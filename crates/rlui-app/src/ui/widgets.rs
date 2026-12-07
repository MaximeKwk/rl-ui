//! Briques de l'interface, dessinées comme le tableau de bord de la v2 : cartes, bouton principal au coin
//! coupé, interrupteurs, contrôles segmentés, pastilles d'état, lignes de réglage.

use super::style::{self, BOLD, DISPLAY, DISPLAY_BOLD, SEMI, family, pal};
use eframe::egui::{
    self, Align, Button, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Pos2, Rect, Response, RichText, Sense, Shape,
    Stroke, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use std::f32::consts::{FRAC_PI_2, PI};

// ---------------------------------------------------------------- textes

pub fn h2(s: impl Into<String>) -> RichText {
    RichText::new(s).family(family(DISPLAY)).size(21.0)
}

pub fn h3(s: impl Into<String>) -> RichText {
    RichText::new(s).family(family(DISPLAY)).size(14.0)
}

pub fn bold(s: impl Into<String>) -> RichText {
    RichText::new(s).family(family(BOLD))
}

pub fn muted(s: impl Into<String>) -> RichText {
    RichText::new(s).color(pal().muted)
}

pub fn small(s: impl Into<String>) -> RichText {
    RichText::new(s).size(12.5).color(pal().muted)
}

/// Chiffres et valeurs mises en avant (Unbounded).
pub fn num(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).family(family(DISPLAY_BOLD)).size(size)
}

// ---------------------------------------------------------------- cadres

/// Carte : panneau bordé aux coins arrondis.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal();
    Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(20, 16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Titre de carte, avec des actions à droite.
pub fn card_head(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(h3(title));
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    ui.add_space(4.0);
}

/// Encadré d'information (`kind` : couleur du liseré et du fond).
pub fn notice<R>(ui: &mut Ui, color: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal();
    let bg = style::mix(p.panel, color, if style::is_dark() { 0.10 } else { 0.07 });
    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, style::mix(p.line, color, 0.45)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Trait horizontal sur toute la largeur (séparation des lignes de réglage).
pub fn row_line(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, pal().line));
}

/// Ligne de réglage : libellé (+ explication) à gauche, contrôle à droite, trait au-dessus.
pub fn setting_row<R>(ui: &mut Ui, label: &str, desc: Option<&str>, right_w: f32, right: impl FnOnce(&mut Ui) -> R) -> R {
    row_line(ui);
    ui.add_space(7.0);
    let out = ui
        .horizontal(|ui| {
            let w = ui.available_width();
            let left_w = (w - right_w - 16.0).max(120.0);
            ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(label);
                if let Some(d) = desc.filter(|d| !d.is_empty()) {
                    ui.label(small(d));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), right).inner
        })
        .inner;
    ui.add_space(7.0);
    out
}

/// Sous-titre d'un groupe de réglages.
pub fn sub_head(ui: &mut Ui, s: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(s.to_uppercase()).family(family(SEMI)).size(11.5).color(pal().faint));
    ui.add_space(2.0);
}

pub fn empty(ui: &mut Ui, s: &str) {
    ui.add_space(6.0);
    ui.vertical_centered(|ui| ui.label(muted(s)));
    ui.add_space(6.0);
}

// ---------------------------------------------------------------- boutons

/// Contour arrondi au coin haut-droit coupé (le logo de RL-UI), dans le sens horaire.
pub fn cut_rect(rect: Rect, r: f32, cut: f32) -> Vec<Pos2> {
    let mut pts = Vec::with_capacity(24);
    let arc = |pts: &mut Vec<Pos2>, c: Pos2, a0: f32| {
        for i in 0..=5 {
            let a = a0 + i as f32 / 5.0 * FRAC_PI_2;
            pts.push(c + vec2(a.cos(), a.sin()) * r);
        }
    };
    arc(&mut pts, pos2(rect.min.x + r, rect.min.y + r), PI);
    pts.push(pos2(rect.max.x - cut, rect.min.y));
    pts.push(pos2(rect.max.x, rect.min.y + cut));
    arc(&mut pts, pos2(rect.max.x - r, rect.max.y - r), 0.0);
    arc(&mut pts, pos2(rect.min.x + r, rect.max.y - r), FRAC_PI_2);
    pts
}

fn accent_button(ui: &mut Ui, text: &str, small: bool) -> Response {
    let p = pal();
    let font = FontId::new(if small { 12.5 } else { 13.0 }, family(SEMI));
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, p.on_accent);
    let pad = if small { vec2(10.0, 4.0) } else { vec2(14.0, 7.0) };
    let h = (galley.size().y + pad.y * 2.0).max(if small { 26.0 } else { ui.spacing().interact_size.y });
    let size = vec2(galley.size().x + pad.x * 2.0 + 6.0, h);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if resp.hovered() && ui.is_enabled() { p.accent_hover } else { p.accent };
        let (r, cut) = if small { (8.0, 8.0) } else { (10.0, 10.0) };
        ui.painter().add(Shape::convex_polygon(cut_rect(rect, r, cut), bg, Stroke::NONE));
        ui.painter().galley(pos2(rect.min.x + pad.x, rect.center().y - galley.size().y / 2.0), galley, p.on_accent);
    }
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
    if ui.is_enabled() { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Bouton principal (fond turquoise, coin coupé).
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    accent_button(ui, text, false)
}

pub fn primary_small(ui: &mut Ui, text: &str) -> Response {
    accent_button(ui, text, true)
}

pub fn button(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(text))
}

pub fn button_small(ui: &mut Ui, text: &str) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(10.0, 4.0);
        ui.add(Button::new(RichText::new(text).size(12.5)).corner_radius(CornerRadius::same(8)).min_size(vec2(0.0, 26.0)))
    })
    .inner
}

pub fn ghost(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(text).fill(Color32::TRANSPARENT))
}

pub fn danger(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(RichText::new(text).color(pal().loss)))
}

/// Petit bouton carré (« + », « − », « × »).
pub fn icon_button(ui: &mut Ui, text: &str, tip: &str) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(0.0, 0.0);
        ui.add(Button::new(RichText::new(text).size(17.0)).corner_radius(CornerRadius::same(8)).min_size(vec2(30.0, 30.0)))
    })
    .inner
    .on_hover_text(tip)
}

/// Lien (texte violet cliquable).
pub fn link(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).color(pal().violet)).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand)
}

/// « ? » d'aide, avec l'explication au survol.
pub fn help_dot(ui: &mut Ui, help: &str) {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    ui.painter().circle_stroke(rect.center(), 7.0, Stroke::new(1.0, p.faint));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "?", FontId::new(10.5, family(SEMI)), p.muted);
    resp.on_hover_text(help);
}

// ---------------------------------------------------------------- contrôles

/// Interrupteur (violet quand il est activé, comme la v2).
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let p = pal();
    let (rect, mut resp) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let value = *on;
    resp.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), value, ""));
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(resp.id, value);
        let track = style::mix(p.line2, p.violet, t);
        ui.painter().rect_filled(rect, CornerRadius::same(10), track);
        let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), t);
        let knob = style::mix(p.muted, Color32::WHITE, t);
        ui.painter().circle_filled(pos2(x, rect.center().y), 7.0, knob);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Contrôle segmenté : rend la valeur choisie quand elle change.
pub fn seg(ui: &mut Ui, cur: &str, opts: &[(&str, String)]) -> Option<String> {
    let p = pal();
    let mut out = None;
    Frame::new()
        .fill(p.well)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.spacing_mut().button_padding = vec2(11.0, 3.0);
                // dans une zone alignée à droite, egui pose les éléments de droite à gauche : on garde l'ordre lu
                let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
                let order: Vec<&(&str, String)> = if rtl { opts.iter().rev().collect() } else { opts.iter().collect() };
                for (v, label) in order {
                    let sel = *v == cur;
                    let txt = RichText::new(label).family(family(SEMI)).size(12.5).color(if sel { p.text } else { p.muted });
                    let b = Button::new(txt)
                        .fill(if sel { p.raised2 } else { Color32::TRANSPARENT })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(vec2(0.0, 25.0));
                    if ui.add(b).clicked() && !sel {
                        out = Some((*v).to_owned());
                    }
                }
            });
        });
    out
}

/// Onglets d'une page (même dessin que le contrôle segmenté, en plus grand).
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, cur: &mut T, opts: &[(T, String)]) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (v, label) in opts {
            let sel = *v == *cur;
            let txt = RichText::new(label).family(family(SEMI)).size(13.0).color(if sel { p.text } else { p.muted });
            let (rect, resp) = {
                let galley = ui.painter().layout_no_wrap(txt.text().to_owned(), FontId::new(13.0, family(SEMI)), p.text);
                let size = vec2(galley.size().x + 4.0, 32.0);
                ui.allocate_exact_size(size, Sense::click())
            };
            if ui.is_rect_visible(rect) {
                let color = if sel { p.text } else if resp.hovered() { style::mix(p.muted, p.text, 0.5) } else { p.muted };
                ui.painter().text(rect.center() - vec2(0.0, 2.0), egui::Align2::CENTER_CENTER, label, FontId::new(13.0, family(SEMI)), color);
                if sel {
                    let y = rect.bottom() - 1.5;
                    ui.painter().line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(2.0, p.accent));
                }
            }
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                *cur = *v;
            }
            ui.add_space(14.0);
        }
    });
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top() - 8.0, Stroke::new(1.0, p.line));
    ui.add_space(6.0);
}

// ---------------------------------------------------------------- états

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Off,
    Ok,
    Live,
    Warn,
    Err,
}

pub fn dot_color(d: Dot) -> Color32 {
    let p = pal();
    match d {
        Dot::Off => p.faint,
        Dot::Ok | Dot::Live => p.win,
        Dot::Warn => p.ot,
        Dot::Err => p.loss,
    }
}

pub fn dot(ui: &mut Ui, d: Dot, r: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(r * 2.0 + 2.0), Sense::hover());
    let c = dot_color(d);
    if d == Dot::Live {
        ui.painter().circle_filled(rect.center(), r + 2.5, c.gamma_multiply(0.22));
    }
    ui.painter().circle_filled(rect.center(), r, c);
}

/// Pastille d'état de la barre du haut : point, nom, valeur.
pub fn chip(ui: &mut Ui, d: Dot, k: &str, v: &str) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        dot(ui, d, 3.5);
        if !k.is_empty() {
            ui.label(RichText::new(k).size(12.5).color(p.faint));
        }
        let vc = if d == Dot::Warn { p.ot } else { p.text };
        ui.label(RichText::new(v).size(12.5).family(family(SEMI)).color(vc));
    });
}

/// Étiquette arrondie colorée.
pub fn pill(ui: &mut Ui, text: &str, fg: Color32) -> Response {
    let p = pal();
    let bg = style::mix(p.panel, fg, if style::is_dark() { 0.16 } else { 0.12 });
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::symmetric(9, 2))
        .show(ui, |ui| ui.label(RichText::new(text).size(11.5).family(family(SEMI)).color(fg)))
        .response
}

/// Pastille de résultat (V / D).
pub fn result_pill(ui: &mut Ui, win: bool, ot: bool) -> Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
    let (bg, fg) = if win { (p.win, p.on_win) } else { (p.loss, p.on_loss) };
    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
    let letter = super::text::t(if win { "lbl.w" } else { "lbl.l" });
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, FontId::new(12.0, family(DISPLAY_BOLD)), fg);
    if ot {
        ui.painter().circle_filled(rect.right_top() + vec2(-3.0, 3.0), 3.0, p.ot);
    }
    resp
}

/// Petite étiquette dans une ligne (OT, MVP…).
pub fn tag(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).size(10.5).family(family(BOLD)).color(color));
}

/// Coche dessinée (indépendante des polices).
pub fn check(painter: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let pts = vec![c + vec2(-r, 0.0), c + vec2(-r * 0.3, r * 0.7), c + vec2(r, -r * 0.65)];
    painter.add(egui::Shape::line(pts, Stroke::new(2.0, color)));
}

/// Libellé aligné à gauche dans une largeur fixe (tronqué s'il dépasse) : colonnes de tableau, listes de liens.
pub fn fixed_label(ui: &mut Ui, width: f32, text: impl Into<egui::WidgetText>) -> Response {
    ui.allocate_ui_with_layout(vec2(width, 20.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(width);
        ui.add(egui::Label::new(text).truncate())
    })
    .inner
}
