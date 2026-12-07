//! Actions : boutons du tableau de bord et de l'interface, Stream Deck (`/api/action/…`), réglages,
//! série du mode caster, corrections depuis le diagnostic, sons des alertes, ouverture de dossiers.

use super::{Core, Effect};
use crate::journal;
use crate::playlists;
use crate::record::MatchRecord;
use crate::settings::ALERT_TYPES;
use crate::tr;
use crate::tracker::{Choice, Snapshot, build_record};
use crate::util::{JsonExt, js_number, js_string, new_uuid, num_value, truthy};
use serde_json::{Map, Value, json};
use std::path::PathBuf;

/// Formats de son acceptés pour les alertes.
pub const SOUND_EXT: [&str; 4] = ["mp3", "wav", "ogg", "m4a"];

fn param<'a>(params: &'a Map<String, Value>, k: &str) -> &'a Value {
    params.get(k).unwrap_or(&Value::Null)
}

/// `p === '1' || p === true` (et `'true'` quand `with_true`).
fn flag(v: &Value, with_true: bool) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::String(s) => s == "1" || (with_true && s == "true"),
        _ => false,
    }
}

fn err(msg: String) -> Value {
    json!({ "ok": false, "error": msg })
}

fn result_type(win: bool, overtime: bool) -> &'static str {
    match (win, overtime) {
        (true, true) => "ot_win",
        (true, false) => "win",
        (false, true) => "ot_loss",
        (false, false) => "loss",
    }
}

impl Core {
    /// Action nommée (`win`, `loss`, `undo`, `new-session`, `pause`, `test`…).
    pub fn action(&mut self, name: &str, params: &Map<String, Value>) -> Value {
        let alert = flag(param(params, "alert"), true);
        let out = match name {
            "win" | "loss" => {
                let now = self.now();
                self.store.auto_reset_if_idle(now);
                let r = MatchRecord {
                    id: format!("manual-{}", new_uuid()),
                    started_at: Some(now),
                    ended_at: now,
                    result: if name == "win" { "W" } else { "L" }.into(),
                    overtime: flag(param(params, "ot"), false),
                    manual: true,
                    playlist_name: Some(tr!("manual")),
                    category: Some("manual".into()),
                    ..Default::default()
                };
                let r = self.store.add_match(r).clone();
                self.stats_changed();
                self.log(tr!("s.addedManually", r = tr!(if name == "win" { "s.win" } else { "s.loss" })), "info");
                if alert {
                    let st = self.session_stats().clone();
                    let ty = result_type(name == "win", r.overtime);
                    let data = self.alert_data(&r, &st);
                    self.alert(ty, data);
                    self.obs_trigger(ty);
                }
                json!({ "ok": true })
            }
            "remove-win" | "remove-loss" | "undo" => {
                let filter = match name {
                    "remove-win" => Some("W"),
                    "remove-loss" => Some("L"),
                    _ => None,
                };
                let r = self.store.remove_last(filter);
                if let Some(r) = &r {
                    self.mmr.forget(&mut self.store, &r.id);
                }
                self.journal_removed(r.as_ref());
                self.stats_changed();
                if let Some(r) = &r {
                    let res = tr!(if r.is_win() { "s.win" } else { "s.loss" });
                    let msg = if name == "undo" { tr!("s.undone", r = res.to_lowercase()) } else { tr!("s.removed", r = res) };
                    self.log(msg, "info");
                }
                json!({ "ok": r.is_some() })
            }
            "new-session" | "reset" => {
                self.store.new_session();
                self.stats_changed();
                self.log(tr!("s.newSession"), "info");
                json!({ "ok": true })
            }
            "pause" | "resume" | "toggle-pause" => {
                let paused = if name == "toggle-pause" { !self.store.settings().truthy_at("paused") } else { name == "pause" };
                self.store.patch_settings(&json!({ "paused": paused }));
                self.log(tr!(if paused { "s.paused" } else { "s.resumed" }), "info");
                self.changed();
                json!({ "ok": true, "paused": paused })
            }
            // v3 : overlay en jeu affiché / masqué (raccourci, Stream Deck)
            "toggle-ingame" => {
                let on = !self.store.settings().truthy_at("ingame.enabled");
                self.store.patch_settings(&json!({ "ingame": { "enabled": on } }));
                self.changed();
                json!({ "ok": true, "enabled": on })
            }
            "test" => {
                let req = param(params, "type").as_str().unwrap_or("");
                let ty = if ALERT_TYPES.contains(&req) { req } else { "win" };
                let a = self.test_alert(ty, params);
                if flag(param(params, "obs"), false) {
                    self.obs_trigger(ty);
                }
                json!({ "ok": a.is_some(), "disabled": a.is_none() })
            }
            _ => err(tr!("s.unknownAction", n = name)),
        };
        self.after();
        out
    }

    fn test_alert(&mut self, ty: &str, params: &Map<String, Value>) -> Option<Value> {
        let st = self.session_stats().clone();
        let loss = ty.contains("loss");
        let s = self.store.settings();
        let show_mmr = s.truthy_at("mmr.enabled") && s.truthy_at("mmr.showInAlerts") && ty != "overtime" && ty != "streak";
        let n = js_number(param(params, "n"));
        let fake = json!({
            "result": if loss { "L" } else { "W" },
            "scoreFor": if loss { 1 } else { 3 },
            "scoreAgainst": 2,
            "overtime": ty.starts_with("ot") || ty == "overtime",
            "otSeconds": 42,
            "mvp": ty == "win" || ty == "ot_win",
            "playlist": playlists::describe(Some(11), true).name,
            "streak": if loss { -1 } else { 2.max(st.streak + 1) },
            "wins": st.wins,
            "losses": st.losses,
            "winRate": st.win_rate,
            "n": num_value(if n.is_nan() || n == 0.0 { 5.0 } else { n }),
            "mmr": if show_mmr { json!({ "delta": if loss { -11 } else { 12 }, "learned": true, "status": "estimated" }) } else { Value::Null },
            "test": true,
        });
        self.alert(ty, fake)
    }

    /// Une partie retirée de l'historique est notée comme telle dans le journal.
    fn journal_removed(&mut self, r: Option<&MatchRecord>) {
        if let Some(r) = r {
            let now = self.now();
            if journal::mark(&mut self.store, &r.id, Map::from_iter([("removedAt".to_owned(), Value::from(now))])).is_some() {
                self.journal_rev += 1;
            }
        }
    }

    /// « C'est moi » : le joueur choisi dans la partie en cours.
    pub fn set_identity(&mut self, key: &str) -> bool {
        let ok = self.with_tracker(|t, cx| t.set_identity(cx, key));
        self.changed();
        self.after();
        ok
    }

    /// Oublie un identifiant de compte reconnu.
    pub fn forget_id(&mut self, id: &str) -> bool {
        let Some(ids) = self.store.settings_mut().get_mut("identity").and_then(|i| i.get_mut("knownIds")).and_then(Value::as_array_mut) else {
            return false;
        };
        let Some(i) = ids.iter().position(|v| v.as_str() == Some(id)) else { return false };
        ids.remove(i);
        self.store.save();
        self.changed();
        self.after();
        true
    }

    pub fn delete_match(&mut self, id: &str) -> bool {
        let r = self.store.remove_match(id);
        if let Some(r) = &r {
            self.mmr.forget(&mut self.store, &r.id);
            self.journal_removed(Some(r));
            self.stats_changed();
            self.log(tr!("s.matchDeleted"), "info");
        }
        self.after();
        r.is_some()
    }

    // ---------------------------------------------------------------- réglages

    /// Patch des réglages venant d'une page ou de l'interface (fusion stricte) ; rend les réglages.
    pub fn patch_settings(&mut self, patch: &Value) -> Value {
        let prev = self.store.settings().clone();
        let empty = Value::Object(Map::new());
        let s = self.store.patch_settings(if patch.is_object() { patch } else { &empty }).clone();
        self.after();
        if s == prev {
            return s;
        }
        let differs = |k: &str| s.at(k) != prev.at(k);
        let lang_changed = differs("language");
        if lang_changed {
            crate::i18n::set_lang(s.str_at("language"));
        }
        if differs("stats") {
            self.effects.push(Effect::ConfigureStatsApi(self.stats_opts()));
        }
        if differs("obs") {
            self.obs_apply();
        }
        if differs("mmr") {
            self.mmr.invalidate();
            self.stats_changed();
        }
        if lang_changed || differs("caster") {
            self.caster_changed();
        }
        if differs("chat.enabled") {
            self.chat_enabled_changed();
        }
        if lang_changed || differs("overlay") || differs("alerts") || differs("caster.themePack") {
            self.broadcast_config();
        }
        if lang_changed || differs("text") || differs("overlay") {
            self.text.clear_cache();
            self.write_text();
        }
        if differs("counting") || differs("paused") {
            self.with_tracker(|t, cx| t.touch(cx.now));
        }
        if differs("port") || differs("lanAccess") {
            self.effects.push(Effect::RestartServer);
        }
        if let Some(h) = &self.hooks.on_settings_changed {
            h(&s, &prev);
        }
        self.changed();
        self.after();
        s
    }

    /// Réglages du logiciel de stream changés : (re)connexion une fois le moteur rendu.
    fn obs_apply(&mut self) {
        self.effects.push(Effect::ObsApply);
    }

    /// Chat Twitch activé / désactivé.
    fn chat_enabled_changed(&mut self) {
        self.effects.push(Effect::ChatConfigure);
    }

    // ---------------------------------------------------------------- mode caster

    /// Fin d'une partie suivie en mode caster : la série avance toute seule (option).
    pub(crate) fn caster_ended(&mut self, winner: i64) {
        if !self.store.settings().truthy_at("caster.autoSeries") {
            return;
        }
        let st = self.caster_state();
        if st.at("series.done") == &Value::Bool(true) {
            return;
        }
        let mut wins: Vec<i64> = st.at("series.wins").as_array().map(|a| a.iter().map(|v| v.as_i64().unwrap_or(0)).collect()).unwrap_or_else(|| vec![0, 0]);
        let Some(w) = usize::try_from(winner).ok().and_then(|i| wins.get_mut(i)) else { return };
        *w += 1;
        self.store.patch_settings(&json!({ "caster": { "wins": wins } }));
        let name = st.at(&format!("match.teams.{winner}.name")).as_str().unwrap_or("").to_owned();
        self.log(tr!("s.casterWin", n = name, a = wins[0], b = wins[1]), "info");
        self.caster_changed();
        self.changed();
        self.after();
    }

    /// Série du mode caster : `swap`, `reset`, `win-0`, `unwin-1`…
    pub fn caster_action(&mut self, name: &str) -> Value {
        let c = self.store.settings().at("caster").clone();
        let or_empty = |v: &Value| if truthy(v) { v.clone() } else { Value::String(String::new()) };
        let or_zero = |v: &Value| if truthy(v) { v.clone() } else { Value::from(0) };
        match name {
            "swap" => {
                let names = json!([or_empty(c.at("names.1")), or_empty(c.at("names.0"))]);
                let wins = json!([or_zero(c.at("wins.1")), or_zero(c.at("wins.0"))]);
                self.store.patch_settings(&json!({ "caster": { "names": names, "wins": wins } }));
                self.caster_swap_logos();
            }
            "reset" => {
                self.store.patch_settings(&json!({ "caster": { "wins": [0, 0] } }));
            }
            "win-0" | "win-1" | "unwin-0" | "unwin-1" => {
                let i = usize::from(name.ends_with('1'));
                // [Number(c.wins[0]) || 0, Number(c.wins[1]) || 0]
                let mut wins = [0, 1].map(|k| {
                    let w = js_number(c.at(&format!("wins.{k}")));
                    if w.is_nan() { 0.0 } else { w }
                });
                wins[i] = (wins[i] + if name.starts_with("win") { 1.0 } else { -1.0 }).max(0.0);
                let wins: Vec<Value> = wins.iter().map(|w| num_value(*w)).collect();
                self.store.patch_settings(&json!({ "caster": { "wins": wins } }));
            }
            _ => return err(tr!("s.unknownAction", n = name)),
        }
        self.caster_changed();
        self.changed();
        self.after();
        json!({ "ok": true, "series": self.caster_state()["series"] })
    }

    /// Échange les logos des deux équipes.
    fn caster_swap_logos(&mut self) {
        self.caster_assets.swap_logos();
    }

    // ---------------------------------------------------------------- diagnostic

    /// « Compter quand même » : une partie vue mais non comptée est ajoutée avec ses vraies données.
    /// `player` = rang du joueur « moi » dans la liste proposée ; `result` = `W` | `L` quand le vainqueur est inconnu.
    pub fn count_skipped(&mut self, id: &str, player: Option<i64>, result: Option<&str>) -> Value {
        let out = self.count_skipped_inner(id, player, result);
        self.after();
        out
    }

    fn count_skipped_inner(&mut self, id: &str, player: Option<i64>, result: Option<&str>) -> Value {
        let Some(e) = journal::get(&self.store, id).cloned() else { return err(tr!("s.dg.cantFix")) };
        if e.str_at("outcome") != "skipped" || !truthy(e.at("draft")) || truthy(e.at("fixed")) {
            return err(tr!("s.dg.cantFix"));
        }
        let eid = e.str_at("id").to_owned();
        if self.store.has_match(&eid) {
            return err(tr!("s.dg.already"));
        }
        let p = player.and_then(|i| usize::try_from(i).ok()).and_then(|i| e.at("draft.players").as_array()?.get(i).cloned());
        let choice = Choice {
            player: p.as_ref().map(|p| js_string(p.at("key"))),
            result: result.filter(|r| *r == "W" || *r == "L").map(str::to_owned),
        };
        let Some(mut record) = Snapshot::from_value(e.at("draft")).and_then(|snap| build_record(&snap, &choice)) else {
            return err(tr!("s.dg.missing"));
        };
        record.extra.insert("fixed".into(), Value::Bool(true)); // comptée à la main depuis le diagnostic
        let rid = record.id.clone();
        self.store.insert_match(record);
        if let Some(p) = &p {
            self.store.learn_id(p.str_at("id")); // « c'était moi » : reconnu tout seul la prochaine fois
        }
        if self.store.settings().truthy_at("mmr.enabled") {
            self.mmr.on_match(&mut self.store, &rid, true);
        }
        let Some(record) = self.store.get_match(&rid).cloned() else { return err(tr!("s.dg.missing")) };
        let now = self.now();
        let fixed = json!({ "result": record.result, "team": record.my_team, "at": now });
        journal::mark(&mut self.store, &eid, Map::from_iter([("fixed".to_owned(), fixed)]));
        self.journal_rev += 1;
        self.stats_changed();
        let score = |v: Option<i64>| v.map_or("undefined".to_owned(), |x| x.to_string());
        let msg = tr!(
            "s.dg.fixedLog",
            r = tr!(if record.is_win() { "s.win" } else { "s.loss" }),
            s = format!("{}-{}", score(record.score_for), score(record.score_against)),
            pl = playlists::label(&record),
        );
        self.log(msg, if record.is_win() { "win" } else { "loss" });
        let in_session = record.session_id.as_deref() == self.store.data.current_session_id.as_deref();
        json!({ "ok": true, "result": record.result, "inSession": in_session })
    }

    /// L'avis de l'accueil est masqué pour cette partie (elle reste dans le journal).
    pub fn dismiss_notice(&mut self, id: &str) -> bool {
        let ok = journal::mark(&mut self.store, id, Map::from_iter([("dismissed".to_owned(), Value::Bool(true))])).is_some();
        if ok {
            self.changed();
        }
        self.after();
        ok
    }

    // ---------------------------------------------------------------- sons des alertes

    pub fn save_sound(&mut self, ty: &str, buf: &[u8], ext: &str) -> Value {
        let ext = ext.to_lowercase().replacen('.', "", 1);
        if !ALERT_TYPES.contains(&ty) {
            return err(tr!("s.unknownType"));
        }
        if !SOUND_EXT.contains(&ext.as_str()) {
            return err(tr!("s.soundFormats"));
        }
        if buf.is_empty() {
            return err(tr!("s.emptyFile"));
        }
        let res = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&self.sounds_dir)?;
            for e in SOUND_EXT {
                let _ = std::fs::remove_file(self.sounds_dir.join(format!("{ty}.{e}")));
            }
            std::fs::write(self.sounds_dir.join(format!("{ty}.{ext}")), buf)
        })();
        if let Err(e) = res {
            return err(e.to_string());
        }
        if let Some(cs) = self.store.settings_mut().get_mut("alerts").and_then(|a| a.get_mut("customSounds")).and_then(Value::as_object_mut) {
            cs.insert(ty.to_owned(), Value::String(format!("{ty}.{ext}")));
        }
        self.store.save();
        self.broadcast_config();
        self.changed();
        self.after();
        json!({ "ok": true })
    }

    pub fn delete_sound(&mut self, ty: &str) -> Value {
        if let Some(f) = self.sound_file(ty) {
            let _ = std::fs::remove_file(f);
        }
        if let Some(cs) = self.store.settings_mut().get_mut("alerts").and_then(|a| a.get_mut("customSounds")).and_then(Value::as_object_mut) {
            cs.shift_remove(ty);
        }
        self.store.save();
        self.broadcast_config();
        self.changed();
        self.after();
        json!({ "ok": true })
    }

    // ---------------------------------------------------------------- divers

    /// État des mises à jour (fourni par l'application de bureau).
    pub fn set_update_status(&mut self, st: Value) {
        self.update = st;
        self.changed();
    }

    /// Lien « Installer dans RL-UI » du site (`rlui://theme/<id>`) : le tableau de bord ouvre la fiche
    /// du thème. Rien n'est installé sans un clic dans l'app.
    pub fn open_market_theme(&mut self, id: &str) -> bool {
        let valid = !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !valid {
            return false;
        }
        let n = self.intent.as_ref().and_then(|i| i.get("n")).and_then(Value::as_i64).unwrap_or(0);
        self.intent = Some(json!({ "type": "market", "id": id, "n": n + 1, "at": self.now() }));
        self.changed();
        true
    }

    /// Dossier à ouvrir pour `text`, `data`, `rlconfig` ou `themes`.
    pub fn open_dir(&self, target: &str) -> Option<PathBuf> {
        let s = self.store.settings();
        match target {
            "text" => Some(self.text.dir(s)),
            "data" => Some(self.data_dir.clone()),
            "rlconfig" => Some(crate::rl_config::user_config_dir(&self.documents_dir)),
            "themes" => Some(self.data_dir.join("themes")),
            _ => None,
        }
    }

    /// `/api/open` : un dossier de l'app ou une adresse autorisée (jamais une adresse quelconque).
    /// `market_ok` : l'adresse est une page que le site de la galerie donne à ouvrir (son accueil,
    /// la page d'un thème, celle pour publier), vu par [`crate::market::Market::can_open`].
    pub fn open(&self, target: &Value, url: &Value, market_ok: bool) -> bool {
        let Some(target) = target.as_str() else { return false };
        if let Some(id) = target.strip_prefix("theme:") {
            return match self.themes.get(id) {
                Some(t) if !t.builtin => self.hooks.open_path.as_ref().is_some_and(|h| h(&t.dir)),
                _ => false,
            };
        }
        if let Some(dir) = self.open_dir(target) {
            let _ = std::fs::create_dir_all(&dir);
            return self.hooks.open_path.as_ref().is_some_and(|h| h(&dir));
        }
        if target == "url"
            && let Some(url) = url.as_str()
            && (url_allowed(url, self.donate_url()) || (url.starts_with("https://") && market_ok))
            && let Some(h) = &self.hooks.open_external
        {
            h(url);
            return true;
        }
        false
    }
}

/// Adresses que l'app accepte d'ouvrir : don, pages locales, OBS, Rocket League, le dépôt, Twitch.
fn url_allowed(url: &str, donate: Option<&str>) -> bool {
    if donate == Some(url) {
        return true;
    }
    let local_port = |rest: &str| {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with('/')
    };
    if let Some(rest) = url.strip_prefix("http://127.0.0.1:").or_else(|| url.strip_prefix("http://localhost:"))
        && local_port(rest)
    {
        return true;
    }
    if url.starts_with("https://obsproject.com/") || url.starts_with("https://www.rocketleague.com/") {
        return true;
    }
    if let Some(rest) = url.strip_prefix("https://github.com/MaximeKwk/rl-ui")
        && (rest.is_empty() || rest.starts_with('/'))
    {
        return true;
    }
    url.starts_with("https://twitch.tv/activate") || url.starts_with("https://www.twitch.tv/activate")
}

#[cfg(test)]
mod url_tests {
    use super::url_allowed;

    #[test]
    fn adresses_autorisees() {
        assert!(url_allowed("http://127.0.0.1:5757/overlay/counter", None));
        assert!(url_allowed("http://localhost:1/", None));
        assert!(!url_allowed("http://127.0.0.1:/x", None));
        assert!(!url_allowed("http://127.0.0.1:5757", None));
        assert!(url_allowed("https://github.com/MaximeKwk/rl-ui", None));
        assert!(url_allowed("https://github.com/MaximeKwk/rl-ui/releases", None));
        assert!(!url_allowed("https://github.com/MaximeKwk/rl-ui-evil", None));
        assert!(url_allowed("https://www.twitch.tv/activate?x", None));
        assert!(url_allowed("https://ko-fi.com/maximekwk", Some("https://ko-fi.com/maximekwk")));
        assert!(!url_allowed("https://ko-fi.com/maximekwk", None));
        assert!(!url_allowed("https://evil.example/", None));
    }
}
