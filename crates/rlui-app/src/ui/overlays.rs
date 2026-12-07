//! Page Overlays : ce que les spectateurs voient (compteur, alertes, historique, récap), thèmes et galerie.
//! Les pages HTML des overlays restent servies au navigateur et à OBS ; ici on les règle, on copie leur lien,
//! on les ajoute à OBS en un clic et on ouvre l'aperçu ou l'éditeur dans le navigateur.

use super::style::{self, DISPLAY_BOLD, SEMI, family, pal};
use super::text::{self, n};
use super::widgets::{self as w, card, card_head, muted, small};
use super::{App, DropTarget, Page, page_head};
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use rlui_core::util::JsonExt;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Counter,
    Alerts,
    More,
    Themes,
    Market,
}

#[derive(Default)]
pub struct State {
    pub tab: Tab,
    /// « Premiers pas » masqués (le temps de la session de l'application).
    pub steps_hidden: bool,
    /// Tests d'alerte : déclencher aussi les actions OBS.
    test_obs: bool,
    /// Nouveau thème : (nom, point de départ) quand la fenêtre est ouverte.
    new_theme: Option<(String, String)>,
    /// Galerie : catalogue chargé, en cours de chargement, recherche.
    market: Option<Value>,
    market_busy: bool,
    pub(super) market_query: String,
}

pub const TYPES: [&str; 6] = ["win", "loss", "overtime", "ot_win", "ot_loss", "streak"];

/// Overlays : identifiant, largeur, hauteur.
const OVERLAYS: [(&str, u32, u32); 4] = [("counter", 1000, 220), ("alerts", 1920, 1080), ("history", 700, 90), ("summary", 1920, 1080)];

impl App {
    pub(super) fn overlays(&mut self, ui: &mut Ui) {
        page_head(ui, &tx!("h.ov.title"), &tx!("h.ov.sub"), |_| {});
        let mut tab = self.ov.tab;
        w::tabs(
            ui,
            &mut tab,
            &[
                (Tab::Counter, tx!("h.ov.tabCounter")),
                (Tab::Alerts, tx!("h.ov.tabAlerts")),
                (Tab::More, tx!("h.ov.tabMore")),
                (Tab::Themes, tx!("h.th.title")),
                (Tab::Market, tx!("h.mk.tab")),
            ],
        );
        self.ov.tab = tab;
        ui.add_space(8.0);
        match tab {
            Tab::Counter => self.ov_counter(ui),
            Tab::Alerts => self.ov_alerts(ui),
            Tab::More => {
                super::home::two_cols(self, ui, 0.5, |app, ui| app.ov_card(ui, "history"), |app, ui| app.ov_card(ui, "summary"));
            }
            Tab::Themes => self.ov_themes(ui),
            Tab::Market => self.ov_market(ui),
        }
        self.new_theme_window(ui.ctx());
    }

    /// Thème actif des overlays (entrée de la liste des thèmes).
    fn active_theme(&self) -> Value {
        let cur = self.s_str("overlay.themePack");
        let cur = if cur.is_empty() { "signature".to_owned() } else { cur };
        self.d["themes"]["list"].as_array().and_then(|l| l.iter().find(|t| t.str_at("id") == cur).cloned()).unwrap_or(Value::Null)
    }

    pub(super) fn editor_url(&self, id: &str, overlay: &str) -> String {
        let mut url = self.local_url(&format!("/editor?theme={}", urlencode(id)));
        if !overlay.is_empty() {
            url.push_str(&format!("&overlay={overlay}"));
        }
        url
    }

    // ------------------------------------------------------------ carte d'un overlay

    pub(super) fn ov_card(&mut self, ui: &mut Ui, id: &str) {
        let p = pal();
        let Some(&(_, mut wd, mut ht)) = OVERLAYS.iter().find(|o| o.0 == id) else { return };
        let mut size = format!("{wd} × {ht}");
        let mut desc = tx!(&format!("o.{id}Desc"));
        if id == "counter" {
            match self.s_str("overlay.layout").as_str() {
                "vertical" => {
                    (wd, ht) = (340, 720);
                    size = "340 × 720".into();
                    desc = tx!("o.counterV");
                }
                "boost" => {
                    (wd, ht) = (1920, 1080);
                    size = tx!("o.fullscreen");
                    desc = tx!("o.counterB");
                }
                _ => {}
            }
        }
        let _ = (wd, ht);
        let live = self.d["status"]["overlays"][id].as_u64().unwrap_or(0);
        let url = self.overlay_url(id);
        let obs = self.d["status"]["obs"].clone();
        let connected = obs.str_at("state") == "connected";
        let mut add = false;
        let mut connect = false;
        let mut copy = false;
        let mut open = false;
        card(ui, |ui| {
            self.preview_stage(ui, id);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(tx!(&format!("o.{id}"))).family(family(DISPLAY_BOLD)).size(14.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(small(size)));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(muted(&desc));
                if live > 0 {
                    w::pill(ui, &text::tn("o.sources", live as f64), p.win);
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if connected {
                    add = w::primary_small(ui, &tx!("d.obsAdd", s = Some(obs.str_at("name")).filter(|s| !s.is_empty()).unwrap_or("OBS"))).clicked();
                } else {
                    connect = w::link(ui, &tx!("d.obsConnect")).clicked();
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let mut u = url.clone();
                ui.add(egui::TextEdit::singleline(&mut u).desired_width(ui.available_width() - 150.0).margin(vec2(8.0, 5.0)).text_color(p.muted));
                copy = w::button_small(ui, &tx!("d.copy")).clicked();
                open = w::button_small(ui, &tx!("d.open")).on_hover_text(n("browser")).clicked();
            });
        });
        if add {
            let engine = self.engine.clone();
            let id = id.to_owned();
            self.spawn(async move { engine.obs_add_overlay(&id).await }, |app, r| {
                if r.truthy_at("ok") {
                    let k = if r.truthy_at("created") { "d.obsAdded" } else { "d.obsUpdated" };
                    app.toast(tx!(k, c = r.str_at("scene"), s = r.str_at("software")));
                } else {
                    let e = r.str_at("error");
                    app.toast_err(if e.is_empty() { tx!("d.failed") } else { text::plain(e) });
                }
            });
        }
        if connect {
            self.stream.tab = super::stream::Tab::Obs;
            self.go(Page::Stream);
        }
        if copy {
            self.copy(&url);
        }
        if open {
            self.open_url(&url);
        }
    }

    /// Aperçu natif simplifié sur fond de jeu (le rendu exact est celui du navigateur / d'OBS).
    fn preview_stage(&mut self, ui: &mut Ui, id: &str) {
        let p = pal();
        let h = if id == "counter" { 120.0 } else { 96.0 };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(10), p.stage);
        // quadrillage discret, comme une capture de jeu
        let grid = Color32::from_rgba_premultiplied(255, 255, 255, 6);
        let mut x = rect.left() + 24.0;
        while x < rect.right() {
            painter.vline(x, rect.y_range(), Stroke::new(1.0, grid));
            x += 24.0;
        }
        let s = &self.p["session"];
        let th = self.active_theme();
        let col = |k: &str, def: &str| {
            let from_theme = self.s_bool("overlay.themeColors").then(|| th["colors"][k].as_str().and_then(style::parse_hex)).flatten();
            from_theme.or_else(|| style::parse_hex(&self.s_str(&format!("overlay.{k}Color")))).or_else(|| style::parse_hex(def)).unwrap_or(Color32::WHITE)
        };
        let (cw, cl, co) = (col("win", "#2ef2a0"), col("loss", "#ff4d6d"), col("ot", "#ffb020"));
        let white = Color32::from_rgb(240, 244, 245);
        let dim = Color32::from_rgb(150, 162, 166);
        let font = |sz: f32| egui::FontId::new(sz, family(DISPLAY_BOLD));
        match id {
            "counter" => {
                let lw = self.label(true);
                let ll = self.label(false);
                let wins = s["wins"].as_i64().unwrap_or(0);
                let losses = s["losses"].as_i64().unwrap_or(0);
                let mut parts: Vec<(String, Color32)> = vec![(format!("{wins} {lw}"), cw), (format!("{losses} {ll}"), cl)];
                if self.s_bool("overlay.showWinrate") && s["played"].as_f64().unwrap_or(0.0) > 0.0 {
                    parts.push((format!("{}%", rlui_core::util::js_num_str(s["winRate"].as_f64().unwrap_or(0.0))), white));
                }
                if self.s_bool("overlay.showStreak") {
                    let st = s["streak"].as_i64().unwrap_or(0);
                    if st != 0 {
                        parts.push((format!("{}{st}", if st > 0 { "+" } else { "" }), if st > 0 { cw } else { cl }));
                    }
                }
                if self.s_bool("overlay.showOt") {
                    parts.push((format!("OT {}-{}", s["otWins"].as_i64().unwrap_or(0), s["otLosses"].as_i64().unwrap_or(0)), co));
                }
                if self.s_bool("overlay.showMmr") && let Some(d) = s["mmr"]["primary"]["delta"].as_f64() {
                    let d = d.round() as i64;
                    parts.push((format!("{}{d} MMR", if d > 0 { "+" } else { "" }), dim));
                }
                let layout = self.s_str("overlay.layout");
                let scale = (self.s_f64("overlay.scale", 1.0) as f32).clamp(0.5, 2.0);
                let sz = 17.0 * scale.min(1.3);
                let galleys: Vec<_> = parts.iter().map(|(t, c)| painter.layout_no_wrap(t.clone(), font(sz), *c)).collect();
                let plate = Color32::from_rgba_premultiplied(10, 14, 17, 225);
                if layout == "vertical" {
                    let total_h: f32 = galleys.iter().map(|g| g.size().y + 2.0).sum::<f32>().min(h - 12.0);
                    let wmax = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 24.0;
                    let r = Rect::from_center_size(rect.center(), vec2(wmax, total_h + 12.0));
                    painter.rect_filled(r, CornerRadius::same(8), plate);
                    let mut y = r.top() + 6.0;
                    for g in galleys {
                        let gh = g.size().y;
                        if y + gh > r.bottom() {
                            break;
                        }
                        painter.galley(pos2(r.center().x - g.size().x / 2.0, y), g, white);
                        y += gh + 2.0;
                    }
                } else {
                    let total_w: f32 = galleys.iter().map(|g| g.size().x).sum::<f32>() + 22.0 * (galleys.len().saturating_sub(1)) as f32;
                    let gh = galleys.first().map_or(20.0, |g| g.size().y);
                    let center = if layout == "boost" { pos2(rect.right() - total_w / 2.0 - 110.0, rect.bottom() - 30.0) } else { rect.center() };
                    let r = Rect::from_center_size(center, vec2(total_w + 32.0, gh + 18.0));
                    painter.rect_filled(r, CornerRadius::same(10), plate);
                    let mut x = r.left() + 16.0;
                    for g in galleys {
                        let gw = g.size().x;
                        painter.galley(pos2(x, r.center().y - gh / 2.0), g, white);
                        x += gw + 22.0;
                    }
                    if layout == "boost" {
                        // jauge de boost du jeu, à droite
                        let c = pos2(rect.right() - 52.0, rect.bottom() - 40.0);
                        painter.circle_stroke(c, 30.0, Stroke::new(6.0, Color32::from_rgba_premultiplied(60, 70, 74, 255)));
                        painter.text(c, egui::Align2::CENTER_CENTER, "100", font(15.0), white);
                    }
                }
            }
            "alerts" => {
                let r = Rect::from_center_size(rect.center(), vec2(260.0, 52.0));
                painter.rect_filled(r, CornerRadius::same(10), Color32::from_rgba_premultiplied(10, 14, 17, 230));
                painter.rect_filled(Rect::from_min_size(r.min, vec2(5.0, r.height())), CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, cw);
                painter.text(r.center(), egui::Align2::CENTER_CENTER, tx!("alert.win"), font(19.0), cw);
            }
            "history" => {
                let list = self.d["sessionMatches"].as_array().cloned().unwrap_or_default();
                let n = list.len().min(10);
                let size = 30.0;
                let total = n as f32 * (size + 6.0) - 6.0;
                let mut x = rect.center().x - total / 2.0;
                for m in list.iter().take(n).rev() {
                    let win = m.str_at("result") == "W";
                    let r = Rect::from_min_size(pos2(x, rect.center().y - size / 2.0), vec2(size, size));
                    painter.rect_filled(r, CornerRadius::same(6), if win { cw } else { cl });
                    painter.text(r.center(), egui::Align2::CENTER_CENTER, self.label(win), font(13.0), Color32::from_rgb(10, 14, 17));
                    x += size + 6.0;
                }
                if n == 0 {
                    painter.text(rect.center(), egui::Align2::CENTER_CENTER, tx!("d.noMatchYet"), egui::FontId::proportional(13.0), dim);
                }
            }
            _ => {
                let r = Rect::from_center_size(rect.center(), vec2(300.0, 70.0));
                painter.rect_filled(r, CornerRadius::same(10), Color32::from_rgba_premultiplied(10, 14, 17, 230));
                let wins = s["wins"].as_i64().unwrap_or(0);
                let losses = s["losses"].as_i64().unwrap_or(0);
                painter.text(r.center() - vec2(0.0, 12.0), egui::Align2::CENTER_CENTER, tx!("h.sess.title").to_uppercase(), egui::FontId::new(11.0, family(SEMI)), dim);
                painter.text(r.center() + vec2(-40.0, 12.0), egui::Align2::CENTER_CENTER, format!("{wins} {}", self.label(true)), font(20.0), cw);
                painter.text(r.center() + vec2(40.0, 12.0), egui::Align2::CENTER_CENTER, format!("{losses} {}", self.label(false)), font(20.0), cl);
            }
        }
        if resp.on_hover_text(n("browser")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            let url = self.overlay_url(id);
            self.open_url(&url);
        }
    }

    /// Lettre V / D (personnalisée dans les options du compteur).
    pub(super) fn label(&self, win: bool) -> String {
        let custom = self.s_str(if win { "overlay.labelWin" } else { "overlay.labelLoss" });
        if custom.is_empty() { tx!(if win { "lbl.w" } else { "lbl.l" }) } else { custom }
    }

    // ------------------------------------------------------------ compteur

    fn ov_counter(&mut self, ui: &mut Ui) {
        super::home::two_cols(
            self,
            ui,
            0.52,
            |app, ui| {
                app.ov_card(ui, "counter");
                if app.s_str("overlay.layout") == "boost" {
                    ui.add_space(16.0);
                    app.boost_card(ui);
                }
            },
            |app, ui| app.counter_options(ui),
        );
    }

    fn boost_card(&mut self, ui: &mut Ui) {
        let mut reset = false;
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.ctr.boostTitle")));
            ui.label(small(tx!("h.ctr.boostHelp")));
            ui.add_space(4.0);
            self.sw(ui, "overlay.boostGuide", &tx!("h.ctr.guide"), None);
            self.sw(ui, "overlay.boostTeamColor", &tx!("h.ctr.team"), None);
            self.slider_row(ui, "overlay.boostScale", &tx!("h.ctr.hud"), None, 0.6..=1.6, 0.01, |v| format!("{:.0} %", v * 100.0));
            self.slider_row(ui, "overlay.boostX", &tx!("h.ctr.x"), None, -400.0..=400.0, 1.0, |v| format!("{v:.0}"));
            self.slider_row(ui, "overlay.boostY", &tx!("h.ctr.y"), None, -400.0..=400.0, 1.0, |v| format!("{v:.0}"));
            ui.add_space(4.0);
            reset = w::ghost(ui, &tx!("h.ctr.reset")).clicked();
        });
        if reset {
            self.set("overlay.boostScale", Value::from(1));
            self.set("overlay.boostX", Value::from(0));
            self.set("overlay.boostY", Value::from(0));
            self.toast(tx!("d.calReset"));
        }
    }

    fn counter_options(&mut self, ui: &mut Ui) {
        let th = self.active_theme();
        let layout = self.s_str("overlay.layout");
        let comp = th["compose"].is_object() && (if layout == "boost" { th["compose"]["boost"].is_object() } else { th["compose"]["counter"].is_object() });
        let mut edit = false;
        let mut change = false;
        card(ui, |ui| {
            let mut opts = vec![("horizontal", if th["compose"].is_object() { tx!("d.cmpLayout") } else { tx!("h.ctr.sh") })];
            if !comp && !(th["compose"].is_object() && layout == "boost") {
                opts.push(("vertical", tx!("h.ctr.sv")));
            }
            opts.push(("boost", "Boost".to_owned()));
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("h.ctr.layout")));
                w::help_dot(ui, &tx!("h.tip.layout"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(v) = w::seg(ui, &layout, &opts) {
                        self.set("overlay.layout", Value::String(v));
                    }
                });
            });
            if comp {
                ui.add_space(6.0);
                ui.label(muted(tx!("h.ctr.cmpNote")));
                if th.truthy_at("editable") {
                    edit = w::primary_small(ui, &tx!("h.ctr.cmpEdit")).clicked();
                }
                return;
            }
            w::sub_head(ui, &tx!("h.ctr.shown"));
            for (path, label, tip) in [
                ("overlay.showWinrate", "h.ctr.showWr", "h.tip.wr"),
                ("overlay.showStreak", "h.ctr.showStreak", "h.tip.streak"),
                ("overlay.showOt", "h.ctr.showOt", "h.tip.ot"),
                ("overlay.showMmr", "h.ctr.showMmr", "h.tip.mmr"),
            ] {
                self.sw(ui, path, &tx!(label), Some(&tx!(tip)));
            }
            ui.add_space(6.0);
            egui::CollapsingHeader::new(RichText::new(tx!("h.ctr.more")).family(family(SEMI)).color(pal().violet)).id_salt("ctr-more").show(ui, |ui| {
                self.sw(ui, "overlay.showOtBadge", &tx!("h.ctr.showOtBadge"), None);
                self.sw(ui, "overlay.showPlaylist", &tx!("h.ctr.showPl"), None);
                self.combo_row(
                    ui,
                    "overlay.mmrMode",
                    &tx!("h.ctr.mmrMode"),
                    None,
                    &[("session".into(), tx!("h.ctr.mmrSession")), ("value".into(), tx!("h.ctr.mmrValue")), ("both".into(), tx!("h.ctr.mmrBoth"))],
                );
                self.combo_row(
                    ui,
                    "overlay.theme",
                    &tx!("h.ctr.style"),
                    None,
                    &[("arena".into(), tx!("h.ctr.arena")), ("broadcast".into(), tx!("h.ctr.broadcast")), ("minimal".into(), tx!("h.ctr.minimal"))],
                );
                w::setting_row(ui, &format!("{} / {}", tx!("h.ctr.lw"), tx!("h.ctr.ll")), None, 130.0, |ui| {
                    self.short_input(ui, "overlay.labelLoss", &tx!("lbl.l"));
                    self.short_input(ui, "overlay.labelWin", &tx!("lbl.w"));
                });
                self.slider_row(ui, "overlay.scale", &tx!("h.size"), None, 0.5..=2.0, 0.05, |v| format!("{:.0} %", v * 100.0));
                self.sw(ui, "overlay.themeColors", &tx!("h.th.colors"), None);
                w::setting_row(ui, &format!("{} · {} · Overtime", tx!("h.win"), tx!("h.loss")), None, 140.0, |ui| {
                    self.color_input(ui, "overlay.otColor");
                    self.color_input(ui, "overlay.lossColor");
                    self.color_input(ui, "overlay.winColor");
                });
            });
        });
        ui.add_space(16.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(small(tx!("h.ctr.themeNow")));
                    let name = th.str_at("name");
                    ui.label(RichText::new(if name.is_empty() { self.s_str("overlay.themePack") } else { name.to_owned() }).family(family(DISPLAY_BOLD)).size(13.5));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| change = w::button_small(ui, &tx!("h.ctr.themeChange")).clicked());
            });
        });
        if edit {
            let id = th.str_at("id").to_owned();
            let url = self.editor_url(&id, if layout == "boost" { "boost" } else { "" });
            self.open_url(&url);
        }
        if change {
            self.ov.tab = Tab::Themes;
        }
    }

    /// Petit champ (lettre V / D, 3 caractères au plus).
    fn short_input(&mut self, ui: &mut Ui, path: &str, hint: &str) {
        let mut buf = self.bufs.get(path).cloned().unwrap_or_else(|| self.s_str(path));
        let resp = ui.add(egui::TextEdit::singleline(&mut buf).char_limit(3).hint_text(hint).desired_width(44.0).margin(vec2(8.0, 5.0)));
        if resp.lost_focus() {
            if buf != self.s_str(path) {
                self.set(path, Value::String(buf.trim().to_owned()));
            }
            self.bufs.remove(path);
        } else if resp.has_focus() {
            self.bufs.insert(path.to_owned(), buf);
        }
    }

    // ------------------------------------------------------------ alertes

    fn ov_alerts(&mut self, ui: &mut Ui) {
        let th = self.active_theme();
        let alert_comp = th["compose"]["alerts"].is_object();
        super::home::two_cols(
            self,
            ui,
            0.52,
            |app, ui| {
                app.ov_card(ui, "alerts");
                ui.add_space(16.0);
                card(ui, |ui| {
                    card_head(ui, &tx!("h.test.title"), |ui| {
                        ui.label(small(tx!("h.test.sub")));
                    });
                    ui.horizontal_wrapped(|ui| {
                        for ty in TYPES {
                            if alert_button(ui, ty).clicked() {
                                app.test_alert(ty, app.ov.test_obs);
                            }
                        }
                    });
                    ui.add_space(4.0);
                    let mut obs = app.ov.test_obs;
                    if w::setting_row(ui, &tx!("h.test.obs"), None, 44.0, |ui| w::switch(ui, &mut obs).changed()) {
                        app.ov.test_obs = obs;
                    }
                });
            },
            |app, ui| {
                let mut edit = false;
                if alert_comp {
                    w::notice(ui, pal().violet, |ui| {
                        ui.label(tx!("h.al.cmpNote"));
                        if th.truthy_at("editable") {
                            edit = w::primary_small(ui, &tx!("h.ctr.cmpEdit")).clicked();
                        }
                    });
                    ui.add_space(16.0);
                }
                card(ui, |ui| {
                    ui.label(w::h3(tx!("h.al.title")));
                    app.sw(ui, "alerts.sound", &tx!("h.al.sound"), None);
                    app.slider_row(ui, "alerts.volume", "Volume", None, 0.0..=1.0, 0.05, |v| format!("{:.0} %", v * 100.0));
                    if !alert_comp {
                        app.combo_row(
                            ui,
                            "alerts.position",
                            "Position",
                            None,
                            &[("center".into(), tx!("h.al.center")), ("top".into(), tx!("h.al.top")), ("bottom".into(), tx!("h.al.bottom"))],
                        );
                        app.slider_row(ui, "alerts.scale", &tx!("h.size"), None, 0.4..=1.6, 0.05, |v| format!("{:.0} %", v * 100.0));
                    }
                    app.milestones_row(ui);
                    app.sw(ui, "alerts.alertOnAbandon", &tx!("h.al.abandon"), None);
                    app.sw(ui, "mmr.showInAlerts", &tx!("h.al.mmr"), None);
                });
                if edit {
                    let id = th.str_at("id").to_owned();
                    let url = app.editor_url(&id, "alerts");
                    app.open_url(&url);
                }
            },
        );
        ui.add_space(16.0);
        self.alert_table(ui);
    }

    fn test_alert(&mut self, ty: &str, obs: bool) {
        let mut params = serde_json::Map::new();
        params.insert("type".into(), Value::String(ty.to_owned()));
        params.insert("obs".into(), Value::Bool(obs));
        let r = self.act_with("test", params);
        if r.truthy_at("disabled") {
            self.toast_err(tx!("d.disabledAlert"));
        }
    }

    /// Paliers de l'alerte « série » (`3, 5, 10`).
    fn milestones_row(&mut self, ui: &mut Ui) {
        let path = "alerts.streakMilestones";
        let cur: Vec<String> = self.s(path).as_array().map(|a| a.iter().map(rlui_core::util::js_string).collect()).unwrap_or_default();
        let shown = cur.join(", ");
        let mut buf = self.bufs.get(path).cloned().unwrap_or_else(|| shown.clone());
        let resp = w::setting_row(ui, &tx!("h.al.milestones"), None, 170.0, |ui| {
            ui.add(egui::TextEdit::singleline(&mut buf).hint_text("3, 5, 10").desired_width(160.0).margin(vec2(8.0, 5.0)))
        });
        if resp.lost_focus() {
            let list: Vec<Value> = buf
                .split([',', ';', ' '])
                .filter_map(|s| s.trim().parse::<f64>().ok())
                .filter(|n| *n > 0.0)
                .map(rlui_core::util::num_value)
                .collect();
            if buf != shown {
                self.set(path, Value::Array(list));
            }
            self.bufs.remove(path);
        } else if resp.has_focus() {
            self.bufs.insert(path.to_owned(), buf);
        }
    }

    fn alert_table(&mut self, ui: &mut Ui) {
        let p = pal();
        let custom = self.s("alerts.customSounds").clone();
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.al.table")));
            ui.label(small(tx!("h.al.tableHelp")));
            ui.add_space(6.0);
            for ty in TYPES {
                w::row_line(ui);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let mut on = self.s_bool(&format!("alerts.enabled.{ty}"));
                    if w::switch(ui, &mut on).on_hover_text(tx!("d.enable")).changed() {
                        self.set(&format!("alerts.enabled.{ty}"), Value::Bool(on));
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(118.0, 20.0), Sense::hover());
                    ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, tx!(&format!("type.{ty}")), egui::FontId::new(13.0, family(SEMI)), p.text);
                    let def = tx!(&format!("alert.{ty}"));
                    let tw = (ui.available_width() - 330.0).max(140.0);
                    self.text_input(ui, &format!("alerts.texts.{ty}"), &def, tw, false).on_hover_text(tx!("d.defaultText", t = def));
                    self.int_input(ui, &format!("alerts.duration.{ty}"), 1.5, 20.0, 42.0);
                    ui.label(small("s"));
                    let file = custom[ty].as_str().unwrap_or("").to_owned();
                    let lbl = if file.is_empty() { tx!("d.builtinSound") } else { tx!("d.customSound", f = file) };
                    ui.add_sized(vec2(96.0, 20.0), egui::Label::new(small(lbl)).truncate());
                    if w::button_small(ui, &tx!("d.sound")).on_hover_text(tx!("d.pickSound")).clicked() {
                        self.drop_target = Some(DropTarget::Sound(ty.to_owned()));
                        self.toast(drop_hint("mp3, wav, ogg"));
                    }
                    if !file.is_empty() && w::button_small(ui, "✕").on_hover_text(tx!("d.revertSound")).clicked() {
                        let r = self.engine.with(|c| c.delete_sound(ty));
                        if r.truthy_at("ok") {
                            self.toast(tx!("d.soundReverted"));
                        }
                    }
                    if w::button_small(ui, "▶").on_hover_text(tx!("d.test")).clicked() {
                        self.test_alert(ty, false);
                    }
                });
                ui.add_space(4.0);
            }
        });
    }

    // ------------------------------------------------------------ thèmes

    fn ov_themes(&mut self, ui: &mut Ui) {
        let list = self.d["themes"]["list"].as_array().cloned().unwrap_or_default();
        let cur = self.s_str("overlay.themePack");
        let cur = if cur.is_empty() { "signature".to_owned() } else { cur };
        let mut folder = false;
        let mut install = false;
        let mut create = false;
        let mut act: Option<(String, &'static str)> = None;
        card(ui, |ui| {
            card_head(ui, &tx!("h.th.title"), |ui| {
                create = w::primary_small(ui, &tx!("h.th.create")).clicked();
                install = w::button_small(ui, &tx!("h.th.install")).clicked();
                folder = w::ghost(ui, &tx!("h.th.folder")).clicked();
            });
            ui.label(muted(tx!("h.th.intro")));
            ui.add_space(10.0);
            let cols = if ui.available_width() > 900.0 { 3 } else { 2 };
            let gap = 12.0;
            let cw = (ui.available_width() - gap * (cols - 1) as f32) / cols as f32;
            for row in list.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for t in row {
                        ui.allocate_ui_with_layout(vec2(cw, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(cw);
                            if let Some(a) = theme_tile(ui, t, t.str_at("id") == cur) {
                                act = Some((t.str_at("id").to_owned(), a));
                            }
                        });
                    }
                });
                ui.add_space(gap);
            }
        });
        if folder {
            self.engine.open(&Value::String("themes".into()), &Value::Null);
        }
        if install {
            self.drop_target = Some(DropTarget::ThemeZip);
            self.toast(drop_hint(".zip"));
        }
        if create {
            self.ov.new_theme = Some((String::new(), "signature".into()));
        }
        if let Some((id, a)) = act {
            self.theme_action(&id, a, &list);
        }
    }

    fn theme_action(&mut self, id: &str, act: &str, list: &[Value]) {
        let name = list.iter().find(|t| t.str_at("id") == id).map(|t| t.str_at("name").to_owned()).unwrap_or_default();
        match act {
            "use" => {
                self.set("overlay.themePack", Value::String(id.to_owned()));
                self.toast(tx!("d.themeApplied", n = name));
            }
            "edit" => {
                let url = self.editor_url(id, "");
                self.open_url(&url);
            }
            "custom" | "copy" => {
                let copy_name = tx!("d.customCopyName", n = name);
                let open = act == "custom";
                let r = self.engine.with(|c| c.duplicate_theme(id, Some(&copy_name), open));
                if r.truthy_at("ok") {
                    if act == "copy" {
                        let url = self.editor_url(r.str_at("id"), "");
                        self.open_url(&url);
                    } else {
                        self.toast(tx!("d.copyCreated"));
                    }
                } else {
                    self.report(&r);
                }
            }
            "folder" => {
                self.engine.open(&Value::String(format!("theme:{id}")), &Value::Null);
            }
            "export" => {
                // le navigateur télécharge le zip (il propose où l'enregistrer)
                let key = self.s_str("apiKey");
                let url = self.local_url(&format!("/api/themes/{}/export?key={}", urlencode(id), urlencode(&key)));
                self.open_url(&url);
            }
            "del" => {
                let id = id.to_owned();
                self.ask(tx!("d.deleteThemeQ", n = name), String::new(), tx!("d.delete"), true, move |app| {
                    if app.engine.remove_theme(&id) { app.toast(tx!("d.themeDeleted")) } else { app.toast_err(tx!("d.failed")) }
                });
            }
            _ => {}
        }
    }

    /// Fenêtre « Créer un thème » : un nom, un point de départ, puis l'éditeur dans le navigateur.
    fn new_theme_window(&mut self, ctx: &egui::Context) {
        let Some((mut name, mut starter)) = self.ov.new_theme.clone() else { return };
        let mut close = false;
        let mut go = false;
        let modal = egui::Modal::new(egui::Id::unique("rlui-new-theme")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(w::h3(tx!("h.th.create")));
            ui.add_space(6.0);
            ui.add(egui::TextEdit::singleline(&mut name).hint_text(tx!("cmp.newName")).desired_width(f32::INFINITY).margin(vec2(8.0, 6.0)));
            ui.add_space(8.0);
            for st in ["signature", "bar", "vertical", "blank"] {
                let sel = starter == st;
                let p = pal();
                egui::Frame::new()
                    .fill(if sel { p.accent_soft } else { p.raised })
                    .stroke(Stroke::new(1.0, if sel { p.accent } else { p.line }))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let r = ui.vertical(|ui| {
                            ui.label(RichText::new(tx!(&format!("d.starter.{st}"))).family(family(SEMI)));
                            ui.label(small(tx!(&format!("d.starter.{st}Text"))));
                        });
                        if ui.interact(r.response.rect, ui.scope_id().with(("starter", st)), Sense::click()).clicked() {
                            starter = st.to_owned();
                        }
                    });
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                go = w::primary(ui, &tx!("h.th.create")).clicked();
                close = w::ghost(ui, n("cancel")).clicked();
            });
        });
        if modal.should_close() {
            close = true;
        }
        if go {
            let nm = if name.trim().is_empty() { tx!("cmp.newName") } else { name.trim().to_owned() };
            let r = self.engine.with(|c| c.create_theme(&nm, &starter));
            if r.truthy_at("ok") {
                let url = self.editor_url(r.str_at("id"), "");
                self.open_url(&url);
                close = true;
            } else {
                self.report(&r);
            }
        }
        self.ov.new_theme = if close { None } else { Some((name, starter)) };
    }

    // ------------------------------------------------------------ galerie

    fn ov_market(&mut self, ui: &mut Ui) {
        if self.ov.market.is_none() && !self.ov.market_busy {
            self.load_market(false);
        }
        let mut refresh = false;
        let mut install: Option<String> = None;
        let mut site = None;
        card(ui, |ui| {
            card_head(ui, &tx!("h.mk.title"), |ui| {
                refresh = w::ghost(ui, &tx!("h.mk.refresh")).clicked();
                if let Some(s) = self.ov.market.as_ref().and_then(|m| m["site"].as_str()).filter(|s| !s.is_empty())
                    && w::ghost(ui, &tx!("h.mk.site")).clicked()
                {
                    site = Some(s.to_owned());
                }
            });
            ui.label(muted(tx!("h.mk.intro")));
            ui.add_space(8.0);
            ui.add(egui::TextEdit::singleline(&mut self.ov.market_query).hint_text(tx!("h.mk.searchPh")).desired_width(320.0).margin(vec2(8.0, 6.0)));
            ui.add_space(8.0);
            let Some(m) = self.ov.market.clone() else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(muted(n("loading")));
                });
                return;
            };
            if !m.truthy_at("ok") && m["themes"].as_array().is_none_or(|t| t.is_empty()) {
                w::notice(ui, pal().ot, |ui| ui.label(text::plain(m.str_at("error"))));
                return;
            }
            let q = self.ov.market_query.to_lowercase();
            let themes: Vec<Value> = m["themes"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|t| q.is_empty() || t.str_at("name").to_lowercase().contains(&q) || t.str_at("author").to_lowercase().contains(&q))
                .collect();
            if themes.is_empty() {
                w::empty(ui, &tx!("d.mk.empty"));
            }
            for t in &themes {
                w::row_line(ui);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    swatches(ui, &t["colors"]);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(t.str_at("name")).family(family(SEMI)));
                        let mut meta = Vec::new();
                        if !t.str_at("author").is_empty() {
                            meta.push(tx!("d.byAuthor", a = t.str_at("author")));
                        }
                        meta.push(format!("v{}", t.str_at("version")));
                        ui.label(small(meta.join(" · ")));
                        if !t.str_at("description").is_empty() {
                            ui.label(small(t.str_at("description")));
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let installed = !t["installed"].is_null();
                        if !t.truthy_at("compatible") {
                            ui.label(small(tx!("d.mk.needs", v = t.str_at("minApp"))));
                        } else if installed && !t.truthy_at("update") {
                            w::pill(ui, &tx!("d.mk.installedBadge"), pal().win);
                        } else if w::primary_small(ui, &tx!(if t.truthy_at("update") { "d.mk.update" } else { "d.mk.install" })).clicked() {
                            install = Some(t.str_at("id").to_owned());
                        }
                    });
                });
                ui.add_space(4.0);
            }
        });
        if refresh {
            self.load_market(true);
        }
        if let Some(s) = site {
            self.open_url(&s);
        }
        if let Some(id) = install {
            let engine = self.engine.clone();
            self.spawn(async move { engine.market_install(&id, true).await }, |app, r| {
                if r.truthy_at("ok") {
                    app.toast(tx!("d.mk.installedUsed", n = r.str_at("name")));
                    app.load_market(false);
                } else {
                    app.report(&r);
                }
            });
        }
    }

    fn load_market(&mut self, force: bool) {
        self.ov.market_busy = true;
        let engine = self.engine.clone();
        self.spawn(async move { engine.market_view(force).await }, |app, v| {
            app.ov.market = Some(v);
            app.ov.market_busy = false;
        });
    }
}

/// Bouton de test d'une alerte, à la couleur de son type.
fn alert_button(ui: &mut Ui, ty: &str) -> egui::Response {
    let p = pal();
    let c = match ty {
        "win" | "ot_win" => p.win,
        "loss" | "ot_loss" => p.loss,
        "overtime" => p.ot,
        _ => p.violet,
    };
    let b = egui::Button::new(RichText::new(tx!(&format!("type.{ty}"))).size(12.5).family(family(SEMI)).color(c))
        .fill(style::mix(p.panel, c, if style::is_dark() { 0.12 } else { 0.08 }))
        .stroke(Stroke::new(1.0, style::mix(p.line, c, 0.5)))
        .corner_radius(CornerRadius::same(8));
    ui.add(b)
}

/// Pastilles des couleurs d'un thème.
fn swatches(ui: &mut Ui, colors: &Value) {
    let (rect, _) = ui.allocate_exact_size(vec2(54.0, 18.0), Sense::hover());
    for (i, (k, def)) in [("win", "#2ef2a0"), ("loss", "#ff4d6d"), ("ot", "#ffb020")].iter().enumerate() {
        let c = colors[*k].as_str().and_then(style::parse_hex).or_else(|| style::parse_hex(def)).unwrap_or(Color32::GRAY);
        ui.painter().circle_filled(pos2(rect.left() + 9.0 + i as f32 * 18.0, rect.center().y), 7.0, c);
    }
}

/// Une vignette de thème ; rend l'action cliquée.
fn theme_tile(ui: &mut Ui, t: &Value, on: bool) -> Option<&'static str> {
    let p = pal();
    let mut act = None;
    egui::Frame::new()
        .fill(if on { p.accent_soft } else { p.raised })
        .stroke(Stroke::new(1.0, if on { p.accent } else { p.line }))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                swatches(ui, &t["colors"]);
                if on {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| w::pill(ui, &tx!("d.active"), p.win));
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(t.str_at("name")).family(family(DISPLAY_BOLD)).size(13.0));
            let kind = tx!(if t.truthy_at("builtin") {
                "d.builtin"
            } else if !t["market"].is_null() {
                "d.fromGallery"
            } else if t["format"].as_i64() == Some(2) {
                "d.madeInEditor"
            } else {
                "d.custom"
            });
            let mut meta = kind;
            if !t.str_at("author").is_empty() {
                meta.push_str(&format!(" · {}", tx!("d.byAuthor", a = t.str_at("author"))));
            }
            meta.push_str(&format!(" · v{}", t.str_at("version")));
            ui.label(small(meta));
            if !t.str_at("problem").is_empty() {
                ui.label(RichText::new(tx!("d.themeBroken")).size(12.0).color(p.ot));
            }
            if !t.str_at("description").is_empty() {
                ui.label(small(t.str_at("description")));
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                let market = !t["market"].is_null();
                let editable = t.truthy_at("editable");
                if !on && w::primary_small(ui, &tx!("d.use")).clicked() {
                    act = Some("use");
                }
                if editable && !market && w::button_small(ui, &tx!("d.editTheme")).clicked() {
                    act = Some("edit");
                }
                if market {
                    if w::button_small(ui, &tx!("d.mk.customize")).on_hover_text(tx!("d.mk.customizeTip")).clicked() {
                        act = Some("copy");
                    }
                } else if t["format"].as_i64() == Some(2) {
                    if w::button_small(ui, &tx!("d.dupTheme")).clicked() {
                        act = Some("copy");
                    }
                } else if w::button_small(ui, &tx!("d.customize")).on_hover_text(tx!("d.customizeTip")).clicked() {
                    act = Some("custom");
                }
                if !t.truthy_at("builtin") && w::button_small(ui, &tx!("d.folder")).clicked() {
                    act = Some("folder");
                }
                if w::button_small(ui, &tx!("d.export")).clicked() {
                    act = Some("export");
                }
                if !t.truthy_at("builtin") && ui.add(egui::Button::new(RichText::new(tx!("d.delete")).size(12.5).color(p.loss)).corner_radius(CornerRadius::same(8))).clicked() {
                    act = Some("del");
                }
            });
        });
    act
}

/// « Glisse un fichier … sur la fenêtre ».
pub(super) fn drop_hint(kinds: &str) -> String {
    if text::fr() {
        format!("Glisse le fichier ({kinds}) sur la fenêtre de RL-UI.")
    } else {
        format!("Drop the file ({kinds}) onto the RL-UI window.")
    }
}

/// Encodage d'un composant d'URL.
pub(super) fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
