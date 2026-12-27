//! Moteur en marche : le cœur partagé, les tâches qui l'alimentent (Stats API, Launch.log, minuteries,
//! « le jeu est-il lancé ? ») et le serveur des overlays.

use super::{Core, CoreConfig, Effect, Hooks, RL_CHECK_MS};
use crate::fetch::HttpClient;
use crate::hub::Hub;
use crate::market::{Market, MarketStore};
use crate::rl_config;
use crate::rl_log_watcher::{self, LogWatcher, POLL_MS};
use crate::server::{self, ServerHandle};
use crate::stats_api::StatsApiClient;
use crate::store::Store;
use crate::stream_bridge::{StreamBridge, StreamEvent};
use crate::tr;
use crate::twitch::{TwitchChat, TwitchEvent, TwitchOptions};
use crate::util::{JsonExt, now_ms};
use crate::vault::Vault;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;

/// Ce qu'il faut pour lancer le moteur.
pub struct EngineConfig {
    pub data_dir: PathBuf,
    pub documents_dir: PathBuf,
    /// Dossier des pages web (overlays, éditeur, tableau de bord web).
    pub web_dir: PathBuf,
    /// Launch.log (par défaut : celui du dossier Documents).
    pub log_path: Option<PathBuf>,
    pub version: String,
    pub vault: Vault,
    pub hooks: Hooks,
}

type Events = (UnboundedReceiver<StreamEvent>, UnboundedReceiver<TwitchEvent>);

struct Inner {
    core: Mutex<Core>,
    hub: Arc<Hub>,
    wake: Arc<Notify>,
    rt: Handle,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    log_watcher: Mutex<Option<LogWatcher>>,
    server: tokio::sync::Mutex<Option<ServerHandle>>,
    /// Galerie, pont OBS / Streamlabs et chat Twitch : ils relisent les réglages dans le cœur, donc ne
    /// sont jamais appelés pendant qu'il est verrouillé (ordre des verrous : le leur, puis le cœur).
    market: Arc<Market>,
    bridge: StreamBridge,
    chat: TwitchChat,
    /// Leurs événements, lus dès le démarrage.
    events: Mutex<Option<Events>>,
}

fn lock_core(i: &Inner) -> MutexGuard<'_, Core> {
    i.core.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Réglages actuels, lus par le pont OBS et le chat (moteur disparu : rien).
fn settings_of(me: &Weak<Inner>) -> Value {
    me.upgrade().map_or(Value::Null, |i| lock_core(&i).store.settings().clone())
}

/// `data.market` et `market.url` vus par la galerie, dans le stockage du moteur.
struct CoreStore(Weak<Inner>);

impl MarketStore for CoreStore {
    fn custom_url(&self) -> String {
        self.0.upgrade().map_or(String::new(), |i| lock_core(&i).store.settings().at("market.url").as_str().unwrap_or("").to_owned())
    }

    fn market(&self) -> Value {
        self.0.upgrade().map_or(Value::Null, |i| lock_core(&i).store.data.market.clone())
    }

    fn set_market(&self, market: Value, save: bool) {
        if let Some(i) = self.0.upgrade() {
            let mut c = lock_core(&i);
            c.store.data.market = market;
            if save {
                c.store.save();
                c.after();
            }
        }
    }
}

/// Le moteur partagé (clonage peu coûteux) : la boucle, le serveur et l'interface s'en servent ensemble.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

impl Engine {
    /// Charge les données (sans rien lancer). À créer depuis le runtime tokio de l'application.
    pub fn new(cfg: EngineConfig) -> Engine {
        let log_path = cfg.log_path.unwrap_or_else(|| rl_log_watcher::default_log_path(&cfg.documents_dir));
        let store = Store::open(&cfg.data_dir, cfg.vault);
        let core = CoreConfig { data_dir: cfg.data_dir, documents_dir: cfg.documents_dir, web_dir: cfg.web_dir, log_path, version: cfg.version, store, hooks: cfg.hooks, clock: Arc::new(now_ms) };
        Engine::from_core(core)
    }

    /// Moteur autour d'un cœur déjà configuré (tests : horloge, stockage…).
    pub fn from_core(cfg: CoreConfig) -> Engine {
        let hub = Arc::new(Hub::new());
        let wake = Arc::new(Notify::new());
        let mut core = Core::new(cfg, hub.clone(), wake.clone());
        let themes = core.themes.clone();
        let version = core.version.clone();
        let vault = core.store.vault().clone();
        let data_dir = core.data_dir.clone();
        let inner = Arc::new_cyclic(|me: &Weak<Inner>| {
            let settings: Arc<dyn Fn() -> Value + Send + Sync> = {
                let me = me.clone();
                Arc::new(move || settings_of(&me))
            };
            let market = Arc::new(Market::new(Arc::new(CoreStore(me.clone())), themes, &version, Arc::new(HttpClient::new())));
            let (bridge, obs_rx) = StreamBridge::new(settings.clone());
            // réponse d'une commande du chat (appelée par la tâche du chat, moteur libre)
            let render: Arc<dyn Fn(&Value) -> String + Send + Sync> = {
                let me = me.clone();
                Arc::new(move |cmd: &Value| me.upgrade().map_or(String::new(), |i| lock_core(&i).chat_response(cmd)))
            };
            let (chat, chat_rx) = TwitchChat::new(TwitchOptions::new(data_dir, settings, render, vault));
            core.chat_status = super::state::to_value(&chat.status());
            Inner {
                core: Mutex::new(core),
                hub,
                wake,
                rt: Handle::current(),
                tasks: Mutex::new(Vec::new()),
                log_watcher: Mutex::new(None),
                server: tokio::sync::Mutex::new(None),
                market,
                bridge,
                chat,
                events: Mutex::new(Some((obs_rx, chat_rx))),
            }
        });
        Engine { inner }
    }

    fn lock(&self) -> MutexGuard<'_, Core> {
        lock_core(&self.inner)
    }

    /// Galerie de thèmes de la communauté.
    pub fn market(&self) -> &Arc<Market> {
        &self.inner.market
    }

    /// Pont vers OBS / Streamlabs.
    pub fn bridge(&self) -> &StreamBridge {
        &self.inner.bridge
    }

    /// Chat Twitch.
    pub fn chat(&self) -> &TwitchChat {
        &self.inner.chat
    }

    /// Travaille sur le cœur (verrouillé le temps de `f`), puis lance le travail asynchrone qu'il demande.
    /// `f` ne doit pas rappeler le moteur.
    pub fn with<R>(&self, f: impl FnOnce(&mut Core) -> R) -> R {
        let (r, effects) = {
            let mut c = self.lock();
            let r = f(&mut c);
            (r, c.take_effects())
        };
        for e in effects {
            self.run_effect(e);
        }
        r
    }

    pub fn hub(&self) -> &Arc<Hub> {
        &self.inner.hub
    }

    fn run_effect(&self, e: Effect) {
        match e {
            Effect::ConfigureStatsApi(opts) => {
                let c = self.lock();
                if let Some(api) = &c.stats_api {
                    api.configure(opts);
                }
            }
            Effect::RestartServer => {
                let me = self.clone();
                self.inner.rt.spawn(async move {
                    // on laisse le temps à la réponse HTTP de partir avant de redémarrer le serveur
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    me.restart_server().await;
                });
            }
            // (appelés aussi depuis le fil de l'interface : on entre dans le runtime pour leurs tâches)
            Effect::ObsApply => {
                let _rt = self.inner.rt.enter();
                self.inner.bridge.apply();
            }
            Effect::ObsTrigger(ty) => {
                let bridge = self.inner.bridge.clone();
                self.inner.rt.spawn(async move {
                    bridge.trigger(&ty).await;
                });
            }
            Effect::ChatConfigure => {
                let _rt = self.inner.rt.enter();
                self.inner.chat.configure();
            }
        }
    }

    fn spawn(&self, fut: impl Future<Output = ()> + Send + 'static) {
        let t = self.inner.rt.spawn(fut);
        self.inner.tasks.lock().unwrap_or_else(PoisonError::into_inner).push(t);
    }

    // ---------------------------------------------------------------- démarrage / arrêt

    /// Lance tout ; rend le port du serveur des overlays.
    pub async fn start(&self) -> std::io::Result<u16> {
        self.with(Core::prepare);
        self.backfill_mmr().await;

        // Stats API
        let opts = self.with(|c| c.stats_opts());
        let (api, mut api_rx) = StatsApiClient::with_runtime(self.inner.rt.clone(), opts);
        api.start();
        self.with(|c| c.stats_api = Some(api));
        let me = self.clone();
        self.spawn(async move {
            while let Some(ev) = api_rx.recv().await {
                me.with(|c| c.on_stats_event(ev));
            }
        });

        // Launch.log
        let path = self.with(|c| c.log_path.clone());
        let (mut watcher, mut log_rx) = LogWatcher::with_runtime(self.inner.rt.clone(), path, POLL_MS);
        watcher.start();
        *self.inner.log_watcher.lock().unwrap_or_else(PoisonError::into_inner) = Some(watcher);
        let me = self.clone();
        self.spawn(async move {
            while let Some(msg) = log_rx.recv().await {
                me.with(|c| c.on_log_msg(msg));
            }
        });

        // minuteries du cœur
        let me = self.clone();
        self.spawn(async move { me.timers().await });

        // thèmes (dossier surveillé), chat Twitch, logiciel de stream
        let (themes, themes_rx) = self.with(|c| (c.themes.clone(), c.themes_rx.take()));
        themes.watch();
        if let Some(mut rx) = themes_rx {
            let me = self.clone();
            self.spawn(async move {
                while rx.recv().await.is_some() {
                    me.with(Core::themes_changed);
                }
            });
        }
        let events = self.inner.events.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some((mut obs_rx, mut chat_rx)) = events {
            let me = self.clone();
            self.spawn(async move {
                while let Some(ev) = obs_rx.recv().await {
                    me.with(|c| c.on_stream_event(ev));
                }
            });
            let me = self.clone();
            self.spawn(async move {
                while let Some(ev) = chat_rx.recv().await {
                    me.with(|c| c.on_chat_event(ev));
                }
            });
        }
        self.inner.chat.start();
        self.inner.bridge.apply();

        // Rocket League lancé ? (avant le serveur : utile même s'il ne peut pas démarrer)
        let me = self.clone();
        self.spawn(async move {
            let mut every = tokio::time::interval(Duration::from_millis(RL_CHECK_MS));
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                every.tick().await;
                let running = tokio::task::spawn_blocking(rl_config::is_rocket_league_running).await.unwrap_or(false);
                me.with(|c| c.set_rl_running(running));
            }
        });

        let port = self.start_server().await?;
        let wanted = self.with(|c| c.store.settings().num_at("port").unwrap_or(5757.0));
        if f64::from(port) != wanted {
            self.with(|c| c.log(tr!("s.portBusy", p = wanted, q = port), "warn"));
        }

        self.with(|c| {
            c.write_text();
            c.log(tr!("s.ready", p = port), "info");
        });
        Ok(port)
    }

    /// Boucle des échéances du cœur (regroupements, minuteries du tracker et du flux caster, écritures).
    async fn timers(&self) {
        loop {
            let wait = self.with(|c| c.next_deadline().map(|t| (t - c.now()).max(0)));
            match wait {
                Some(0) => self.with(Core::tick),
                Some(ms) => {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(ms as u64)) => self.with(Core::tick),
                        _ = self.inner.wake.notified() => {}
                    }
                }
                None => self.inner.wake.notified().await,
            }
        }
    }

    /// MMR des sessions de jeu précédentes : ton MMR est connu dès le lancement de l'app.
    async fn backfill_mmr(&self) {
        let (enabled, path, newer) = self.with(|c| (c.store.settings().truthy_at("mmr.enabled"), c.log_path.clone(), c.mmr.last_sample_at(&c.store) - 60_000));
        if !enabled {
            return;
        }
        let samples = tokio::task::spawn_blocking(move || rl_log_watcher::scan_backups(&path, 12, newer as f64)).await;
        match samples {
            Ok(s) => self.with(|c| c.backfill_mmr(&s)),
            Err(e) => self.with(|c| c.log(tr!("s.oldLogs", e = e.to_string()), "warn")),
        }
    }

    /// Arrête tout et écrit les données.
    pub async fn stop(&self) {
        let tasks: Vec<JoinHandle<()>> = self.inner.tasks.lock().unwrap_or_else(PoisonError::into_inner).drain(..).collect();
        for t in tasks {
            t.abort();
        }
        let watcher = self.inner.log_watcher.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut w) = watcher {
            w.stop();
        }
        let themes = self.with(|c| {
            if let Some(api) = c.stats_api.take() {
                api.stop();
            }
            // (jeu disparu en pleine partie : elle est close maintenant plutôt qu'oubliée)
            c.shutdown();
            c.themes.clone()
        });
        themes.stop();
        self.inner.chat.stop();
        self.inner.bridge.stop();
        self.stop_server().await;
        // dernière chance : un fichier tenu un instant par un autre programme ne fait pas perdre la session
        for _ in 0..5 {
            self.with(|c| c.store.flush());
            if !self.with(|c| c.store.is_dirty()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    // ---------------------------------------------------------------- serveur

    /// Ouvre le serveur sur le port réglé, ou l'un des 19 suivants s'il est pris.
    async fn start_server(&self) -> std::io::Result<u16> {
        let (wanted, lan) = self.with(|c| {
            let s = c.store.settings();
            let p = s.num_at("port").filter(|p| (1.0..=65535.0).contains(p)).unwrap_or(5757.0) as u16;
            (p, s.truthy_at("lanAccess"))
        });
        let handle = server::start(self.clone(), wanted, lan).await?;
        let port = handle.port;
        let lan_addresses = if lan { server::lan_addresses() } else { Vec::new() };
        self.with(|c| {
            c.server = super::ServerInfo { port, lan };
            c.lan_addresses = lan_addresses;
            c.changed();
        });
        *self.inner.server.lock().await = Some(handle);
        Ok(port)
    }

    async fn stop_server(&self) {
        let handle = self.inner.server.lock().await.take();
        if let Some(h) = handle {
            h.stop().await;
        }
        self.inner.hub.clear();
        self.with(|c| c.server = super::ServerInfo::default());
    }

    /// Port ou accès réseau changés : le serveur repart avec les nouveaux réglages.
    pub async fn restart_server(&self) {
        self.stop_server().await;
        match self.start_server().await {
            Ok(port) => {
                let hook = self.with(|c| {
                    let lan = if c.store.settings().truthy_at("lanAccess") { tr!("s.lan") } else { String::new() };
                    c.log(tr!("s.restarted", p = port, lan = lan), "info");
                    c.hooks.on_server_restarted.clone()
                });
                if let Some(h) = hook {
                    h(port);
                }
            }
            Err(e) => self.with(|c| c.log(tr!("s.restartFail", e = e.to_string()), "error")),
        }
    }

    // ---------------------------------------------------------------- actions longues

    /// Active la Stats API dans les fichiers du jeu ; `rate` : fréquence imposée (mode caster), sinon celle du jeu.
    pub async fn enable_stats_api(&self, elevated: bool, rate: Option<f64>) -> Value {
        let (rate, force) = match rate {
            Some(r) if r > 0.0 => (crate::util::js_round(r).clamp(1.0, 120.0), true),
            _ => (10.0, false),
        };
        let docs = self.with(|c| c.documents_dir.clone());
        if elevated {
            let r = tokio::task::spawn_blocking(move || rl_config::enable_stats_api_elevated(&docs, rate, force)).await;
            return match r {
                Ok(_) => self.with(|c| {
                    let config = super::state::to_value(c.refresh_rl_config());
                    c.log(tr!("s.apiAdmin"), "info");
                    json!({ "ok": true, "config": config })
                }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            };
        }
        let r = tokio::task::spawn_blocking(move || rl_config::enable_stats_api(&docs, rate, force)).await;
        match r {
            Ok(r) => self.with(|c| {
                let config = super::state::to_value(c.refresh_rl_config());
                let failed: Vec<&rl_config::WriteResult> = r.results.iter().filter(|x| !x.ok).collect();
                if failed.is_empty() {
                    c.log(tr!("s.apiEnabled"), "info");
                } else {
                    let f = failed.iter().map(|f| f.file.as_str()).collect::<Vec<_>>().join(", ");
                    c.log(tr!("s.writeFail", f = f), "warn");
                }
                json!({
                    "ok": failed.is_empty(),
                    "needsAdmin": failed.iter().any(|f| f.needs_admin == Some(true)),
                    "results": r.results,
                    "config": config,
                })
            }),
            Err(e) => json!({ "ok": false, "error": e.to_string() }),
        }
    }
}
