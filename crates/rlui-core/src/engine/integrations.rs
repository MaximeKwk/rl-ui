//! Intégrations branchées sur le moteur : thèmes (installés, éditeur), galerie de la communauté, images du
//! mode caster, logiciel de stream (OBS / Streamlabs), chat Twitch et mises à jour.
//!
//! Les thèmes et les images sont des fichiers : leurs opérations sont synchrones et se font dans le cœur.
//! La galerie, le pont OBS et le chat relisent les réglages dans le moteur : on les appelle depuis
//! [`Engine`], moteur rendu, jamais pendant qu'il est verrouillé.

use super::state::to_value;
use super::{Core, Engine};
use crate::compose;
use crate::market::MarketFile;
use crate::settings::DEFAULT_THEME;
use crate::stream_bridge::{BrowserSource, StreamEvent};
use crate::twitch::TwitchEvent;
use crate::theme_format::{self, ThemeFile};
use crate::theme_starters;
use crate::themes;
use crate::tr;
use crate::util::{JsonExt, js_number, js_string, truthy};
use serde_json::{Map, Value, json};

fn fail(e: impl Into<String>) -> Value {
    json!({ "ok": false, "error": e.into() })
}

/// `{ ok: true, ...x }`
fn ok_with(x: Value) -> Value {
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(true));
    if let Value::Object(m) = x {
        out.extend(m);
    }
    Value::Object(out)
}

/// Overlays ajoutables en un clic au logiciel de stream : nom de la source (fixe, pour la retrouver et la
/// mettre à jour), taille, plein canevas, son de la page.
fn overlay_source(id: &str) -> Option<(&'static str, f64, f64, bool, bool)> {
    Some(match id {
        "counter" => ("RL-UI Counter", 1000.0, 220.0, false, false),
        "alerts" => ("RL-UI Alerts", 1920.0, 1080.0, true, true),
        "history" => ("RL-UI Matches", 700.0, 90.0, false, false),
        "summary" => ("RL-UI Recap", 1920.0, 1080.0, true, false),
        _ => return None,
    })
}

impl Core {
    // ---------------------------------------------------------------- images du mode caster

    /// Logo d'équipe (`kind` = `logo`, `key` = 0 ou 1) ou photo de joueur (`photo`, `key` = pseudo).
    pub fn caster_image(&mut self, kind: &str, key: &str, buf: &[u8], ext: &str) -> Value {
        if let Err(e) = self.caster_assets.save(kind, key, buf, ext) {
            let k = match e.as_str() {
                "format" => Some("s.imgFormats"),
                "size" => Some("s.imgSize"),
                "empty" => Some("s.emptyFile"),
                "name" => Some("s.imgName"),
                _ => None,
            };
            return fail(k.map_or(e.clone(), |k| tr!(k)));
        }
        self.caster_changed();
        self.changed();
        json!({ "ok": true })
    }

    pub fn caster_image_remove(&mut self, kind: &str, key: &str) -> Value {
        let ok = self.caster_assets.remove(kind, key);
        self.caster_changed();
        self.changed();
        json!({ "ok": ok })
    }

    // ---------------------------------------------------------------- thèmes

    fn active_theme(&self) -> String {
        let p = self.store.settings().str_at("overlay.themePack");
        if p.is_empty() { DEFAULT_THEME.into() } else { p.to_owned() }
    }

    /// Thème reçu en .zip (glisser-déposer, fichier choisi).
    pub fn install_theme(&mut self, buf: &[u8]) -> Value {
        match self.themes.install(buf) {
            Ok(r) => {
                let refused = if r.refused.is_empty() { String::new() } else { tr!("s.themeRefused", n = r.refused.len()) };
                self.log(tr!("s.themeInstalled", n = r.name, r = refused), "info");
                ok_with(to_value(&r))
            }
            Err(e) => fail(e),
        }
    }

    /// Copie d'un thème. `open = false` : copie faite depuis l'éditeur, qui s'y ouvre (ni dossier ouvert,
    /// ni thème changé) ; sinon la copie devient le thème des overlays et son dossier s'ouvre.
    pub fn duplicate_theme(&mut self, id: &str, name: Option<&str>, open: bool) -> Value {
        match self.themes.duplicate(id, name) {
            Ok((nid, dir)) => {
                self.log(tr!("s.themeCreated", n = nid), "info");
                let r = json!({ "ok": true, "id": nid, "dir": dir.to_string_lossy() });
                if open {
                    self.store.patch_settings(&json!({ "overlay": { "themePack": nid } }));
                    self.broadcast_config();
                    self.changed();
                    self.after();
                    if let Some(h) = &self.hooks.open_path {
                        h(&dir);
                    }
                }
                r
            }
            Err(e) => fail(e),
        }
    }

    /// Nouveau thème de l'éditeur visuel, à partir d'un point de départ.
    pub fn create_theme(&mut self, name: &str, starter: &str) -> Value {
        let author = self.log.account.as_ref().map(|a| a.name.clone()).unwrap_or_default();
        match self.themes.create(name, starter, &author) {
            Ok((id, _)) => {
                self.log(tr!("s.themeCreated", n = id), "info");
                json!({ "ok": true, "id": id })
            }
            Err(e) => fail(e),
        }
    }

    /// Composition de départ d'un overlay (alertes, dernières parties, récap), dans la langue de l'app.
    pub fn overlay_starter(&self, overlay: &str) -> Value {
        match theme_starters::overlay_starter(overlay, &compose::tr_app) {
            Some(comp) => match compose::clean(&comp) {
                Ok(c) => json!({ "ok": true, "composition": c }),
                Err(e) => fail(e),
            },
            None => fail(tr!("s.unknownType")),
        }
    }

    pub fn theme_source(&self, id: &str) -> Value {
        match self.themes.source(id) {
            Ok(src) => {
                let mut v = ok_with(to_value(&src));
                v["active"] = Value::Bool(self.active_theme() == id);
                v
            }
            Err(e) => fail(e),
        }
    }

    /// Composition enregistrée depuis l'éditeur (les overlays se rechargent : le dossier est surveillé).
    pub fn save_theme_source(&self, id: &str, data: &Value) -> Value {
        match self.themes.save_source(id, data) {
            Ok((id, theme)) => json!({ "ok": true, "id": id, "theme": theme }),
            Err(e) => fail(e),
        }
    }

    pub fn save_theme_image(&self, id: &str, buf: &[u8], name: &str) -> Value {
        match self.themes.save_image(id, buf, name) {
            Ok(src) => json!({ "ok": true, "src": src }),
            Err(e) => fail(e),
        }
    }

    pub fn save_theme_preview(&self, id: &str, buf: &[u8]) -> Value {
        match self.themes.save_preview(id, buf) {
            Ok(()) => json!({ "ok": true }),
            Err(e) => fail(e),
        }
    }

    /// Le thème est-il prêt à être proposé à la galerie ? (mêmes règles que celles appliquées à l'entrée)
    pub fn check_theme(&self, id: &str) -> Value {
        let Some(t) = self.themes.get(id) else { return json!({ "ok": false, "problems": ["theme:missing"] }) };
        let mut files = Vec::new();
        for rel in themes::walk(&t.dir) {
            match std::fs::read(t.dir.join(&rel)) {
                Ok(data) => files.push(ThemeFile { path: rel, data }),
                Err(e) => return json!({ "ok": false, "problems": [format!("theme:{e}")] }),
            }
        }
        let r = theme_format::review(&files, Some(&self.version));
        json!({ "ok": r.ok, "problems": r.problems })
    }

    /// Après la suppression d'un thème installé : les overlays qui l'utilisaient reprennent le thème par défaut.
    pub(crate) fn theme_removed(&mut self, id: &str) {
        if self.store.settings().str_at("overlay.themePack") == id {
            self.store.patch_settings(&json!({ "overlay": { "themePack": DEFAULT_THEME } }));
        }
        self.log(tr!("s.themeDeleted", n = id), "info");
        self.after();
    }

    // ---------------------------------------------------------------- logiciel de stream, chat

    /// Événement du pont OBS / Streamlabs.
    pub fn on_stream_event(&mut self, ev: StreamEvent) {
        match ev {
            StreamEvent::Status(st) => {
                self.obs_status = to_value(&st);
                self.changed();
            }
            StreamEvent::Log(m) => self.log(m, "warn"),
        }
        self.after();
    }

    /// Événement du chat Twitch (les lignes qui citent des spectateurs restent hors du rapport de diagnostic).
    pub fn on_chat_event(&mut self, ev: TwitchEvent) {
        match ev {
            TwitchEvent::Status(st) => {
                self.chat_status = to_value(&st);
                self.changed();
            }
            TwitchEvent::Command { name, user, text } => self.log_tagged(tr!("s.chatCmd", u = user, c = name, t = text), "info", "chat"),
        }
        self.after();
    }

    /// Adresse d'un overlay vue depuis le logiciel de stream (autre PC : adresse du réseau local).
    pub fn overlay_url(&self, id: &str) -> String {
        let s = self.store.settings();
        let host = s.str_at("obs.host");
        let local = host.is_empty() || ["127.0.0.1", "localhost", "::1"].iter().any(|h| h.eq_ignore_ascii_case(host));
        let lan = if !local && s.truthy_at("lanAccess") { self.lan_addresses.first().cloned() } else { None };
        let port = if self.server.port != 0 { self.server.port.to_string() } else { js_string(s.at("port")) };
        format!("http://{}:{port}/overlay/{id}", lan.as_deref().unwrap_or("127.0.0.1"))
    }

    /// Source navigateur à poser pour un overlay (taille : celle du thème de l'éditeur s'il le dessine).
    fn browser_source(&self, id: &str) -> Option<BrowserSource> {
        let (name, width, height, canvas, audio) = overlay_source(id)?;
        let boost = self.store.settings().str_at("overlay.layout") == "boost";
        // le compteur collé à la jauge de boost se pose en plein écran
        let canvas = canvas || (id == "counter" && boost);
        // un thème de l'éditeur a sa propre toile : la source prend sa taille
        let comp = self.themes.get(&self.active_theme()).and_then(|t| t.compose).and_then(|c| match id {
            "counter" if !boost => c.get("counter").cloned(),
            "history" => c.get("history").cloned(),
            _ => None,
        });
        let (width, height) = comp.map_or((width, height), |c| (js_number(c.at("width")), js_number(c.at("height"))));
        Some(BrowserSource { name: name.into(), url: self.overlay_url(id), width, height, audio, canvas })
    }
}

impl Engine {
    // ---------------------------------------------------------------- galerie

    pub async fn market_view(&self, force: bool) -> Value {
        self.market().view(force).await
    }

    /// Installe (ou met à jour) un thème de la galerie ; `use_it` : il devient le thème des overlays.
    pub async fn market_install(&self, id: &str, use_it: bool) -> Value {
        match self.market().install(id).await {
            Ok(r) => self.with(|c| {
                let k = if truthy(r.at("updated")) { "s.mk.updated" } else { "s.mk.installed" };
                c.log(tr!(k, n = js_string(r.at("name")), v = js_string(r.at("version"))), "info");
                if use_it {
                    c.store.patch_settings(&json!({ "overlay": { "themePack": r.at("id") } }));
                    c.broadcast_config();
                    c.after();
                }
                c.changed();
                ok_with(r)
            }),
            Err(e) => self.with(|c| {
                c.log(tr!("s.mk.failed", e = e.clone()), "warn");
                fail(e)
            }),
        }
    }

    pub fn market_favorite(&self, id: &str, on: bool) -> Value {
        json!({ "ok": true, "favorite": self.market().favorite(id, on) })
    }

    /// Composition d'un thème de la galerie, pour l'aperçu en direct.
    pub async fn market_theme(&self, id: &str) -> Option<Value> {
        self.market().theme(id).await
    }

    /// Image d'un thème de la galerie (aperçus).
    pub async fn market_file(&self, id: &str, rel: &str) -> Option<MarketFile> {
        self.market().file(id, rel).await
    }

    /// Supprime un thème installé (et l'oublie dans la galerie).
    pub fn remove_theme(&self, id: &str) -> bool {
        let ok = self.with(|c| c.themes.remove(id));
        if ok {
            self.market().forget(id);
            self.with(|c| c.theme_removed(id));
        }
        ok
    }

    /// `/api/open` : un dossier de l'app, un thème installé ou une adresse autorisée.
    pub fn open(&self, target: &Value, url: &Value) -> bool {
        let market_ok = url.as_str().is_some_and(|u| self.market().can_open(u));
        self.with(|c| c.open(target, url, market_ok))
    }

    // ---------------------------------------------------------------- logiciel de stream

    pub async fn obs_scenes(&self) -> Value {
        match self.bridge().list_scenes().await {
            Ok(v) => ok_with(v),
            Err(e) => fail(e),
        }
    }

    /// Ajoute un overlay dans la scène affichée du logiciel de stream connecté (ou met à jour sa source).
    pub async fn obs_add_overlay(&self, id: &str) -> Value {
        let Some(source) = self.with(|c| c.browser_source(id)) else { return fail(tr!("s.unknownType")) };
        match self.bridge().add_browser_source(&source).await {
            Ok(r) => self.with(|c| {
                let sw = c.obs_status.str_at("name").to_owned();
                let k = if truthy(r.at("created")) { "s.obsAdded" } else { "s.obsUpdated" };
                c.log(tr!(k, n = source.name, c = js_string(r.at("scene")), s = sw), "info");
                let mut out = ok_with(r);
                out["name"] = Value::String(source.name.clone());
                out["software"] = Value::String(sw);
                out
            }),
            Err(e) => fail(e),
        }
    }

    // ---------------------------------------------------------------- chat Twitch

    /// `login` (connexion par code), `logout`, `reconnect`.
    pub async fn chat_action(&self, name: &str) -> Value {
        let chat = self.chat().clone();
        let r = match name {
            "login" => chat.start_login().await.map(Some),
            "logout" => {
                chat.logout();
                Ok(None)
            }
            "reconnect" => {
                chat.connect();
                Ok(None)
            }
            _ => return fail(tr!("s.unknownAction", n = name)),
        };
        match r {
            Ok(st) => json!({ "ok": true, "chat": to_value(&st.unwrap_or_else(|| chat.status())) }),
            Err(e) => fail(if e == "twitch-unavailable" { tr!("s.twitchUnavailable") } else { e }),
        }
    }

    // ---------------------------------------------------------------- mises à jour

    /// `check` / `install` : fait par l'application de bureau (sans elle : pas de mise à jour ici).
    pub async fn update_action(&self, name: &str) -> Value {
        let hook = self.with(|c| c.hooks.update_action.clone());
        match hook {
            Some(h) => h(name).await,
            None => fail(tr!("s.noUpdater")),
        }
    }
}
