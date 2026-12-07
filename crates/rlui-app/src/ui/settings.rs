//! Page Réglages : général (langue, apparence, raccourcis, application), suivi des parties (parties comptées,
//! identité, MMR) et liens avec le jeu et les outils (Stats API, serveur local, Stream Deck, fichiers texte).

use super::home::two_cols;
use super::overlays::urlencode;
use super::style::{SEMI, family, pal};
use super::text::{self, n};
use super::widgets::{self as w, card, muted, small};
use super::{App, page_head};
use eframe::egui::{self, Key, Modifiers, RichText, Ui, vec2};
use rlui_core::util::JsonExt;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Tab {
    #[default]
    General,
    Tracking,
    Links,
}

#[derive(Default)]
pub struct State {
    pub tab: Tab,
    /// Raccourci en cours d'enregistrement (chemin du réglage).
    pub recording: Option<String>,
}

const CATS: [&str; 7] = ["ranked", "casual", "extra", "tournament", "private", "offline", "unknown"];

impl App {
    pub(super) fn settings(&mut self, ui: &mut Ui) {
        let mut tab = self.settings.tab;
        page_head(ui, &tx!("h.nav.settings"), &tx!("h.set.sub"), |ui| {
            let cur = match tab {
                Tab::General => "general",
                Tab::Tracking => "tracking",
                Tab::Links => "links",
            };
            let opts = [("general", tx!("h.set.tabGeneral")), ("tracking", tx!("h.set.tabTracking")), ("links", tx!("h.set.tabLinks"))];
            if let Some(v) = w::seg(ui, cur, &opts) {
                tab = match v.as_str() {
                    "tracking" => Tab::Tracking,
                    "links" => Tab::Links,
                    _ => Tab::General,
                };
            }
        });
        if tab != self.settings.tab {
            self.settings.recording = None;
        }
        self.settings.tab = tab;
        match tab {
            Tab::General => {
                two_cols(self, ui, 0.5, |app, ui| app.set_lang(ui), |app, ui| app.set_look(ui));
                ui.add_space(16.0);
                two_cols(self, ui, 0.5, |app, ui| app.set_hotkeys(ui), |app, ui| app.set_app(ui));
            }
            Tab::Tracking => {
                two_cols(self, ui, 0.5, |app, ui| app.set_counted(ui), |app, ui| app.set_identity(ui));
                ui.add_space(16.0);
                self.set_mmr(ui);
            }
            Tab::Links => {
                two_cols(self, ui, 0.5, |app, ui| app.set_api(ui), |app, ui| app.set_server(ui));
                ui.add_space(16.0);
                two_cols(self, ui, 0.5, |app, ui| app.set_deck(ui), |app, ui| app.set_text(ui));
            }
        }
    }

    // ------------------------------------------------------------ général

    fn set_lang(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.label(w::h3("Language (langue)"));
            ui.add_space(4.0);
            self.combo_row(ui, "language", &tx!("h.set.lang"), None, &[("en".into(), "English".into()), ("fr".into(), "Français".into())]);
        });
    }

    fn set_look(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.set.look")));
            ui.add_space(4.0);
            let opts = [("system".into(), tx!("h.set.themeSystem")), ("light".into(), tx!("h.set.themeLight")), ("dark".into(), tx!("h.set.themeDark"))];
            self.combo_row(ui, "app.theme", &tx!("h.set.theme"), None, &opts);
        });
    }

    fn set_hotkeys(&mut self, ui: &mut Ui) {
        let p = pal();
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.set.hotkeys")));
            ui.label(muted(tx!("h.set.hotkeysHelp")));
            ui.add_space(4.0);
            self.sw(ui, "hotkeys.enabled", &tx!("h.set.hotkeysOn"), None);
            for (k, label) in [("win", "h.plusWin"), ("loss", "h.plusLoss"), ("undo", "h.undo")] {
                let path = format!("hotkeys.{k}");
                w::setting_row(ui, &tx!(label), None, 220.0, |ui| self.hotkey_input(ui, &path));
            }
            let errs: Vec<String> = self.d["hotkeyErrors"].as_array().into_iter().flatten().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect();
            if !errs.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(tx!("d.hotkeyErr", k = errs.join(", "))).size(12.5).color(p.ot));
            }
        });
    }

    /// Champ de raccourci : un clic, puis la combinaison (Échap annule, Suppr efface).
    pub(super) fn hotkey_input(&mut self, ui: &mut Ui, path: &str) {
        let p = pal();
        let rec = self.settings.recording.as_deref() == Some(path);
        let cur = self.s_str(path);
        let label = if rec {
            tx!("d.pressKeys")
        } else if cur.is_empty() {
            "—".to_owned()
        } else {
            cur.clone()
        };
        let b = egui::Button::new(RichText::new(label).family(family(SEMI)).size(12.5).color(if rec { p.accent_text } else { p.text }))
            .min_size(vec2(210.0, 28.0))
            .fill(if rec { p.well } else { p.raised })
            .stroke(egui::Stroke::new(1.0, if rec { p.accent } else { p.line2 }));
        let resp = ui.add(b);
        if resp.clicked() {
            self.settings.recording = if rec { None } else { Some(path.to_owned()) };
        }
        if !rec {
            return;
        }
        if resp.clicked_elsewhere() {
            self.settings.recording = None;
            return;
        }
        let events = ui.input(|i| i.events.clone());
        for e in events {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = e else { continue };
            if key == Key::Escape {
                self.settings.recording = None;
                return;
            }
            let bare = !modifiers.ctrl && !modifiers.alt && !modifiers.shift && !modifiers.mac_cmd;
            if (key == Key::Delete || key == Key::Backspace) && bare {
                self.set(path, Value::String(String::new()));
                self.settings.recording = None;
                return;
            }
            if let Some(acc) = accelerator(key, modifiers) {
                self.set(path, Value::String(acc));
                self.settings.recording = None;
                return;
            }
        }
    }

    fn set_app(&mut self, ui: &mut Ui) {
        let p = pal();
        let u = self.d["update"].clone();
        let mode = u.str_at("mode").to_owned();
        let store = mode == "store";
        card(ui, |ui| {
            ui.label(w::h3("Application"));
            ui.add_space(4.0);
            self.sw(ui, "app.minimizeToTray", &tx!("h.set.tray"), None);
            if !store {
                self.sw(ui, "app.startWithWindows", &tx!("h.set.startWin"), None);
            }
            self.sw(ui, "app.startMinimized", &tx!("h.set.startMin"), None);
            if !store && mode != "dev" && !mode.is_empty() {
                self.sw(ui, "app.autoUpdate", &tx!("h.set.autoUpdate"), None);
            }
            ui.add_space(6.0);
            // mises à jour
            let mut act = None;
            if store {
                ui.label(small(tx!("d.up.storeStartup")));
                ui.label(small(tx!("d.up.store")));
            } else if mode == "dev" || mode.is_empty() {
                ui.label(small(tx!("d.up.dev")));
            } else {
                ui.horizontal(|ui| {
                    if w::ghost(ui, &tx!("d.up.check")).clicked() {
                        act = Some("check");
                    }
                    match u.str_at("state") {
                        "error" => {
                            ui.label(RichText::new(tx!("d.up.error", e = u.str_at("error"))).size(12.5).color(p.ot));
                        }
                        "none" => {
                            ui.label(RichText::new(tx!("d.up.none", v = self.d.str_at("version"))).size(12.5).color(p.win));
                        }
                        "checking" => {
                            ui.label(small(tx!("d.up.checking")));
                        }
                        _ => {}
                    }
                });
                match u.str_at("state") {
                    "ready" => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tx!("d.up.ready", v = u.str_at("version"))).size(13.0));
                            if w::primary_small(ui, &tx!("d.up.restart")).clicked() {
                                act = Some("install");
                            }
                        });
                    }
                    "manual" => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tx!("d.up.available", v = u.str_at("version"))).size(13.0));
                            if w::primary_small(ui, &tx!("d.up.download")).clicked() {
                                act = Some("download");
                            }
                        });
                    }
                    "downloading" => {
                        ui.label(small(tx!("d.up.downloading", p = u["percent"].as_f64().unwrap_or(0.0))));
                    }
                    _ => {}
                }
            }
            ui.add_space(8.0);
            if w::ghost(ui, &tx!("h.set.openData")).clicked() {
                self.open_dir("data");
            }
            if let Some(a) = act {
                if a == "download" {
                    let url = u.str_at("url").to_owned();
                    self.open_url(&url);
                } else {
                    let engine = self.engine.clone();
                    self.spawn(async move { engine.update_action(a).await }, |app, r| app.report(&r));
                }
            }
        });
    }

    /// Ouvre un dossier connu du moteur (`data`, `text`, `rlconfig`, `themes`).
    pub(super) fn open_dir(&mut self, target: &str) {
        if !self.engine.open(&Value::String(target.to_owned()), &Value::Null) {
            self.toast_err(tx!("d.failed"));
        }
    }

    // ------------------------------------------------------------ suivi des parties

    fn set_counted(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.set.counted")));
            ui.add_space(4.0);
            for k in CATS {
                self.sw(ui, &format!("counting.{k}"), &tx!(&format!("cat.{k}")), None);
            }
            ui.add_space(6.0);
            let ab = [("ranked".into(), tx!("h.set.abRanked")), ("always".into(), tx!("h.set.abAlways")), ("never".into(), tx!("h.set.abNever"))];
            self.combo_row(ui, "abandonAsLoss", &tx!("h.set.abandon"), None, &ab);
            let hours = [(0.0, tx!("h.set.never")), (3.0, tx!("h.set.after3")), (6.0, tx!("h.set.after6")), (12.0, tx!("h.set.after12")), (24.0, tx!("h.set.after24"))];
            self.num_combo_row(ui, "session.autoResetHours", &tx!("h.set.autoSession"), &hours);
        });
    }

    /// Liste déroulante liée à un réglage numérique.
    fn num_combo_row(&mut self, ui: &mut Ui, path: &str, label: &str, opts: &[(f64, String)]) {
        let cur = self.s_f64(path, opts.first().map_or(0.0, |o| o.0));
        let shown = opts.iter().find(|(v, _)| *v == cur).map_or_else(|| text::num(cur, 0), |(_, l)| l.clone());
        let mut pick = None;
        w::setting_row(ui, label, None, 220.0, |ui| {
            egui::ComboBox::from_id_salt(path).selected_text(shown).width(210.0).truncate().show_ui(ui, |ui| {
                for (v, l) in opts {
                    if ui.selectable_label(*v == cur, l).clicked() && *v != cur {
                        pick = Some(*v);
                    }
                }
            });
        });
        if let Some(v) = pick {
            self.set(path, rlui_core::util::num_value(v));
        }
    }

    fn set_identity(&mut self, ui: &mut Ui) {
        let p = pal();
        let acct = self.d["status"]["account"].clone();
        let ids: Vec<String> = self.s("identity.knownIds").as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        let mut forget = None;
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.set.who")));
            ui.add_space(4.0);
            if acct.is_object() {
                w::notice(ui, p.win, |ui| {
                    ui.label(RichText::new(tx!("d.acctDetected", n = acct.str_at("name"), p = acct.str_at("platform"))).size(13.0));
                    ui.label(RichText::new(acct.str_at("id")).monospace().size(12.0).color(p.muted));
                });
            } else {
                w::notice(ui, p.ot, |ui| {
                    ui.label(RichText::new(tx!("d.noAcct")).size(13.0));
                    ui.label(small(tx!("d.noAcctHelp")));
                });
            }
            ui.add_space(6.0);
            w::setting_row(ui, &tx!("h.set.names"), None, 270.0, |ui| self.list_input(ui, "identity.names", "Zoxam, MySmurf", 260.0));
            self.sw(ui, "identity.useCameraTarget", &tx!("h.set.camera"), None);
            if !ids.is_empty() {
                ui.add_space(6.0);
                ui.label(small(tx!("d.knownAccts")));
                for id in &ids {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(id).monospace().size(12.0));
                        if w::button_small(ui, &tx!("d.forget")).clicked() {
                            forget = Some(id.clone());
                        }
                    });
                }
            }
        });
        if let Some(id) = forget {
            self.engine.with(|c| c.forget_id(&id));
        }
    }

    /// Champ « liste séparée par des virgules » lié à un réglage tableau.
    fn list_input(&mut self, ui: &mut Ui, path: &str, hint: &str, width: f32) {
        let cur: Vec<String> = self.s(path).as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        let joined = cur.join(", ");
        let key = format!("@{path}");
        let mut buf = self.bufs.get(&key).cloned().unwrap_or_else(|| joined.clone());
        let resp = ui.add(egui::TextEdit::singleline(&mut buf).hint_text(hint).desired_width(width).margin(vec2(8.0, 5.0)));
        if resp.lost_focus() {
            let list: Vec<String> = buf.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
            if list != cur {
                self.set(path, json!(list));
            }
            self.bufs.remove(&key);
        } else if resp.has_focus() {
            self.bufs.insert(key, buf);
        }
    }

    fn set_mmr(&mut self, ui: &mut Ui) {
        let p = pal();
        let known = self.d["mmr"]["known"].as_array().cloned().unwrap_or_default();
        card(ui, |ui| {
            ui.label(w::h3("MMR"));
            ui.label(muted(tx!("h.set.mmrHelp")));
            ui.add_space(6.0);
            if known.is_empty() {
                w::notice(ui, p.ot, |ui| {
                    ui.label(RichText::new(tx!("d.noMmr")).size(13.0));
                    ui.label(small(tx!("d.noMmrHelp")));
                });
            } else {
                w::notice(ui, p.accent, |ui| {
                    for k in &known {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(k.str_at("name")).family(family(SEMI)).size(13.0));
                            ui.label(RichText::new(format!("{} MMR", k["mmr"])).size(13.0));
                            let when = text::date(k["at"].as_i64().unwrap_or(0)).to_lowercase();
                            ui.label(small(tx!("d.mmrRead", d = when)));
                        });
                    }
                });
            }
            ui.add_space(6.0);
            self.sw(ui, "mmr.enabled", &tx!("h.set.mmrOn"), None);
            self.sw(ui, "mmr.includeCasual", &tx!("h.set.mmrCasual"), None);
            self.int_row(ui, "mmr.defaultDelta", &tx!("h.set.mmrDefault"), None, 1.0, 50.0);
        });
    }

    // ------------------------------------------------------------ jeu et outils

    fn set_api(&mut self, ui: &mut Ui) {
        let p = pal();
        let st = self.d["status"].clone();
        let c = &st["rlConfig"];
        card(ui, |ui| {
            ui.label(w::h3("Rocket League Stats API"));
            ui.add_space(4.0);
            if c.is_object() {
                let eff = &c["effective"];
                let (color, head) = if c.bool_at("enabled") {
                    (p.win, tx!("d.apiOn", n = eff["PacketSendRate"].to_string().trim_matches('"').to_owned()))
                } else if c.bool_at("known") {
                    (p.loss, tx!("d.apiOffCfg"))
                } else {
                    (p.ot, tx!("d.cfgMissing"))
                };
                w::notice(ui, color, |ui| {
                    ui.label(RichText::new(head).size(13.0).family(family(SEMI)));
                    let port = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
                    ui.label(RichText::new(tx!("d.ports", t = port(&eff["Port"]), w = port(&eff["WebPort"]))).size(12.5));
                    let api = st["api"].str_at("state");
                    let s = tx!(match api {
                        "live" => "d.receiving",
                        "waiting" => "d.connected",
                        _ => "d.noConn",
                    });
                    let mut conn = tx!("d.conn", s = s);
                    if let Some(m) = st["api"]["messages"].as_f64().filter(|m| *m > 0.0) {
                        conn.push_str(&tx!("d.msgs", n = m));
                    }
                    ui.label(RichText::new(conn).size(12.5));
                    let installs = c["installs"].as_array().cloned().unwrap_or_default();
                    if installs.is_empty() {
                        ui.label(RichText::new(tx!("d.noInstall")).size(12.0).color(p.ot));
                    }
                    for i in &installs {
                        ui.label(small(format!("{} : {}", i.str_at("platform"), i.str_at("dir"))));
                    }
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if w::primary(ui, &tx!("h.set.enableApi")).clicked() {
                    self.enable_api(false);
                }
                if w::ghost(ui, &tx!("h.set.openCfg")).clicked() {
                    self.open_dir("rlconfig");
                }
            });
            ui.add_space(6.0);
            egui::CollapsingHeader::new(RichText::new(tx!("h.set.advanced")).size(12.5)).id_salt("set-adv").show(ui, |ui| {
                let opts = [("auto".into(), tx!("h.set.tAuto")), ("tcp".into(), tx!("h.set.tTcp")), ("ws".into(), tx!("h.set.tWs"))];
                self.combo_row(ui, "stats.transport", &tx!("h.set.transport"), None, &opts);
                self.int_row(ui, "stats.tcpPort", "TCP port (0 = auto)", None, 0.0, 65535.0);
                self.int_row(ui, "stats.webPort", "WebSocket port (0 = auto)", None, 0.0, 65535.0);
            });
        });
    }

    fn set_server(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.set.server")));
            ui.add_space(4.0);
            self.int_row(ui, "port", &tx!("h.set.port"), None, 1024.0, 65535.0);
            self.sw(ui, "lanAccess", &tx!("h.set.lan"), None);
            let port = self.port();
            let lan: Vec<String> = self.d["lanAddresses"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
            let info = if self.s_bool("lanAccess") {
                if lan.is_empty() {
                    tx!("d.noLan")
                } else {
                    let urls: Vec<String> = lan.iter().map(|ip| format!("http://{ip}:{port}/overlay/…")).collect();
                    tx!("d.lanOn", u = urls.join(&tx!("d.or")))
                }
            } else {
                tx!("d.lanOff", p = port)
            };
            ui.add_space(4.0);
            ui.label(small(info));
        });
    }

    fn set_deck(&mut self, ui: &mut Ui) {
        let key = urlencode(self.d["settings"].str_at("apiKey"));
        let urls: Vec<(String, String)> = [
            ("d.u.win", format!("/api/action/win?key={key}")),
            ("d.u.winAlert", format!("/api/action/win?key={key}&alert=1")),
            ("d.u.loss", format!("/api/action/loss?key={key}")),
            ("d.u.undo", format!("/api/action/undo?key={key}")),
            ("d.u.pause", format!("/api/action/toggle-pause?key={key}")),
            ("d.u.new", format!("/api/action/new-session?key={key}")),
            ("d.u.ingame", format!("/api/action/toggle-ingame?key={key}")),
            ("d.u.text", "/api/text/record".to_owned()),
            ("d.u.mmr", "/api/text/mmrsession".to_owned()),
        ]
        .into_iter()
        .map(|(k, path)| (if k == "d.u.ingame" { n("ig.deckUrl").to_owned() } else { tx!(k) }, self.local_url(&path)))
        .collect();
        let mut copy = None;
        let mut regen = false;
        card(ui, |ui| {
            ui.label(w::h3("Stream Deck"));
            ui.label(muted(tx!("h.set.deckHelp")));
            ui.add_space(6.0);
            for (label, url) in &urls {
                ui.horizontal(|ui| {
                    w::fixed_label(ui, 150.0, RichText::new(label).size(12.5));
                    let mut shown = url.clone();
                    let tw = (ui.available_width() - 80.0).max(80.0);
                    ui.add(egui::TextEdit::singleline(&mut shown).desired_width(tw).interactive(false).font(egui::TextStyle::Small).margin(vec2(6.0, 3.0)));
                    if w::button_small(ui, &tx!("d.copy")).clicked() {
                        copy = Some(url.clone());
                    }
                });
            }
            ui.add_space(6.0);
            regen = w::ghost(ui, &tx!("h.set.regen")).clicked();
        });
        if let Some(u) = copy {
            self.copy(&u);
        }
        if regen {
            self.ask(tx!("d.regenQ"), String::new(), tx!("d.regen"), true, |app| {
                app.set("apiKey", Value::String(rlui_core::util::random_api_key()));
            });
        }
    }

    fn set_text(&mut self, ui: &mut Ui) {
        let dir = self.d.str_at("textDir").to_owned();
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.set.text")));
            ui.label(muted(tx!("h.set.textHelp")));
            ui.add_space(4.0);
            self.sw(ui, "text.enabled", &tx!("h.set.textOn"), None);
            self.text_row(ui, "text.template", &tx!("h.set.template"), None, "");
            ui.label(small("Variables : {w} {l} {wr} {streak} {best} {otw} {otl} {mvp} {goals} {played} {lw} {ll} {mmr} {mmrd}"));
            self.text_row(ui, "text.dir", &tx!("h.set.dir"), None, "");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if w::ghost(ui, &tx!("h.set.openDir")).clicked() {
                    self.open_dir("text");
                }
                ui.add(egui::Label::new(small(&dir)).truncate());
            });
        });
    }
}

/// Combinaison au format des raccourcis globaux (`Ctrl+Shift+W`, `F9`) ; un modificateur est exigé
/// sauf pour les touches F.
fn accelerator(key: Key, m: Modifiers) -> Option<String> {
    let name = key.name();
    let k = match key {
        Key::ArrowUp => "Up".to_owned(),
        Key::ArrowDown => "Down".to_owned(),
        Key::ArrowLeft => "Left".to_owned(),
        Key::ArrowRight => "Right".to_owned(),
        Key::Space => "Space".to_owned(),
        Key::Enter => "Enter".to_owned(),
        Key::Backspace => "Backspace".to_owned(),
        Key::Delete => "Delete".to_owned(),
        Key::Insert => "Insert".to_owned(),
        Key::Home => "Home".to_owned(),
        Key::End => "End".to_owned(),
        Key::PageUp => "PageUp".to_owned(),
        Key::PageDown => "PageDown".to_owned(),
        Key::Tab => "Tab".to_owned(),
        Key::Minus => "-".to_owned(),
        Key::Equals => "=".to_owned(),
        Key::OpenBracket => "[".to_owned(),
        Key::CloseBracket => "]".to_owned(),
        Key::Semicolon => ";".to_owned(),
        Key::Quote => "'".to_owned(),
        Key::Comma => ",".to_owned(),
        Key::Period => ".".to_owned(),
        Key::Slash => "/".to_owned(),
        Key::Backslash => "\\".to_owned(),
        Key::Backtick => "`".to_owned(),
        _ if name.len() == 1 && name.chars().all(|c| c.is_ascii_alphanumeric()) => name.to_ascii_uppercase(),
        _ if name.starts_with('F') && name[1..].parse::<u8>().is_ok() => name.to_owned(),
        _ => return None,
    };
    let mut mods = Vec::new();
    if m.ctrl {
        mods.push("Ctrl");
    }
    if m.alt {
        mods.push("Alt");
    }
    if m.shift {
        mods.push("Shift");
    }
    if m.mac_cmd {
        mods.push("Super");
    }
    if mods.is_empty() && !k.starts_with('F') {
        return None;
    }
    if mods.is_empty() && k.len() == 1 {
        return None;
    }
    mods.push(&k);
    Some(mods.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinaisons() {
        let ctrl_shift = Modifiers { ctrl: true, shift: true, ..Default::default() };
        assert_eq!(accelerator(Key::W, ctrl_shift).as_deref(), Some("Ctrl+Shift+W"));
        assert_eq!(accelerator(Key::F9, Modifiers::NONE).as_deref(), Some("F9"));
        assert_eq!(accelerator(Key::Num5, Modifiers { alt: true, ..Default::default() }).as_deref(), Some("Alt+5"));
        assert_eq!(accelerator(Key::ArrowUp, Modifiers { ctrl: true, ..Default::default() }).as_deref(), Some("Ctrl+Up"));
        // une lettre seule n'est pas un raccourci global
        assert_eq!(accelerator(Key::W, Modifiers::NONE), None);
    }
}
