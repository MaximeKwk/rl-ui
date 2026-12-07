//! Placement de l'overlay en jeu : zone de jeu × échelle × disposition → rectangles (en points egui, dans le
//! repère de la fenêtre de l'overlay, qui couvre exactement la zone de jeu). Fonctions pures, testées.
//!
//! Les mesures du HUD de Rocket League sont données pour un écran de 1920 × 1080 (comme dans
//! `web/overlay/counter.js`) ; le HUD du jeu suit la hauteur de l'image : l'échelle de base est
//! `min(largeur / 1920, hauteur / 1080)`.

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

use super::view::{Corner, CounterLayout};

pub const REF_W: f32 = 1920.0;
pub const REF_H: f32 = 1080.0;
/// Jauge de boost du jeu : distance de son centre aux bords droit et bas, rayon extérieur.
pub const GAUGE_RIGHT: f32 = 156.0;
pub const GAUGE_BOTTOM: f32 = 150.0;
pub const GAUGE_RADIUS: f32 = 118.0;
/// Panneau « boost » : écart avec la jauge, hauteur au-dessus / en dessous du centre, largeur de la colonne V/D.
pub const PANEL_GAP: f32 = 12.0;
pub const PANEL_TOP: f32 = 118.0;
pub const PANEL_BOTTOM: f32 = 100.0;
pub const PANEL_WIDTH: f32 = 128.0;
/// Marge des dispositions horizontale et verticale avec le coin de la zone de jeu.
pub const MARGIN: f32 = 24.0;

/// Échelle du HUD du jeu pour cette zone (1 en 1080p).
pub fn hud_scale(area: Rect) -> f32 {
    (area.width() / REF_W).min(area.height() / REF_H).max(0.05)
}

/// Géométrie du compteur collé à la jauge de boost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoostGeom {
    /// Rectangle englobant du panneau
    pub rect: Rect,
    /// Échelle (points par pixel de référence)
    pub k: f32,
    /// Centre de la jauge du jeu
    pub center: Pos2,
    /// Rayon du bord droit du panneau (arc concentrique à la jauge)
    pub radius: f32,
}

impl BoostGeom {
    /// Abscisse du bord droit (l'arc) à l'ordonnée `y`.
    pub fn arc_x(&self, y: f32) -> f32 {
        let dy = (y - self.center.y).clamp(-self.radius, self.radius);
        self.center.x - (self.radius * self.radius - dy * dy).sqrt()
    }

    /// Point à la distance `r` du centre de la jauge, à l'angle `deg` (degrés, 0 = droite, sens horaire à l'écran).
    pub fn arc_point(&self, deg: f32, r: f32) -> Pos2 {
        let a = deg.to_radians();
        pos2(self.center.x + r * a.cos(), self.center.y + r * a.sin())
    }

    /// Angles (degrés, dans [0, 360[) des extrémités haute et basse de l'arc.
    pub fn arc_angles(&self) -> (f32, f32) {
        let ang = |y: f32| (y - self.center.y).atan2(self.arc_x(y) - self.center.x).to_degrees().rem_euclid(360.0);
        (ang(self.rect.top()), ang(self.rect.bottom()))
    }
}

/// Panneau « boost » : `scale` = `ingame.scale` (suit l'échelle de l'interface du jeu), `offset` = calibrage
/// `overlay.boostX` / `boostY` en pixels de référence (le même que la source OBS).
pub fn boost_panel(area: Rect, scale: f32, offset: Vec2) -> BoostGeom {
    let vs = hud_scale(area);
    let k = vs * scale.max(0.1);
    let r = GAUGE_RADIUS + PANEL_GAP;
    let x0 = (r * r - PANEL_TOP * PANEL_TOP).sqrt();
    let center = pos2(area.right() - GAUGE_RIGHT * k + offset.x * vs, area.bottom() - GAUGE_BOTTOM * k + offset.y * vs);
    let left = center.x - (r + PANEL_WIDTH) * k;
    let rect = Rect::from_min_max(pos2(left, center.y - PANEL_TOP * k), pos2(center.x - x0 * k, center.y + PANEL_BOTTOM * k));
    BoostGeom { rect, k, center, radius: r * k }
}

/// Taille du compteur horizontal / vertical en pixels de référence, selon le nombre de statistiques.
pub fn counter_size(layout: CounterLayout, stats: usize) -> Vec2 {
    let n = stats as f32;
    match layout {
        CounterLayout::Vertical => vec2(168.0, 112.0 + 54.0 * n),
        _ => vec2(212.0 + 104.0 * n, 76.0),
    }
}

/// Rectangle du compteur horizontal / vertical, dans le coin choisi.
pub fn counter_rect(area: Rect, layout: CounterLayout, corner: Corner, scale: f32, stats: usize) -> Rect {
    let k = hud_scale(area) * scale.max(0.1);
    let size = counter_size(layout, stats) * k;
    let m = MARGIN * k;
    let x = match corner {
        Corner::TopLeft | Corner::BottomLeft => area.left() + m,
        Corner::TopRight | Corner::BottomRight => area.right() - m - size.x,
    };
    let y = match corner {
        Corner::TopLeft | Corner::TopRight => area.top() + m,
        Corner::BottomLeft | Corner::BottomRight => area.bottom() - m - size.y,
    };
    Rect::from_min_size(pos2(x, y), size)
}

/// Emplacements du HUD caster.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CasterGeom {
    pub k: f32,
    /// Tableau des scores, en haut au centre
    pub bug: Rect,
    /// Boosts des joueurs : équipe bleue à gauche, orange à droite
    pub boosts: [Rect; 2],
    /// Joueur suivi, en bas à gauche
    pub target: Rect,
    /// Bandeau de but, au centre bas
    pub goal: Rect,
}

pub const BUG: Vec2 = vec2(820.0, 96.0);
pub const BOOST_ROW: Vec2 = vec2(300.0, 46.0);
pub const TARGET: Vec2 = vec2(600.0, 124.0);
pub const GOAL: Vec2 = vec2(780.0, 112.0);

/// HUD caster pour `rows` joueurs par équipe au plus.
pub fn caster_layout(area: Rect, scale: f32, rows: usize) -> CasterGeom {
    let k = hud_scale(area) * scale.max(0.1);
    let m = MARGIN * k;
    let c = area.center();
    let bug = Rect::from_center_size(pos2(c.x, area.top() + 16.0 * k + BUG.y * k / 2.0), BUG * k);
    let h = BOOST_ROW.y * k * rows.max(1) as f32;
    let top = area.top() + area.height() * 0.30;
    let boosts = [
        Rect::from_min_size(pos2(area.left() + m, top), vec2(BOOST_ROW.x * k, h)),
        Rect::from_min_size(pos2(area.right() - m - BOOST_ROW.x * k, top), vec2(BOOST_ROW.x * k, h)),
    ];
    let target = Rect::from_min_size(pos2(area.left() + m, area.bottom() - m - TARGET.y * k), TARGET * k);
    let goal = Rect::from_center_size(pos2(c.x, area.top() + area.height() * 0.70), GOAL * k);
    CasterGeom { k, bug, boosts, target, goal }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.05
    }

    fn area(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    #[test]
    fn echelle_du_hud() {
        assert!(close(hud_scale(area(0.0, 0.0, 1920.0, 1080.0)), 1.0));
        assert!(close(hud_scale(area(0.0, 0.0, 2560.0, 1440.0)), 4.0 / 3.0));
        // écran large (21:9) : le HUD suit la hauteur
        assert!(close(hud_scale(area(0.0, 0.0, 2560.0, 1080.0)), 1.0));
        // fenêtre 1280 × 720
        assert!(close(hud_scale(area(0.0, 0.0, 1280.0, 720.0)), 2.0 / 3.0));
    }

    #[test]
    fn panneau_colle_a_la_jauge() {
        let g = boost_panel(area(0.0, 0.0, 1920.0, 1080.0), 1.0, Vec2::ZERO);
        assert!(close(g.center.x, 1764.0) && close(g.center.y, 930.0));
        assert!(close(g.radius, 130.0));
        // valeurs du compteur web : largeur cx - x0, hauteur 218, bord bas à 50 px du bas
        let x0 = (130.0f32 * 130.0 - 118.0 * 118.0).sqrt();
        assert!(close(g.rect.width(), 258.0 - x0), "{}", g.rect.width());
        assert!(close(g.rect.height(), 218.0));
        assert!(close(g.rect.bottom(), 1030.0) && close(g.rect.top(), 812.0));
        assert!(close(g.rect.right(), 1764.0 - x0));
        // l'arc touche le coin haut droit et passe à 130 px du centre au milieu
        assert!(close(g.arc_x(g.rect.top()), g.rect.right()));
        assert!(close(g.arc_x(930.0), 1634.0));
        assert!(g.arc_x(g.rect.bottom()) < g.rect.right());
        let (a_top, a_bot) = g.arc_angles();
        assert!(a_top > 180.0 && a_top < 270.0 && a_bot > 90.0 && a_bot < 180.0, "{a_top} {a_bot}");

        // zone de jeu décalée (fenêtre), 1440p, échelle de l'interface 0,8, calibrage
        let g = boost_panel(area(100.0, 50.0, 2560.0, 1440.0), 0.8, vec2(10.0, -6.0));
        let vs = 4.0 / 3.0;
        let k = vs * 0.8;
        assert!(close(g.k, k));
        assert!(close(g.center.x, 100.0 + 2560.0 - 156.0 * k + 10.0 * vs));
        assert!(close(g.center.y, 50.0 + 1440.0 - 150.0 * k - 6.0 * vs));
        assert!(close(g.rect.height(), 218.0 * k));
    }

    #[test]
    fn compteur_dans_les_coins() {
        let a = area(0.0, 0.0, 1920.0, 1080.0);
        let r = counter_rect(a, CounterLayout::Horizontal, Corner::TopLeft, 1.0, 3);
        assert_eq!(r, Rect::from_min_size(pos2(24.0, 24.0), vec2(212.0 + 312.0, 76.0)));
        let r = counter_rect(a, CounterLayout::Horizontal, Corner::BottomRight, 1.0, 3);
        assert!(close(r.right(), 1896.0) && close(r.bottom(), 1056.0));
        let r = counter_rect(a, CounterLayout::Vertical, Corner::TopRight, 1.5, 2);
        assert!(close(r.width(), 168.0 * 1.5) && close(r.height(), (112.0 + 108.0) * 1.5));
        assert!(close(r.right(), 1920.0 - 36.0) && close(r.top(), 36.0));
        // 720p décalé : tout suit l'échelle et le décalage
        let a = area(300.0, 200.0, 1280.0, 720.0);
        let r = counter_rect(a, CounterLayout::Horizontal, Corner::BottomLeft, 1.0, 0);
        assert!(close(r.left(), 316.0) && close(r.bottom(), 904.0) && close(r.height(), 76.0 * 2.0 / 3.0));
        assert!(a.contains_rect(r));
    }

    #[test]
    fn hud_caster_dans_la_zone() {
        for a in [area(0.0, 0.0, 1920.0, 1080.0), area(50.0, 80.0, 1280.0, 720.0), area(0.0, 0.0, 3440.0, 1440.0)] {
            let g = caster_layout(a, 1.0, 3);
            for r in [g.bug, g.boosts[0], g.boosts[1], g.target, g.goal] {
                assert!(a.contains_rect(r), "{r:?} hors de {a:?}");
            }
            assert!(close(g.bug.center().x, a.center().x));
            assert!(!g.boosts[0].intersects(g.boosts[1]) && !g.bug.intersects(g.target));
            assert!(close(g.boosts[0].height(), 3.0 * BOOST_ROW.y * g.k));
        }
    }
}
