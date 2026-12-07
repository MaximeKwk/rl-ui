//! Page Stream : pilotage du logiciel de stream (OBS Studio / Streamlabs Desktop : connexion, actions
//! automatiques sur les alertes) et commandes du chat Twitch (connexion du compte, réponses aux viewers).

use super::overlays::TYPES;
use super::style::{DISPLAY_BOLD, SEMI, family, pal};
use super::text;
use super::widgets::{self as w, card, muted, small};
use super::{App, page_head};
use eframe::egui::{self, Align, Layout, RichText, Ui, vec2};
use rlui_core::util::JsonExt;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Obs,
    Twitch,
}

#[derive(Default)]
pub struct State {
    pub tab: Tab,
    /// Scènes du logiciel de stream, avec leurs sources (`None` : pas encore lues).
    scenes: Option<Vec<(String, Vec<String>)>>,
    scenes_busy: bool,
    /// Logiciel et état de connexion vus à l'image précédente (pour relire les scènes quand ils changent).
    seen: (String, String),
    /// Aperçu des réponses du chat : clé (numéro d'état + commandes) et textes.
    preview_key: (u64, String),
    previews: Vec<String>,
}

/// Commandes livrées avec RL-UI (texte par défaut traduit, pas de suppression).
const BUILTIN_CMDS: [&str; 5] = ["wl", "mmr", "last", "streak", "ot"];

impl App {
    pub(super) fn stream(&mut self, ui: &mut Ui) {
        page_head(ui, &tx!("h.nav.obs"), "", |_| {});
        let mut tab = self.stream.tab;
        w::tabs(ui, &mut tab, &[(Tab::Obs, tx!("h.obs.title")), (Tab::Twitch, "Twitch".to_owned())]);
        self.stream.tab = tab;
        ui.add_space(14.0);
        match tab {
            Tab::Obs => self.obs_page(ui),
            Tab::Twitch => self.twitch_page(ui),
        }
    }

    // ------------------------------------------------------------ OBS / Streamlabs

    fn obs_page(&mut self, ui: &mut Ui) {
        let p = pal();
        let software = if self.s_str("obs.software") == "streamlabs" { "streamlabs" } else { "obs" };
        let o = self.d["status"]["obs"].clone();
        let state = o.str_at("state").to_owned();
        let enabled = self.s_bool("obs.enabled");
        // logiciel changé ou connexion (re)faite : les scènes sont à relire
        let seen = (software.to_owned(), state.clone());
        if self.stream.seen != seen {
            if self.stream.seen.0 != seen.0 || seen.1 == "connected" {
                self.stream.scenes = None;
            }
            self.stream.seen = seen;
        }
        if enabled && state == "connected" && self.stream.scenes.is_none() && !self.stream.scenes_busy {
            self.load_scenes(true);
        }

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("h.obs.title")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (txt, c) = if !enabled {
                        (tx!("d.obsOff"), p.muted)
                    } else if state == "connected" {
                        let v = o.str_at("version");
                        let base = tx!("d.obsConnected", n = o.str_at("name"));
                        (if v.is_empty() { base } else { format!("{base} · {v}") }, p.win)
                    } else if state == "connecting" {
                        (tx!("d.obsConnecting"), p.ot)
                    } else {
                        let e = o.str_at("error");
                        (if e.is_empty() { tx!("d.obsError") } else { text::plain(e) }, p.loss)
                    };
                    w::pill(ui, &txt, c);
                });
            });
            ui.add_space(6.0);
            self.sw(ui, "obs.enabled", &tx!("h.obs.enable"), None);
            self.seg_row(ui, "obs.software", &tx!("h.obs.software"), None, &[("obs", "OBS Studio".to_owned()), ("streamlabs", "Streamlabs Desktop".to_owned())]);
            ui.add_space(6.0);
            w::notice(ui, p.accent, |ui| {
                ui.label(small(tx!(if software == "obs" { "h.obs.help" } else { "h.obs.slHelp" })));
            });
            ui.add_space(4.0);
            self.text_row(ui, "obs.host", &tx!("h.obs.host"), None, "127.0.0.1");
            let (port, secret, secret_label) =
                if software == "obs" { ("obs.port", "obs.password", tx!("h.obs.password")) } else { ("obs.slPort", "obs.slToken", tx!("h.obs.token")) };
            self.int_row(ui, port, "Port", None, 1.0, 65535.0);
            w::setting_row(ui, &secret_label, None, 270.0, |ui| self.text_input(ui, secret, "", 260.0, true));
        });
        ui.add_space(14.0);
        self.obs_actions(ui);
    }

    /// Lit les scènes du logiciel de stream (suggestions des champs scène / source).
    fn load_scenes(&mut self, quiet: bool) {
        self.stream.scenes_busy = true;
        let engine = self.engine.clone();
        self.spawn(async move { engine.obs_scenes().await }, move |app, r| {
            app.stream.scenes_busy = false;
            if !r.truthy_at("ok") {
                // échec silencieux : on ne réessaie qu'à la prochaine connexion ou sur demande
                app.stream.scenes.get_or_insert_with(Vec::new);
                if !quiet {
                    let e = r.str_at("error");
                    app.toast_err(if e.is_empty() { tx!("d.swNotConnected") } else { text::plain(e) });
                }
                return;
            }
            let list: Vec<(String, Vec<String>)> = r["scenes"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|s| {
                            let srcs = s["sources"].as_array().map(|v| v.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                            (s.str_at("name").to_owned(), srcs)
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !quiet {
                app.toast(text::tn("d.scenesFound", list.len() as f64));
            }
            app.stream.scenes = Some(list);
        });
    }

    fn obs_actions(&mut self, ui: &mut Ui) {
        let p = pal();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("h.obs.actions")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let busy = self.stream.scenes_busy;
                    if ui.add_enabled(!busy, egui::Button::new(RichText::new(tx!("h.obs.refresh")).size(12.5))).clicked() {
                        self.load_scenes(false);
                    }
                });
            });
            ui.label(small(tx!("h.obs.example")));
            ui.add_space(6.0);
            let scenes = self.stream.scenes.clone().unwrap_or_default();
            for ty in TYPES {
                w::row_line(ui);
                ui.add_space(6.0);
                let base = format!("obs.actions.{ty}");
                let kind = self.s_str(&format!("{base}.type"));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(112.0, 22.0), egui::Sense::hover());
                    ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, tx!(&format!("type.{ty}")), egui::FontId::new(13.0, family(SEMI)), p.text);
                    let opts = [("none", tx!("d.none")), ("source", tx!("d.showSource")), ("scene", tx!("d.switchScene"))];
                    let shown = opts.iter().find(|(v, _)| *v == kind).map_or_else(|| opts[0].1.clone(), |(_, l)| l.clone());
                    let mut pick = None;
                    egui::ComboBox::from_id_salt(format!("{base}.type")).selected_text(shown).width(150.0).truncate().show_ui(ui, |ui| {
                        for (v, l) in &opts {
                            if ui.selectable_label(*v == kind, l).clicked() && *v != kind {
                                pick = Some(*v);
                            }
                        }
                    });
                    if let Some(v) = pick {
                        self.set(&format!("{base}.type"), Value::String(v.to_owned()));
                    }
                    let active = kind != "none" && !kind.is_empty();
                    ui.add_enabled_ui(active, |ui| {
                        // scène : suggestions = toutes les scènes ; source : celles de la scène choisie (ou toutes)
                        let names: Vec<String> = scenes.iter().map(|(s, _)| s.clone()).collect();
                        self.suggest_input(ui, &format!("{base}.scene"), &tx!("d.scene"), &names);
                        if kind != "scene" {
                            let scene = self.s_str(&format!("{base}.scene"));
                            let srcs: Vec<String> = match scenes.iter().find(|(s, _)| *s == scene) {
                                Some((_, v)) => v.clone(),
                                None => {
                                    let mut all: Vec<String> = scenes.iter().flat_map(|(_, v)| v.iter().cloned()).collect();
                                    all.sort();
                                    all.dedup();
                                    all
                                }
                            };
                            self.suggest_input(ui, &format!("{base}.source"), &tx!("d.source"), &srcs);
                        }
                        self.int_input(ui, &format!("{base}.duration"), 0.0, 120.0, 40.0).on_hover_text(tx!("d.durTip"));
                        ui.label(small("s"));
                        let mut back = self.s_bool(&format!("{base}.returnBack"));
                        if ui.checkbox(&mut back, RichText::new(tx!("d.backScene")).size(12.5)).changed() {
                            self.set(&format!("{base}.returnBack"), Value::Bool(back));
                        }
                    });
                    if w::icon_button(ui, "▶", &tx!("d.test")).clicked() {
                        let mut params = Map::new();
                        params.insert("type".into(), Value::String(ty.to_owned()));
                        params.insert("obs".into(), Value::Bool(true));
                        let r = self.act_with("test", params);
                        if r.get("ok") == Some(&Value::Bool(false)) && r.str_at("error").is_empty() {
                            self.toast_err(tx!("d.failed"));
                        }
                    }
                });
                ui.add_space(4.0);
            }
        });
    }

    /// Champ de texte lié à un réglage, avec un menu des valeurs connues (scènes, sources).
    fn suggest_input(&mut self, ui: &mut Ui, path: &str, hint: &str, values: &[String]) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            self.text_input(ui, path, hint, 140.0, false);
            let mut pick = None;
            ui.add_enabled_ui(!values.is_empty(), |ui| {
                ui.menu_button("▾", |ui| {
                    ui.set_max_height(280.0);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for v in values {
                            if ui.button(v).clicked() {
                                pick = Some(v.clone());
                                ui.close();
                            }
                        }
                    });
                });
            });
            if let Some(v) = pick {
                self.bufs.remove(path);
                self.set(path, Value::String(v));
            }
        });
    }

    // ------------------------------------------------------------ Twitch

    fn twitch_page(&mut self, ui: &mut Ui) {
        let p = pal();
        let c = self.d["chat"].clone();
        let state = Some(c.str_at("state")).filter(|s| !s.is_empty()).unwrap_or("off").to_owned();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("h.tw.title")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let col = match state.as_str() {
                        "connected" => p.win,
                        "error" => p.loss,
                        "off" => p.muted,
                        _ => p.ot,
                    };
                    w::pill(ui, &tx!(&format!("d.tw.st.{state}")), col);
                });
            });
            ui.label(muted(tx!("h.tw.intro")));
            ui.add_space(10.0);
            self.twitch_auth(ui, &c, &state);
            ui.add_space(8.0);
            self.sw(ui, "chat.enabled", &tx!("h.tw.enable"), None);
            self.int_row(ui, "chat.cooldown", &tx!("h.tw.cooldown"), None, 0.0, 600.0);
            ui.add_space(6.0);
            ui.label(small(tx!("h.tw.vars")));
            ui.add_space(8.0);
            self.chat_table(ui);
            ui.add_space(8.0);
            if w::ghost(ui, &tx!("h.tw.add")).clicked() {
                let mut list = self.s("chat.commands").as_array().cloned().unwrap_or_default();
                let name = format!("cmd{}", list.len() + 1);
                list.push(json!({ "name": name, "aliases": "", "enabled": true, "text": "RL-UI" }));
                self.set("chat.commands", Value::Array(list));
            }
        });
    }

    fn twitch_auth(&mut self, ui: &mut Ui, c: &Value, state: &str) {
        let p = pal();
        let mut act: Option<&'static str> = None;
        if !c.bool_at("available") {
            w::notice(ui, p.ot, |ui| ui.label(RichText::new(tx!("d.tw.unavailable")).size(13.0)));
        } else if state == "code" {
            w::notice(ui, p.violet, |ui| {
                ui.label(RichText::new(tx!("d.tw.codeHelp")).size(13.0));
                ui.add_space(4.0);
                let code = c.str_at("code").to_owned();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&code).family(family(DISPLAY_BOLD)).size(26.0).color(p.text));
                    ui.add_space(8.0);
                    if w::button_small(ui, &tx!("d.copy")).clicked() {
                        self.copy(&code);
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if w::primary_small(ui, &tx!("d.tw.openActivate")).clicked() {
                        let uri = Some(c.str_at("uri")).filter(|u| !u.is_empty()).unwrap_or("https://www.twitch.tv/activate").to_owned();
                        self.open_url(&uri);
                    }
                    if w::ghost(ui, &tx!("d.tw.cancel")).clicked() {
                        act = Some("logout");
                    }
                });
            });
        } else if !c.str_at("login").is_empty() {
            w::notice(ui, p.win, |ui| {
                ui.label(RichText::new(tx!("d.tw.as", n = c.str_at("login"), c = format!("#{}", c.str_at("channel")))).size(13.0).family(family(SEMI)));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if w::button_small(ui, &tx!("d.tw.reconnect")).clicked() {
                        act = Some("reconnect");
                    }
                    if w::danger(ui, &tx!("d.tw.logout")).clicked() {
                        act = Some("logout");
                    }
                });
            });
        } else {
            let e = c.str_at("error");
            if !e.is_empty() {
                let msg = match e {
                    "expired" => tx!("d.tw.expired"),
                    "auth" => tx!("d.tw.authLost"),
                    _ => tx!("d.tw.error", e = e),
                };
                w::notice(ui, p.loss, |ui| ui.label(RichText::new(msg).size(13.0)));
                ui.add_space(6.0);
            }
            if w::primary(ui, &tx!("d.tw.login")).clicked() {
                act = Some("login");
            }
        }
        if let Some(name) = act {
            let engine = self.engine.clone();
            self.spawn(async move { engine.chat_action(name).await }, |app, r| {
                if r.get("ok") == Some(&Value::Bool(false)) {
                    let e = r.str_at("error");
                    app.toast_err(if e.is_empty() { tx!("d.failed") } else { text::plain(e) });
                }
            });
        }
    }

    /// Table des commandes : enregistrée en entier dans `chat.commands` à chaque changement.
    fn chat_table(&mut self, ui: &mut Ui) {
        let p = pal();
        let list = self.s("chat.commands").as_array().cloned().unwrap_or_default();
        // aperçus des réponses, relus quand l'état ou les commandes changent
        let key = (self.rev, Value::Array(list.clone()).to_string());
        if self.stream.preview_key != key {
            self.stream.previews = self.engine.with(|c| list.iter().map(|cmd| c.chat_response(cmd)).collect());
            self.stream.preview_key = key;
        }
        let mut next = list.clone();
        let mut changed = false;
        let mut delete = None;
        for (i, cmd) in list.iter().enumerate() {
            w::row_line(ui);
            ui.add_space(6.0);
            let name = cmd.str_at("name").to_owned();
            let builtin = BUILTIN_CMDS.contains(&name.as_str());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                let mut on = cmd.get("enabled") != Some(&Value::Bool(false));
                if w::switch(ui, &mut on).on_hover_text(tx!("d.enable")).changed() {
                    next[i]["enabled"] = Value::Bool(on);
                    changed = true;
                }
                ui.label(RichText::new("!").family(family(DISPLAY_BOLD)).size(14.0).color(p.accent));
                if let Some(v) = self.cmd_field(ui, i, "name", &name, "", 96.0, 30) {
                    let v = v.trim().trim_start_matches('!').to_lowercase();
                    next[i]["name"] = Value::String(if v.is_empty() { "cmd".to_owned() } else { v });
                    changed = true;
                }
                if let Some(v) = self.cmd_field(ui, i, "aliases", cmd.str_at("aliases"), &tx!("d.tw.aliases"), 170.0, 200) {
                    next[i]["aliases"] = Value::String(v.trim().to_owned());
                    changed = true;
                }
                let def = if builtin { tx!(&format!("chat.{name}")) } else { String::new() };
                let tw = (ui.available_width() - 40.0).clamp(200.0, 460.0);
                if let Some(v) = self.cmd_field(ui, i, "text", cmd.str_at("text"), &def, tw, 500) {
                    next[i]["text"] = Value::String(v.trim().to_owned());
                    changed = true;
                }
                if !builtin && w::icon_button(ui, "✕", &tx!("d.delete")).clicked() {
                    delete = Some(i);
                }
            });
            let pv = self.stream.previews.get(i).cloned().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.add_space(52.0);
                ui.add(egui::Label::new(small(format!("→ {pv}"))).truncate());
            });
            ui.add_space(4.0);
        }
        if let Some(i) = delete {
            next.remove(i);
            // les champs en cours d'édition suivent leur ligne : on les oublie
            self.bufs.retain(|k, _| !k.starts_with("chat#"));
            changed = true;
        }
        if changed {
            self.set("chat.commands", Value::Array(next));
        }
    }

    /// Champ d'une commande du chat ; rend le nouveau texte quand on quitte le champ.
    #[allow(clippy::too_many_arguments)]
    fn cmd_field(&mut self, ui: &mut Ui, i: usize, field: &str, cur: &str, hint: &str, width: f32, max: usize) -> Option<String> {
        let key = format!("chat#{i}#{field}");
        let mut buf = self.bufs.get(&key).cloned().unwrap_or_else(|| cur.to_owned());
        let resp = ui.add(egui::TextEdit::singleline(&mut buf).hint_text(hint).desired_width(width).char_limit(max).margin(vec2(8.0, 5.0)));
        if resp.lost_focus() {
            self.bufs.remove(&key);
            return (buf != cur).then_some(buf);
        }
        if resp.has_focus() {
            self.bufs.insert(key, buf);
        }
        None
    }
}

