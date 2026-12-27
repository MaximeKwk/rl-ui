//! Rendu natif (egui, sans WebView) du compteur et du HUD caster, dans la fenêtre transparente de l'overlay.
//! Le verre, les couleurs et les tailles reprennent ceux des overlays web (thème Signature, `counter.html`,
//! `caster.html`). Comme dans OBS, le jeu passe derrière sans être flouté : le verre est assez teinté pour rester
//! lisible sur n'importe quel décor.

use std::f32::consts::{FRAC_PI_2, PI};

use eframe::egui::epaint::PathStroke;
use eframe::egui::{Align2, Color32, FontFamily, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::layout::{self, BoostGeom, PANEL_WIDTH};
use super::view::{CasterView, Corner, CounterLayout, CounterView, GoalView, Stat, TargetView, Tone, lighten};

/// Teinte du verre (`--plate`), reflet blanc du bord et cases posées dans le verre (`--tile`).
const GLASS: Color32 = Color32::from_rgb(15, 12, 25);
const GLASS_ALPHA: f32 = 0.78;
const TILE: Color32 = Color32::from_rgba_premultiplied(23, 23, 23, 23);
/// Filet entre victoires et défaites (`--plate-line`).
const LINE: Color32 = Color32::from_rgba_premultiplied(36, 36, 36, 36);
/// Lueurs du verre : citron en haut à gauche, violet en bas à droite.
const LIME: Color32 = Color32::from_rgb(0xc6, 0xf2, 0x4e);
const VIOLET: Color32 = Color32::from_rgb(0x7d, 0x4d, 0xff);
const HOT: Color32 = Color32::from_rgb(0xc3, 0xad, 0xff);
const COLD: Color32 = Color32::from_rgb(0x9c, 0xc4, 0xff);
const TEXT: Color32 = Color32::from_rgb(0xf6, 0xf5, 0xfa);
const MUTED: Color32 = Color32::from_rgb(0xc6, 0xc3, 0xd2);
/// Texte posé sur une couleur vive.
const ON: Color32 = Color32::from_rgb(0x15, 0x18, 0x0a);
/// Démolition, prolongation (HUD caster).
const DEMO: Color32 = Color32::from_rgb(0xff, 0x8a, 0x95);
const GOLD: Color32 = Color32::from_rgb(0xff, 0xb4, 0x54);
/// Durée du bandeau de but (comme l'overlay caster web).
pub const GOAL_SECS: f32 = 5.6;
/// Durée de l'éclat d'une victoire / défaite.
pub const FLASH_SECS: f32 = 1.0;

/// Animations en cours (0 → 1 sur leur durée).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anim {
    /// Victoire (`true`) ou défaite ajoutée : éclat
    pub flash: Option<(bool, f32)>,
    /// Bandeau de but
    pub goal: Option<(GoalView, f32)>,
}

fn tone_color(t: Tone, v: &CounterView) -> Color32 {
    match t {
        Tone::Plain => TEXT,
        Tone::Hot => HOT,
        Tone::Cold => COLD,
        Tone::Up => v.win_color,
        Tone::Down => v.loss_color,
    }
}

fn alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

/// Police de l'application (`ui::style::install_fonts`) dans la graisse voulue ; celle d'egui si elle n'est pas
/// installée (exemple `ingame_demo`).
fn font(p: &Painter, size: f32, name: &'static str) -> FontId {
    let fam = FontFamily::Name(name.into());
    let known = p.ctx().fonts(|f| f.definitions().families.contains_key(&fam));
    FontId::new(size.max(1.0), if known { fam } else { FontFamily::Proportional })
}

const STRONG: &str = "onest-600";
const LIGHT: &str = "onest-500";

fn text_in(p: &Painter, pos: Pos2, align: Align2, s: &str, font: FontId, color: Color32) -> Rect {
    let shadow = Color32::from_black_alpha((f32::from(color.a()) * 0.35) as u8);
    p.text(pos + vec2(0.0, (font.size * 0.05).max(1.0)), align, s, font.clone(), shadow);
    p.text(pos, align, s, font, color)
}

/// Texte avec une ombre légère : valeurs et noms.
fn text(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) -> Rect {
    text_in(p, pos, align, s, font(p, size, STRONG), color)
}

/// Texte secondaire : libellés.
fn label(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) -> Rect {
    text_in(p, pos, align, s, font(p, size, LIGHT), color)
}

/// Texte posé sur une couleur vive (sans ombre).
fn text_on(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) -> Rect {
    p.text(pos, align, s, font(p, size, STRONG), color)
}

/// Largeur d'un texte.
fn width(p: &Painter, s: &str, size: f32) -> f32 {
    p.layout_no_wrap(s.to_owned(), font(p, size, STRONG), TEXT).size().x
}

// ---------------------------------------------------------------- verre

/// `top` par-dessus `bottom` (couleurs prémultipliées).
fn over(top: Color32, bottom: Color32) -> Color32 {
    let k = 1.0 - f32::from(top.a()) / 255.0;
    let f = |t: u8, b: u8| (f32::from(t) + f32::from(b) * k).round().min(255.0) as u8;
    Color32::from_rgba_premultiplied(f(top.r(), bottom.r()), f(top.g(), bottom.g()), f(top.b(), bottom.b()), f(top.a(), bottom.a()))
}

/// Lueurs d'une surface en verre.
#[derive(Clone, Copy)]
pub enum Glow {
    /// Citron et violet (compteur)
    Brand,
    /// Couleur d'équipe à gauche (HUD caster)
    Left(Color32),
    /// Couleur d'équipe à droite
    Right(Color32),
    /// Une couleur par côté (tableau des scores)
    Both(Color32, Color32),
    None,
}

impl Glow {
    /// Lueur en un point de la surface (`u`, `v` de 0 à 1).
    fn at(self, u: f32, v: f32) -> Color32 {
        let side = |c: Color32, d: f32, reach: f32, max: f32| alpha(c, max * (1.0 - d / reach).max(0.0));
        match self {
            Glow::Brand => over(side(LIME, (u * u * 0.8 + v * v * 0.5).sqrt(), 0.6, 0.2), side(VIOLET, ((1.0 - u).powi(2) * 0.8 + (1.0 - v).powi(2) * 0.4).sqrt(), 0.62, 0.38)),
            Glow::Left(c) => side(c, u, 0.55, 0.55),
            Glow::Right(c) => side(c, 1.0 - u, 0.55, 0.55),
            Glow::Both(l, r) => over(side(l, u, 0.38, 0.8), side(r, 1.0 - u, 0.38, 0.8)),
            Glow::None => Color32::TRANSPARENT,
        }
    }
}

/// Contour d'un rectangle arrondi, dans le sens horaire.
fn outline(rect: Rect, r: f32) -> Vec<Pos2> {
    let steps = (r / 2.0).ceil().clamp(6.0, 16.0) as usize;
    let corners = [(rect.min.x + r, rect.min.y + r, PI), (rect.max.x - r, rect.min.y + r, PI + FRAC_PI_2), (rect.max.x - r, rect.max.y - r, 0.0), (rect.min.x + r, rect.max.y - r, FRAC_PI_2)];
    let point = |(x, y, a0): (f32, f32, f32), i: usize| {
        let a = a0 + i as f32 / steps as f32 * FRAC_PI_2;
        pos2(x + a.cos() * r, y + a.sin() * r)
    };
    corners.into_iter().flat_map(|c| (0..=steps).map(move |i| point(c, i))).collect()
}

/// Surface en verre entre deux bords (`left(y)`, `right(y)`), cernée par `edge` : teinte sombre, lueurs, voile clair
/// en haut et reflet du bord, vif en haut à gauche, éteint au milieu, rallumé en bas à droite.
fn glass_between(p: &Painter, r: Rect, (left, right): (impl Fn(f32) -> f32, impl Fn(f32) -> f32), edge: Vec<Pos2>, glow: Glow, k: f32, a: f32) {
    const COLS: u32 = 16;
    let soft = 0.5 / p.ctx().pixels_per_point();
    let rows = (r.height() / 1.5).clamp(16.0, 120.0) as u32;
    let color = |x: f32, v: f32| {
        let sheen = if v < 0.46 { 0.17 - 0.13 * v / 0.46 } else { 0.04 + 0.03 * (v - 0.46) / 0.54 };
        let c = over(glow.at((x - r.left()) / r.width().max(1.0), v), alpha(GLASS, GLASS_ALPHA));
        alpha(over(alpha(Color32::WHITE, sheen), c), a)
    };
    let mut mesh = Mesh::default();
    for j in 0..=rows {
        let v = j as f32 / rows as f32;
        let y = r.top() + soft + v * (r.height() - 2.0 * soft);
        let (x0, x1) = (left(y) + soft, right(y) - soft);
        for i in 0..=COLS {
            let x = x0 + (x1 - x0) * i as f32 / COLS as f32;
            mesh.colored_vertex(pos2(x, y), color(x, v));
            if i > 0 && j > 0 {
                let n = j * (COLS + 1) + i;
                mesh.add_triangle(n, n - 1, n - COLS - 1);
                mesh.add_triangle(n - 1, n - COLS - 2, n - COLS - 1);
            }
        }
    }
    // bord adouci : une bande d'un pixel, pleine à l'intérieur et transparente à l'extérieur
    let (first, n) = (mesh.vertices.len() as u32, edge.len());
    for (i, pt) in edge.iter().enumerate() {
        let t = (edge[(i + 1) % n] - edge[(i + n - 1) % n]).normalized();
        let out = vec2(t.y, -t.x) * soft;
        let v = ((pt.y - r.top()) / r.height()).clamp(0.0, 1.0);
        mesh.colored_vertex(*pt - out, color(pt.x, v));
        mesh.colored_vertex(*pt + out, Color32::TRANSPARENT);
        let (a, b) = (first + 2 * i as u32, first + 2 * ((i + 1) % n) as u32);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(a + 1, b, b + 1);
    }
    p.add(Shape::mesh(mesh));
    let rim = PathStroke::new_uv((1.5 * k).max(1.0), move |b, pt| {
        let d = (pt.x - b.left()) / b.width().max(1.0) * 0.5 + (pt.y - b.top()) / b.height().max(1.0) * 0.5;
        let l = if d < 0.3 { 0.75 - 0.59 * d / 0.3 } else { 0.14 + 0.36 * ((d - 0.68) / 0.32).max(0.0) };
        alpha(Color32::WHITE, l * a)
    });
    p.add(Shape::closed_line(edge, rim));
}

/// Rectangle arrondi en verre.
pub fn glass(p: &Painter, r: Rect, radius: f32, glow: Glow, k: f32, a: f32) {
    let radius = radius.min(r.width() / 2.0).min(r.height() / 2.0);
    let inset = move |y: f32| {
        let dy = (r.top() + radius - y).max(y - (r.bottom() - radius)).max(0.0);
        radius - (radius * radius - dy * dy).max(0.0).sqrt()
    };
    glass_between(p, r, (move |y| r.left() + inset(y), move |y| r.right() - inset(y)), outline(r, radius), glow, k, a);
}

/// Bloc de couleur vive, avec un reflet sur le haut.
fn solid(p: &Painter, r: Rect, radius: f32, c: Color32) {
    p.rect_filled(r, radius, c);
    let a = f32::from(c.a()) / 255.0;
    p.line_segment([pos2(r.left() + radius, r.top() + 0.75), pos2(r.right() - radius, r.top() + 0.75)], Stroke::new(1.0, alpha(Color32::WHITE, 0.4 * a)));
}

/// Coupe un texte trop long avec « … ».
fn fit(p: &Painter, s: &str, size: f32, max: f32) -> String {
    if width(p, s, size) <= max {
        return s.to_owned();
    }
    let mut out = s.to_owned();
    while !out.is_empty() && width(p, &format!("{out}…"), size) > max {
        out.pop();
    }
    format!("{out}…")
}

// ---------------------------------------------------------------- compteur

/// Réglages de placement du compteur.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CounterPlace {
    pub layout: CounterLayout,
    pub corner: Corner,
    /// `ingame.scale`
    pub scale: f32,
    /// Calibrage de la disposition « boost » (`overlay.boostX` / `boostY`, pixels de référence)
    pub boost_offset: Vec2,
    /// Repère de calibrage de la jauge (`overlay.boostGuide`)
    pub guide: bool,
}

/// Dessine le compteur dans la zone de jeu `area`.
pub fn counter(p: &Painter, area: Rect, v: &CounterView, place: &CounterPlace, anim: &Anim) {
    match place.layout {
        CounterLayout::Boost => {
            let g = layout::boost_panel(area, place.scale, place.boost_offset);
            if place.guide {
                boost_guide(p, &g);
            }
            boost(p, &g, v, anim);
        }
        l => plate(p, layout::counter_rect(area, l, place.corner, place.scale, v.stats.len()), area, l, v, anim),
    }
}

/// Une valeur et son libellé, centrés dans leur case.
fn stat(p: &Painter, tile: Rect, s: &Stat, v: &CounterView, k: f32) {
    p.rect_filled(tile, 19.0 * k, TILE);
    let big = 23.0 * k;
    let c = tile.center() - vec2(0.0, 7.5 * k);
    let small_w = if s.small.is_empty() { 0.0 } else { width(p, &s.small, big * 0.6) + 4.0 * k };
    let fit_k = ((tile.width() - 8.0 * k) / (width(p, &s.value, big) + small_w)).min(1.0);
    let val = text(p, c - vec2(small_w * fit_k / 2.0, 0.0), Align2::CENTER_CENTER, &s.value, big * fit_k, tone_color(s.tone, v));
    if !s.small.is_empty() {
        text(p, pos2(val.right() + 4.0 * k * fit_k, val.bottom() - 2.5 * k), Align2::LEFT_BOTTOM, &s.small, big * 0.6 * fit_k, tone_color(s.small_tone, v));
    }
    label(p, pos2(tile.center().x, tile.center().y + 14.0 * k), Align2::CENTER_CENTER, &s.label, 12.0 * k, MUTED);
}

/// Nombre suivi de sa lettre (V / D) dans une pastille pleine, centré sur `c`, sur `max` de large au plus.
fn record(p: &Painter, c: Pos2, n: i64, lbl: &str, col: Color32, big: f32, max: f32) {
    let num = n.to_string();
    let size = |big: f32| (width(p, &num, big), (width(p, lbl, big * 0.29) + big * 0.26).max(big * 0.5), big * 0.15);
    let (nw, bw, gap) = size(big);
    let big = big * (max / (nw + bw + gap)).min(1.0);
    let (nw, bw, gap) = size(big);
    let x = c.x - (nw + bw + gap) / 2.0;
    text(p, pos2(x, c.y), Align2::LEFT_CENTER, &num, big, col);
    let badge = Rect::from_min_size(pos2(x + nw + gap, c.y - big * 0.25), vec2(bw, big * 0.5));
    p.rect_filled(badge, big * 0.25, col);
    text_on(p, badge.center(), Align2::CENTER_CENTER, lbl, big * 0.29, ON);
}

/// Disposition horizontale ou verticale : une plaque de verre avec V, D puis une case par statistique.
fn plate(p: &Painter, r: Rect, area: Rect, layout: CounterLayout, v: &CounterView, anim: &Anim) {
    let vertical = layout == CounterLayout::Vertical;
    let k = if vertical { r.width() / 168.0 } else { r.height() / 76.0 };
    let radius = 27.0 * k;
    glass(p, r, radius, Glow::Brand, k, 1.0);
    if let Some((win, t)) = anim.flash {
        let c = if win { v.win_color } else { v.loss_color };
        p.rect_stroke(r.expand((2.0 + 6.0 * t) * k), radius + (2.0 + 6.0 * t) * k, Stroke::new(3.0 * k, alpha(c, 1.0 - t)), StrokeKind::Outside);
    }
    let cells = [(v.wins, &v.label_win, v.win_color), (v.losses, &v.label_loss, v.loss_color)];
    for (i, (n, lbl, col)) in cells.into_iter().enumerate() {
        let c = if vertical { pos2(r.center().x, r.top() + (31.0 + 48.0 * i as f32) * k) } else { pos2(r.left() + (58.0 + 98.0 * i as f32) * k, r.center().y) };
        record(p, c, n, lbl, col, 44.0 * k, if vertical { 144.0 } else { 90.0 } * k);
    }
    for (i, s) in v.stats.iter().enumerate() {
        let tile = if vertical {
            Rect::from_min_size(pos2(r.left() + 8.0 * k, r.top() + (110.0 + 54.0 * i as f32) * k), vec2(152.0, 48.0) * k)
        } else {
            Rect::from_min_size(pos2(r.left() + (210.0 + 104.0 * i as f32) * k, r.top() + 8.0 * k), vec2(98.0, 60.0) * k)
        };
        stat(p, tile, s, v, k);
    }
    if let Some(clock) = &v.overtime {
        // au-dessus de la plaque, ou en dessous quand elle est trop près du haut de l'écran
        let bottom = if r.top() - 31.0 * k < area.top() { r.bottom() + 31.0 * k } else { r.top() - 5.0 * k };
        ot_badge(p, pos2(r.center().x, bottom), k, v, clock);
    }
}

/// Badge « OVERTIME +m:ss » posé au-dessus de `bottom_center`.
fn ot_badge(p: &Painter, bottom_center: Pos2, k: f32, v: &CounterView, clock: &str) {
    let size = 14.0 * k;
    let s = format!("OVERTIME  {clock}");
    let r = Rect::from_min_max(pos2(bottom_center.x, bottom_center.y - 26.0 * k), bottom_center).expand2(vec2(width(p, &s, size) / 2.0 + 13.0 * k, 0.0));
    p.rect_filled(r, 13.0 * k, v.ot_color);
    text_on(p, r.center(), Align2::CENTER_CENTER, &s, size, ON);
}

/// Points de l'arc du panneau, du bas vers le haut, à la distance `r` du centre de la jauge.
fn arc(g: &BoostGeom, r: f32) -> Vec<Pos2> {
    let (a_top, a_bot) = g.arc_angles();
    let a_top = if a_top < a_bot { a_top + 360.0 } else { a_top };
    let n = 40;
    (0..=n).map(|i| g.arc_point(a_bot + (a_top - a_bot) * i as f32 / n as f32, r)).collect()
}

/// Panneau collé à la jauge de boost : fond découpé en arc concentrique à la jauge, filet et graduations à la
/// couleur de mon équipe, colonne V / D puis deux statistiques.
fn boost(p: &Painter, g: &BoostGeom, v: &CounterView, anim: &Anim) {
    let k = g.k;
    let r = g.rect;
    // le verre : coins arrondis à gauche, arc à droite
    let corner = 26.0 * k;
    let left = move |y: f32| {
        let dy = (r.top() + corner - y).max(y - (r.bottom() - corner)).max(0.0);
        r.left() + corner - (corner * corner - dy * dy).max(0.0).sqrt()
    };
    let half = outline(r, corner);
    let n = half.len() / 4;
    // coin haut gauche, arc de haut en bas, coin bas gauche
    let edge: Vec<Pos2> = half[..n].iter().copied().chain(arc(g, g.radius).into_iter().rev()).chain(half[3 * n..].iter().copied()).collect();
    glass_between(p, r, (left, |y| g.arc_x(y)), edge, Glow::Brand, k, 1.0);
    // filet en arc + graduations (comme la jauge du jeu)
    p.add(Shape::line(arc(g, g.radius), Stroke::new(3.0 * k, v.accent)));
    let (a_top, a_bot) = g.arc_angles();
    let a_top = if a_top < a_bot { a_top + 360.0 } else { a_top };
    for i in 1..8 {
        let a = a_bot + (a_top - a_bot) * i as f32 / 8.0;
        let len = if i == 4 { 12.0 } else { 6.0 } * k;
        p.line_segment([g.arc_point(a, g.radius + 3.0 * k), g.arc_point(a, g.radius + 3.0 * k + len)], Stroke::new(2.2 * k, alpha(v.accent, 0.85)));
    }
    if let Some((win, t)) = anim.flash {
        let c = if win { v.win_color } else { v.loss_color };
        p.add(Shape::line(arc(g, g.radius - 2.0 * k), Stroke::new((3.0 + 8.0 * (1.0 - t)) * k, alpha(c, 1.0 - t))));
    }

    // colonne centrée verticalement : V, filet, D, statistiques
    let cx = r.left() + PANEL_WIDTH * k / 2.0;
    let stats: Vec<&Stat> = v.stats.iter().take(2).collect();
    let h = (58.0 + 11.0 + 58.0 + if stats.is_empty() { 0.0 } else { 6.0 + 27.0 + 16.0 }) * k;
    let mut y = r.center().y - h / 2.0;
    record(p, pos2(cx, y + 29.0 * k), v.wins, &v.label_win, v.win_color, 50.0 * k, 106.0 * k);
    y += 58.0 * k;
    p.line_segment([pos2(cx - 23.0 * k, y + 4.5 * k), pos2(cx + 23.0 * k, y + 4.5 * k)], Stroke::new(1.0, LINE));
    y += 11.0 * k;
    record(p, pos2(cx, y + 29.0 * k), v.losses, &v.label_loss, v.loss_color, 50.0 * k, 106.0 * k);
    y += 58.0 * k;
    if !stats.is_empty() {
        y += 6.0 * k;
        let gap = 14.0 * k;
        let widths: Vec<f32> = stats.iter().map(|s| width(p, &s.value, 21.0 * k).max(width(p, &s.label, 12.0 * k))).collect();
        let total: f32 = widths.iter().sum::<f32>() + gap * (stats.len() - 1) as f32;
        let mut x = cx - total / 2.0;
        for (s, w) in stats.iter().zip(widths) {
            let c = pos2(x + w / 2.0, y);
            let val = text(p, c, Align2::CENTER_TOP, &s.value, 21.0 * k, tone_color(s.tone, v));
            label(p, pos2(c.x, val.bottom() + 1.0 * k), Align2::CENTER_TOP, &s.label, 12.0 * k, MUTED);
            x += w + gap;
        }
    }
    if let Some(clock) = &v.overtime {
        ot_badge(p, pos2(cx, r.top() - 5.0 * k), k, v, clock);
    }
}

/// Repère de calibrage : où l'overlay pense que se trouve la jauge du jeu (`overlay.boostGuide`).
pub fn boost_guide(p: &Painter, g: &BoostGeom) {
    let c = Color32::from_rgba_unmultiplied(255, 176, 32, 200);
    p.circle_stroke(g.center, layout::GAUGE_RADIUS * g.k, Stroke::new(2.0, c));
    p.circle_stroke(g.center, 94.0 * g.k, Stroke::new(1.0, alpha(c, 0.6)));
}

// ---------------------------------------------------------------- HUD caster

/// Dessine le HUD caster dans la zone de jeu `area`.
pub fn caster(p: &Painter, area: Rect, v: &CasterView, scale: f32, anim: &Anim) {
    let rows = (0..2).map(|t| v.players.iter().filter(|pl| pl.team == t).count()).max().unwrap_or(0).max(1);
    let g = layout::caster_layout(area, scale, rows);
    let k = g.k;
    scorebug(p, g.bug, v, k);
    for (t, r) in g.boosts.iter().enumerate() {
        boosts(p, *r, v, t, k);
    }
    if let Some(tp) = &v.target {
        target(p, g.target, v, tp, k);
    }
    if let Some((goal, t)) = &anim.goal
        && v.show_goals
    {
        goal_banner(p, g.goal, v, goal, *t, k);
    }
}

fn scorebug(p: &Painter, r: Rect, v: &CasterView, k: f32) {
    let row = Rect::from_min_size(r.min, vec2(r.width(), r.height() * 0.72));
    glass(p, row, 26.0 * k, Glow::Both(v.teams[0].color, v.teams[1].color), k, 1.0);
    // de chaque côté de l'horloge : le score dans une case à la couleur de l'équipe, puis son nom
    let score = vec2(70.0 * k, row.height() - 14.0 * k);
    let half_clock = 76.0 * k;
    for (t, tm) in v.teams.iter().enumerate() {
        let dir = if t == 0 { -1.0 } else { 1.0 };
        let sc = Rect::from_center_size(pos2(row.center().x + dir * (half_clock + score.x / 2.0), row.center().y), score);
        solid(p, sc, 19.0 * k, tm.color);
        text(p, sc.center(), Align2::CENTER_CENTER, &tm.score.to_string(), 40.0 * k, Color32::WHITE);
        let near = sc.center().x + dir * (score.x / 2.0 + 16.0 * k);
        let room = row.width() / 2.0 - half_clock - score.x - 40.0 * k;
        let align = if t == 0 { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
        text(p, pos2(near, row.center().y), align, &fit(p, &tm.name, 23.0 * k, room), 23.0 * k, Color32::WHITE);
    }
    let clock_col = if v.overtime { GOLD } else { Color32::WHITE };
    let has_sub = !v.sub.is_empty();
    text(p, row.center() - vec2(0.0, if has_sub { 8.0 * k } else { 0.0 }), Align2::CENTER_CENTER, &v.clock, 34.0 * k, clock_col);
    if has_sub {
        label(p, pos2(row.center().x, row.bottom() - 6.0 * k), Align2::CENTER_BOTTOM, &v.sub, 13.0 * k, MUTED);
    }
    // pastille du dessous : points de série de chaque équipe autour du titre
    if v.line.is_empty() && v.need <= 0 {
        return;
    }
    let (d, gap) = (18.0 * k, 5.0 * k);
    let pips = if v.need > 0 { v.need as f32 * (d + gap) - gap } else { 0.0 };
    let line_w = if v.line.is_empty() { 0.0 } else { width(p, &v.line, 14.0 * k) };
    let pad = if v.need > 0 { 14.0 * k } else { 0.0 };
    let pill = Rect::from_center_size(pos2(r.center().x, r.bottom() - 9.0 * k), vec2(line_w + 2.0 * (pips + pad) + 30.0 * k, 25.0 * k));
    glass(p, pill, 12.5 * k, Glow::None, k, 1.0);
    label(p, pill.center(), Align2::CENTER_CENTER, &v.line, 14.0 * k, TEXT);
    for (t, tm) in v.teams.iter().enumerate() {
        let x0 = if t == 0 { pill.left() + 15.0 * k } else { pill.right() - 15.0 * k - pips };
        for i in 0..v.need {
            let pr = Rect::from_min_size(pos2(x0 + i as f32 * (d + gap), pill.center().y - 3.0 * k), vec2(d, 6.0 * k));
            p.rect_filled(pr, 3.0 * k, if i < tm.series_wins { tm.color } else { Color32::from_white_alpha(56) });
        }
    }
}

fn boosts(p: &Painter, r: Rect, v: &CasterView, team: usize, k: f32) {
    let row_h = layout::BOOST_ROW.y * k;
    let col = v.teams[team].color;
    for (i, pl) in v.players.iter().filter(|pl| pl.team == team).enumerate() {
        let row = Rect::from_min_size(pos2(r.left(), r.top() + i as f32 * row_h), vec2(r.width(), row_h - 4.0 * k));
        glass(p, row, 15.0 * k, if team == 0 { Glow::Left(col) } else { Glow::Right(col) }, k, 1.0);
        if pl.target {
            p.rect_stroke(row, 15.0 * k, Stroke::new(2.0 * k, Color32::WHITE), StrokeKind::Inside);
        }
        let dim = if pl.demolished { 0.45 } else { 1.0 };
        let pad = 14.0 * k;
        text(p, pos2(row.left() + pad, row.top() + 15.0 * k), Align2::LEFT_CENTER, &fit(p, &pl.name, 16.0 * k, row.width() - 78.0 * k), 16.0 * k, alpha(TEXT, dim));
        let (bv, bc) = if pl.demolished { (rlui_core::tr!("c.demolished"), DEMO) } else { (pl.boost.to_string(), TEXT) };
        text(p, pos2(row.right() - pad, row.top() + 15.0 * k), Align2::RIGHT_CENTER, &bv, 16.0 * k, bc);
        let bar = Rect::from_min_size(pos2(row.left() + pad, row.bottom() - 13.0 * k), vec2(row.width() - 2.0 * pad, 6.0 * k));
        p.rect_filled(bar, 3.0 * k, Color32::from_white_alpha(46));
        let fill = Rect::from_min_size(bar.min, vec2(bar.width() * pl.boost as f32 / 100.0, bar.height()));
        p.rect_filled(fill, 3.0 * k, alpha(if pl.supersonic { lighten(col, 0.35) } else { col }, dim));
    }
}

fn target(p: &Painter, r: Rect, v: &CasterView, tp: &TargetView, k: f32) {
    let col = v.teams[tp.team].color;
    glass(p, r, 34.0 * k, Glow::Left(col), k, 1.0);
    // anneau de boost
    let c = pos2(r.left() + 64.0 * k, r.center().y);
    let rad = 40.0 * k;
    p.circle_stroke(c, rad, Stroke::new(8.0 * k, Color32::from_white_alpha(50)));
    if tp.boost > 0 {
        let n = 48;
        let end = 360.0 * tp.boost as f32 / 100.0;
        let pts: Vec<Pos2> = (0..=n)
            .map(|i| {
                let a = (-90.0 + end * i as f32 / n as f32).to_radians();
                pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
            })
            .collect();
        p.add(Shape::line(pts, Stroke::new(8.0 * k, lighten(col, 0.4))));
    }
    text(p, c, Align2::CENTER_CENTER, &tp.boost.to_string(), 26.0 * k, Color32::WHITE);
    let x = r.left() + 124.0 * k;
    text(p, pos2(x, r.top() + 46.0 * k), Align2::LEFT_CENTER, &fit(p, &tp.name, 25.0 * k, 180.0 * k), 25.0 * k, Color32::WHITE);
    label(p, pos2(x, r.top() + 78.0 * k), Align2::LEFT_CENTER, &fit(p, &tp.team_name, 15.0 * k, 180.0 * k), 15.0 * k, MUTED);
    // statistiques : une case chacune, sur deux lignes
    let (sx, gap, m) = (r.left() + 316.0 * k, 6.0 * k, 14.0 * k);
    let cols = tp.stats.len().div_ceil(2).max(1);
    let cell = vec2((r.right() - m - sx - gap * (cols - 1) as f32) / cols as f32, (r.height() - 2.0 * m - gap) / 2.0);
    for (i, (val, lbl)) in tp.stats.iter().enumerate() {
        let tile = Rect::from_min_size(pos2(sx + (i % cols) as f32 * (cell.x + gap), r.top() + m + (i / cols) as f32 * (cell.y + gap)), cell);
        p.rect_filled(tile, 15.0 * k, TILE);
        text(p, tile.center() - vec2(0.0, 7.0 * k), Align2::CENTER_CENTER, &val.to_string(), 19.0 * k, Color32::WHITE);
        label(p, tile.center() + vec2(0.0, 11.0 * k), Align2::CENTER_CENTER, &fit(p, lbl, 12.0 * k, cell.x - 8.0 * k), 12.0 * k, MUTED);
    }
}

/// Bandeau de but : entre par la gauche, reste, puis s'efface (t de 0 à 1 sur [`GOAL_SECS`]).
fn goal_banner(p: &Painter, r: Rect, v: &CasterView, g: &GoalView, t: f32, k: f32) {
    let s = t * GOAL_SECS;
    let a = if s < 0.35 {
        s / 0.35
    } else if s > GOAL_SECS - 0.5 {
        (GOAL_SECS - s) / 0.5
    } else {
        1.0
    };
    let slide = (1.0 - (s / 0.35).min(1.0)).powi(3) * 60.0 * k;
    let r = r.translate(vec2(-slide, 0.0));
    let col = v.teams[g.team].color;
    glass(p, r, 36.0 * k, Glow::Left(col), k, a);
    let tag = Rect::from_min_size(r.min, vec2(200.0 * k, r.height())).shrink(12.0 * k);
    solid(p, tag, 25.0 * k, alpha(col, a));
    text(p, tag.center(), Align2::CENTER_CENTER, &rlui_core::tr!("c.goal"), 34.0 * k, alpha(Color32::WHITE, a));
    let x = tag.right() + 24.0 * k;
    let scorer = if g.scorer.is_empty() { v.teams[g.team].name.clone() } else { g.scorer.clone() };
    let top = if g.assist.is_empty() { r.center().y } else { r.top() + 40.0 * k };
    text(p, pos2(x, top), Align2::LEFT_CENTER, &scorer, 30.0 * k, alpha(Color32::WHITE, a));
    if !g.assist.is_empty() {
        label(p, pos2(x, r.top() + 77.0 * k), Align2::LEFT_CENTER, &g.assist, 17.0 * k, alpha(MUTED, a));
    }
    if !g.speed.is_empty() {
        text(p, pos2(r.right() - 30.0 * k, r.center().y), Align2::RIGHT_CENTER, &g.speed, 28.0 * k, alpha(Color32::WHITE, a));
    }
}
