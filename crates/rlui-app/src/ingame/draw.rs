//! Rendu natif (egui, sans WebView) du compteur et du HUD caster, dans la fenêtre transparente de l'overlay.
//! Les couleurs et les tailles reprennent celles des overlays web (`counter.html`, `caster.html`).

use eframe::egui::{Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::layout::{self, BoostGeom, PANEL_WIDTH};
use super::view::{CasterView, Corner, CounterLayout, CounterView, GoalView, Stat, TargetView, Tone, lighten};

/// Fond des plaques (`--plate`) et filet (`--plate-line`).
pub const PLATE: Color32 = Color32::from_rgba_premultiplied(9, 12, 15, 218);
pub const PLATE_LINE: Color32 = Color32::from_rgba_premultiplied(40, 46, 50, 60);
const HOT: Color32 = Color32::from_rgb(0xff, 0xcf, 0x5a);
const COLD: Color32 = Color32::from_rgb(0x8f, 0xd3, 0xff);
const TEXT: Color32 = Color32::from_rgb(0xf2, 0xf5, 0xf7);
const MUTED: Color32 = Color32::from_rgb(0x9a, 0xa7, 0xb0);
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

/// Coins arrondis à gauche ou à droite seulement.
fn side_radius(r: f32, left: bool) -> CornerRadius {
    let r = r.round().clamp(0.0, 255.0) as u8;
    if left { CornerRadius { nw: r, sw: r, ne: 0, se: 0 } } else { CornerRadius { nw: 0, sw: 0, ne: r, se: r } }
}

/// Texte avec une ombre légère (lisible sur n'importe quel décor du jeu).
fn text(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) -> Rect {
    let font = FontId::proportional(size.max(1.0));
    let shadow = Color32::from_black_alpha((f32::from(color.a()) * 0.7) as u8);
    p.text(pos + vec2(0.0, (size * 0.06).max(1.0)), align, s, font.clone(), shadow);
    p.text(pos, align, s, font, color)
}

/// Largeur d'un texte.
fn width(p: &Painter, s: &str, size: f32) -> f32 {
    p.layout_no_wrap(s.to_owned(), FontId::proportional(size.max(1.0)), TEXT).size().x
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
        l => plate(p, layout::counter_rect(area, l, place.corner, place.scale, v.stats.len()), l, v, anim),
    }
}

/// Une valeur et son libellé, centrés sur `c`.
fn stat(p: &Painter, c: Pos2, s: &Stat, v: &CounterView, big: f32) {
    let small = big * 0.48;
    let val = text(p, c - vec2(0.0, small * 0.55), Align2::CENTER_CENTER, &s.value, big, tone_color(s.tone, v));
    if !s.small.is_empty() {
        text(p, pos2(val.right() + 3.0, val.bottom() - 2.0), Align2::LEFT_BOTTOM, &s.small, big * 0.55, tone_color(s.small_tone, v));
    }
    text(p, pos2(c.x, val.bottom() + small * 0.15), Align2::CENTER_TOP, &s.label.to_uppercase(), small, MUTED);
}

/// Nombre suivi de sa lettre (V / D), centré sur `c`.
fn record(p: &Painter, c: Pos2, n: i64, lbl: &str, col: Color32, big: f32, small: f32) {
    let num = n.to_string();
    let total = width(p, &num, big) + big * 0.08 + width(p, lbl, small);
    let nr = text(p, pos2(c.x - total / 2.0, c.y), Align2::LEFT_CENTER, &num, big, col);
    text(p, pos2(nr.right() + big * 0.08, nr.bottom() - big * 0.14), Align2::LEFT_BOTTOM, lbl, small, alpha(col, 0.72));
}

/// Disposition horizontale ou verticale : une plaque avec V, D puis les statistiques.
fn plate(p: &Painter, r: Rect, layout: CounterLayout, v: &CounterView, anim: &Anim) {
    let vertical = layout == CounterLayout::Vertical;
    let k = if vertical { r.width() / 168.0 } else { r.height() / 76.0 };
    let radius = 12.0 * k;
    p.rect_filled(r, radius, PLATE);
    p.rect_stroke(r, radius, Stroke::new(1.0, PLATE_LINE), StrokeKind::Inside);
    if let Some((win, t)) = anim.flash {
        let c = if win { v.win_color } else { v.loss_color };
        p.rect_stroke(r.expand((2.0 + 6.0 * t) * k), radius, Stroke::new(3.0 * k, alpha(c, 1.0 - t)), StrokeKind::Outside);
    }
    let cells = [(v.wins, &v.label_win, v.win_color), (v.losses, &v.label_loss, v.loss_color)];
    for (i, (n, lbl, col)) in cells.into_iter().enumerate() {
        let c = if vertical { pos2(r.center().x, r.top() + (28.0 + 56.0 * i as f32) * k) } else { pos2(r.left() + (53.0 + 104.0 * i as f32) * k, r.center().y) };
        record(p, c, n, lbl, col, 44.0 * k, 18.0 * k);
    }
    // filet entre le record et les statistiques
    let line = Stroke::new(1.0, PLATE_LINE);
    if vertical {
        p.line_segment([pos2(r.left() + 30.0 * k, r.top() + 112.0 * k), pos2(r.right() - 30.0 * k, r.top() + 112.0 * k)], line);
    } else if !v.stats.is_empty() {
        p.line_segment([pos2(r.left() + 212.0 * k, r.top() + 14.0 * k), pos2(r.left() + 212.0 * k, r.bottom() - 14.0 * k)], line);
    }
    for (i, s) in v.stats.iter().enumerate() {
        let c = if vertical { pos2(r.center().x, r.top() + (139.0 + 54.0 * i as f32) * k) } else { pos2(r.left() + (264.0 + 104.0 * i as f32) * k, r.center().y) };
        stat(p, c, s, v, 26.0 * k);
    }
    if let Some(clock) = &v.overtime {
        ot_badge(p, pos2(r.center().x, r.top() - 4.0 * k), k, v, clock);
    }
}

/// Badge « OVERTIME +m:ss » posé au-dessus de `bottom_center`.
fn ot_badge(p: &Painter, bottom_center: Pos2, k: f32, v: &CounterView, clock: &str) {
    let label = "OVERTIME";
    let size = 17.0 * k;
    let w = width(p, label, size) + width(p, clock, size) + 26.0 * k;
    let r = Rect::from_min_max(pos2(bottom_center.x - w / 2.0, bottom_center.y - 28.0 * k), pos2(bottom_center.x + w / 2.0, bottom_center.y));
    p.rect_filled(r, 3.0 * k, v.ot_color);
    let dark = Color32::from_rgb(0x1b, 0x10, 0x00);
    let l = p.text(pos2(r.left() + 10.0 * k, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(size), dark);
    p.text(pos2(l.right() + 6.0 * k, r.center().y), Align2::LEFT_CENTER, clock, FontId::proportional(size), dark);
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
    // fond : bandes horizontales entre le bord gauche (coins arrondis) et l'arc
    let mut mesh = Mesh::default();
    let rows = 48;
    let corner = 14.0 * k;
    for i in 0..=rows {
        let y = r.top() + r.height() * i as f32 / rows as f32;
        let dy = (r.top() + corner - y).max(y - (r.bottom() - corner)).max(0.0);
        let inset = corner - (corner * corner - dy * dy).max(0.0).sqrt();
        mesh.colored_vertex(pos2(r.left() + inset, y), PLATE);
        mesh.colored_vertex(pos2(g.arc_x(y), y), PLATE);
        if i > 0 {
            let b = (i * 2) as u32;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    p.add(Shape::mesh(mesh));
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
    let h = (58.0 + 11.0 + 58.0 + if stats.is_empty() { 0.0 } else { 9.0 + 27.0 + 16.0 }) * k;
    let mut y = r.center().y - h / 2.0;
    record(p, pos2(cx, y + 29.0 * k), v.wins, &v.label_win, v.win_color, 58.0 * k, 20.0 * k);
    y += 58.0 * k;
    p.line_segment([pos2(cx - 23.0 * k, y + 4.5 * k), pos2(cx + 23.0 * k, y + 4.5 * k)], Stroke::new(1.0, PLATE_LINE));
    y += 11.0 * k;
    record(p, pos2(cx, y + 29.0 * k), v.losses, &v.label_loss, v.loss_color, 58.0 * k, 20.0 * k);
    y += 58.0 * k;
    if !stats.is_empty() {
        y += 9.0 * k;
        let gap = 14.0 * k;
        let widths: Vec<f32> = stats.iter().map(|s| width(p, &s.value, 27.0 * k).max(width(p, &s.label, 13.0 * k))).collect();
        let total: f32 = widths.iter().sum::<f32>() + gap * (stats.len() - 1) as f32;
        let mut x = cx - total / 2.0;
        for (s, w) in stats.iter().zip(widths) {
            let c = pos2(x + w / 2.0, y);
            let val = text(p, c, Align2::CENTER_TOP, &s.value, 27.0 * k, tone_color(s.tone, v));
            text(p, pos2(c.x, val.bottom() + 3.0 * k), Align2::CENTER_TOP, &s.label, 13.0 * k, alpha(TEXT, 0.55));
            x += w + gap;
        }
    }
    if let Some(clock) = &v.overtime {
        ot_badge(p, pos2(cx, r.top() - 4.0 * k), k, v, clock);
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
    let side = r.width() * 0.38;
    let h = r.height() * 0.72;
    let boxes = [Rect::from_min_size(r.min, vec2(side, h)), Rect::from_min_size(pos2(r.right() - side, r.top()), vec2(side, h))];
    let mid = Rect::from_min_max(pos2(boxes[0].right(), r.top()), pos2(boxes[1].left(), boxes[0].bottom()));
    p.rect_filled(mid, 0.0, PLATE);
    let score_w = 70.0 * k;
    for (t, b) in boxes.iter().enumerate() {
        let tm = &v.teams[t];
        p.rect_filled(*b, side_radius(10.0 * k, t == 0), alpha(tm.color, 0.92));
        let (name_pos, name_align, score_c) = if t == 0 {
            (pos2(b.left() + 16.0 * k, b.center().y), Align2::LEFT_CENTER, pos2(b.right() - score_w / 2.0, b.center().y))
        } else {
            (pos2(b.right() - 16.0 * k, b.center().y), Align2::RIGHT_CENTER, pos2(b.left() + score_w / 2.0, b.center().y))
        };
        p.rect_filled(Rect::from_center_size(score_c, vec2(score_w, b.height())), 0.0, Color32::from_black_alpha(70));
        text(p, name_pos, name_align, &fit(p, &tm.name, 26.0 * k, side - score_w - 26.0 * k), 26.0 * k, Color32::WHITE);
        text(p, score_c, Align2::CENTER_CENTER, &tm.score.to_string(), 44.0 * k, Color32::WHITE);
        // points de série sous la boîte de l'équipe
        if v.need > 0 {
            let (d, gap) = (16.0 * k, 6.0 * k);
            let total = v.need as f32 * d + (v.need - 1) as f32 * gap;
            let x0 = if t == 0 { b.right() - score_w - total - 10.0 * k } else { b.left() + score_w + 10.0 * k };
            for i in 0..v.need {
                let pr = Rect::from_min_size(pos2(x0 + i as f32 * (d + gap), b.bottom() + 6.0 * k), vec2(d, 6.0 * k));
                p.rect_filled(pr, 2.0 * k, if i < tm.series_wins { tm.color } else { Color32::from_white_alpha(60) });
            }
        }
    }
    let clock_col = if v.overtime { Color32::from_rgb(0xff, 0xb0, 0x20) } else { Color32::WHITE };
    let has_sub = !v.sub.is_empty();
    text(p, mid.center() - vec2(0.0, if has_sub { 8.0 * k } else { 0.0 }), Align2::CENTER_CENTER, &v.clock, 36.0 * k, clock_col);
    if has_sub {
        text(p, pos2(mid.center().x, mid.bottom() - 5.0 * k), Align2::CENTER_BOTTOM, &v.sub, 13.0 * k, MUTED);
    }
    if !v.line.is_empty() {
        let lr = Rect::from_center_size(pos2(r.center().x, r.bottom() - 10.0 * k), vec2(width(p, &v.line, 15.0 * k) + 28.0 * k, 24.0 * k));
        p.rect_filled(lr, 4.0 * k, PLATE);
        text(p, lr.center(), Align2::CENTER_CENTER, &v.line, 15.0 * k, TEXT);
    }
}

fn boosts(p: &Painter, r: Rect, v: &CasterView, team: usize, k: f32) {
    let row_h = layout::BOOST_ROW.y * k;
    let col = v.teams[team].color;
    for (i, pl) in v.players.iter().filter(|pl| pl.team == team).enumerate() {
        let row = Rect::from_min_size(pos2(r.left(), r.top() + i as f32 * row_h), vec2(r.width(), row_h - 4.0 * k));
        p.rect_filled(row, 6.0 * k, PLATE);
        if pl.target {
            p.rect_stroke(row, 6.0 * k, Stroke::new(2.0 * k, Color32::WHITE), StrokeKind::Inside);
        }
        let dim = if pl.demolished { 0.45 } else { 1.0 };
        let pad = 10.0 * k;
        text(p, pos2(row.left() + pad, row.top() + 13.0 * k), Align2::LEFT_CENTER, &fit(p, &pl.name, 17.0 * k, row.width() - 70.0 * k), 17.0 * k, alpha(TEXT, dim));
        let (bv, bc) = if pl.demolished { (rlui_core::tr!("c.demolished"), Color32::from_rgb(0xff, 0x4d, 0x6d)) } else { (pl.boost.to_string(), TEXT) };
        text(p, pos2(row.right() - pad, row.top() + 13.0 * k), Align2::RIGHT_CENTER, &bv, 17.0 * k, bc);
        let bar = Rect::from_min_size(pos2(row.left() + pad, row.bottom() - 11.0 * k), vec2(row.width() - 2.0 * pad, 5.0 * k));
        p.rect_filled(bar, 2.0 * k, Color32::from_white_alpha(28));
        let fill = Rect::from_min_size(bar.min, vec2(bar.width() * pl.boost as f32 / 100.0, bar.height()));
        p.rect_filled(fill, 2.0 * k, alpha(if pl.supersonic { lighten(col, 0.35) } else { col }, dim));
    }
}

fn target(p: &Painter, r: Rect, v: &CasterView, tp: &TargetView, k: f32) {
    let col = v.teams[tp.team].color;
    p.rect_filled(r, 10.0 * k, PLATE);
    p.rect_filled(Rect::from_min_size(r.min, vec2(6.0 * k, r.height())), side_radius(10.0 * k, true), col);
    // anneau de boost
    let c = pos2(r.left() + 66.0 * k, r.center().y);
    let rad = 40.0 * k;
    p.circle_stroke(c, rad, Stroke::new(8.0 * k, Color32::from_white_alpha(30)));
    if tp.boost > 0 {
        let n = 48;
        let end = 360.0 * tp.boost as f32 / 100.0;
        let pts: Vec<Pos2> = (0..=n)
            .map(|i| {
                let a = (-90.0 + end * i as f32 / n as f32).to_radians();
                pos2(c.x + rad * a.cos(), c.y + rad * a.sin())
            })
            .collect();
        p.add(Shape::line(pts, Stroke::new(8.0 * k, col)));
    }
    text(p, c, Align2::CENTER_CENTER, &tp.boost.to_string(), 28.0 * k, Color32::WHITE);
    let x = r.left() + 124.0 * k;
    text(p, pos2(x, r.top() + 46.0 * k), Align2::LEFT_CENTER, &fit(p, &tp.name, 26.0 * k, 190.0 * k), 26.0 * k, Color32::WHITE);
    text(p, pos2(x, r.top() + 80.0 * k), Align2::LEFT_CENTER, &fit(p, &tp.team_name, 15.0 * k, 190.0 * k), 15.0 * k, MUTED);
    let sx = r.left() + 330.0 * k;
    let cw = (r.right() - 12.0 * k - sx) / tp.stats.len().max(1) as f32;
    for (i, (val, lbl)) in tp.stats.iter().enumerate() {
        let cx = sx + cw * (i as f32 + 0.5);
        text(p, pos2(cx, r.center().y - 8.0 * k), Align2::CENTER_CENTER, &val.to_string(), 24.0 * k, Color32::WHITE);
        text(p, pos2(cx, r.center().y + 18.0 * k), Align2::CENTER_CENTER, &fit(p, lbl, 11.0 * k, cw - 4.0 * k), 11.0 * k, MUTED);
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
    p.rect_filled(r, 10.0 * k, alpha(PLATE, a));
    let tag = Rect::from_min_size(r.min, vec2(200.0 * k, r.height()));
    p.rect_filled(tag, side_radius(10.0 * k, true), alpha(col, a));
    text(p, tag.center(), Align2::CENTER_CENTER, &rlui_core::tr!("c.goal"), 38.0 * k, alpha(Color32::WHITE, a));
    let x = tag.right() + 22.0 * k;
    let scorer = if g.scorer.is_empty() { v.teams[g.team].name.clone() } else { g.scorer.clone() };
    let top = if g.assist.is_empty() { r.center().y } else { r.top() + 40.0 * k };
    text(p, pos2(x, top), Align2::LEFT_CENTER, &scorer, 32.0 * k, alpha(Color32::WHITE, a));
    if !g.assist.is_empty() {
        text(p, pos2(x, r.top() + 78.0 * k), Align2::LEFT_CENTER, &g.assist, 17.0 * k, alpha(MUTED, a));
    }
    if !g.speed.is_empty() {
        text(p, pos2(r.right() - 22.0 * k, r.center().y), Align2::RIGHT_CENTER, &g.speed, 28.0 * k, alpha(Color32::WHITE, a));
    }
}
