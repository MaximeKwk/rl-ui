//! Page Caster : overlay de diffusion pour commenter un match en spectateur (score de la série, boosts,
//! joueur suivi, bandeau de but, tableau de fin). L'overlay reste une page web pour OBS ; ici on règle la
//! série, l'affichage, les logos et photos, et on suit la partie en direct.

use super::home::{clock, two_cols};
use super::overlays::{drop_hint, urlencode};
use super::style::{self, DISPLAY_BOLD, SEMI, family, pal};
use super::text::{self, n};
use super::widgets::{self as w, card, card_head, muted, small};
use super::{App, DropTarget, page_head};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, RichText, Sense, Ui, vec2};
use rlui_core::util::JsonExt;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Default)]
pub struct State {
    /// Nom du joueur pour une nouvelle photo.
    photo_name: String,
}

impl App {
    pub(super) fn caster(&mut self, ui: &mut Ui) {
        // l'état du mode caster bouge à chaque paquet de la Stats API : relu à chaque image sur cette page
        let cs = self.engine.with(|c| c.caster_state());
        if cs["match"].bool_at("active") {
            self.ctx.request_repaint_after(Duration::from_millis(150));
        }
        page_head(ui, &tx!("h.cs.title"), &tx!("h.cs.sub"), |_| {});
        self.caster_head(ui);
        ui.add_space(16.0);
        two_cols(self, ui, 0.5, |app, ui| app.caster_series(ui, &cs), |app, ui| app.caster_display(ui));
        ui.add_space(16.0);
        self.caster_photos(ui, &cs);
        ui.add_space(16.0);
        two_cols(self, ui, 0.56, |app, ui| app.caster_live(ui, &cs), |app, ui| app.caster_deck(ui));
    }

    fn caster_head(&mut self, ui: &mut Ui) {
        let p = pal();
        let url = self.local_url("/overlay/caster");
        card(ui, |ui| {
            ui.label(muted(tx!("h.cs.intro")));
            ui.add_space(10.0);
            let mut copy = false;
            let mut open = false;
            let mut preview = false;
            ui.horizontal(|ui| {
                let mut shown = url.clone();
                let tw = (ui.available_width() - 330.0).max(200.0);
                ui.add(egui::TextEdit::singleline(&mut shown).desired_width(tw).interactive(false).margin(vec2(8.0, 5.0)));
                copy = w::button_small(ui, &tx!("h.cs.copy")).clicked();
                open = w::button_small(ui, &tx!("h.cs.open")).clicked();
                preview = w::link(ui, n("preview")).clicked();
                let live = self.d["status"]["overlays"]["caster"].as_f64().unwrap_or(0.0);
                if live > 0.0 {
                    w::pill(ui, &text::tn("o.sources", live), p.win);
                }
            });
            if copy {
                self.copy(&url);
            }
            if open {
                self.open_url(&url);
            }
            if preview {
                self.open_url(&format!("{url}?preview=1&demo=1"));
            }
            ui.add_space(10.0);
            // fréquence de la Stats API : 30 par seconde conseillé pour des barres de boost fluides
            let rate = self.d["status"]["rlConfig"]["effective"]["PacketSendRate"].as_f64().or_else(|| self.d["status"]["rlConfig"]["effective"].str_at("PacketSendRate").parse().ok()).unwrap_or(0.0);
            if rate >= 20.0 {
                w::notice(ui, p.win, |ui| ui.label(RichText::new(tx!("d.cs.rateOk", n = rate)).size(13.0)));
            } else {
                let mut fix = false;
                w::notice(ui, p.ot, |ui| {
                    ui.label(RichText::new(tx!("d.cs.rateLow", n = rate)).size(13.0));
                    ui.add_space(6.0);
                    fix = w::primary_small(ui, &tx!("d.cs.rateBtn")).clicked();
                });
                if fix {
                    self.set_fluid(false);
                }
            }
        });
    }

    /// Passe la Stats API à 30 envois par seconde (droits administrateur proposés si besoin).
    fn set_fluid(&mut self, elevated: bool) {
        let engine = self.engine.clone();
        self.spawn(async move { engine.enable_stats_api(elevated, Some(30.0)).await }, move |app, r| {
            if r.truthy_at("ok") {
                app.toast(tx!("d.cs.rateDone"));
            } else if r.truthy_at("needsAdmin") && !elevated {
                app.ask(tx!("d.adminQ"), String::new(), tx!("d.retry"), false, |app| app.set_fluid(true));
            } else {
                let e = r.str_at("error");
                app.toast_err(if e.is_empty() { tx!(if elevated { "d.failed" } else { "d.cfgFail" }) } else { text::plain(e) });
            }
        });
    }

    fn caster_action(&mut self, name: &str) {
        let r = self.engine.with(|c| c.caster_action(name));
        self.report(&r);
    }

    fn caster_series(&mut self, ui: &mut Ui, cs: &Value) {
        let p = pal();
        let m = &cs["match"];
        let ser = &cs["series"];
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.cs.series")));
            ui.add_space(6.0);
            self.text_row(ui, "caster.title", &tx!("h.cs.event"), None, "RL-UI Cup · Grand Final");
            for i in 0..2usize {
                let label = tx!(if i == 0 { "h.cs.blue" } else { "h.cs.orange" });
                let placeholder = m["teams"][i].str_at("name").to_owned();
                w::setting_row(ui, &label, None, 270.0, |ui| self.team_name_input(ui, i, &placeholder));
            }
            // logos
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for i in 0..2usize {
                    let color = if i == 0 { p.blue } else { p.orange };
                    let has = !m["teams"][i]["logo"].is_null();
                    thumb(ui, color, has, &tx!(if i == 0 { "team.blue" } else { "team.orange" }), 40.0, 8);
                    if w::button_small(ui, &tx!("d.cs.logo")).clicked() {
                        self.drop_target = Some(DropTarget::Caster("logo".into(), i.to_string()));
                        self.toast(drop_hint("png, jpg, webp, gif, svg"));
                    }
                    if has && w::icon_button(ui, "✕", &tx!("d.delete")).clicked() {
                        let r = self.engine.with(|c| c.caster_image_remove("logo", &i.to_string()));
                        self.report(&r);
                    }
                    ui.add_space(18.0);
                }
            });
            ui.add_space(6.0);
            // format de la série (nombre)
            let best = ser["bestOf"].as_i64().unwrap_or(5);
            let opts = [(1, tx!("h.cs.bo1")), (3, "Best of 3".to_owned()), (5, "Best of 5".to_owned()), (7, "Best of 7".to_owned())];
            let shown = opts.iter().find(|(v, _)| *v == best).map_or_else(String::new, |(_, l)| l.clone());
            let mut pick = None;
            w::setting_row(ui, &tx!("h.cs.format"), None, 220.0, |ui| {
                egui::ComboBox::from_id_salt("caster.bestOf").selected_text(shown).width(210.0).truncate().show_ui(ui, |ui| {
                    for (v, l) in &opts {
                        if ui.selectable_label(*v == best, l).clicked() && *v != best {
                            pick = Some(*v);
                        }
                    }
                });
            });
            if let Some(v) = pick {
                self.set("caster.bestOf", Value::from(v));
            }
            // score de la série
            ui.add_space(10.0);
            let mut act = None;
            egui::Frame::new().fill(p.well).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.columns(3, |cols| {
                    for (col, i) in [(0usize, 0usize), (2, 1)] {
                        let color = if i == 0 { p.blue } else { p.orange };
                        let ui = &mut cols[col];
                        ui.vertical_centered(|ui| {
                            ui.add(egui::Label::new(RichText::new(m["teams"][i].str_at("name")).family(family(SEMI)).size(13.5).color(color)).truncate());
                            ui.horizontal(|ui| {
                                // − n + centrés ; le chiffre rétrécit si la colonne est étroite (jamais de débordement)
                                let (sp, avail) = (ui.spacing().item_spacing.x, ui.available_width());
                                let num_w = (avail - 60.0 - sp * 2.0 - 1.0).clamp(20.0, 44.0);
                                ui.add_space(((avail - 60.0 - num_w - sp * 2.0) / 2.0 - 1.0).max(0.0));
                                if w::icon_button(ui, "−", "").clicked() {
                                    act = Some(format!("unwin-{i}"));
                                }
                                let wins = ser["wins"][i].as_i64().unwrap_or(0);
                                ui.add_sized(vec2(num_w, 30.0), egui::Label::new(w::num(wins.to_string(), 26.0)));
                                if w::icon_button(ui, "+", "").clicked() {
                                    act = Some(format!("win-{i}"));
                                }
                            });
                        });
                    }
                    cols[1].vertical_centered(|ui| {
                        ui.add_space(14.0);
                        let best = ser["bestOf"].as_i64().unwrap_or(1);
                        let mid = if best > 1 { tx!("d.cs.game", n = ser["game"].as_i64().unwrap_or(1), b = best) } else { tx!("d.cs.single") };
                        ui.label(RichText::new(mid).size(12.5).color(p.muted));
                    });
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if w::button(ui, &tx!("h.cs.swap")).clicked() {
                    act = Some("swap".into());
                }
                if w::ghost(ui, &tx!("h.cs.reset")).clicked() {
                    act = Some("reset".into());
                }
            });
            if let Some(a) = act {
                self.caster_action(&a);
            }
            ui.add_space(4.0);
            self.sw(ui, "caster.autoSeries", &tx!("h.cs.auto"), None);
        });
    }

    /// Nom d'équipe personnalisé : les deux noms sont enregistrés ensemble dans `caster.names`.
    fn team_name_input(&mut self, ui: &mut Ui, i: usize, placeholder: &str) {
        let key = format!("caster#name#{i}");
        let names = self.s("caster.names").clone();
        let cur = names[i].as_str().unwrap_or("").to_owned();
        let mut buf = self.bufs.get(&key).cloned().unwrap_or_else(|| cur.clone());
        let resp = ui.add(egui::TextEdit::singleline(&mut buf).hint_text(placeholder).desired_width(260.0).char_limit(40).margin(vec2(8.0, 5.0)));
        if resp.lost_focus() {
            self.bufs.remove(&key);
            let v = buf.trim().to_owned();
            if v != cur {
                let other = names[1 - i].as_str().unwrap_or("").trim().to_owned();
                let pair = if i == 0 { json!([v, other]) } else { json!([other, v]) };
                self.set("caster.names", pair);
            }
        } else if resp.has_focus() {
            self.bufs.insert(key, buf);
        }
    }

    fn caster_display(&mut self, ui: &mut Ui) {
        let p = pal();
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.cs.display")));
            ui.add_space(6.0);
            let list = self.d["themes"]["list"].as_array().cloned().unwrap_or_default();
            let main_id = Some(self.s_str("overlay.themePack")).filter(|s| !s.is_empty()).unwrap_or_else(|| "signature".into());
            let main_name = list.iter().find(|t| t.str_at("id") == main_id).map_or("Classic", |t| t.str_at("name")).to_owned();
            let mut opts = vec![(String::new(), tx!("d.cs.sameTheme", n = main_name))];
            opts.extend(list.iter().map(|t| (t.str_at("id").to_owned(), t.str_at("name").to_owned())));
            self.combo_row(ui, "caster.themePack", &tx!("h.cs.theme"), None, &opts);
            ui.label(small(tx!("h.cs.themeHelp")));
            // thème qui dessine lui-même l'overlay caster : son apparence se règle dans l'éditeur
            let cur = Some(self.s_str("caster.themePack")).filter(|s| !s.is_empty()).unwrap_or(main_id);
            let th = list.iter().find(|t| t.str_at("id") == cur).cloned().unwrap_or(Value::Null);
            if th["compose"]["caster"].is_object() || th["compose"].truthy_at("caster") {
                ui.add_space(6.0);
                let mut edit = false;
                w::notice(ui, p.violet, |ui| {
                    ui.label(RichText::new(tx!("h.cs.cmpNote")).size(13.0));
                    if th.truthy_at("editable") {
                        ui.add_space(6.0);
                        edit = w::primary_small(ui, &tx!("h.ctr.cmpEdit")).clicked();
                    }
                });
                if edit {
                    let url = self.editor_url(th.str_at("id"), "caster");
                    self.open_url(&url);
                }
            }
            ui.add_space(6.0);
            for (k, label) in [
                ("showSeries", "h.cs.showSeries"),
                ("showBoosts", "h.cs.showBoosts"),
                ("showTarget", "h.cs.showTarget"),
                ("showGoals", "h.cs.showGoals"),
                ("showFeed", "h.cs.showFeed"),
                ("showPostgame", "h.cs.showPost"),
            ] {
                self.sw(ui, &format!("caster.{k}"), &tx!(label), None);
            }
            self.seg_row(ui, "caster.speedUnit", &tx!("h.cs.unit"), None, &[("kmh", "km/h".to_owned()), ("mph", "mph".to_owned())]);
            ui.add_space(4.0);
            ui.label(small(tx!("h.cs.hideHelp")));
        });
    }

    fn caster_photos(&mut self, ui: &mut Ui, cs: &Value) {
        let p = pal();
        // joueurs de la partie en cours, puis photos déjà enregistrées
        let mut list: Vec<(String, bool, Option<i64>)> = Vec::new();
        for pl in cs["match"]["players"].as_array().into_iter().flatten() {
            list.push((pl.str_at("name").to_owned(), !pl["photo"].is_null(), pl["team"].as_i64()));
        }
        for ph in cs["photos"].as_array().into_iter().flatten() {
            let name = ph.str_at("name");
            if !list.iter().any(|(n, _, _)| n.to_lowercase() == name.to_lowercase()) {
                list.push((name.to_owned(), true, None));
            }
        }
        card(ui, |ui| {
            card_head(ui, &tx!("h.cs.photos"), |ui| {
                ui.label(small(tx!("h.cs.photosSub")));
            });
            if list.is_empty() {
                w::empty(ui, &tx!("d.cs.noPlayers"));
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                    for (name, has, team) in &list {
                        let color = match team {
                            Some(0) => p.blue,
                            Some(1) => p.orange,
                            _ => p.muted,
                        };
                        egui::Frame::new().fill(p.raised).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                            ui.set_width(150.0);
                            ui.vertical_centered(|ui| {
                                thumb(ui, color, *has, name, 48.0, 24);
                                ui.add(egui::Label::new(RichText::new(name).family(family(SEMI)).size(13.0)).truncate());
                                ui.horizontal(|ui| {
                                    let bw = if *has { 120.0 } else { 90.0 };
                                    ui.add_space(((ui.available_width() - bw) / 2.0).max(0.0));
                                    if w::button_small(ui, &tx!("d.cs.photo")).clicked() {
                                        self.drop_target = Some(DropTarget::Caster("photo".into(), name.clone()));
                                        self.toast(drop_hint("png, jpg, webp, gif, svg"));
                                    }
                                    if *has && w::icon_button(ui, "✕", &tx!("d.delete")).clicked() {
                                        let r = self.engine.with(|c| c.caster_image_remove("photo", name));
                                        self.report(&r);
                                    }
                                });
                            });
                        });
                    }
                });
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.caster.photo_name).hint_text(tx!("h.cs.photoName")).desired_width(240.0).char_limit(40).margin(vec2(8.0, 5.0)));
                if w::button_small(ui, &tx!("h.cs.photoAdd")).clicked() {
                    let name = self.caster.photo_name.trim().to_owned();
                    if !name.is_empty() {
                        self.drop_target = Some(DropTarget::Caster("photo".into(), name));
                        self.caster.photo_name.clear();
                        self.toast(drop_hint("png, jpg, webp, gif, svg"));
                    }
                }
            });
        });
    }

    fn caster_live(&mut self, ui: &mut Ui, cs: &Value) {
        let p = pal();
        let m = &cs["match"];
        card(ui, |ui| {
            card_head(ui, &tx!("h.cs.live"), |ui| {
                if m.bool_at("active") {
                    let mut s = format!("{} - {} · {}", m["teams"][0]["score"].as_i64().unwrap_or(0), m["teams"][1]["score"].as_i64().unwrap_or(0), clock(&m["time"], m.bool_at("overtime")));
                    if m.bool_at("replay") {
                        s.push_str(&format!(" · {}", tx!("c.replay")));
                    }
                    ui.label(muted(s));
                }
            });
            let players = m["players"].as_array().cloned().unwrap_or_default();
            if !m.bool_at("active") || players.is_empty() {
                w::empty(ui, &tx!("d.cs.noMatch"));
                return;
            }
            let target = m.str_at("target").to_owned();
            let cols = [tx!("c.score"), tx!("c.goals"), tx!("c.assists"), tx!("c.saves"), tx!("c.shots"), tx!("c.demos")];
            let stat_w = 46.0;
            let name_w = (ui.available_width() - 120.0 - stat_w * 6.0).max(90.0);
            ui.horizontal(|ui| {
                ui.add_space(name_w + 8.0);
                ui.add_sized(vec2(112.0, 16.0), egui::Label::new(small("Boost")));
                for c in &cols {
                    ui.add_sized(vec2(stat_w, 16.0), egui::Label::new(small(c)).truncate());
                }
            });
            for pl in &players {
                let color = if pl["team"].as_i64() == Some(0) { p.blue } else { p.orange };
                let tgt = pl.str_at("key") == target;
                let fill = if tgt { style::mix(p.panel, p.accent, 0.14) } else { Color32::TRANSPARENT };
                egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(4, 3)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(4.0, 18.0), Sense::hover());
                        ui.painter().rect_filled(r, 2, color);
                        w::fixed_label(ui, name_w, RichText::new(pl.str_at("name")).family(family(SEMI)).size(13.0));
                        // jauge de boost
                        let boost = pl["boost"].as_f64().unwrap_or(0.0).clamp(0.0, 100.0);
                        let (r, _) = ui.allocate_exact_size(vec2(76.0, 18.0), Sense::hover());
                        let bar = egui::Rect::from_min_size(r.left_center() - vec2(0.0, 3.0), vec2(r.width(), 6.0));
                        ui.painter().rect_filled(bar, 3, p.well);
                        ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, vec2(bar.width() * boost as f32 / 100.0, 6.0)), 3, color);
                        let bt = if pl.bool_at("demolished") { "DEMO".to_owned() } else { format!("{}", boost as i64) };
                        ui.add_sized(vec2(32.0, 18.0), egui::Label::new(RichText::new(bt).size(12.0).family(family(SEMI))));
                        for k in ["score", "goals", "assists", "saves", "shots", "demos"] {
                            ui.add_sized(vec2(stat_w, 18.0), egui::Label::new(RichText::new(pl[k].as_i64().unwrap_or(0).to_string()).size(12.5)));
                        }
                    });
                });
            }
        });
    }

    fn caster_deck(&mut self, ui: &mut Ui) {
        let key = urlencode(self.d["settings"].str_at("apiKey"));
        let urls: Vec<(String, String)> =
            [("d.cs.u.win0", "win-0"), ("d.cs.u.win1", "win-1"), ("d.cs.u.unwin0", "unwin-0"), ("d.cs.u.unwin1", "unwin-1"), ("d.cs.u.swap", "swap"), ("d.cs.u.reset", "reset")]
                .iter()
                .map(|(label, a)| (tx!(label), self.local_url(&format!("/api/caster/{a}?key={key}"))))
                .collect();
        card(ui, |ui| {
            ui.label(w::h3("Stream Deck"));
            ui.label(muted(tx!("h.cs.deck")));
            ui.add_space(6.0);
            let mut copy = None;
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
            if let Some(u) = copy {
                self.copy(&u);
            }
        });
    }
}

/// Vignette d'un logo ou d'une photo : pastille à la couleur de l'équipe, initiale, coche si une image existe
/// (l'image elle-même s'affiche dans l'overlay ; l'interface native ne décode pas d'images).
fn thumb(ui: &mut Ui, color: Color32, has: bool, name: &str, size: f32, radius: u8) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let fill = if has { style::mix(p.panel, color, 0.5) } else { p.well };
    ui.painter().rect_filled(rect, CornerRadius::same(radius), fill);
    ui.painter().rect_stroke(rect, CornerRadius::same(radius), egui::Stroke::new(1.5, color), egui::StrokeKind::Inside);
    let initial: String = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default();
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, initial, FontId::new(size * 0.4, family(DISPLAY_BOLD)), if has { p.text } else { p.muted });
    if has {
        let c = rect.right_bottom() - vec2(size * 0.16, size * 0.16);
        ui.painter().circle_filled(c, size * 0.15, p.win);
        w::check(ui.painter(), c, size * 0.07, p.on_win);
    }
}
