//! Points de départ de l'éditeur de thèmes : des compositions prêtes à modifier (copie de `core/themeStarters.js`).
//! Toile = taille conseillée de la source OBS du compteur (1000 × 220) sauf pour le modèle vertical.

use crate::compose::Tr;
use crate::jsval::spread;
use crate::util::{js_round, num_value};
use serde_json::{Value, json};

pub const STARTER_IDS: &[&str] = &["signature", "bar", "vertical", "blank"];
/// Overlays autres que le compteur qui ont un point de départ (dans l'ordre de la v2).
pub const OVERLAY_STARTERS: &[&str] = &["alerts", "history", "summary", "boost", "caster"];

const PLATE: &str = "#0a0f11";

/// Fabrique des éléments : `line` = nom des traits de séparation, dans la langue de l'app.
struct K<'a> {
    tr: Tr<'a>,
    line: String,
}

fn n(x: f64) -> Value {
    num_value(x)
}

impl K<'_> {
    fn t(&self, k: &str) -> String {
        (self.tr)(k, &[])
    }
    fn bx(&self, name: &str, x: f64, y: f64, w: f64, h: f64, o: Value) -> Value {
        spread(&json!({ "type": "box", "name": name, "x": n(x), "y": n(y), "w": n(w), "h": n(h), "fill": PLATE, "fillOpacity": 0.94 }), &o)
    }
    fn line(&self, x: f64, y: f64, w: f64, h: f64) -> Value {
        json!({ "type": "box", "name": self.line, "x": n(x), "y": n(y), "w": n(w), "h": n(h), "fill": "white", "fillOpacity": 0.12 })
    }
    #[allow(clippy::too_many_arguments)]
    fn value(&self, name: &str, bind: &str, x: f64, y: f64, w: f64, h: f64, o: Value) -> Value {
        spread(
            &json!({ "type": "value", "name": name, "bind": bind, "x": n(x), "y": n(y), "w": n(w), "h": n(h), "font": "Unbounded", "size": 24, "weight": 700, "color": "white", "align": "center" }),
            &o,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn text(&self, name: &str, t: &str, x: f64, y: f64, w: f64, h: f64, o: Value) -> Value {
        spread(
            &json!({ "type": "text", "name": name, "text": t, "x": n(x), "y": n(y), "w": n(w), "h": n(h), "font": "Onest", "size": 13, "weight": 500, "color": "white", "align": "center", "opacity": 0.62 }),
            &o,
        )
    }

    /// Badge « OVERTIME +0:37 » et mode de jeu : n'apparaissent qu'en partie
    fn live_tags(&self, x: f64, y: f64, right: f64) -> Vec<Value> {
        vec![
            self.bx(&self.t("cmp.n.modeTag"), x, y, 170.0, 28.0, json!({ "radius": 8, "when": "match" })),
            self.value(&self.t("cmp.n.mode"), "mode", x + 8.0, y, 154.0, 28.0, json!({ "font": "Onest", "size": 14, "weight": 600, "when": "match" })),
            self.bx(&self.t("cmp.n.otBadge"), right - 178.0, y, 178.0, 28.0, json!({ "fill": "ot", "fillOpacity": 1, "radius": 8, "when": "overtime" })),
            self.text(
                "OVERTIME",
                "OVERTIME",
                right - 170.0,
                y,
                100.0,
                28.0,
                json!({ "font": "Unbounded", "size": 12, "weight": 700, "color": "black", "align": "left", "opacity": 1, "when": "overtime" }),
            ),
            self.value(&self.t("cmp.n.clock"), "clock", right - 70.0, y, 62.0, 28.0, json!({ "size": 13, "color": "black", "align": "right", "when": "overtime" })),
        ]
    }

    fn cell(&self, key: &str, bind: &str, x: f64, y: f64, w: f64, o: Value) -> Vec<Value> {
        let cap = self.t(&format!("cmp.cap.{key}"));
        vec![self.value(&self.t(&format!("cmp.n.{key}")), bind, x, y, w, 30.0, spread(&json!({ "size": 23 }), &o)), self.text(&cap, &cap, x, y + 34.0, w, 18.0, json!({}))]
    }

    fn signature(&self) -> Value {
        let y = 56.0;
        let mut e = self.live_tags(34.0, 24.0, 644.0);
        e.push(self.bx(&self.t("cmp.n.plate"), 18.0, y, 642.0, 86.0, json!({ "radius": 16, "cut": 22 })));
        e.push(self.value(&self.t("cmp.n.wins"), "wins", 34.0, y, 74.0, 86.0, json!({ "size": 46, "color": "win", "align": "right" })));
        e.push(self.value(&self.t("cmp.n.labelWin"), "labelWin", 112.0, y + 44.0, 30.0, 22.0, json!({ "font": "Onest", "size": 17, "color": "win", "align": "left", "opacity": 0.75 })));
        e.push(self.line(150.0, y + 23.0, 1.0, 40.0));
        e.push(self.value(&self.t("cmp.n.losses"), "losses", 158.0, y, 74.0, 86.0, json!({ "size": 46, "color": "loss", "align": "right" })));
        e.push(self.value(&self.t("cmp.n.labelLoss"), "labelLoss", 236.0, y + 44.0, 30.0, 22.0, json!({ "font": "Onest", "size": 17, "color": "loss", "align": "left", "opacity": 0.75 })));
        e.push(self.line(276.0, y + 14.0, 1.0, 58.0));
        e.extend(self.cell("winRate", "winRate", 277.0, y + 17.0, 92.0, json!({})));
        e.push(self.line(369.0, y + 14.0, 1.0, 58.0));
        e.extend(self.cell("streak", "streak", 370.0, y + 17.0, 92.0, json!({ "color": "auto" })));
        e.push(self.line(461.0, y + 14.0, 1.0, 58.0));
        e.extend(self.cell("ot", "otRecord", 462.0, y + 17.0, 92.0, json!({})));
        e.push(self.line(553.0, y + 14.0, 1.0, 58.0));
        e.extend(self.cell("mmr", "mmrDelta", 554.0, y + 17.0, 92.0, json!({ "color": "auto" })));
        json!({ "width": 1000, "height": 220, "elements": e })
    }

    fn bar(&self) -> Value {
        let y = 60.0;
        let mut e = self.live_tags(34.0, 28.0, 610.0);
        e.push(self.bx(&self.t("cmp.n.plate"), 18.0, y, 608.0, 60.0, json!({ "radius": 30 })));
        e.push(self.value(&self.t("cmp.n.record"), "record", 40.0, y, 150.0, 60.0, json!({ "size": 28, "align": "left" })));
        e.push(self.line(196.0, y + 14.0, 1.0, 32.0));
        e.push(self.value(&self.t("cmp.n.winRate"), "winRate", 208.0, y, 86.0, 60.0, json!({ "size": 20 })));
        e.push(self.line(304.0, y + 14.0, 1.0, 32.0));
        e.push(json!({ "type": "results", "name": self.t("cmp.n.results"), "x": 320, "y": n(y + 14.0), "w": 284, "h": 32, "count": 10, "gap": 4, "radius": 7 }));
        json!({ "width": 1000, "height": 220, "elements": e })
    }

    fn vertical(&self) -> Value {
        let w = 180.0;
        let mut e = vec![
            self.bx(&self.t("cmp.n.plate"), 20.0, 20.0, w, 430.0, json!({ "radius": 18, "cut": 24 })),
            self.value(&self.t("cmp.n.wins"), "wins", 20.0, 36.0, w, 64.0, json!({ "size": 50, "color": "win" })),
            self.value(&self.t("cmp.n.labelWin"), "labelWin", 20.0, 100.0, w, 20.0, json!({ "font": "Onest", "size": 16, "color": "win", "opacity": 0.75 })),
            self.line(70.0, 134.0, 80.0, 1.0),
            self.value(&self.t("cmp.n.losses"), "losses", 20.0, 146.0, w, 64.0, json!({ "size": 50, "color": "loss" })),
            self.value(&self.t("cmp.n.labelLoss"), "labelLoss", 20.0, 210.0, w, 20.0, json!({ "font": "Onest", "size": 16, "color": "loss", "opacity": 0.75 })),
            json!({ "type": "bar", "name": self.t("cmp.n.bar"), "x": 44, "y": 246, "w": n(w - 48.0), "h": 8, "radius": 4, "gap": 2 }),
        ];
        e.extend(self.cell("winRate", "winRate", 20.0, 272.0, w, json!({})));
        e.push(self.line(44.0, 334.0, w - 48.0, 1.0));
        e.extend(self.cell("streak", "streak", 20.0, 346.0, w / 2.0, json!({ "color": "auto" })));
        e.extend(self.cell("mmr", "mmrDelta", 20.0 + w / 2.0, 346.0, w / 2.0, json!({ "color": "auto" })));
        e.push(self.bx(&self.t("cmp.n.otBadge"), 20.0, 412.0, w, 26.0, json!({ "fill": "ot", "fillOpacity": 1, "radius": 0, "when": "overtime" })));
        e.push(self.value(&self.t("cmp.n.clock"), "clock", 20.0, 412.0, w, 26.0, json!({ "size": 13, "color": "black", "prefix": "OT ", "when": "overtime" })));
        json!({ "width": 220, "height": 470, "elements": e })
    }

    fn blank(&self) -> Value {
        json!({
            "width": 1000, "height": 220,
            "elements": [
                self.bx(&self.t("cmp.n.plate"), 18.0, 56.0, 320.0, 86.0, json!({ "radius": 16 })),
                self.value(&self.t("cmp.n.record"), "record", 18.0, 56.0, 320.0, 86.0, json!({ "size": 40 })),
            ]
        })
    }

    /// Un bandeau au centre de l'écran : barre de la couleur de l'alerte, titre, puis le détail de la partie.
    fn alerts(&self) -> Value {
        let (x, y) = (360.0, 420.0);
        let chip = json!({ "font": "Onest", "size": 28, "weight": 700, "align": "left" });
        let ch = |o: Value| spread(&chip, &o);
        let e = vec![
            self.bx(&self.t("cmp.n.plate"), x, y, 1200.0, 240.0, json!({ "cut": 28, "shadow": "strong" })),
            self.bx(&self.t("cmp.n.eventBar"), x, y, 16.0, 240.0, json!({ "fill": "event", "fillOpacity": 1 })),
            self.value(&self.t("cmp.n.alertDetail"), "alertDetail", x + 60.0, y + 24.0, 1080.0, 36.0, ch(json!({ "size": 26, "opacity": 0.62 }))),
            self.value(&self.t("cmp.n.alertTitle"), "alertTitle", x + 60.0, y + 58.0, 1080.0, 108.0, json!({ "size": 92, "weight": 800, "color": "event", "align": "left", "fit": true })),
            self.line(x + 60.0, y + 176.0, 1080.0, 1.0),
            self.value(&self.t("cmp.n.record"), "record", x + 60.0, y + 186.0, 300.0, 44.0, ch(json!({ "prefix": format!("{} ", self.t("al.session")) }))),
            self.value(&self.t("cmp.n.matchScore"), "matchScore", x + 370.0, y + 186.0, 170.0, 44.0, json!({ "size": 32, "weight": 800, "align": "left", "when": "matchScore" })),
            self.value(&self.t("cmp.n.matchMmr"), "matchMmr", x + 550.0, y + 186.0, 230.0, 44.0, ch(json!({ "color": "auto", "suffix": " MMR", "when": "matchMmr" }))),
            self.text(&self.t("cmp.n.nextGoal"), &self.t("al.nextGoal"), x + 550.0, y + 186.0, 420.0, 44.0, ch(json!({ "color": "ot", "opacity": 1, "when": "alertOt", "fit": true }))),
            self.value(&self.t("cmp.n.matchOt"), "matchOt", x + 790.0, y + 186.0, 180.0, 44.0, ch(json!({ "color": "ot", "prefix": "OT ", "when": "alertOtEnd" }))),
            self.text("MVP", "MVP", x + 1000.0, y + 186.0, 140.0, 44.0, ch(json!({ "color": "ot", "opacity": 1, "align": "right", "when": "alertMvp" }))),
        ];
        json!({ "width": 1920, "height": 1080, "enter": "slide", "elements": e })
    }

    fn history(&self) -> Value {
        let recent = self.t("ov.recent");
        json!({
            "width": 700, "height": 90,
            "elements": [
                self.bx(&self.t("cmp.n.plate"), 10.0, 12.0, 566.0, 66.0, json!({ "radius": 12, "cut": 16 })),
                self.text(&recent, &recent, 28.0, 12.0, 104.0, 66.0, json!({ "size": 18, "weight": 700, "align": "left", "opacity": 0.55, "fit": true })),
                { "type": "results", "name": self.t("cmp.n.results"), "x": 140, "y": 24, "w": 418, "h": 42, "count": 10, "gap": 6, "radius": 5 },
            ]
        })
    }

    fn summary(&self) -> Value {
        let x = 510.0;
        let tile = |i: f64, row: f64, key: &str, bind: &str, o: Value| {
            let (tx, ty) = (x + i * 230.0, 566.0 + row * 126.0);
            let cap = self.t(&format!("cmp.cap.{key}"));
            vec![
                self.bx(&self.t("cmp.n.tile"), tx, ty, 210.0, 110.0, json!({ "fill": "white", "fillOpacity": 0.05, "radius": 14 })),
                self.value(&self.t(&format!("cmp.n.{key}")), bind, tx, ty + 14.0, 210.0, 50.0, spread(&json!({ "size": 38 }), &o)),
                self.text(&cap, &cap, tx, ty + 70.0, 210.0, 24.0, json!({ "size": 16 })),
            ]
        };
        let (recap, wins, losses, wr) = (self.t("ov.recap"), self.t("ov.wins"), self.t("ov.losses"), self.t("cmp.cap.winRate"));
        let mut e = vec![
            self.bx(&self.t("cmp.n.plate"), 460.0, 180.0, 1000.0, 720.0, json!({ "radius": 24, "cut": 40, "shadow": "strong" })),
            self.text(&recap, &recap, x, 214.0, 560.0, 56.0, json!({ "font": "Unbounded", "size": 34, "weight": 700, "align": "left", "opacity": 1, "fit": true })),
            self.value(&self.t("cmp.n.player"), "player", 1110.0, 214.0, 300.0, 56.0, json!({ "font": "Onest", "size": 24, "weight": 600, "align": "right", "opacity": 0.6, "fit": true })),
            self.value(&self.t("cmp.n.wins"), "wins", 540.0, 300.0, 280.0, 150.0, json!({ "size": 130, "weight": 800, "color": "win" })),
            self.text(&wins, &wins, 540.0, 452.0, 280.0, 30.0, json!({ "size": 20, "color": "win", "opacity": 0.8 })),
            self.text("–", "–", 820.0, 300.0, 80.0, 150.0, json!({ "font": "Unbounded", "size": 70, "weight": 500, "opacity": 0.35 })),
            self.value(&self.t("cmp.n.losses"), "losses", 900.0, 300.0, 280.0, 150.0, json!({ "size": 130, "weight": 800, "color": "loss" })),
            self.text(&losses, &losses, 900.0, 452.0, 280.0, 30.0, json!({ "size": 20, "color": "loss", "opacity": 0.8 })),
            self.line(1200.0, 320.0, 1.0, 150.0),
            self.value(&self.t("cmp.n.winRate"), "winRate", 1210.0, 336.0, 200.0, 80.0, json!({ "size": 54 })),
            self.text(&wr, &wr, 1210.0, 420.0, 200.0, 28.0, json!({ "size": 18 })),
            json!({ "type": "bar", "name": self.t("cmp.n.bar"), "x": n(x), "y": 512, "w": 900, "h": 12, "radius": 6, "gap": 4 }),
        ];
        e.extend(tile(0.0, 0.0, "bestStreak", "bestStreak", json!({})));
        e.extend(tile(1.0, 0.0, "ot", "otRecord", json!({ "color": "ot" })));
        e.extend(tile(2.0, 0.0, "mvps", "mvps", json!({})));
        e.extend(tile(3.0, 0.0, "timePlayed", "timePlayed", json!({})));
        e.extend(tile(0.0, 1.0, "goals", "goals", json!({})));
        e.extend(tile(1.0, 1.0, "assists", "assists", json!({})));
        e.extend(tile(2.0, 1.0, "saves", "saves", json!({})));
        e.extend(tile(3.0, 1.0, "mmr", "mmrDelta", json!({ "color": "auto" })));
        e.push(json!({ "type": "results", "name": self.t("cmp.n.results"), "x": n(x), "y": 828, "w": 900, "h": 40, "count": 14, "gap": 8, "radius": 6 }));
        json!({ "width": 1920, "height": 1080, "elements": e })
    }

    /// Compteur « Boost » : la plaque collée à gauche de la jauge de boost du jeu.
    fn boost(&self) -> Value {
        let (w, h) = (480.0, 320.0);
        let (gx, gy) = (w - 156.0, h - 150.0);
        let r = 130.0; // rayon de la jauge + écart
        let px = gx - r - 128.0; // bord gauche de la plaque
        let py = gy - 118.0;
        let f = json!({ "font": "Barlow Condensed" });
        let ff = |o: Value| spread(&f, &o);
        let deg = |x: f64, y: f64| (f64::atan2(x, -y) * 180.0 / std::f64::consts::PI + 360.0) % 360.0;
        let a0 = deg(-(r * r - 100.0 * 100.0_f64).sqrt(), 100.0); // bas de la plaque
        let a1 = deg(-(r * r - 118.0 * 118.0_f64).sqrt(), -118.0); // haut de la plaque
        let step = (a1 - a0) / 8.0;
        let stat = |i: f64, key: &str, bind: &str, cap: &str| {
            vec![
                self.value(&self.t(&format!("cmp.n.{key}")), bind, px + 1.0 + i * 64.0, py + 155.0, 62.0, 28.0, ff(json!({ "size": 27, "weight": 800, "color": "auto", "fit": true }))),
                self.text(cap, cap, px + 1.0 + i * 64.0, py + 185.0, 62.0, 14.0, ff(json!({ "size": 13, "weight": 600, "opacity": 0.55, "fit": true }))),
            ]
        };
        let mut e = vec![
            // (la plaque dépasse sous la jauge : la découpe autour de la jauge lui donne son bord arrondi)
            self.bx(&self.t("cmp.n.plate"), px, py, 234.0, 218.0, json!({ "radius": 14 })),
            json!({ "type": "arc", "name": self.t("cmp.n.rim"), "x": n(gx - r - 3.0), "y": n(gy - r - 3.0), "w": n(2.0 * r + 6.0), "h": n(2.0 * r + 6.0), "from": n(js_round(a0)), "to": n(js_round(a1)), "thickness": 3, "color": "team" }),
            json!({ "type": "arc", "name": self.t("cmp.n.ticks"), "x": n(gx - r - 11.0), "y": n(gy - r - 11.0), "w": n(2.0 * r + 22.0), "h": n(2.0 * r + 22.0), "from": n(js_round(a0 + step)), "to": n(js_round(a1 - step)), "thickness": 7, "ticks": 7, "tickW": 2.2, "color": "team", "opacity": 0.85 }),
            self.value(&self.t("cmp.n.wins"), "wins", px + 4.0, py + 18.0, 82.0, 60.0, ff(json!({ "size": 58, "weight": 800, "color": "win", "align": "right" }))),
            self.value(&self.t("cmp.n.labelWin"), "labelWin", px + 91.0, py + 44.0, 34.0, 26.0, ff(json!({ "size": 20, "weight": 700, "color": "win", "align": "left", "opacity": 0.7 }))),
            self.bx(&self.line, px + 41.0, py + 82.0, 46.0, 1.0, json!({ "fill": "white", "fillOpacity": 0.14 })),
            self.value(&self.t("cmp.n.losses"), "losses", px + 4.0, py + 88.0, 82.0, 60.0, ff(json!({ "size": 58, "weight": 800, "color": "loss", "align": "right" }))),
            self.value(&self.t("cmp.n.labelLoss"), "labelLoss", px + 91.0, py + 114.0, 34.0, 26.0, ff(json!({ "size": 20, "weight": 700, "color": "loss", "align": "left", "opacity": 0.7 }))),
        ];
        e.extend(stat(0.0, "mmr", "mmrDelta", "MMR"));
        e.extend(stat(1.0, "streak", "streak", &self.t("ov.streak")));
        e.push(self.bx(&self.t("cmp.n.otBadge"), px - 11.0, py - 32.0, 150.0, 27.0, json!({ "fill": "ot", "fillOpacity": 1, "when": "overtime" })));
        e.push(self.text("OVERTIME", "OVERTIME", px - 2.0, py - 32.0, 84.0, 27.0, ff(json!({ "size": 17, "weight": 800, "color": "#1b1000", "align": "left", "opacity": 1, "when": "overtime" }))));
        e.push(self.value(&self.t("cmp.n.clock"), "clock", px + 84.0, py - 32.0, 48.0, 27.0, ff(json!({ "size": 17, "weight": 800, "color": "#1b1000", "align": "right", "when": "overtime" }))));
        json!({ "width": n(w), "height": n(h), "gaugeGap": 12, "elements": e })
    }

    /// Overlay caster : tableau des scores, boost des joueurs, joueur suivi, but, actions, tableau final.
    fn caster(&self) -> Value {
        const PANEL: &str = "#080b14";
        const GOLD: &str = "#ffd35a";
        let f = json!({ "font": "Barlow Condensed", "weight": 900 });
        let panel = |name: &str, x: f64, y: f64, w: f64, h: f64, o: Value| self.bx(name, x, y, w, h, spread(&json!({ "fill": PANEL, "fillOpacity": 0.9 }), &o));
        let val = |name: &str, bind: &str, x: f64, y: f64, w: f64, h: f64, o: Value| self.value(name, bind, x, y, w, h, spread(&f, &o));
        let txt = |name: &str, t: &str, x: f64, y: f64, w: f64, h: f64, o: Value| self.text(name, t, x, y, w, h, spread(&spread(&f, &json!({ "opacity": 1 })), &o));
        let pips = |name: &str, team: i64, x: f64, y: f64, o: Value| spread(&json!({ "type": "pips", "name": name, "team": team, "x": n(x), "y": n(y), "w": 122, "h": 8 }), &o);
        let t = |k: &str| self.t(k);
        // tableau des scores : équipe, score, horloge, score, équipe
        let (bx, by) = (463.0, 18.0);
        let side = |team: i64| {
            let one = team == 1;
            let x = if one { bx + 664.0 } else { bx };
            let sx = if one { bx + 572.0 } else { bx + 330.0 };
            vec![
                self.bx(
                    &t(if one { "cmp.n.team1" } else { "cmp.n.team0" }),
                    x,
                    by,
                    330.0,
                    78.0,
                    json!({ "fill": format!("team{team}"), "fillOpacity": 1, "cut": 14, "cutCorner": if one { "br" } else { "bl" } }),
                ),
                json!({ "type": "image", "name": t(if one { "e.ibind.teamLogo1" } else { "e.ibind.teamLogo0" }), "bind": format!("teamLogo{team}"), "x": n(if one { x + 262.0 } else { x + 10.0 }), "y": n(by + 10.0), "w": 58, "h": 58 }),
                val(
                    &t(if one { "e.bind.teamName1" } else { "e.bind.teamName0" }),
                    &format!("teamName{team}"),
                    if one { x + 20.0 } else { x + 78.0 },
                    by,
                    232.0,
                    78.0,
                    json!({ "size": 34, "upper": true, "spacing": 1.4, "align": if one { "left" } else { "right" }, "fit": true }),
                ),
                panel(&t("cmp.n.scoreBox"), sx, by, 92.0, 78.0, json!({})),
                self.bx(&self.line, sx, by + 74.0, 92.0, 4.0, json!({ "fill": format!("team{team}"), "fillOpacity": 1 })),
                val(&t(if one { "e.bind.teamScore1" } else { "e.bind.teamScore0" }), &format!("teamScore{team}"), sx, by, 92.0, 74.0, json!({ "size": 60 })),
            ]
        };
        let mut bug = side(0);
        bug.extend(side(1));
        bug.extend([
            self.bx(&t("cmp.n.clockBox"), bx + 422.0, by, 150.0, 78.0, json!({ "fill": "#05070d", "fillOpacity": 1 })),
            self.bx(&self.line, bx + 422.0, by + 74.0, 150.0, 4.0, json!({ "fill": "white", "fillOpacity": 0.25 })),
            self.bx(&self.line, bx + 422.0, by + 74.0, 150.0, 4.0, json!({ "fill": GOLD, "fillOpacity": 1, "when": "overtime" })),
            val(&t("e.bind.matchClock"), "matchClock", bx + 422.0, by + 6.0, 150.0, 48.0, json!({ "size": 42, "color": "auto" })),
            val(&t("e.bind.clockNote"), "clockNote", bx + 422.0, by + 54.0, 150.0, 16.0, json!({ "size": 13, "weight": 800, "spacing": 2.6, "color": "auto", "opacity": 0.8 })),
            panel(&t("cmp.n.seriesBar"), 700.0, by + 77.0, 520.0, 30.0, json!({ "radius": 12, "when": "series" })),
            pips(&t("cmp.n.pips0"), 0, 722.0, by + 88.0, json!({ "when": "series" })),
            val(
                &t("e.bind.seriesLine"),
                "seriesLine",
                856.0,
                by + 77.0,
                208.0,
                30.0,
                json!({ "size": 15, "weight": 800, "spacing": 2.4, "upper": true, "opacity": 0.85, "fit": true, "when": "series" }),
            ),
            pips(&t("cmp.n.pips1"), 1, 1076.0, by + 88.0, json!({ "when": "series" })),
        ]);
        // boost des joueurs, une colonne par équipe
        let boosts: Vec<Value> = [0, 1]
            .iter()
            .map(|&team| json!({ "type": "players", "name": t(if team == 1 { "cmp.n.players1" } else { "cmp.n.players0" }), "team": team, "x": if team == 1 { 1566 } else { 24 }, "y": 24, "w": 330, "h": 256, "rowH": 58, "gap": 8, "when": "boosts" }))
            .collect();
        // joueur suivi, en bas au centre
        let (tx, ty) = (533.0, 942.0);
        let stat = |i: f64, bind: &str, cap: &str| {
            vec![
                self.bx(&t("cmp.n.tile"), tx + 426.0 + i * 68.0, ty + 26.0, 62.0, 58.0, json!({ "fill": "white", "fillOpacity": 0.05, "radius": 8, "when": "target" })),
                val(&t(&format!("e.bind.{bind}")), bind, tx + 426.0 + i * 68.0, ty + 31.0, 62.0, 28.0, json!({ "size": 26, "when": "target" })),
                txt(cap, cap, tx + 426.0 + i * 68.0, ty + 61.0, 62.0, 16.0, json!({ "size": 11, "weight": 800, "spacing": 1.5, "upper": true, "opacity": 0.55, "fit": true, "when": "target" })),
            ]
        };
        let mut target = vec![
            panel(&t("cmp.n.targetCard"), tx, ty, 854.0, 110.0, json!({ "radius": 16, "shadow": "soft", "when": "target" })),
            self.bx(&t("cmp.n.teamLine"), tx + 14.0, ty, 826.0, 4.0, json!({ "fill": "event", "fillOpacity": 1, "when": "target" })),
            json!({ "type": "arc", "name": t("cmp.n.boostRing"), "x": n(tx + 14.0), "y": n(ty + 16.0), "w": 82, "h": 82, "from": 0, "to": 360, "thickness": 7, "cap": "round", "color": "event", "bind": "tgBoost", "track": 0.18, "when": "target" }),
            val(&t("e.bind.tgBoost"), "tgBoost", tx + 14.0, ty + 16.0, 82.0, 82.0, json!({ "size": 30, "when": "target" })),
            // la photo du joueur (onglet Caster), cerclée de la couleur de son équipe ; sans photo, une silhouette
            self.bx(&t("cmp.n.photoRing"), tx + 110.0, ty + 16.0, 82.0, 82.0, json!({ "fill": "event", "fillOpacity": 1, "radius": 41, "when": "target" })),
            json!({ "type": "image", "name": t("e.ibind.tgPhoto"), "bind": "tgPhoto", "x": n(tx + 113.0), "y": n(ty + 19.0), "w": 76, "h": 76, "radius": 38, "fit": "cover", "when": "target" }),
            val(&t("e.bind.tgName"), "tgName", tx + 208.0, ty + 20.0, 200.0, 42.0, json!({ "size": 34, "align": "left", "fit": true, "when": "target" })),
            val(
                &t("e.bind.tgTeam"),
                "tgTeam",
                tx + 208.0,
                ty + 64.0,
                200.0,
                22.0,
                json!({ "size": 15, "weight": 800, "spacing": 2.4, "upper": true, "color": "event", "align": "left", "fit": true, "when": "target" }),
            ),
        ];
        for (i, (bind, cap)) in [("tgScore", "c.score"), ("tgGoals", "c.goals"), ("tgAssists", "c.assists"), ("tgSaves", "c.saves"), ("tgShots", "c.shots"), ("tgDemos", "c.demos")].iter().enumerate()
        {
            target.extend(stat(i as f64, bind, &t(cap)));
        }
        // bannière de but, sous le tableau des scores
        let goal_t = t("c.goal");
        let goal = vec![
            panel(&t("cmp.n.goalBanner"), 640.0, 150.0, 640.0, 82.0, json!({ "radius": 14, "when": "goal" })),
            self.bx(&t("cmp.n.goalTag"), 650.0, 160.0, 170.0, 62.0, json!({ "fill": "event", "fillOpacity": 1, "radius": 10, "when": "goal" })),
            txt(&goal_t, &goal_t, 658.0, 160.0, 154.0, 62.0, json!({ "size": 46, "fit": true, "when": "goal" })),
            val(&t("e.bind.goalScorer"), "goalScorer", 842.0, 162.0, 300.0, 38.0, json!({ "size": 34, "align": "left", "fit": true, "when": "goal" })),
            val(&t("e.bind.goalAssist"), "goalAssist", 842.0, 200.0, 300.0, 22.0, json!({ "size": 18, "weight": 700, "align": "left", "opacity": 0.7, "fit": true, "when": "goal" })),
            val(&t("e.bind.goalSpeed"), "goalSpeed", 1150.0, 160.0, 112.0, 62.0, json!({ "size": 30, "align": "right", "fit": true, "when": "goal" })),
        ];
        // action du statfeed, en bas à gauche
        let feed = vec![
            panel(&t("cmp.n.feedLine"), 24.0, 1014.0, 420.0, 38.0, json!({ "radius": 10, "when": "feed" })),
            self.bx(&t("cmp.n.teamLine"), 24.0, 1014.0, 5.0, 38.0, json!({ "fill": "event", "fillOpacity": 1, "when": "feed" })),
            val(&t("e.bind.feedLabel"), "feedLabel", 40.0, 1014.0, 150.0, 38.0, json!({ "size": 15, "spacing": 1.8, "upper": true, "color": GOLD, "align": "right", "fit": true, "when": "feed" })),
            val(&t("e.bind.feedText"), "feedText", 202.0, 1014.0, 230.0, 38.0, json!({ "size": 19, "weight": 700, "align": "left", "fit": true, "when": "feed" })),
        ];
        // tableau de fin de partie
        let post = vec![
            self.bx(&t("cmp.n.backdrop"), 0.0, 0.0, 1920.0, 1080.0, json!({ "fill": "#03050a", "fillOpacity": 0.55, "when": "post" })),
            panel(&t("cmp.n.postCard"), 340.0, 300.0, 1240.0, 480.0, json!({ "fillOpacity": 0.96, "cut": 26, "shadow": "strong", "when": "post" })),
            self.bx(&t("cmp.n.team0"), 340.0, 300.0, 500.0, 106.0, json!({ "fill": "team0", "fillOpacity": 1, "when": "post" })),
            self.bx(&t("cmp.n.team1"), 1080.0, 300.0, 500.0, 106.0, json!({ "fill": "team1", "fillOpacity": 1, "cut": 26, "when": "post" })),
            val(&t("e.bind.teamName0"), "teamName0", 370.0, 318.0, 440.0, 46.0, json!({ "size": 40, "upper": true, "align": "left", "fit": true, "when": "post" })),
            val(&t("e.bind.teamName1"), "teamName1", 1110.0, 318.0, 440.0, 46.0, json!({ "size": 40, "upper": true, "align": "right", "fit": true, "when": "post" })),
            pips(&t("cmp.n.pips0"), 0, 370.0, 376.0, json!({ "color": "white", "when": "post" })),
            pips(&t("cmp.n.pips1"), 1, 1428.0, 376.0, json!({ "color": "white", "when": "post" })),
            val(&t("e.bind.finalScore"), "finalScore", 840.0, 304.0, 240.0, 78.0, json!({ "size": 76, "when": "post" })),
            val(&t("e.bind.clockNote"), "clockNote", 840.0, 382.0, 240.0, 18.0, json!({ "size": 15, "weight": 800, "spacing": 3, "opacity": 0.6, "when": "post" })),
            val(&t("e.bind.winnerLine"), "winnerLine", 360.0, 406.0, 1200.0, 58.0, json!({ "size": 30, "spacing": 3.6, "upper": true, "color": GOLD, "fit": true, "when": "post" })),
            json!({ "type": "board", "name": t("e.type.board"), "x": 340, "y": 465, "w": 1240, "h": 315, "rowH": 46, "size": 24, "when": "post" }),
        ];
        let elements: Vec<Value> = [boosts, bug, goal, target, feed, post].concat();
        json!({ "width": 1920, "height": 1080, "elements": elements })
    }
}

/// Composition de départ du compteur : `signature`, `bar`, `vertical`, `blank` (un nom inconnu donne `signature`).
pub fn starter(kind: &str, tr: Tr) -> Value {
    let k = K { tr, line: tr("cmp.n.line", &[]) };
    match kind {
        "bar" => k.bar(),
        "vertical" => k.vertical(),
        "blank" => k.blank(),
        _ => k.signature(),
    }
}

/// Composition de départ d'un overlay autre que le compteur ; `None` si le nom est inconnu.
pub fn overlay_starter(overlay: &str, tr: Tr) -> Option<Value> {
    let k = K { tr, line: tr("cmp.n.line", &[]) };
    Some(match overlay {
        "alerts" => k.alerts(),
        "history" => k.history(),
        "summary" => k.summary(),
        "boost" => k.boost(),
        "caster" => k.caster(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose;
    use crate::i18n::{Lang, tl};
    use std::collections::HashSet;

    fn fits(e: &Value, c: &Value) -> bool {
        let g = |k: &str, o: &Value| o[k].as_f64().unwrap();
        g("x", e) >= 0.0 && g("y", e) >= 0.0 && g("x", e) + g("w", e) <= g("width", c) && g("y", e) + g("h", e) <= g("height", c)
    }

    #[test]
    fn modeles_de_depart_valides_dans_les_deux_langues() {
        for lang in [Lang::En, Lang::Fr] {
            let tr = move |k: &str, v: &[(&str, String)]| tl(lang, k, v);
            for id in STARTER_IDS {
                let raw = starter(id, &tr);
                let c = compose::clean(&raw).unwrap();
                let els = c["elements"].as_array().unwrap();
                assert_eq!(els.len(), raw["elements"].as_array().unwrap().len(), "{id} : aucun élément perdu");
                assert!(els.iter().all(|e| fits(e, &c)), "{id} : tout tient sur la toile");
                assert!(!els.iter().any(|e| e["name"].as_str().unwrap().starts_with("cmp.") || e["text"].as_str().unwrap_or("").starts_with("cmp.")), "{id} : tout est traduit");
            }
        }
    }

    #[test]
    fn points_de_depart_des_autres_overlays() {
        let mut ids: Vec<&str> = OVERLAY_STARTERS.to_vec();
        ids.sort();
        let mut kinds: Vec<&str> = compose::KINDS.iter().copied().filter(|k| *k != "counter").collect();
        kinds.sort();
        assert_eq!(ids, kinds);
        for lang in [Lang::En, Lang::Fr] {
            let tr = move |k: &str, v: &[(&str, String)]| tl(lang, k, v);
            for kind in OVERLAY_STARTERS {
                let raw = overlay_starter(kind, &tr).unwrap();
                let c = compose::clean(&raw).unwrap();
                // rien n'est corrigé : chaque élément nettoyé seul donne le même résultat (hors identifiant)
                let strip = |mut v: Value| {
                    v.as_object_mut().unwrap().remove("id");
                    v
                };
                let a: Vec<Value> = c["elements"].as_array().unwrap().iter().cloned().map(strip).collect();
                let b: Vec<Value> = raw["elements"].as_array().unwrap().iter().map(|e| strip(compose::clean_element(e, 0, &mut HashSet::new()).unwrap())).collect();
                assert_eq!(a, b, "{kind} : rien n'est corrigé");
                let (w, h) = compose::size_of(kind).unwrap();
                assert_eq!((c["width"].as_i64().unwrap(), c["height"].as_i64().unwrap()), (w, h), "{kind}");
                for e in c["elements"].as_array().unwrap() {
                    if e["type"] == "value" {
                        assert!(compose::binds_for(kind).contains(&e["bind"].as_str().unwrap()), "{kind} {}", e["bind"]);
                    }
                    assert!(compose::types_for(kind).contains(&e["type"].as_str().unwrap()), "{kind} {}", e["type"]);
                    for k in ["color", "fill", "borderColor"] {
                        if let Some(c) = e.get(k).and_then(Value::as_str)
                            && compose::TOKENS.contains(&c)
                            && !["win", "loss", "ot", "white", "black", "auto"].contains(&c)
                        {
                            assert!(compose::tokens_for(kind).contains(&c), "{kind} : couleur {c}");
                        }
                    }
                    assert!(compose::when_for(kind).contains(&e["when"].as_str().unwrap()), "{kind} {}", e["when"]);
                    assert!(fits(e, &c), "{kind} : « {} » tient dans la toile", e["name"]);
                    let name = e["name"].as_str().unwrap();
                    let bad = |s: &str| ["cmp.", "ov.", "al.", "e.", "c."].iter().any(|p| s.starts_with(p));
                    assert!(!name.is_empty() && !bad(name) && !bad(e["text"].as_str().unwrap_or("")), "{kind} : {name}");
                }
            }
            assert_eq!(overlay_starter("alerts", &tr).unwrap()["enter"], "slide");
        }
        assert_eq!(overlay_starter("boost", &compose::tr_keys).unwrap()["gaugeGap"], 12, "le compteur Boost de départ épouse la jauge du jeu");
        assert!(compose::clean(&overlay_starter("caster", &compose::tr_keys).unwrap()).unwrap()["elements"].as_array().unwrap().len() <= compose::LIMITS.elements);
        assert!(overlay_starter("counter", &compose::tr_keys).is_none());
        assert!(overlay_starter("constructor", &compose::tr_keys).is_none());
    }
}
