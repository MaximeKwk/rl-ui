//! Verre translucide : le fond lumineux de la fenêtre et les surfaces posées dessus (remplissage en dégradé, reflet
//! sur le bord, ombre douce). Le fond est déjà flou, donc une surface translucide suffit à donner l'effet du verre
//! dépoli, sans relire l'image affichée (rien de plus à calculer pour la carte graphique).

use super::style::{is_dark, pal};
use eframe::egui::epaint::{PathStroke, Shadow};
use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, Mesh, Painter, Pos2, Rect, Shape, Ui, pos2, vec2};
use std::f32::consts::{FRAC_PI_2, PI};

/// Halos du fond : centre et rayon (en part de la fenêtre), force, citron ou violet.
const GLOWS: [(f32, f32, f32, f32, bool); 4] = [(0.0, -0.06, 0.42, 0.80, true), (1.02, 0.02, 0.52, 0.90, false), (0.66, 1.18, 0.54, 0.85, false), (0.10, 0.92, 0.34, 0.28, false)];

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Couleur du fond en un point (coordonnées de 0 à 1).
fn backdrop_color(x: f32, y: f32) -> Color32 {
    let p = pal();
    GLOWS.iter().fold(p.desk, |c, (cx, cy, r, k, lime)| {
        let d2 = ((x - cx).powi(2) + ((y - cy) * 0.8).powi(2)) / (r * r);
        lerp(c, if *lime { p.glow_lime } else { p.glow_violet }, k * (-d2 * 1.6).exp())
    })
}

/// Fond de la fenêtre : une grille de couleurs interpolées par la carte graphique.
pub fn backdrop(painter: &Painter, rect: Rect) {
    const NX: u32 = 28;
    const NY: u32 = 18;
    let mut mesh = Mesh::default();
    for j in 0..=NY {
        for i in 0..=NX {
            let (x, y) = (i as f32 / NX as f32, j as f32 / NY as f32);
            mesh.colored_vertex(rect.min + vec2(x * rect.width(), y * rect.height()), backdrop_color(x, y));
            if i > 0 && j > 0 {
                let k = j * (NX + 1) + i;
                mesh.add_triangle(k, k - 1, k - NX - 1);
                mesh.add_triangle(k - 1, k - NX - 2, k - NX - 1);
            }
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// Fondu du contenu qui défile vers le fond, au ras de la barre du haut (`down`) ou du bas : le fond est redessiné
/// par-dessus, opaque au bord et transparent `h` points plus loin.
pub fn fade(painter: &Painter, window: Rect, edge: f32, h: f32, down: bool) {
    const N: u32 = 28;
    let far = if down { edge + h } else { edge - h };
    let mut mesh = Mesh::default();
    for i in 0..=N {
        let u = i as f32 / N as f32;
        let x = window.left() + u * window.width();
        mesh.colored_vertex(pos2(x, edge), backdrop_color(u, (edge - window.top()) / window.height()));
        mesh.colored_vertex(pos2(x, far), Color32::TRANSPARENT);
        if i > 0 {
            let k = i * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// Contour d'un rectangle arrondi, dans le sens horaire.
fn outline(rect: Rect, r: f32) -> Vec<Pos2> {
    let r = r.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let steps = (r / 2.0).ceil().clamp(4.0, 12.0) as usize;
    let corners = [(rect.min.x + r, rect.min.y + r, PI), (rect.max.x - r, rect.min.y + r, PI + FRAC_PI_2), (rect.max.x - r, rect.max.y - r, 0.0), (rect.min.x + r, rect.max.y - r, FRAC_PI_2)];
    let mut pts = Vec::with_capacity(corners.len() * (steps + 1));
    for (x, y, a0) in corners {
        for i in 0..=steps {
            let a = a0 + i as f32 / steps as f32 * FRAC_PI_2;
            pts.push(pos2(x + a.cos() * r, y + a.sin() * r));
        }
    }
    pts
}

/// Surface en verre. `tint` : couleur ajoutée au remplissage (transparent : aucune).
pub fn surface(rect: Rect, radius: f32, shadow: bool, tint: Color32) -> Shape {
    let p = pal();
    let mut out = Vec::with_capacity(4);
    // en sombre, l'ombre assombrit le fond sous toute la surface (le texte reste lisible sur les halos) ; en clair,
    // c'est une ombre portée douce
    if shadow && is_dark() {
        out.push(Shape::rect_filled(rect, CornerRadius::same(radius as u8), p.shadow));
    } else if shadow {
        out.push(Shadow { offset: [0, 10], blur: 30, spread: 0, color: p.shadow }.as_shape(rect.shrink(4.0), CornerRadius::same(radius as u8)).into());
    }
    let pts = outline(rect.shrink(0.5), radius);
    let mut mesh = Mesh::default();
    let color = |y: f32| lerp(p.glass_top, p.glass_bottom, ((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0));
    mesh.colored_vertex(rect.center(), color(rect.center().y));
    for pt in &pts {
        mesh.colored_vertex(*pt, color(pt.y));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    out.push(Shape::mesh(mesh));
    if tint != Color32::TRANSPARENT {
        out.push(Shape::rect_filled(rect, CornerRadius::same(radius as u8), tint));
    }
    // le reflet : vif en haut à gauche, éteint au milieu, rallumé en bas à droite
    let (hi, lo) = (p.rim, p.rim_low);
    let rim = PathStroke::new_uv(1.0, move |b, pt| {
        let (u, v) = ((pt.x - b.left()) / b.width().max(1.0), (pt.y - b.top()) / b.height().max(1.0));
        let near = (1.0 - (u * 0.6 + v * 1.4)).max(0.0);
        let far = ((u * 0.6 + v * 1.4) - 1.6).max(0.0) * 1.2;
        lerp(lo, hi, (near.powf(1.6) + far).min(1.0))
    });
    out.push(Shape::closed_line(pts, rim));
    Shape::Vec(out)
}

/// Contenu posé sur une surface en verre (peinte après coup, une fois sa hauteur connue).
pub fn show<R>(ui: &mut Ui, radius: f32, margin: Margin, tint: Color32, shadow: bool, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let idx = ui.painter().add(Shape::Noop);
    let r = Frame::new().inner_margin(margin).show(ui, add);
    if ui.is_rect_visible(r.response.rect) {
        ui.painter().set(idx, surface(r.response.rect, radius, shadow, tint));
    }
    r
}
