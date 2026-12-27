//! Briques de l'interface : cartes en verre, boutons en pastille, interrupteurs, contrôles segmentés, pastilles
//! d'état, lignes de réglage, icônes au trait.

use super::glass;
use super::style::{self, BOLD, DISPLAY, DISPLAY_BOLD, SEMI, family, pal};
use eframe::egui::{self, Align, Button, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};
use std::f32::consts::{FRAC_PI_2, PI};

// ---------------------------------------------------------------- textes

pub fn h2(s: impl Into<String>) -> RichText {
    RichText::new(s).family(family(DISPLAY)).size(30.0)
}

pub fn h3(s: impl Into<String>) -> RichText {
    RichText::new(s).family(family(DISPLAY)).size(16.0)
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

/// Carte : surface en verre aux grands coins arrondis.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    glass::show(ui, 22.0, Margin::symmetric(20, 17), Color32::TRANSPARENT, true, |ui| {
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
    Frame::new()
        .fill(color.gamma_multiply(if style::is_dark() { 0.13 } else { 0.09 }))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Cadre des fenêtres modales : opaque, aux mêmes coins que les cartes.
pub fn modal_frame() -> Frame {
    let p = pal();
    let shadow = egui::epaint::Shadow { offset: [0, 14], blur: 40, spread: 0, color: p.shadow };
    Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line2)).corner_radius(CornerRadius::same(22)).inner_margin(Margin::same(20)).shadow(shadow)
}

/// Trait horizontal sur toute la largeur (séparation des lignes de réglage).
pub fn row_line(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, pal().rim_low));
}

/// Ligne de réglage : libellé (+ explication) à gauche, contrôle à droite, trait au-dessus.
pub fn setting_row<R>(ui: &mut Ui, label: &str, desc: Option<&str>, right_w: f32, right: impl FnOnce(&mut Ui) -> R) -> R {
    row_line(ui);
    ui.add_space(7.0);
    let desc = desc.filter(|d| !d.is_empty());
    let start = ui.cursor().min;
    let width = ui.available_width();
    let left_w = (width - right_w - 16.0).max(120.0);
    // la hauteur du texte d'abord : libellé et contrôle sont centrés sur la même ligne
    let body = egui::TextStyle::Body.resolve(ui.style());
    let measure = |font: FontId, t: &str| ui.painter().layout(t.to_owned(), font, Color32::WHITE, left_w).size().y;
    let text_h = measure(body.clone(), label) + desc.map_or(0.0, |d| 2.0 + measure(FontId::new(12.5, body.family), d));
    let row = Rect::from_min_size(start, vec2(width, text_h.max(ui.spacing().interact_size.y)));

    let text = Rect::from_min_size(pos2(row.left(), row.center().y - text_h / 2.0), vec2(left_w, text_h));
    let mut left = ui.new_child(egui::UiBuilder::new().max_rect(text).layout(Layout::top_down(Align::Min)));
    left.spacing_mut().item_spacing.y = 2.0;
    left.label(label);
    if let Some(d) = desc {
        left.label(small(d));
    }
    let mut control = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Center)));
    let out = right(&mut control);
    ui.advance_cursor_after_rect(row.union(left.min_rect()).union(control.min_rect()));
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

fn solid_button(ui: &mut Ui, text: &str, small: bool) -> Response {
    let p = pal();
    let font = FontId::new(if small { 12.5 } else { 13.0 }, family(SEMI));
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, p.on_solid);
    let h = if small { 26.0 } else { 32.0 };
    let size = vec2(galley.size().x + if small { 26.0 } else { 34.0 }, h);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if resp.hovered() && ui.is_enabled() { p.solid_hover } else { p.solid };
        ui.painter().rect_filled(rect, CornerRadius::same(16), bg);
        focus_ring(ui, rect, &resp);
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.on_solid);
    }
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
    if ui.is_enabled() { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Repère du clavier (touche Tab) autour d'un élément dessiné à la main.
fn focus_ring(ui: &Ui, rect: Rect, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(1.0), CornerRadius::same(20), Stroke::new(2.0, pal().accent), egui::StrokeKind::Outside);
    }
}

/// Bouton principal (pastille pleine).
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    solid_button(ui, text, false)
}

pub fn primary_small(ui: &mut Ui, text: &str) -> Response {
    solid_button(ui, text, true)
}

pub fn button(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(text))
}

pub fn button_small(ui: &mut Ui, text: &str) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(10.0, 4.0);
        ui.add(Button::new(RichText::new(text).size(12.5)).corner_radius(CornerRadius::same(13)).min_size(vec2(0.0, 26.0)))
    })
    .inner
}

pub fn ghost(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(text).fill(Color32::TRANSPARENT))
}

pub fn danger(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(RichText::new(text).color(pal().loss)))
}

/// Petit bouton rond (« + », « − », « × »).
pub fn icon_button(ui: &mut Ui, text: &str, tip: &str) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(0.0, 0.0);
        ui.add(Button::new(RichText::new(text).size(17.0)).corner_radius(CornerRadius::same(15)).min_size(vec2(30.0, 30.0)))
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
        let track = style::mix(p.line2, p.accent, t);
        ui.painter().rect_filled(rect, CornerRadius::same(10), track);
        let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), t);
        let knob = style::mix(p.muted, Color32::WHITE, t);
        ui.painter().circle_filled(pos2(x, rect.center().y), 7.0, knob);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Dessin d'une rangée de pastilles ([`pills`]).
pub struct Pills {
    pub font: f32,
    pub pad: f32,
    pub height: f32,
    pub gap: f32,
    /// Une seule surface pour toute la rangée (contrôle segmenté) au lieu d'une par pastille (menu).
    pub joined: bool,
}

impl Pills {
    pub const NAV: Pills = Pills { font: 13.0, pad: 17.0, height: 36.0, gap: 5.0, joined: false };
    pub const SEG: Pills = Pills { font: 12.5, pad: 12.0, height: 26.0, gap: 2.0, joined: true };
    pub const TABS: Pills = Pills { font: 13.0, pad: 17.0, height: 32.0, gap: 2.0, joined: true };

    /// Largeur de la rangée pour ces libellés.
    pub fn width(&self, ui: &Ui, labels: &[String]) -> f32 {
        let text: f32 = labels.iter().map(|l| ui.painter().layout_no_wrap(l.clone(), FontId::new(self.font, family(SEMI)), Color32::WHITE).size().x + self.pad * 2.0).sum();
        text + self.gap * labels.len().saturating_sub(1) as f32 + if self.joined { 6.0 } else { 0.0 }
    }
}

/// Rangée de pastilles, l'active glisse d'un choix à l'autre ; rend l'indice cliqué.
pub fn pills(ui: &mut Ui, st: &Pills, labels: &[String], sel: Option<usize>) -> Option<usize> {
    let p = pal();
    let inset = if st.joined { 3.0 } else { 0.0 };
    let galleys: Vec<_> = labels.iter().map(|l| ui.painter().layout_no_wrap(l.clone(), FontId::new(st.font, family(SEMI)), Color32::PLACEHOLDER)).collect();
    let (row, base) = ui.allocate_exact_size(vec2(st.width(ui, labels), st.height + inset * 2.0), Sense::hover());
    if st.joined {
        ui.painter().rect(row, CornerRadius::same((row.height() / 2.0) as u8), p.well, Stroke::new(1.0, p.rim_low), egui::StrokeKind::Inside);
    }
    let mut x = row.left() + inset;
    let rects: Vec<Rect> = galleys
        .iter()
        .map(|g| {
            let r = Rect::from_min_size(pos2(x, row.top() + inset), vec2(g.size().x + st.pad * 2.0, st.height));
            x = r.right() + st.gap;
            r
        })
        .collect();
    let radius = st.height / 2.0;
    let resps: Vec<Response> = rects.iter().enumerate().map(|(i, r)| ui.interact(*r, base.id.with(i), Sense::click())).collect();
    if !st.joined {
        for (r, resp) in rects.iter().zip(&resps) {
            ui.painter().add(glass::surface(*r, radius, false, if resp.hovered() { p.hover } else { Color32::TRANSPARENT }));
        }
    }
    if let Some(r) = sel.and_then(|i| rects.get(i)) {
        // position relative à la rangée : seul un changement de choix est animé, pas le défilement
        let left = ui.ctx().animate_value_with_time(base.id.with("x"), r.left() - row.left(), 0.16);
        let width = ui.ctx().animate_value_with_time(base.id.with("w"), r.width(), 0.16);
        let on = Rect::from_min_size(pos2(row.left() + left, r.top()), vec2(width, r.height()));
        ui.painter().rect_filled(on, CornerRadius::same(radius as u8), p.solid);
    }
    let mut out = None;
    for (i, (g, (r, resp))) in galleys.into_iter().zip(rects.iter().zip(resps)).enumerate() {
        let on = sel == Some(i);
        let color = if on {
            p.on_solid
        } else if resp.hovered() {
            p.text
        } else {
            p.muted
        };
        focus_ring(ui, *r, &resp);
        ui.painter().galley(r.center() - g.size() / 2.0, g, color);
        resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, &labels[i]));
        if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
            out = Some(i);
        }
    }
    out
}

/// Contrôle segmenté : rend la valeur choisie quand elle change.
pub fn seg(ui: &mut Ui, cur: &str, opts: &[(&str, String)]) -> Option<String> {
    let labels: Vec<String> = opts.iter().map(|(_, l)| l.clone()).collect();
    pills(ui, &Pills::SEG, &labels, opts.iter().position(|(v, _)| *v == cur)).map(|i| opts[i].0.to_owned())
}

/// Onglets d'une page (même dessin que le contrôle segmenté, en plus grand).
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, cur: &mut T, opts: &[(T, String)]) {
    let labels: Vec<String> = opts.iter().map(|(_, l)| l.clone()).collect();
    if let Some(i) = pills(ui, &Pills::TABS, &labels, opts.iter().position(|(v, _)| v == cur)) {
        *cur = opts[i].0;
    }
    ui.add_space(12.0);
}

// ---------------------------------------------------------------- icônes

/// Icônes au trait, dessinées (indépendantes des polices).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Pulse,
    Sliders,
    Help,
    Pause,
    Play,
    More,
    Undo,
    Curve,
    Clock,
    List,
}

pub fn icon(painter: &egui::Painter, icon: Icon, c: Pos2, color: Color32) {
    let st = Stroke::new(1.6, color);
    let at = |x: f32, y: f32| c + vec2(x, y);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(pts.iter().map(|(x, y)| at(*x, *y)).collect(), st));
    };
    match icon {
        Icon::Pulse => line(&[(-8.0, 0.5), (-4.5, 0.5), (-1.8, -6.0), (1.8, 6.0), (4.2, 0.5), (8.0, 0.5)]),
        Icon::Sliders => {
            for (y, x) in [(-5.0, 2.5), (0.0, -3.0), (5.0, 1.0)] {
                line(&[(-7.0, y), (x - 2.2, y)]);
                line(&[(x + 2.2, y), (7.0, y)]);
                painter.circle_stroke(at(x, y), 2.0, st);
            }
        }
        Icon::Help => {
            painter.text(c, egui::Align2::CENTER_CENTER, "?", FontId::new(16.0, family(SEMI)), color);
        }
        Icon::Pause => {
            for x in [-3.0, 3.0] {
                painter.line_segment([at(x, -5.0), at(x, 5.0)], Stroke::new(2.4, color));
            }
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(vec![at(-3.5, -5.5), at(6.0, 0.0), at(-3.5, 5.5)], color, Stroke::NONE));
        }
        Icon::More => {
            for y in [-5.0, 0.0, 5.0] {
                painter.circle_filled(at(0.0, y), 1.5, color);
            }
        }
        Icon::Undo => {
            let arc: Vec<Pos2> = (0..=12).map(|i| -FRAC_PI_2 + i as f32 / 12.0 * PI).map(|a| at(1.0 + a.cos() * 4.5, 1.0 + a.sin() * 4.5)).collect();
            painter.add(Shape::line(arc, st));
            line(&[(1.0, -3.5), (-6.0, -3.5)]);
            line(&[(-3.0, -6.8), (-6.4, -3.5), (-3.0, -0.2)]);
            line(&[(1.0, 5.5), (-3.0, 5.5)]);
        }
        Icon::Curve => line(&[(-8.0, 4.0), (-3.5, -1.0), (0.0, 2.0), (7.5, -5.5)]),
        Icon::Clock => {
            painter.circle_stroke(c, 7.0, st);
            line(&[(0.0, -4.0), (0.0, 0.0), (3.0, 2.0)]);
        }
        Icon::List => {
            for y in [-5.0, 0.0, 5.0] {
                painter.circle_filled(at(-6.5, y), 1.2, color);
                line(&[(-3.0, y), (7.0, y)]);
            }
        }
    }
}

/// Bouton rond en verre avec une icône ; plein quand il est actif.
pub fn round_icon(ui: &mut Ui, ic: Icon, size: f32, on: bool, tip: &str) -> Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if ui.is_rect_visible(rect) {
        if on {
            ui.painter().circle_filled(rect.center(), size / 2.0, p.solid);
        } else {
            ui.painter().add(glass::surface(rect, size / 2.0, false, if resp.hovered() { p.hover } else { Color32::TRANSPARENT }));
        }
        focus_ring(ui, rect, &resp);
        icon(ui.painter(), ic, rect.center(), if on { p.on_solid } else { p.text });
    }
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tip));
    resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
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
    let bg = fg.gamma_multiply(if style::is_dark() { 0.18 } else { 0.13 });
    Frame::new().fill(bg).corner_radius(CornerRadius::same(20)).inner_margin(Margin::symmetric(9, 2)).show(ui, |ui| ui.label(RichText::new(text).size(11.5).family(family(SEMI)).color(fg))).response
}

/// Pastille de résultat (V / D).
pub fn result_pill(ui: &mut Ui, win: bool, ot: bool) -> Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
    let (bg, fg) = if win { (p.win, p.on_win) } else { (p.loss, p.on_loss) };
    ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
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
