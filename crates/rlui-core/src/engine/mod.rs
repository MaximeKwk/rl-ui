//! Moteur de l'application (sans interface) : relie la Stats API, Launch.log, le tracker, le MMR,
//! le flux caster, le stockage, les fichiers texte et les pages connectées (`core/index.js` de la v2).
//!
//! Tout l'état vit dans [`Core`], machine synchrone : l'heure vient de son horloge, ses minuteries sont
//! des échéances ([`Core::next_deadline`] / [`Core::tick`]) et ce qui demande une tâche asynchrone
//! (redémarrer le serveur…) est rendu sous forme d'[`Effect`]. [`Engine`] la partage entre la boucle
//! asynchrone (messages du jeu et du journal), le serveur HTTP/WebSocket et l'interface native.

mod actions;
mod integrations;
mod run;
mod state;

pub use run::{Engine, EngineConfig};

use crate::caster::{CasterFeed, CasterOut};
use crate::caster_assets::CasterAssets;
use crate::hub::{Filter, Hub};
use crate::journal;
use crate::mmr::{MmrTracker, MmrUpdate};
use crate::playlists;
use crate::record::MatchRecord;
use crate::rl_config::{self, StatsConfig};
use crate::rl_log_watcher::{LogMsg, LogNotice, LogState};
use crate::stats::{self, Stats};
use crate::stats_api::{ApiState, StatsApiClient, StatsApiEvent, StatsApiOpts, StatsApiStatus, Transport};
use crate::store::Store;
use crate::text_export::{TextExporter, render_template};
use crate::themes::{ThemeEvent, ThemeManager};
use crate::tr;
use crate::tracker::{Before, Ctx, Tracker, TrackerEvent};
use crate::util::{JsonExt, js_number, js_round, js_string, new_uuid, num_value, truthy};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedReceiver;

/// Regroupement des envois de l'état (`_changed` de la v2).
pub const CHANGE_DELAY_MS: i64 = 120;
/// Au plus ~20 envois par seconde de l'état du mode caster.
pub const CASTER_MIN_GAP_MS: i64 = 50;
/// Lignes gardées dans le journal de l'application.
pub const LOG_MAX: usize = 200;
/// Fréquence de la vérification « Rocket League est-il lancé ? ».
pub const RL_CHECK_MS: u64 = 5000;
/// Page de dons du développeur (un pourboire libre : RL-UI reste gratuit, rien n'est réservé aux donateurs).
pub const DONATE_URL: &str = "https://ko-fi.com/maximekwk";

pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
pub type ValueHook = Arc<dyn Fn(&Value) + Send + Sync>;
pub type PathHook = Arc<dyn Fn(&Path) -> bool + Send + Sync>;
pub type UrlHook = Arc<dyn Fn(&str) -> bool + Send + Sync>;
pub type SettingsHook = Arc<dyn Fn(&Value, &Value) + Send + Sync>;

/// Rappels fournis par l'application (fenêtre native, bureau). Appelés pendant que le moteur est
/// verrouillé : ils ne doivent pas rappeler le moteur (sinon blocage), seulement prévenir ou lancer.
#[derive(Clone, Default)]
pub struct Hooks {
    /// L'état a changé (au plus toutes les 120 ms) : l'interface se redessine.
    pub on_changed: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Une alerte vient de partir vers les overlays.
    pub on_alert: Option<ValueHook>,
    /// Ouvre un dossier dans l'explorateur.
    pub open_path: Option<PathHook>,
    /// Ouvre une adresse dans le navigateur.
    pub open_external: Option<UrlHook>,
    /// Réglages modifiés : (nouveaux, anciens).
    pub on_settings_changed: Option<SettingsHook>,
    /// Le serveur des overlays a redémarré sur ce port.
    pub on_server_restarted: Option<Arc<dyn Fn(u16) + Send + Sync>>,
    /// Mise à jour du logiciel (absent : « pas de mise à jour ici », comme la v2 hors Electron).
    pub update_action: Option<UpdateHook>,
    /// Version du Microsoft Store : pas de lien de don (ses règles encadrent les paiements proposés).
    pub no_donate: bool,
}

/// Mise à jour du logiciel (`check` / `install`), fournie par l'application de bureau.
pub type UpdateHook = Arc<dyn Fn(&str) -> std::pin::Pin<Box<dyn Future<Output = Value> + Send>> + Send + Sync>;

/// Travail asynchrone demandé par le moteur, fait par [`Engine`] une fois le verrou rendu.
/// (Le pont OBS / Streamlabs et le chat Twitch relisent les réglages dans le moteur : ils ne sont
/// jamais appelés pendant qu'il est verrouillé.)
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Port ou accès réseau changés : le serveur redémarre (après le départ de la réponse HTTP).
    RestartServer,
    /// Adresse ou mode de connexion de la Stats API changés.
    ConfigureStatsApi(StatsApiOpts),
    /// Réglages du logiciel de stream changés : (re)connexion ou arrêt.
    ObsApply,
    /// Action du logiciel de stream liée à un événement (`win`, `overtime`…).
    ObsTrigger(String),
    /// Chat Twitch activé / désactivé.
    ChatConfigure,
}

/// Une ligne du journal de l'application.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LogLine {
    pub at: i64,
    pub msg: String,
    pub level: &'static str,
    /// `chat` : ligne qui cite des spectateurs, laissée hors du rapport de diagnostic.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub tag: &'static str,
}

/// Serveur des overlays tel que le moteur le voit (adresse affichée, accès réseau).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    /// Port d'écoute (0 = arrêté).
    pub port: u16,
    pub lan: bool,
}

/// État du moteur. Une seule instance, verrouillée par [`Engine`].
pub struct Core {
    pub version: String,
    pub data_dir: PathBuf,
    pub documents_dir: PathBuf,
    pub web_dir: PathBuf,
    pub log_path: PathBuf,
    pub sounds_dir: PathBuf,
    pub store: Store,
    pub tracker: Tracker,
    pub caster: CasterFeed,
    pub mmr: MmrTracker,
    /// État tiré de Launch.log.
    pub log: LogState,
    pub text: TextExporter,
    /// Client de la Stats API (absent dans les tests du moteur).
    pub stats_api: Option<StatsApiClient>,
    pub logs: Vec<LogLine>,
    pub rl_config: Option<StatsConfig>,
    pub rl_running: bool,
    pub hotkey_errors: Vec<Value>,
    /// Mises à jour (fournies par l'application de bureau).
    pub update: Value,
    pub hooks: Hooks,
    pub hub: Arc<Hub>,
    pub server: ServerInfo,
    /// Adresses IPv4 du PC sur le réseau local (rafraîchies au démarrage du serveur).
    pub lan_addresses: Vec<String>,
    /// Thèmes des overlays (intégrés et installés).
    pub themes: Arc<ThemeManager>,
    pub(crate) themes_rx: Option<UnboundedReceiver<ThemeEvent>>,
    /// Logos et photos du mode caster.
    pub caster_assets: CasterAssets,
    /// Dernier état connu du logiciel de stream et du chat Twitch (copiés à chaque changement : le
    /// moteur ne les interroge jamais lui-même, voir [`Effect`]).
    pub obs_status: Value,
    pub chat_status: Value,
    clock: Clock,
    wake: Arc<Notify>,
    stats_cache: OnceCell<Stats>,
    change_due: Option<i64>,
    caster_due: Option<i64>,
    caster_sent_at: i64,
    save_due: Option<i64>,
    journal_rev: u64,
    themes_rev: u64,
    backfilling: bool,
    /// Ce qu'un lien « rlui:// » demande d'afficher (thème de la galerie à ouvrir).
    intent: Option<Value>,
    effects: Vec<Effect>,
}

/// Ce qu'il faut pour créer le cœur (sans réseau ni tâche : utilisable dans les tests).
pub struct CoreConfig {
    pub data_dir: PathBuf,
    pub documents_dir: PathBuf,
    pub web_dir: PathBuf,
    pub log_path: PathBuf,
    pub version: String,
    pub store: Store,
    pub hooks: Hooks,
    pub clock: Clock,
}

impl Core {
    pub fn new(cfg: CoreConfig, hub: Arc<Hub>, wake: Arc<Notify>) -> Core {
        let mut store = cfg.store;
        crate::i18n::set_lang(store.settings().str_at("language"));
        let mmr = MmrTracker::new(&mut store);
        let text = TextExporter::new(cfg.data_dir.join("texte"));
        let (themes, themes_rx) = ThemeManager::new(cfg.web_dir.join("themes"), cfg.data_dir.join("themes"));
        let caster_assets = CasterAssets::new(cfg.data_dir.join("caster"));
        let software = if store.settings().str_at("obs.software") == "streamlabs" { "streamlabs" } else { "obs" };
        let obs_status = json!({ "state": "off", "error": "", "software": software, "name": if software == "streamlabs" { "Streamlabs" } else { "OBS" }, "version": "" });
        Core {
            version: cfg.version,
            sounds_dir: cfg.data_dir.join("sounds"),
            data_dir: cfg.data_dir,
            documents_dir: cfg.documents_dir,
            web_dir: cfg.web_dir,
            log_path: cfg.log_path,
            store,
            tracker: Tracker::new(),
            caster: CasterFeed::new(),
            mmr,
            log: LogState::new(),
            text,
            stats_api: None,
            logs: Vec::new(),
            rl_config: None,
            rl_running: false,
            hotkey_errors: Vec::new(),
            update: json!({ "state": "idle", "mode": "dev" }),
            hooks: cfg.hooks,
            hub,
            server: ServerInfo::default(),
            lan_addresses: Vec::new(),
            themes: Arc::new(themes),
            themes_rx: Some(themes_rx),
            caster_assets,
            obs_status,
            chat_status: Value::Null,
            clock: cfg.clock,
            wake,
            stats_cache: OnceCell::new(),
            change_due: None,
            caster_due: None,
            caster_sent_at: 0,
            save_due: None,
            journal_rev: 0,
            themes_rev: 0,
            backfilling: false,
            intent: None,
            effects: Vec::new(),
        }
    }

    pub fn now(&self) -> i64 {
        (self.clock)()
    }

    /// Travail asynchrone en attente (vidé par [`Engine`]).
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    // ---------------------------------------------------------------- minuteries

    /// Prochaine échéance (ms) à laquelle appeler [`Core::tick`].
    pub fn next_deadline(&self) -> Option<i64> {
        [self.tracker.next_deadline(), self.caster.next_deadline(), self.change_due, self.caster_due, self.save_due].into_iter().flatten().min()
    }

    /// Fait avancer les minuteries arrivées à échéance.
    pub fn tick(&mut self) {
        let now = self.now();
        if self.tracker.next_deadline().is_some_and(|t| t <= now) {
            self.with_tracker(|t, cx| t.tick(cx));
        }
        if self.caster.next_deadline().is_some_and(|t| t <= now) {
            self.caster.tick(now);
            self.pump_caster();
        }
        if self.caster_due.is_some_and(|t| t <= now) {
            self.caster_due = None;
            self.caster_sent_at = now;
            if self.server.port != 0 && self.hub.has(Filter::CASTER) {
                let state = self.caster_state();
                self.hub.broadcast(&json!({ "type": "caster", "state": state }), Filter::CASTER);
            }
        }
        if self.change_due.is_some_and(|t| t <= now) {
            self.change_due = None;
            self.emit_changed();
        }
        if self.save_due.is_some_and(|t| t <= now) {
            self.save_due = None;
            self.save_now();
        }
        self.after();
    }

    /// À la fin de chaque opération : écriture de data.json regroupée (250 ms) si quelque chose a changé.
    pub(crate) fn after(&mut self) {
        if self.store.is_dirty() && self.save_due.is_none() {
            self.save_due = Some(self.now() + self.store.save_delay_ms() as i64);
            self.wake.notify_one();
        }
    }

    /// Écrit data.json ; un échec (puis le retour à la normale) est dit une fois dans le journal.
    fn save_now(&mut self) {
        let failing = self.store.last_error().is_some();
        self.store.flush();
        match self.store.last_error().map(str::to_owned) {
            Some(e) if !failing => self.log(tr!("s.saveFail", e = e), "error"),
            None if failing => self.log(tr!("s.saveBack"), "info"),
            _ => {}
        }
    }

    /// État à renvoyer aux pages (regroupé : au plus un envoi toutes les 120 ms).
    pub fn changed(&mut self) {
        if self.change_due.is_none() {
            self.change_due = Some(self.now() + CHANGE_DELAY_MS);
            self.wake.notify_one();
        }
    }

    fn emit_changed(&mut self) {
        if let Some(h) = &self.hooks.on_changed {
            h();
        }
        if self.server.port == 0 {
            return;
        }
        if self.hub.has(Filter::ALL) {
            let state = self.public_state();
            self.hub.broadcast(&json!({ "type": "state", "state": state }), Filter::ALL);
        }
        // (l'état du tableau de bord est lourd : calculé seulement s'il est ouvert)
        if self.hub.has(Filter::DASHBOARD) {
            let data = self.dashboard_state();
            self.hub.broadcast(&json!({ "type": "dashboard", "data": data }), Filter::DASHBOARD);
        }
    }

    /// Bilan, fichiers texte et état à refaire (une partie ajoutée, retirée ou corrigée).
    pub(crate) fn stats_changed(&mut self) {
        self.stats_cache.take();
        self.write_text();
        self.changed();
    }

    /// État du mode caster à renvoyer (au plus ~20 envois par seconde).
    pub(crate) fn caster_changed(&mut self) {
        if self.caster_due.is_some() {
            return;
        }
        let now = self.now();
        let wait = (CASTER_MIN_GAP_MS - (now - self.caster_sent_at)).max(0);
        self.caster_due = Some(now + wait);
        self.wake.notify_one();
    }

    /// Nouvelle liste de thèmes : les pages rechargent leur habillage.
    pub fn themes_changed(&mut self) {
        self.themes_rev += 1;
        self.broadcast_config();
        self.changed();
    }

    /// Réglages des overlays à renvoyer à toutes les pages.
    pub(crate) fn broadcast_config(&mut self) {
        if self.hub.has(Filter::ALL) {
            let config = self.overlay_config();
            self.hub.broadcast(&json!({ "type": "config", "config": config }), Filter::ALL);
        }
    }

    // ---------------------------------------------------------------- journal de l'application

    pub fn log(&mut self, msg: impl Into<String>, level: &'static str) {
        self.log_tagged(msg, level, "");
    }

    pub fn log_tagged(&mut self, msg: impl Into<String>, level: &'static str, tag: &'static str) {
        let msg = msg.into();
        if std::env::var_os("RLUI_DEBUG").is_some() {
            println!("[{level}] {msg}");
        }
        self.logs.push(LogLine { at: self.now(), msg, level, tag });
        if self.logs.len() > LOG_MAX {
            let n = self.logs.len() - LOG_MAX;
            self.logs.drain(..n);
        }
        self.changed();
    }

    // ---------------------------------------------------------------- démarrage / arrêt

    /// Avant l'ouverture du serveur : nouvelle session si la dernière partie est ancienne,
    /// configuration Stats API du jeu.
    pub fn prepare(&mut self) {
        let now = self.now();
        if self.store.recovered() {
            self.log(tr!("s.dg.storageRecovered"), "warn");
        }
        self.store.auto_reset_if_idle(now);
        self.refresh_rl_config();
        self.after();
    }

    /// Réglages de connexion de la Stats API : ceux de l'utilisateur, sinon ceux du jeu.
    pub fn stats_opts(&self) -> StatsApiOpts {
        let s = self.store.settings();
        let eff = self.rl_config.as_ref().map(|c| c.effective);
        let port = |path: &str, def: f64| -> u16 {
            let v = js_number(s.at(path));
            let p = if v > 0.0 { v } else { def };
            if (1.0..=65535.0).contains(&p) { p as u16 } else { 0 }
        };
        let host = s.str_at("stats.host");
        let transport = s.str_at("stats.transport");
        StatsApiOpts {
            host: if host.is_empty() { "127.0.0.1".into() } else { host.into() },
            tcp_port: port("stats.tcpPort", eff.map_or(rl_config::DEFAULT_PORT, |e| e.port.0)),
            web_port: port("stats.webPort", eff.map_or(rl_config::DEFAULT_WEB_PORT, |e| e.web_port.0)),
            transport: if transport.is_empty() { "auto".into() } else { transport.into() },
        }
    }

    /// Relit la configuration Stats API du jeu (fichiers .ini) et reconfigure le client.
    pub fn refresh_rl_config(&mut self) -> &StatsConfig {
        self.rl_config = Some(rl_config::get_stats_config(&self.documents_dir));
        self.effects.push(Effect::ConfigureStatsApi(self.stats_opts()));
        self.changed();
        self.rl_config.as_ref().expect("configuration lue")
    }

    /// Changement d'état du jeu (lancé / fermé).
    pub fn set_rl_running(&mut self, running: bool) {
        if running != self.rl_running {
            self.rl_running = running;
            self.log(tr!(if running { "s.rlRunning" } else { "s.rlClosed" }), "info");
        }
    }

    /// MMR des sessions de jeu précédentes (copies de Launch.log) : connu dès le lancement.
    pub fn backfill_mmr(&mut self, samples: &[crate::rl_log_watcher::MmrSample]) {
        self.backfilling = true;
        let mut n = 0;
        for s in samples {
            if let Some(u) = self.mmr.on_sample(&mut self.store, s) {
                n += 1;
                self.on_mmr_update(u);
            }
        }
        self.backfilling = false;
        if n > 0 {
            self.log(crate::i18n::tn("s.mmrFound", f64::from(n), &[]), "info");
        }
        self.after();
    }

    /// Jeu disparu en pleine partie : elle est close maintenant plutôt qu'oubliée ; tout est écrit.
    pub fn shutdown(&mut self) {
        self.with_tracker(|t, cx| t.shutdown(cx));
        self.store.flush();
    }

    // ---------------------------------------------------------------- événements

    /// Message de la Stats API.
    pub fn on_stats_event(&mut self, ev: StatsApiEvent) {
        match ev {
            StatsApiEvent::Message(env) => {
                self.with_tracker(|t, cx| t.handle(cx, &env.event, &env.data));
                let now = self.now();
                self.caster.handle(now, &env.event, &env.data);
                self.pump_caster();
            }
            StatsApiEvent::Connected(kind) => {
                let k = if kind == Transport::Tcp { "TCP" } else { "WebSocket" };
                self.log(tr!("s.apiConnected", k = k), "info");
            }
            StatsApiEvent::Disconnected(_) => {
                self.log(tr!("s.apiDisconnected"), "info");
                self.with_tracker(|t, cx| t.on_disconnected(cx));
                self.caster.on_disconnected();
                self.pump_caster();
            }
            StatsApiEvent::Status(_) => self.changed(),
        }
        self.after();
    }

    /// Message du lecteur de Launch.log.
    pub fn on_log_msg(&mut self, msg: LogMsg) {
        for n in self.log.handle(msg) {
            match n {
                LogNotice::Account(a) => {
                    self.log(tr!("s.account", n = a.name, p = a.platform), "info");
                    self.store.learn_id(&a.id);
                    self.changed();
                }
                LogNotice::Playlist(_) | LogNotice::Change => self.changed(),
                LogNotice::Mmr(s) => {
                    if self.store.settings().truthy_at("mmr.enabled")
                        && let Some(u) = self.mmr.on_sample(&mut self.store, &s)
                    {
                        self.on_mmr_update(u);
                    }
                    self.changed();
                }
                // recherche de partie vue mais MMR inutilisable (plusieurs modes cochés…) : on le dit, une fois par recherche
                LogNotice::MmrSkip(e) => {
                    let at = e.at.unwrap_or(0);
                    if self.store.settings().truthy_at("mmr.enabled") && self.now() - at < 60_000 {
                        let why = match e.why.as_str() {
                            w @ ("multi" | "no-account") => w,
                            _ => "other",
                        };
                        let t = crate::util::local_when(at, self.now());
                        self.log(tr!(&format!("s.dg.mmrSkip.{why}"), t = t), "warn");
                    }
                    self.changed();
                }
            }
        }
        self.after();
    }

    fn on_mmr_update(&mut self, u: MmrUpdate) {
        if let Some(m) = &u.log {
            self.log(m.clone(), "info");
        }
        if !self.backfilling
            && let Some(delta) = u.delta
            && delta.0.abs() >= 0.05
        {
            let d = js_round(delta.0) as i64;
            let n = u.assigned.len();
            let g = if n > 1 { tr!("s.overGames", n = n) } else { String::new() };
            let pl = playlists::describe(Some(u.playlist), true).name;
            let sign = if d > 0 { "+" } else { "" };
            self.log(tr!("s.mmr", pl = pl, v = js_round(u.mmr.0), d = format!("{sign}{d}"), g = g), "info");
        }
        self.stats_changed();
    }

    /// Appelle le tracker avec le stockage et l'état du journal, puis traite ce qu'il annonce.
    pub(crate) fn with_tracker<R>(&mut self, f: impl FnOnce(&mut Tracker, &mut Ctx) -> R) -> R {
        let now = self.now();
        let Core { tracker, store, log, .. } = self;
        let mut cx = Ctx { store, log: Some(&*log), now };
        let r = f(tracker, &mut cx);
        self.pump_tracker();
        r
    }

    fn pump_tracker(&mut self) {
        for ev in self.tracker.drain_events() {
            match ev {
                TrackerEvent::Live => self.changed(),
                TrackerEvent::Log(m) => self.log(m, "info"),
                TrackerEvent::Identity(i) => {
                    let via = if ["account", "known", "name", "camera", "manual"].contains(&i.via.as_str()) { tr!(&format!("s.via.{}", i.via)) } else { i.via.clone() };
                    self.log(tr!("s.playing", n = i.name, v = via), "info");
                }
                TrackerEvent::Session => {
                    self.log(tr!("s.autoSession"), "info");
                    self.stats_changed();
                }
                TrackerEvent::Overtime(info) => {
                    self.log("OVERTIME !", "info");
                    let mut data = serde_json::to_value(&info).unwrap_or(Value::Null);
                    data["playlist"] = Value::String(info.playlist.name.clone());
                    self.alert("overtime", data);
                    self.obs_trigger("overtime");
                }
                TrackerEvent::Result(r) => self.on_result(&r.id),
                TrackerEvent::Corrected(r, before) => self.on_corrected(&r.id, &before),
                TrackerEvent::Decision(d) => {
                    journal::add(&mut self.store, d.to_map());
                    self.journal_rev += 1;
                    self.changed();
                }
                TrackerEvent::RecordUpdated(_) => self.stats_changed(),
                TrackerEvent::Goal(_) => {}
            }
        }
    }

    fn pump_caster(&mut self) {
        for out in self.caster.drain_events() {
            match out {
                CasterOut::Update => self.caster_changed(),
                CasterOut::Event(e) => self.hub.broadcast(&json!({ "type": "casterEvent", "event": e }), Filter::CASTER),
                CasterOut::Ended(r) => self.caster_ended(r.winner),
            }
        }
    }

    // ---------------------------------------------------------------- résultats et alertes

    fn result_type(r: &MatchRecord) -> &'static str {
        match (r.is_win(), r.overtime) {
            (true, true) => "ot_win",
            (true, false) => "win",
            (false, true) => "ot_loss",
            (false, false) => "loss",
        }
    }

    fn on_result(&mut self, id: &str) {
        // estimation immédiate de la variation de MMR (remplacée par la vraie valeur à la prochaine file)
        if self.store.settings().truthy_at("mmr.enabled") {
            self.mmr.on_match(&mut self.store, id, false);
        }
        self.stats_changed();
        let Some(r) = self.store.get_match(id).cloned() else { return };
        let st = self.session_stats().clone();
        let mmr_txt = r.mmr.as_ref().map_or(String::new(), |m| format!(" · MMR ≈ {}{}", if m.delta.0 > 0.0 { "+" } else { "" }, crate::util::js_num_str(js_round(m.delta.0))));
        let msg = tr!(
            "s.result",
            r = tr!(if r.is_win() { "s.win" } else { "s.loss" }),
            ot = if r.overtime { tr!("s.inOt") } else { String::new() },
            ab = if r.abandon() { tr!("s.ab") } else { String::new() },
            s = score_pair(&r),
            pl = playlists::label(&r),
            w = st.wins,
            lw = self.label_win(),
            l = st.losses,
            ll = self.label_loss(),
            mmr = mmr_txt,
        );
        self.log(msg, if r.is_win() { "win" } else { "loss" });
        let ty = Self::result_type(&r);
        if !r.abandon() || self.store.settings().truthy_at("alerts.alertOnAbandon") {
            let data = self.alert_data(&r, &st);
            self.alert(ty, data);
            self.obs_trigger(ty);
        }
        let milestone = self.store.settings().at("alerts.streakMilestones").as_array().is_some_and(|a| a.iter().any(|v| v.as_f64() == Some(st.streak as f64)));
        if r.is_win() && milestone {
            let mut data = self.alert_data(&r, &st);
            data["n"] = Value::from(st.streak);
            self.alert("streak", data);
            self.obs_trigger("streak");
        }
    }

    // Retour dans une partie notée comme abandon : le vrai résultat l'a remplacée (compteurs, MMR, alerte).
    fn on_corrected(&mut self, id: &str, before: &Before) {
        self.mmr.forget(&mut self.store, id);
        if self.store.settings().truthy_at("mmr.enabled") {
            self.mmr.on_match(&mut self.store, id, false);
        }
        self.stats_changed();
        let Some(r) = self.store.get_match(id).cloned() else { return };
        let st = self.session_stats().clone();
        let msg =
            tr!("s.dg.correctedLog", r = tr!(if r.is_win() { "s.win" } else { "s.loss" }), ot = if r.overtime { tr!("s.inOt") } else { String::new() }, s = score_pair(&r), pl = playlists::label(&r),);
        self.log(msg, if r.is_win() { "win" } else { "loss" });
        // la défaite n'est pas annoncée deux fois si l'abandon l'avait déjà été
        if r.result != before.result || !self.store.settings().truthy_at("alerts.alertOnAbandon") {
            let ty = Self::result_type(&r);
            let data = self.alert_data(&r, &st);
            self.alert(ty, data);
            self.obs_trigger(ty);
        }
    }

    pub(crate) fn alert_data(&self, r: &MatchRecord, st: &Stats) -> Value {
        let mut o = Map::new();
        o.insert("result".into(), Value::String(r.result.clone()));
        // (`undefined` en v2 : la clé n'est pas écrite)
        if let Some(f) = r.score_for {
            o.insert("scoreFor".into(), Value::from(f));
        }
        if let Some(a) = r.score_against {
            o.insert("scoreAgainst".into(), Value::from(a));
        }
        o.insert("overtime".into(), Value::Bool(r.overtime));
        o.insert("otSeconds".into(), Value::from(r.ot_seconds.unwrap_or(0)));
        o.insert("abandon".into(), Value::Bool(r.abandon()));
        o.insert("mvp".into(), Value::Bool(r.mvp()));
        o.insert("playlist".into(), Value::String(playlists::label(r)));
        o.insert("manual".into(), Value::Bool(r.manual));
        o.insert("streak".into(), Value::from(st.streak));
        o.insert("wins".into(), Value::from(st.wins));
        o.insert("losses".into(), Value::from(st.losses));
        o.insert("winRate".into(), Value::from(st.win_rate));
        o.insert("n".into(), Value::from(st.streak));
        let mmr = match (&r.mmr, self.store.settings().truthy_at("mmr.showInAlerts")) {
            (Some(m), true) => {
                let mut x = Map::new();
                x.insert("delta".into(), num_value(m.delta.0));
                if let Some(a) = m.after {
                    x.insert("after".into(), num_value(a.0));
                }
                x.insert("learned".into(), Value::Bool(m.learned == Some(true)));
                x.insert("status".into(), Value::String(m.status.clone()));
                Value::Object(x)
            }
            _ => Value::Null,
        };
        o.insert("mmr".into(), mmr);
        Value::Object(o)
    }

    /// Envoie une alerte aux overlays (si ce type est activé). Rend l'alerte envoyée.
    pub fn alert(&mut self, ty: &str, data: Value) -> Option<Value> {
        let s = self.store.settings();
        if !s.truthy_at(&format!("alerts.enabled.{ty}")) {
            return None;
        }
        let text = s.str_at(&format!("alerts.texts.{ty}"));
        let tpl = if text.is_empty() { tr!(&format!("alert.{ty}")) } else { text.to_owned() };
        // `data.n ?? data.streak ?? ''`
        let n = [data.get("n"), data.get("streak")].into_iter().flatten().find(|v| !v.is_null()).map_or(String::new(), js_string);
        let duration = js_number(s.at(&format!("alerts.duration.{ty}")));
        let test = truthy(data.get("test").unwrap_or(&Value::Null));
        let alert = json!({
            "id": new_uuid(),
            "type": ty,
            "at": self.now(),
            "title": render_template(&tpl, &[("n", n)]),
            "duration": num_value(if duration.is_nan() || duration == 0.0 { 4.0 } else { duration }),
            "data": data,
            "test": test,
        });
        self.hub.broadcast(&json!({ "type": "alert", "alert": alert }), Filter::ALL);
        if let Some(h) = &self.hooks.on_alert {
            h(&alert);
        }
        Some(alert)
    }

    /// Action du logiciel de stream liée à une alerte (OBS / Streamlabs), faite une fois le moteur rendu.
    pub(crate) fn obs_trigger(&mut self, ty: &str) {
        self.effects.push(Effect::ObsTrigger(ty.to_owned()));
    }

    // ---------------------------------------------------------------- bilan, textes

    pub fn session_stats(&self) -> &Stats {
        self.stats_cache.get_or_init(|| stats::compute(self.store.session_matches(None)))
    }

    pub(crate) fn write_text(&mut self) {
        let st = self.session_stats().clone();
        let mmr = self.mmr_summary_now().and_then(|s| s.text());
        let Core { store, text, .. } = self;
        let ms = store.session_matches(None);
        text.write(&st, store.settings(), ms.last().copied(), mmr);
    }

    pub fn label_win(&self) -> String {
        let v = self.store.settings().str_at("overlay.labelWin");
        if v.is_empty() { tr!("lbl.w") } else { v.to_owned() }
    }

    pub fn label_loss(&self) -> String {
        let v = self.store.settings().str_at("overlay.labelLoss");
        if v.is_empty() { tr!("lbl.l") } else { v.to_owned() }
    }

    /// État de la Stats API (`stats.status` de la v2).
    pub fn api_status(&self) -> StatsApiStatus {
        match &self.stats_api {
            Some(c) => c.status(),
            None => {
                let o = self.stats_opts();
                StatsApiStatus {
                    state: ApiState::Off,
                    transport: None,
                    connected: Vec::new(),
                    last_message_at: 0,
                    messages: 0,
                    host: o.host,
                    tcp_port: o.tcp_port,
                    web_port: o.web_port,
                    transport_mode: o.transport,
                }
            }
        }
    }

    /// `live` (messages reçus), `running` (jeu lancé ou connecté sans message) ou `closed`.
    pub fn rl_state(&self) -> &'static str {
        let api = self.api_status().state;
        if api == ApiState::Live {
            "live"
        } else if self.rl_running || api == ApiState::Waiting {
            "running"
        } else {
            "closed"
        }
    }
}

/// `${r.scoreFor}-${r.scoreAgainst}` (score inconnu : `undefined`, comme la v2).
fn score_pair(r: &MatchRecord) -> String {
    let f = |v: Option<i64>| v.map_or("undefined".to_owned(), |x| x.to_string());
    format!("{}-{}", f(r.score_for), f(r.score_against))
}

#[cfg(test)]
mod tests;
