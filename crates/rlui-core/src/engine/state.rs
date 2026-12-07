//! États envoyés aux pages et à l'interface : état public (overlays), réglages des overlays,
//! tableau de bord, mode caster, statistiques.

use super::{Core, DONATE_URL};
use crate::insights;
use crate::mmr::{MmrTracker, Summary, SummaryEntry};
use crate::playlists;
use crate::record::MatchRecord;
use crate::settings::{ALERT_TYPES, DEFAULT_THEME};
use crate::stats;
use crate::text_export::{custom_template, render_template, template_vars};
use crate::tr;
use crate::tracker::LiveState;
use crate::util::{JsonExt, js_number, js_round, js_string, truthy};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// Valeur JSON d'une structure (jamais d'erreur pour nos types).
pub(crate) fn to_value<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// `({ key, ...e }) => e`
fn without_key(mut v: Value) -> Value {
    if let Value::Object(m) = &mut v {
        m.shift_remove("key");
    }
    v
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `String(x || '')` de JavaScript.
fn js_text_or_empty(v: &Value) -> String {
    if truthy(v) { js_string(v) } else { String::new() }
}

impl Core {
    // ---------------------------------------------------------------- MMR

    /// MMR de la session : mode principal (partie en cours ou dernier joué) + détail par mode.
    pub fn mmr_summary(&self, live: &LiveState) -> Option<Summary> {
        if !self.store.settings().truthy_at("mmr.enabled") {
            return None;
        }
        let live_key = match (&live.detail, live.in_match) {
            (Some(d), true) => match (&d.me, d.playlist.id) {
                (Some(me), Some(pl)) if self.mmr.tracks(&self.store, Some(pl)) => Some(MmrTracker::key(&me.key, pl)),
                _ => None,
            },
            _ => None,
        };
        let acc = self.log.account.as_ref().map(|a| a.id.as_str());
        let ms = self.store.session_matches(None);
        Some(self.mmr.summary(&self.store, &ms, live_key.as_deref(), acc))
    }

    pub fn mmr_summary_now(&self) -> Option<Summary> {
        let live = self.tracker.live(&self.store);
        self.mmr_summary(&live)
    }

    // ---------------------------------------------------------------- état public (overlays)

    pub fn public_state(&self) -> Value {
        let live = self.tracker.live(&self.store);
        let s = self.store.settings();
        let strip = |e: &SummaryEntry| {
            json!({ "playlist": e.playlist, "name": e.name, "short": e.short, "current": e.current, "delta": e.delta, "games": e.games, "approx": e.approx })
        };
        let mmr = self.mmr_summary(&live);
        let mut session = Map::new();
        session.insert("id".into(), Value::String(self.store.session().id.clone()));
        session.insert("startedAt".into(), Value::from(self.store.session().started_at));
        if let Value::Object(st) = to_value(self.session_stats()) {
            session.extend(st);
        }
        session.insert(
            "mmr".into(),
            match &mmr {
                Some(m) => json!({ "primary": m.primary.as_ref().map(strip), "list": m.list.iter().map(strip).collect::<Vec<_>>() }),
                None => Value::Null,
            },
        );
        let mut live_v = to_value(&live);
        if let Value::Object(o) = &mut live_v {
            let players: Vec<Value> = live.detail.as_ref().map_or_else(Vec::new, |d| d.players.iter().map(|p| without_key(to_value(p))).collect());
            o.insert("players".into(), Value::Array(players));
            let me = live.detail.as_ref().and_then(|d| d.me.as_ref()).map_or(Value::Null, |m| json!({ "name": m.name, "team": m.team }));
            o.insert("me".into(), me);
        }
        json!({
            "app": { "name": "RL-UI", "version": self.version },
            "session": session,
            "live": live_v,
            "status": {
                "rl": self.rl_state(),
                "paused": s.truthy_at("paused"),
                "account": self.log.account.as_ref().map(|a| a.name.clone()),
            },
        })
    }

    // ---------------------------------------------------------------- réglages des overlays

    /// Thème des overlays : feuille de style, couleurs et sons qu'il apporte (branché avec les thèmes).
    pub fn theme_info(&self, _id: &str) -> Option<Value> {
        None
    }

    fn themed_overlay(&self) -> Value {
        let mut o = self.store.settings().at("overlay").clone();
        if let Value::Object(m) = &mut o {
            // couleurs réglées par l'utilisateur, avant celles du thème : le compteur « Boost » garde les siennes
            let base = json!({ "win": m.get("winColor"), "loss": m.get("lossColor"), "ot": m.get("otColor") });
            m.insert("baseColors".into(), base);
        }
        o
    }

    /// Fichier de son personnalisé d'une alerte, s'il existe.
    pub fn sound_file(&self, ty: &str) -> Option<PathBuf> {
        let name = self.store.settings().str_at(&format!("alerts.customSounds.{ty}"));
        if name.is_empty() || !ALERT_TYPES.contains(&ty) {
            return None;
        }
        let base = Path::new(name).file_name()?;
        let f = self.sounds_dir.join(base);
        f.is_file().then_some(f)
    }

    pub fn overlay_config(&self) -> Value {
        let s = self.store.settings();
        let custom: Map<String, Value> = ALERT_TYPES.iter().map(|t| ((*t).to_owned(), Value::Bool(self.sound_file(t).is_some()))).collect();
        let pack = |p: &str| if p.is_empty() { None } else { Some(p.to_owned()) };
        let theme_id = pack(s.str_at("overlay.themePack")).unwrap_or_else(|| DEFAULT_THEME.into());
        let caster_theme = pack(s.str_at("caster.themePack")).or_else(|| pack(s.str_at("overlay.themePack"))).unwrap_or_else(|| DEFAULT_THEME.into());
        let a = s.at("alerts");
        json!({
            "lang": crate::i18n::lang().code(),
            "overlay": self.themed_overlay(),
            "theme": self.theme_info(&theme_id),
            "casterTheme": self.theme_info(&caster_theme),
            "alerts": {
                "enabled": a.at("enabled"),
                "texts": a.at("texts"),
                "duration": a.at("duration"),
                "sound": a.at("sound"),
                "volume": a.at("volume"),
                "position": a.at("position"),
                "scale": a.at("scale"),
                "customSounds": custom,
            },
        })
    }

    // ---------------------------------------------------------------- tableau de bord

    /// Partie telle qu'affichée : nom du mode dans la langue actuelle.
    pub fn view(r: &MatchRecord) -> Value {
        let mut v = to_value(r);
        if let Value::Object(m) = &mut v {
            m.insert("playlistName".into(), Value::String(playlists::label(r)));
        }
        v
    }

    pub fn donate_url(&self) -> Option<&'static str> {
        (!self.hooks.no_donate).then_some(DONATE_URL)
    }

    /// Résumé du diagnostic envoyé avec l'état du tableau de bord (branché avec le module de diagnostic).
    pub fn diag_summary(&self) -> Value {
        json!({ "checks": [], "level": "ok", "rev": self.journal_rev, "notice": null })
    }

    pub fn dashboard_state(&self) -> Value {
        let s = self.store.settings();
        let all = &self.store.data.matches;
        let mut all_stats = stats::compute(all.iter());
        all_stats.last = None;
        let mut all_time = match to_value(&all_stats) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        all_time.insert("byPlaylist".into(), to_value(&stats::by_playlist(all.iter())));
        all_time.insert("sessions".into(), Value::from(self.store.data.sessions.len()));
        let session_matches: Vec<Value> = self.store.session_matches(None).iter().rev().take(100).map(|r| Self::view(r)).collect();
        let acc = self.log.account.as_ref().map(|a| a.id.as_str());
        let live = self.tracker.live(&self.store);
        let logs: Vec<Value> = self.logs.iter().skip(self.logs.len().saturating_sub(80)).map(to_value).collect();
        json!({
            "version": self.version,
            "donate": self.donate_url(),
            "settings": s,
            "port": self.server.port,
            "lanAddresses": if self.server.lan { self.lan_addresses.clone() } else { Vec::new() },
            "dataDir": path_str(&self.data_dir),
            "textDir": path_str(&self.text.dir(s)),
            "sessionMatches": session_matches,
            "allTime": all_time,
            "live": live,
            "status": {
                "rl": self.rl_state(),
                "rlRunning": self.rl_running,
                "api": self.api_status(),
                "account": self.log.account,
                "logFound": self.log.exists,
                "playlist": self.log.playlist,
                "rlConfig": self.rl_config,
                "obs": self.obs_status(),
                "overlays": self.hub.overlay_clients(),
            },
            "categories": playlists::category_labels(),
            "logs": logs,
            "hotkeyErrors": self.hotkey_errors,
            "update": self.update,
            "chat": self.chat_status(),
            "themes": { "list": self.theme_list(), "dir": path_str(&self.data_dir.join("themes")), "rev": self.themes_rev },
            "mmr": {
                "summary": self.mmr_summary(&live),
                "known": self.mmr.known(&self.store, acc),
            },
            "diag": self.diag_summary(),
            "intent": self.intent,
        })
    }

    /// État du logiciel de stream (branché avec les intégrations).
    pub fn obs_status(&self) -> Value {
        Value::Null
    }

    /// État du chat Twitch (branché avec les intégrations).
    pub fn chat_status(&self) -> Value {
        Value::Null
    }

    /// Thèmes installés (branché avec les thèmes).
    pub fn theme_list(&self) -> Value {
        Value::Array(Vec::new())
    }

    /// Fichier d'un thème installé, servi sous `/themes/<id>/…` (branché avec les thèmes).
    pub fn theme_file(&self, _id: &str, _rel: &str) -> Option<PathBuf> {
        None
    }

    /// Logo ou photo du mode caster, servi sous `/caster-assets/…` (branché avec les assets caster).
    pub fn caster_asset_file(&self, _name: &str) -> Option<PathBuf> {
        None
    }

    /// Diagnostic complet : vérifications et journal des parties (branché avec le module de diagnostic).
    pub fn diagnostic(&self) -> Value {
        json!({ "checks": [], "level": "ok", "rev": self.journal_rev, "journal": [] })
    }

    /// Rapport texte à copier (branché avec le module de diagnostic).
    pub fn diagnostic_report(&self) -> String {
        String::new()
    }

    // ---------------------------------------------------------------- mode caster

    pub fn caster_state(&self) -> Value {
        let c = self.store.settings().at("caster");
        let m = self.caster.state();
        let best = js_number(c.at("bestOf"));
        let best_of: i64 = if [1.0, 3.0, 5.0, 7.0].contains(&best) { best as i64 } else { 5 };
        let need = (best_of + 1) / 2;
        // Math.max(0, Math.min(need, Math.round(Number(w) || 0)))
        let wins: [i64; 2] = [0, 1].map(|i| {
            let w = js_number(c.at(&format!("wins.{i}")));
            let w = if w.is_nan() { 0.0 } else { js_round(w) };
            w.min(need as f64).max(0.0) as i64
        });
        let teams: Vec<Value> = m
            .teams
            .iter()
            .map(|t| {
                let mut v = to_value(t);
                let custom = js_text_or_empty(c.at(&format!("names.{}", t.num))).trim().to_owned();
                let name = if !custom.is_empty() {
                    custom
                } else if !t.name.is_empty() {
                    t.name.clone()
                } else {
                    tr!(if t.num == 0 { "team.blue" } else { "team.orange" })
                };
                if let Value::Object(o) = &mut v {
                    o.insert("logo".into(), self.caster_logo_url(t.num));
                    o.insert("name".into(), Value::String(name));
                    o.insert("seriesWins".into(), Value::from(wins.get(t.num as usize).copied().unwrap_or(0)));
                }
                v
            })
            .collect();
        let players: Vec<Value> = m
            .players
            .iter()
            .map(|p| {
                let mut v = to_value(p);
                if let Value::Object(o) = &mut v {
                    o.insert("photo".into(), self.caster_photo_url(&p.name));
                }
                v
            })
            .collect();
        let mut matchv = to_value(m);
        if let Value::Object(o) = &mut matchv {
            o.insert("teams".into(), Value::Array(teams));
            o.insert("players".into(), Value::Array(players));
        }
        let on = |k: &str| c.at(k) != &Value::Bool(false);
        json!({
            "match": matchv,
            "photos": self.caster_photos(),
            "series": {
                "title": js_text_or_empty(c.at("title")),
                "bestOf": best_of,
                "need": need,
                "wins": wins,
                "game": best_of.min(wins[0] + wins[1] + if m.ended { 0 } else { 1 }),
                "done": wins.iter().any(|w| *w >= need),
            },
            "options": {
                "showSeries": on("showSeries"),
                "showBoosts": on("showBoosts"),
                "showTarget": on("showTarget"),
                "showGoals": on("showGoals"),
                "showFeed": on("showFeed"),
                "showPostgame": on("showPostgame"),
                "speedUnit": if c.str_at("speedUnit") == "mph" { "mph" } else { "kmh" },
            },
        })
    }

    /// Logo d'une équipe (branché avec les images du mode caster).
    fn caster_logo_url(&self, _team: i64) -> Value {
        Value::Null
    }

    /// Photo d'un joueur (branché avec les images du mode caster).
    fn caster_photo_url(&self, _name: &str) -> Value {
        Value::Null
    }

    fn caster_photos(&self) -> Value {
        Value::Array(Vec::new())
    }

    // ---------------------------------------------------------------- textes, chat

    /// Valeur d'un champ texte (`/api/text/<champ>`, sources « Texte » de Streamlabs…).
    pub fn text_value(&self, field: &str) -> Option<String> {
        let st = self.session_stats();
        let s = self.store.settings();
        let v = template_vars(st, s, self.mmr_summary_now().and_then(|m| m.text()));
        let get = |k: &str| v.iter().find(|(n, _)| *n == k).map_or(String::new(), |(_, x)| x.clone());
        Some(match field {
            "mmr" => get("mmr"),
            "mmrsession" => get("mmrd"),
            "record" => format!("{} - {}", get("w"), get("l")),
            "wins" => get("w"),
            "losses" => get("l"),
            "winrate" => format!("{}%", get("wr")),
            "streak" => get("streak"),
            "ot" => format!("{} - {}", get("otw"), get("otl")),
            "summary" => render_template(&custom_template(s), &v),
            "played" => get("played"),
            _ => return None,
        })
    }

    /// Variables des réponses du chat (`{w}`, `{name}`, `{last}`…), avec « MMR connu » et « une partie jouée ».
    pub fn chat_vars(&self) -> (Vec<(&'static str, String)>, bool, bool) {
        let st = self.session_stats();
        let mmr = self.mmr_summary_now();
        let mut v = template_vars(st, self.store.settings(), mmr.as_ref().and_then(|m| m.text()));
        let (lw, ll) = (self.label_win(), self.label_loss());
        let ms = self.store.session_matches(None);
        let last = ms.last();
        let primary = mmr.as_ref().and_then(|m| m.primary.as_ref());
        let name = self.log.account.as_ref().map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Streamer".into());
        let streak = match st.streak {
            n if n > 0 => format!("{n}{lw}"),
            n if n < 0 => format!("{}{ll}", -n),
            _ => "0".into(),
        };
        let last_txt = last.map_or(String::new(), |r| {
            let score = match (r.score_for, r.manual) {
                (Some(f), false) => format!(" {f}-{}", r.score_against.map_or("undefined".into(), |a| a.to_string())),
                _ => String::new(),
            };
            format!("{}{score}{} · {}", tr!(if r.is_win() { "s.win" } else { "s.loss" }), if r.overtime { " (OT)" } else { "" }, playlists::label(r))
        });
        let set = |v: &mut Vec<(&'static str, String)>, k: &'static str, x: String| match v.iter_mut().find(|(n, _)| *n == k) {
            Some(e) => e.1 = x,
            None => v.push((k, x)),
        };
        set(&mut v, "name", name);
        set(&mut v, "streak", streak);
        set(&mut v, "playlist", primary.map_or(String::new(), |p| p.name.clone()));
        set(&mut v, "last", last_txt);
        let has_mmr = primary.is_some_and(|p| p.current.is_some());
        (v, has_mmr, last.is_some())
    }

    /// Réponse d'une commande du chat : texte perso ou texte par défaut de la langue choisie.
    pub fn chat_response(&self, cmd: &Value) -> String {
        let (v, has_mmr, has_last) = self.chat_vars();
        let name = cmd.str_at("name");
        let def = if ["wl", "mmr", "last", "streak", "ot"].contains(&name) { tr!(&format!("chat.{name}")) } else { String::new() };
        let own = js_text_or_empty(cmd.at("text"));
        let own = own.trim();
        let no_text = !truthy(cmd.at("text"));
        let mut tpl = if own.is_empty() { def } else { own.to_owned() };
        if no_text && name == "mmr" && !has_mmr {
            tpl = tr!("chat.mmrNone");
        }
        if no_text && name == "last" && !has_last {
            tpl = tr!("chat.lastNone");
        }
        render_template(&tpl, &v)
    }

    // ---------------------------------------------------------------- historique et statistiques

    pub fn history(&self, scope: &str, limit: usize) -> Value {
        let list: Vec<&MatchRecord> = if scope == "all" { self.store.data.matches.iter().collect() } else { self.store.session_matches(None) };
        let matches: Vec<Value> = list.iter().rev().take(limit).map(|r| Self::view(r)).collect();
        json!({ "scope": scope, "total": list.len(), "matches": matches })
    }

    /// Vue d'ensemble d'une période (session | 7d | 30d | 90d | all), éventuellement pour un seul mode.
    pub fn stats_overview(&self, range: &str, mode: &str) -> Value {
        let sel = insights::select(&self.store, range, mode, self.now());
        let mmr: Vec<Value> = insights::mmr_of(&sel.list).iter().map(|e| without_key(to_value(e))).collect();
        json!({ "range": range, "mode": mode, "modes": sel.modes, "overview": insights::overview(&sel.list), "mmr": mmr })
    }

    /// Évolution du MMR, une courbe par mode suivi (compte connecté, sinon le dernier compte vu).
    pub fn mmr_series(&self, range: &str) -> Value {
        let acc = self.log.account.as_ref().map(|a| a.id.as_str());
        let view = self.mmr.view(&self.store);
        let now = self.now();
        let mut list = insights::mmr_series(&self.store, &view, acc, range, now, 400);
        if list.is_empty() && acc.is_some() {
            list = insights::mmr_series(&self.store, &view, None, range, now, 400);
        }
        let series: Vec<Value> = list.iter().map(|s| without_key(to_value(s))).collect();
        json!({ "range": range, "series": series })
    }

    pub fn session_list(&self, limit: usize) -> Value {
        let mut v = to_value(&insights::sessions(&self.store, limit));
        if let Some(list) = v.get_mut("sessions").and_then(Value::as_array_mut) {
            for s in list {
                strip_mmr_keys(s);
            }
        }
        v
    }

    pub fn session_detail(&self, id: &str) -> Option<Value> {
        let d = insights::session_detail(&self.store, id)?;
        let mut v = to_value(&d);
        if let Some(s) = v.get_mut("summary") {
            strip_mmr_keys(s);
        }
        Some(v)
    }

    pub fn history_csv(&self, scope: &str) -> String {
        let list: Vec<&MatchRecord> = if scope == "all" { self.store.data.matches.iter().collect() } else { self.store.session_matches(None) };
        insights::csv(&list)
    }
}

fn strip_mmr_keys(s: &mut Value) {
    if let Some(list) = s.get_mut("mmr").and_then(Value::as_array_mut) {
        for e in list.iter_mut() {
            if let Value::Object(m) = e {
                m.shift_remove("key");
            }
        }
    }
}
