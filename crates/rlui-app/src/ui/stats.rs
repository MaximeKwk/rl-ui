//! Page Statistiques : vue d'ensemble d'une période (courbe du MMR, séries, modes, rang dans la session),
//! sessions comparées et liste des parties. Les calculs sont ceux du moteur (`insights`) ; ici on affiche.

use super::home::{mmr_delta, score_of, two_cols};
use super::style::{DISPLAY_BOLD, SEMI, family, pal};
use super::text::{self, day, n, num, pct, signed};
use super::widgets::{self as w, card, card_head, muted, small};
use super::{App, page_head};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, Mesh, Pos2, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use rlui_core::util::JsonExt;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Tab {
    #[default]
    Overview,
    Sessions,
    Matches,
}

pub struct State {
    pub tab: Tab,
    /// Données à relire (partie supprimée…).
    pub dirty: bool,
    range: String,
    mode: String,
    /// Mode montré sur la courbe quand « tous les modes » est choisi.
    mmr_pick: Option<String>,
    overview: Value,
    series: Vec<Value>,
    ov_key: String,
    sessions: Value,
    sess_key: String,
    picked: Option<String>,
    detail: Value,
    detail_key: String,
    cmp: String,
    scope: String,
    history: Value,
    hist_key: String,
    hist_limit: usize,
}

impl Default for State {
    fn default() -> State {
        State {
            tab: Tab::Overview,
            dirty: false,
            range: "30d".into(),
            mode: "all".into(),
            mmr_pick: None,
            overview: Value::Null,
            series: Vec::new(),
            ov_key: String::new(),
            sessions: Value::Null,
            sess_key: String::new(),
            picked: None,
            detail: Value::Null,
            detail_key: String::new(),
            cmp: "prev".into(),
            scope: "session".into(),
            history: Value::Null,
            hist_key: String::new(),
            hist_limit: 100,
        }
    }
}

/// Une tuile : un chiffre, son nom, une précision (ou une jauge).
struct Tile {
    label: String,
    value: String,
    sub: String,
    color: Option<Color32>,
    meter: Option<f64>,
}

fn tile(label: String, value: String, sub: String) -> Tile {
    Tile { label, value, sub, color: None, meter: None }
}

impl App {
    pub(super) fn stats(&mut self, ui: &mut Ui) {
        let mut tab = self.stats.tab;
        page_head(ui, &tx!("h.st.title"), &tx!("h.st.sub"), |ui| {
            let cur = match tab {
                Tab::Overview => "overview",
                Tab::Sessions => "sessions",
                Tab::Matches => "matches",
            };
            let opts = [("overview", tx!("h.st.tabOverview")), ("sessions", tx!("h.st.tabSessions")), ("matches", tx!("h.st.tabMatches"))];
            if let Some(v) = w::seg(ui, cur, &opts) {
                tab = match v.as_str() {
                    "sessions" => Tab::Sessions,
                    "matches" => Tab::Matches,
                    _ => Tab::Overview,
                };
            }
        });
        self.stats.tab = tab;
        self.stats_load();
        match tab {
            Tab::Overview => self.st_overview(ui),
            Tab::Sessions => self.st_sessions(ui),
            Tab::Matches => self.st_matches(ui),
        }
    }

    /// Signature des données : change quand une partie est ajoutée, supprimée ou que le MMR est relu.
    fn stats_sig(&self) -> String {
        let a = &self.d["allTime"];
        let first = self.d["sessionMatches"][0].str_at("id");
        format!("{}|{}|{}|{}|{}", a["played"], a["wins"], a["sessions"], first, self.d["mmr"])
    }

    fn stats_load(&mut self) {
        if std::mem::take(&mut self.stats.dirty) {
            self.stats.ov_key.clear();
            self.stats.sess_key.clear();
            self.stats.detail_key.clear();
            self.stats.hist_key.clear();
        }
        let sig = self.stats_sig();
        match self.stats.tab {
            Tab::Overview => {
                let key = format!("{sig}|{}|{}", self.stats.range, self.stats.mode);
                if self.stats.ov_key != key {
                    let (range, mode) = (self.stats.range.clone(), self.stats.mode.clone());
                    let (s, m) = self.engine.with(|c| (c.stats_overview(&range, &mode), c.mmr_series(&range)));
                    // le mode choisi n'existe plus sur cette période : retour à « tous les modes »
                    if mode != "all" && !s["modes"].as_array().is_some_and(|l| l.iter().any(|x| x.str_at("key") == mode)) {
                        self.stats.mode = "all".into();
                        return self.stats_load();
                    }
                    self.stats.overview = s;
                    self.stats.series = m["series"].as_array().cloned().unwrap_or_default();
                    self.stats.ov_key = key;
                }
            }
            Tab::Sessions => {
                if self.stats.sess_key != sig {
                    self.stats.sessions = self.engine.with(|c| c.session_list(200));
                    self.stats.sess_key = sig.clone();
                    let list = self.stats.sessions["sessions"].as_array().cloned().unwrap_or_default();
                    if !self.stats.picked.as_ref().is_some_and(|p| list.iter().any(|s| s.str_at("id") == p)) {
                        self.stats.picked = list.first().map(|s| s.str_at("id").to_owned());
                    }
                }
                let key = format!("{sig}|{}", self.stats.picked.clone().unwrap_or_default());
                if self.stats.detail_key != key {
                    self.stats.detail = match &self.stats.picked {
                        Some(id) => {
                            let id = id.clone();
                            self.engine.with(|c| c.session_detail(&id)).unwrap_or(Value::Null)
                        }
                        None => Value::Null,
                    };
                    self.stats.detail_key = key;
                }
            }
            Tab::Matches => {
                let key = format!("{sig}|{}", self.stats.scope);
                if self.stats.hist_key != key {
                    let scope = self.stats.scope.clone();
                    self.stats.history = self.engine.with(|c| c.history(&scope, 1000));
                    self.stats.hist_key = key;
                }
            }
        }
    }

    // ------------------------------------------------------------ vue d'ensemble

    fn st_overview(&mut self, ui: &mut Ui) {
        let s = self.stats.overview.clone();
        let o = &s["overview"];
        let played = o["played"].as_i64().unwrap_or(0);
        // filtres : période, mode
        ui.horizontal_wrapped(|ui| {
            let opts = [("session", tx!("h.st.rSession")), ("7d", tx!("h.st.r7")), ("30d", tx!("h.st.r30")), ("all", tx!("h.st.rAll"))];
            if let Some(v) = w::seg(ui, &self.stats.range, &opts) {
                self.stats.range = v;
            }
            ui.add_space(8.0);
            let modes = s["modes"].as_array().cloned().unwrap_or_default();
            if modes.len() >= 2 || self.stats.mode != "all" {
                let mut opts = vec![("all".to_owned(), tx!("d.st.allModes"))];
                opts.extend(modes.iter().map(|m| (m.str_at("key").to_owned(), tx!("d.st.modeN", name = m.str_at("name"), n = m["played"].as_i64().unwrap_or(0)))));
                let shown = opts.iter().find(|(k, _)| *k == self.stats.mode).map_or_else(String::new, |(_, l)| l.clone());
                egui::ComboBox::from_id_salt("st-mode").selected_text(shown).width(200.0).truncate().show_ui(ui, |ui| {
                    for (k, l) in &opts {
                        if ui.selectable_label(*k == self.stats.mode, l).clicked() {
                            self.stats.mode = k.clone();
                        }
                    }
                });
            }
            if played > 0 {
                ui.add_space(8.0);
                let a = day(o["firstAt"].as_i64().unwrap_or(0), true);
                let b = day(o["lastAt"].as_i64().unwrap_or(0), true);
                ui.label(small(text::tnv("d.st.scope", played as f64, &[("a", a), ("b", b)])));
            }
        });
        ui.add_space(12.0);
        if played == 0 {
            card(ui, |ui| w::empty(ui, &tx!(if self.stats.range == "session" { "d.st.empty.session" } else { "d.st.empty.range" })));
            return;
        }
        let sr = self.current_series();
        let mmr_tile = match &sr {
            Some(sr) => {
                let d = sr["delta"].as_f64().unwrap_or(0.0);
                Tile {
                    label: tx!("d.st.mmr"),
                    value: format!("{}{}", if sr.truthy_at("currentApprox") { "≈ " } else { "" }, signed(d, 0)),
                    sub: tx!("d.st.mmrNow", pl = sr.str_at("name"), v = num(sr["current"].as_f64().unwrap_or(f64::NAN), 0)),
                    color: Some(delta_color(d)),
                    meter: None,
                }
            }
            None => tile(tx!("d.st.mmr"), "—".into(), tx!("d.st.mmrNone")),
        };
        let wins = o["wins"].as_i64().unwrap_or(0);
        let losses = o["losses"].as_i64().unwrap_or(0);
        let best = o["bestWinStreak"].as_f64().unwrap_or(0.0);
        let mvps = o["mvps"].as_f64().unwrap_or(0.0);
        tiles(
            ui,
            vec![
                tile(tx!("d.st.record"), format!("{wins}–{losses}"), wl(wins, losses)),
                Tile { meter: o["winRate"].as_f64(), ..tile(tx!("d.st.winrate"), pct(o["winRate"].as_f64()), String::new()) },
                mmr_tile,
                tile(tx!("d.st.bestStreak"), num(best, 0), text::tn("d.st.winsRow", best)),
                tile(
                    tx!("d.st.goalDiff"),
                    signed(o["goalDiff"].as_f64().unwrap_or(0.0), 0),
                    tx!("d.st.goalsFA", f = num(o["goalsFor"].as_f64().unwrap_or(0.0), 0), a = num(o["goalsAgainst"].as_f64().unwrap_or(0.0), 0)),
                ),
                tile(tx!("d.st.time"), text::dur(o["timePlayedSec"].as_f64().unwrap_or(0.0)), if mvps > 0.0 { format!("{} × {}", tx!("d.st.mvp"), num(mvps, 0)) } else { String::new() }),
            ],
        );
        ui.add_space(16.0);
        two_cols(self, ui, 0.6, |app, ui| app.st_mmr(ui), |app, ui| app.st_streaks(ui));
        ui.add_space(16.0);
        two_cols(self, ui, 0.5, |app, ui| app.st_modes(ui), |app, ui| app.st_positions(ui));
        ui.add_space(16.0);
        let pm = &o["perMatch"];
        let per = tx!("d.st.perMatch");
        card(ui, |ui| {
            ui.label(w::h3(tx!("h.st.perMatch")));
            ui.add_space(8.0);
            let f = |k: &str| pm[k].as_f64().map_or_else(|| "—".to_owned(), |v| num(v, 1));
            tiles(
                ui,
                vec![
                    tile(tx!("d.st.goals"), f("goals"), per.clone()),
                    tile(tx!("d.st.assists"), f("assists"), per.clone()),
                    tile(tx!("d.st.saves"), f("saves"), per.clone()),
                    tile(tx!("d.st.shots"), f("shots"), per.clone()),
                    Tile { meter: o["shotPct"].as_f64(), ..tile(tx!("d.st.shotPct"), pct(o["shotPct"].as_f64()), String::new()) },
                    tile(tx!("d.st.mvp"), num(mvps, 0), text::tn("d.st.mvpOf", wins as f64)),
                ],
            );
        });
    }

    /// Courbe montrée : celle du mode filtré, sinon celle choisie, sinon la première.
    fn current_series(&self) -> Option<Value> {
        let list = &self.stats.series;
        if list.is_empty() {
            return None;
        }
        let key = |s: &Value| match &s["playlist"] {
            Value::String(x) => x.clone(),
            v => v.to_string(),
        };
        if self.stats.mode != "all" {
            return list.iter().find(|s| key(s) == self.stats.mode).cloned();
        }
        self.stats.mmr_pick.as_ref().and_then(|p| list.iter().find(|s| key(s) == *p)).or(list.first()).cloned()
    }

    fn st_mmr(&mut self, ui: &mut Ui) {
        let p = pal();
        let s = self.current_series();
        let many = self.stats.mode == "all" && self.stats.series.len() > 1;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("h.st.mmr")));
                w::help_dot(ui, &tx!("h.tip.stMmr"));
                if many && let Some(cur) = &s {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut pick = None;
                        egui::ComboBox::from_id_salt("st-mmr-mode").selected_text(cur.str_at("name")).width(150.0).truncate().show_ui(ui, |ui| {
                            for x in &self.stats.series {
                                let k = match &x["playlist"] {
                                    Value::String(v) => v.clone(),
                                    v => v.to_string(),
                                };
                                if ui.selectable_label(x.str_at("name") == cur.str_at("name"), x.str_at("name")).clicked() {
                                    pick = Some(k);
                                }
                            }
                        });
                        if pick.is_some() {
                            self.stats.mmr_pick = pick;
                        }
                    });
                }
            });
            ui.add_space(6.0);
            let Some(s) = s else {
                ui.label(muted(tx!("d.st.mmrEmpty")));
                return;
            };
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let cur = format!("{}{}", if s.truthy_at("currentApprox") { "≈ " } else { "" }, num(s["current"].as_f64().unwrap_or(f64::NAN), 0));
                    ui.label(w::num(cur, 30.0));
                    ui.label(small(format!("{} · {}", s.str_at("name"), tx!("d.st.mmrCurrent"))));
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.vertical(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            ui.label(small(tx!("d.st.mmrOver")));
                            delta_label(ui, s["delta"].as_f64(), 0, "", false);
                        });
                        let peak = tx!("d.st.mmrPeak", v = num(s["max"].as_f64().unwrap_or(f64::NAN), 0));
                        let low = tx!("d.st.mmrLow", v = num(s["min"].as_f64().unwrap_or(f64::NAN), 0));
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| ui.label(small(format!("{peak} · {low}"))));
                    });
                });
            });
            let pts = s["points"].as_array().cloned().unwrap_or_default();
            if pts.len() < 2 {
                ui.add_space(8.0);
                ui.label(muted(tx!("d.st.mmrFew")));
                return;
            }
            ui.add_space(8.0);
            mmr_chart(ui, &pts, 230.0);
            ui.add_space(6.0);
            egui::CollapsingHeader::new(RichText::new(tx!("d.st.values")).size(12.5)).id_salt("st-values").show(ui, |ui| {
                egui::Grid::new("st-values-grid").num_columns(3).spacing(vec2(24.0, 4.0)).show(ui, |ui| {
                    ui.label(small(tx!("d.st.thDate")));
                    ui.label(small("MMR"));
                    ui.label(small(tx!("d.st.thNote")));
                    ui.end_row();
                    for pt in pts.iter().rev().take(80) {
                        let at = pt["at"].as_i64().unwrap_or(0);
                        ui.label(RichText::new(format!("{} {}", day(at, false), text::hour(at))).size(12.5));
                        ui.label(RichText::new(num(pt["mmr"].as_f64().unwrap_or(f64::NAN), 0)).size(12.5).family(family(SEMI)));
                        ui.label(RichText::new(tx!(if pt.truthy_at("approx") { "d.st.mmrEst" } else { "d.st.mmrReal" })).size(12.5).color(p.muted));
                        ui.end_row();
                    }
                });
            });
        });
    }

    fn st_streaks(&mut self, ui: &mut Ui) {
        let p = pal();
        let o = self.stats.overview["overview"].clone();
        card(ui, |ui| {
            card_head(ui, &tx!("h.st.streaks"), |ui| {
                let now = o["streak"].as_f64().unwrap_or(0.0);
                if now > 0.0 {
                    ui.label(small(text::tn("d.st.nowW", now)));
                } else if now < 0.0 {
                    ui.label(small(text::tn("d.st.nowL", -now)));
                }
            });
            let results = o["results"].as_array().cloned().unwrap_or_default();
            result_strip(ui, &results);
            ui.label(small(tx!("d.st.lastN", n = results.len())));
            ui.add_space(8.0);
            let run = |r: &Value| -> (String, String) {
                if !r.is_object() {
                    return ("—".into(), String::new());
                }
                let (from, to) = (r["from"].as_i64().unwrap_or(0), r["to"].as_i64().unwrap_or(0));
                let when = if from == to || day(from, true) == day(to, true) { day(to, true) } else { format!("{} → {}", day(from, false), day(to, false)) };
                (num(r["n"].as_f64().unwrap_or(0.0), 0), when)
            };
            let rate = |x: &Value| -> (String, String, Option<f64>) {
                if x["played"].as_i64().unwrap_or(0) >= 3 {
                    (pct(x["winRate"].as_f64()), format!("{} / {}", x["wins"], x["played"]), x["winRate"].as_f64())
                } else {
                    (String::new(), tx!("d.st.noData"), None)
                }
            };
            let rows: Vec<StreakRow> = vec![
                (tx!("d.st.longestW"), {
                    let (a, b) = run(&o["bestWin"]);
                    (a, b, None)
                }),
                (tx!("d.st.longestL"), {
                    let (a, b) = run(&o["worstLoss"]);
                    (a, b, None)
                }),
                (tx!("d.st.afterW"), rate(&o["afterWin"])),
                (tx!("d.st.afterL"), rate(&o["afterLoss"])),
                (tx!("d.st.close"), rate(&o["close"])),
                (tx!("d.st.ot"), rate(&o["overtime"])),
            ];
            for (k, (big, sub, meter)) in rows {
                w::row_line(ui);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(k).size(13.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(small(sub));
                        if !big.is_empty() {
                            ui.label(RichText::new(big).family(family(SEMI)).size(13.5));
                        }
                        if let Some(m) = meter {
                            meter_bar(ui, 70.0, m);
                        }
                    });
                });
            }
            // lecture en une phrase, seulement quand l'écart est net et l'échantillon suffisant
            if o["afterWin"]["played"].as_i64().unwrap_or(0) >= 8 && o["afterLoss"]["played"].as_i64().unwrap_or(0) >= 8 {
                let d = o["afterWin"]["winRate"].as_f64().unwrap_or(0.0) - o["afterLoss"]["winRate"].as_f64().unwrap_or(0.0);
                let note = if d >= 12.0 {
                    Some(tx!("d.st.tiltUp"))
                } else if d <= -12.0 {
                    Some(tx!("d.st.tiltDown"))
                } else {
                    None
                };
                if let Some(nt) = note {
                    ui.add_space(8.0);
                    w::notice(ui, p.violet, |ui| ui.label(RichText::new(nt).size(13.0)));
                }
            }
        });
    }

    fn st_modes(&mut self, ui: &mut Ui) {
        let p = pal();
        let modes = self.stats.overview["modes"].as_array().cloned().unwrap_or_default();
        let mut pick = None;
        card(ui, |ui| {
            card_head(ui, &tx!("h.st.byMode"), |ui| {
                ui.label(small(tx!("h.st.byModeSub")));
            });
            for m in modes.iter().take(8) {
                let key = m.str_at("key").to_owned();
                let on = self.stats.mode == key;
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                if on || resp.hovered() {
                    ui.painter().rect_filled(rect, CornerRadius::same(8), if on { p.accent_soft } else { p.hover });
                }
                let painter = ui.painter();
                let mid = rect.center().y;
                painter.text(pos2(rect.left() + 8.0, mid), Align2::LEFT_CENTER, m.str_at("name"), FontId::new(13.0, family(SEMI)), p.text);
                let bar = egui::Rect::from_min_size(pos2(rect.left() + rect.width() * 0.36, mid - 4.0), vec2(rect.width() * 0.32, 8.0));
                paint_meter(painter, bar, m["winRate"].as_f64().unwrap_or(0.0));
                let txt = text::tnv("d.st.modeRow", m["played"].as_f64().unwrap_or(0.0), &[("p", m["winRate"].to_string())]);
                painter.text(pos2(rect.right() - 8.0, mid), Align2::RIGHT_CENTER, txt, FontId::proportional(12.0), p.muted);
                let resp = resp.on_hover_text(wl(m["wins"].as_i64().unwrap_or(0), m["losses"].as_i64().unwrap_or(0)));
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    pick = Some(if on { "all".to_owned() } else { key });
                }
            }
        });
        // une barre « par mode » sert aussi de filtre (un second clic revient à tous les modes)
        if let Some(k) = pick {
            self.stats.mode = k;
        }
    }

    fn st_positions(&mut self, ui: &mut Ui) {
        let p = pal();
        let o = self.stats.overview["overview"].clone();
        let cols = o["byPosition"].as_array().cloned().unwrap_or_default();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("h.st.byPos")));
                w::help_dot(ui, &tx!("h.tip.stPos"));
            });
            ui.add_space(10.0);
            let n = cols.len().max(1);
            let width = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(vec2(width, 150.0), Sense::hover());
            let cw = width / n as f32;
            for (i, c) in cols.iter().enumerate() {
                let x = rect.left() + cw * (i as f32 + 0.5);
                let played = c["played"].as_i64().unwrap_or(0);
                let rate = c["winRate"].as_f64().unwrap_or(0.0);
                let base = rect.top() + 100.0;
                let h = if played > 0 { (rate * 0.8).max(3.0) as f32 } else { 0.0 };
                let bar = egui::Rect::from_min_max(pos2(x - 16.0, base - h), pos2(x + 16.0, base));
                ui.painter().rect_filled(bar, CornerRadius::same(5), if played > 0 { p.chart2 } else { p.well });
                let v = if played > 0 { pct(Some(rate)) } else { "—".into() };
                ui.painter().text(pos2(x, base - h - 4.0), Align2::CENTER_BOTTOM, v, FontId::new(12.5, family(SEMI)), if played > 0 { p.text } else { p.faint });
                let label = match c["to"].as_i64() {
                    Some(to) => tx!("d.st.pos", a = c["from"].as_i64().unwrap_or(0), b = to),
                    None => tx!("d.st.posLast", a = c["from"].as_i64().unwrap_or(0)),
                };
                ui.painter().text(pos2(x, base + 8.0), Align2::CENTER_TOP, label, FontId::proportional(12.0), p.text);
                ui.painter().text(pos2(x, base + 26.0), Align2::CENTER_TOP, text::tn("d.st.posN", played as f64), FontId::proportional(11.0), p.muted);
            }
            if cols.len() >= 4 {
                let (first, late) = (&cols[0], &cols[3]);
                if first["played"].as_i64().unwrap_or(0) >= 8 && late["played"].as_i64().unwrap_or(0) >= 8 {
                    let (a, b) = (first["winRate"].as_i64().unwrap_or(0), late["winRate"].as_i64().unwrap_or(0));
                    let note = if a - b >= 10 {
                        Some(tx!("d.st.posDrop", a = a, b = b))
                    } else if a - b <= -10 {
                        Some(tx!("d.st.posRise", a = a, b = b))
                    } else {
                        None
                    };
                    if let Some(nt) = note {
                        w::notice(ui, p.violet, |ui| ui.label(RichText::new(nt).size(13.0)));
                    }
                }
            }
        });
    }

    // ------------------------------------------------------------ sessions

    fn st_sessions(&mut self, ui: &mut Ui) {
        two_cols(self, ui, 0.38, |app, ui| app.st_sess_list(ui), |app, ui| app.st_sess_detail(ui));
    }

    fn st_sess_list(&mut self, ui: &mut Ui) {
        let p = pal();
        let list = self.stats.sessions["sessions"].as_array().cloned().unwrap_or_default();
        let mut pick = None;
        card(ui, |ui| {
            card_head(ui, &tx!("h.st.tabSessions"), |ui| {
                if !list.is_empty() {
                    ui.label(small(text::tn("d.st.nSessions", self.stats.sessions["total"].as_f64().unwrap_or(0.0))));
                }
            });
            if list.is_empty() {
                w::empty(ui, &tx!("d.st.sessEmpty"));
            }
            for s in &list {
                let id = s.str_at("id").to_owned();
                let on = self.stats.picked.as_deref() == Some(id.as_str());
                let resp = egui::Frame::new()
                    .fill(if on { p.raised } else { Color32::TRANSPARENT })
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        // colonnes fixes à droite (score, MMR) placées dans des rectangles exacts : alignées
                        // d'une session à l'autre et sans jamais élargir la carte
                        let full = ui.available_rect_before_wrap();
                        let (score_w, delta_w, gap) = (56.0, 46.0, 8.0);
                        let lw = (full.width() - score_w - delta_w - gap * 2.0).max(60.0);
                        let left = ui
                            .allocate_ui_with_layout(vec2(lw, 0.0), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(lw);
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(day(s["startedAt"].as_i64().unwrap_or(0), true)).family(family(SEMI)).size(13.0));
                                    if s.truthy_at("current") {
                                        w::tag(ui, &tx!("d.st.current"), p.accent_text);
                                    }
                                });
                                let mut sub = format!("{} · {}", text::hour(s["startedAt"].as_i64().unwrap_or(0)), text::dur(s["timePlayedSec"].as_f64().unwrap_or(0.0)));
                                if !s.str_at("mode").is_empty() {
                                    sub.push_str(&format!(" · {}", s.str_at("mode")));
                                }
                                ui.add(egui::Label::new(small(sub)).truncate());
                            })
                            .response
                            .rect;
                        let (top, bottom) = (left.top(), left.bottom());
                        let score_r = egui::Rect::from_min_max(pos2(full.right() - delta_w - gap - score_w, top), pos2(full.right() - delta_w - gap, bottom));
                        ui.scope_builder(egui::UiBuilder::new().max_rect(score_r).layout(Layout::top_down(Align::Min)), |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(RichText::new(format!("{}–{}", s["wins"], s["losses"])).family(family(DISPLAY_BOLD)).size(13.0));
                            ui.label(small(pct(s["winRate"].as_f64())));
                        });
                        let delta_r = egui::Rect::from_min_max(pos2(full.right() - delta_w, top), pos2(full.right(), bottom));
                        ui.scope_builder(egui::UiBuilder::new().max_rect(delta_r).layout(Layout::right_to_left(Align::Center)), |ui| {
                            if let Some(d) = s["mmrDelta"].as_f64() {
                                mmr_delta(ui, d, false, 12.5);
                            }
                        });
                    })
                    .response;
                let resp = ui.interact(resp.rect, ui.scope_id().with(("sess", &id)), Sense::click());
                if resp.hovered() && !on {
                    ui.painter().rect_stroke(resp.rect, CornerRadius::same(14), Stroke::new(1.0, p.line2), egui::StrokeKind::Inside);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                    pick = Some(id);
                }
            }
        });
        if let Some(id) = pick {
            self.stats.picked = Some(id);
            self.stats.cmp = "prev".into();
        }
    }

    fn st_sess_detail(&mut self, ui: &mut Ui) {
        let p = pal();
        let d = self.stats.detail.clone();
        let s = &d["summary"];
        if !s.is_object() {
            return;
        }
        let o = &d["overview"];
        let mut share = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(w::h3(tx!("d.st.sessTitle", d = day(s["startedAt"].as_i64().unwrap_or(0), true))));
                        if s.truthy_at("current") {
                            w::tag(ui, &tx!("d.st.current"), p.accent_text);
                        }
                    });
                    let played = s["played"].as_f64().unwrap_or(0.0);
                    let mut sub = text::tnv("d.st.sessSub", played, &[("a", text::hour(s["startedAt"].as_i64().unwrap_or(0))), ("b", text::hour(s["endedAt"].as_i64().unwrap_or(0)))]);
                    let modes: Vec<&str> = d["modes"].as_array().into_iter().flatten().take(3).map(|m| m.str_at("name")).collect();
                    if !modes.is_empty() {
                        sub.push_str(&format!(" · {}", modes.join(", ")));
                    }
                    ui.label(small(sub));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    share = w::primary(ui, &tx!("d.st.share")).clicked();
                });
            });
            ui.add_space(10.0);
            let wins = s["wins"].as_i64().unwrap_or(0);
            let losses = s["losses"].as_i64().unwrap_or(0);
            let mm = &s["mmr"][0];
            let mdelta = s["mmrDelta"].as_f64();
            let mmr_tile = if mm.is_object() {
                let sub = match mm["end"].as_f64() {
                    Some(e) => format!("{}, {}", mm.str_at("name"), num(e, 0)),
                    None => mm.str_at("name").to_owned(),
                };
                Tile {
                    label: tx!("d.st.mmr"),
                    value: format!("{}{}", if mm.truthy_at("approx") { "≈ " } else { "" }, mdelta.map_or("—".into(), |v| signed(v.round(), 0))),
                    sub,
                    color: mdelta.map(delta_color),
                    meter: None,
                }
            } else {
                tile(tx!("d.st.mmr"), "—".into(), tx!("d.st.mmrNone"))
            };
            let best = s["bestWinStreak"].as_f64().unwrap_or(0.0);
            let mvps = s["mvps"].as_f64().unwrap_or(0.0);
            tiles(
                ui,
                vec![
                    tile(tx!("d.st.record"), format!("{wins}–{losses}"), text::tn("d.nMatches", s["played"].as_f64().unwrap_or(0.0))),
                    Tile { meter: s["winRate"].as_f64(), ..tile(tx!("d.st.winrate"), pct(s["winRate"].as_f64()), String::new()) },
                    mmr_tile,
                    tile(tx!("d.st.bestStreak"), num(best, 0), text::tn("d.st.winsRow", best)),
                    tile(tx!("d.otwl"), format!("{}-{}", s["otWins"], s["otLosses"]), if mvps > 0.0 { format!("{} × {}", tx!("d.st.mvp"), num(mvps, 0)) } else { String::new() }),
                    tile(
                        tx!("d.st.time"),
                        text::dur(s["timePlayedSec"].as_f64().unwrap_or(0.0)),
                        tx!("d.st.goalsFA", f = num(s["goalsFor"].as_f64().unwrap_or(0.0), 0), a = num(s["goalsAgainst"].as_f64().unwrap_or(0.0), 0)),
                    ),
                ],
            );
            ui.add_space(10.0);
            result_strip(ui, o["results"].as_array().map_or(&[][..], |v| v.as_slice()));
        });
        if share {
            let url = self.local_url("/");
            self.open_url(&url);
            self.toast(n("shareWeb"));
        }
        ui.add_space(16.0);
        self.st_compare(ui, s);
    }

    /// Comparaison avec la session d'avant, la moyenne ou une autre session.
    fn st_compare(&mut self, ui: &mut Ui, s: &Value) {
        let p = pal();
        let list = self.stats.sessions["sessions"].as_array().cloned().unwrap_or_default();
        let id = s.str_at("id").to_owned();
        let i = list.iter().position(|x| x.str_at("id") == id).unwrap_or(0);
        let others: Vec<&Value> = list.iter().filter(|x| x.str_at("id") != id).collect();
        let has_prev = list.get(i + 1).is_some();
        let avg = &self.stats.sessions["average"];
        let has_avg = avg.is_object() && avg["sessions"].as_i64().unwrap_or(0) > 1;
        if self.stats.cmp == "prev" && !has_prev {
            self.stats.cmp = "average".into();
        }
        let mut opts: Vec<(String, String)> = Vec::new();
        if has_prev {
            opts.push(("prev".into(), tx!("d.st.cmpPrev")));
        }
        if has_avg {
            opts.push(("average".into(), tx!("d.st.cmpAvg", n = avg["sessions"].as_i64().unwrap_or(0))));
        }
        for x in others.iter().take(60) {
            opts.push((x.str_at("id").to_owned(), format!("{} · {}–{}", day(x["startedAt"].as_i64().unwrap_or(0), true), x["wins"], x["losses"])));
        }
        if !opts.iter().any(|(k, _)| *k == self.stats.cmp)
            && let Some((k, _)) = opts.first()
        {
            self.stats.cmp = k.clone();
        }
        let b: Option<Value> = if others.is_empty() {
            None
        } else {
            match self.stats.cmp.as_str() {
                "prev" => list.get(i + 1).cloned(),
                "average" => Some(avg.clone()).filter(Value::is_object),
                k => others.iter().find(|x| x.str_at("id") == k).map(|v| (*v).clone()).or_else(|| list.get(i + 1).cloned()),
            }
        };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("d.st.compare")));
                if !opts.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let shown = opts.iter().find(|(k, _)| *k == self.stats.cmp).map_or_else(String::new, |(_, l)| l.clone());
                        egui::ComboBox::from_id_salt("st-cmp").selected_text(shown).width(220.0).truncate().show_ui(ui, |ui| {
                            for (k, l) in &opts {
                                if ui.selectable_label(*k == self.stats.cmp, l).clicked() {
                                    self.stats.cmp = k.clone();
                                }
                            }
                        });
                    });
                }
            });
            ui.add_space(8.0);
            let Some(b) = b else {
                ui.label(muted(tx!("d.st.cmpNone")));
                return;
            };
            let is_avg = b.str_at("id") == "average" || self.stats.cmp == "average";
            let dg = if is_avg { 1 } else { 0 };
            let other_head = if is_avg { tx!("d.st.cmpAvg", n = b["sessions"].as_i64().unwrap_or(0)) } else { day(b["startedAt"].as_i64().unwrap_or(0), true) };
            let mmr = |v: &Value| v["mmrDelta"].as_f64().map(f64::round);
            // (nom, cette session, l'autre, chiffres, type)
            let rows: Vec<CmpRow> = vec![
                (tx!("d.st.cmpPlayed"), s["played"].as_f64(), b["played"].as_f64(), dg, Kind::Neutral),
                (tx!("d.st.winrate"), s["winRate"].as_f64(), b["winRate"].as_f64(), 0, Kind::Pct),
                (tx!("d.st.bestStreak"), s["bestWinStreak"].as_f64(), b["bestWinStreak"].as_f64(), dg, Kind::Plain),
                (tx!("d.st.cmpGoals"), s["goals"].as_f64(), b["goals"].as_f64(), 1, Kind::Plain),
                (tx!("d.st.cmpAssists"), s["assists"].as_f64(), b["assists"].as_f64(), 1, Kind::Plain),
                (tx!("d.st.cmpSaves"), s["saves"].as_f64(), b["saves"].as_f64(), 1, Kind::Plain),
                (tx!("d.st.cmpMmr"), mmr(s), mmr(&b), 0, Kind::Sign),
                (tx!("d.st.time"), s["timePlayedSec"].as_f64(), b["timePlayedSec"].as_f64(), 0, Kind::Dur),
            ];
            egui::Grid::new("st-cmp-grid").num_columns(4).spacing(vec2(28.0, 8.0)).striped(false).show(ui, |ui| {
                ui.label("");
                ui.label(small(tx!("d.st.cmpThis")));
                ui.label(small(other_head));
                ui.label(small(tx!("d.st.cmpDiff")));
                ui.end_row();
                for (k, a, c, digits, kind) in rows {
                    ui.label(RichText::new(k).size(13.0).color(p.muted));
                    ui.label(RichText::new(cell(a, digits, kind)).family(family(SEMI)).size(13.5));
                    ui.label(RichText::new(cell(c, digits, kind)).size(13.0));
                    match (a, c) {
                        (Some(a), Some(c)) if kind == Kind::Dur => {
                            let m = ((a - c) / 60.0).round();
                            let txt = if m == 0.0 { tx!("d.st.same") } else { format!("{}{}", if m > 0.0 { "+" } else { "−" }, text::dur(m.abs() * 60.0)) };
                            ui.label(RichText::new(txt).size(12.5).color(p.muted));
                        }
                        (Some(a), Some(c)) => {
                            let dd = if matches!(kind, Kind::Pct | Kind::Sign) { 0 } else { digits };
                            delta_label(ui, Some(a - c), dd, if kind == Kind::Pct { "pts" } else { "" }, kind == Kind::Neutral);
                        }
                        _ => {
                            ui.label(RichText::new("—").color(p.faint));
                        }
                    }
                    ui.end_row();
                }
            });
        });
    }

    // ------------------------------------------------------------ parties

    fn st_matches(&mut self, ui: &mut Ui) {
        let p = pal();
        let h = self.stats.history.clone();
        let list = h["matches"].as_array().cloned().unwrap_or_default();
        let mut del = None;
        let mut csv = false;
        card(ui, |ui| {
            card_head(ui, &tx!("h.st.tabMatches"), |ui| {
                csv = w::button_small(ui, &tx!("h.st.csv")).clicked();
                ui.add_space(6.0);
                let opts = [("session", "Session".to_owned()), ("all", tx!("h.hist.all"))];
                if let Some(v) = w::seg(ui, &self.stats.scope, &opts) {
                    self.stats.scope = v;
                    self.stats.hist_limit = 100;
                }
            });
            if list.is_empty() {
                w::empty(ui, &tx!("d.noMatches"));
                return;
            }
            // en-têtes
            let cols: [(f32, String); 8] = [
                (118.0, tx!("h.hist.date")),
                (132.0, tx!("h.hist.result")),
                (56.0, "Score".into()),
                (56.0, "MMR".into()),
                (120.0, tx!("h.hist.mode")),
                (120.0, tx!("h.hist.map")),
                (64.0, tx!("h.hist.duration")),
                (96.0, tx!("h.hist.you")),
            ];
            let fixed: f32 = cols.iter().map(|(w, _)| w).sum::<f32>() + 30.0 + 8.0 * 9.0;
            let extra = ((ui.available_width() - fixed) / 2.0).max(0.0);
            let width = |i: usize| cols[i].0 + if i == 4 || i == 5 { extra } else { 0.0 };
            ui.horizontal(|ui| {
                for (i, (_, label)) in cols.iter().enumerate() {
                    let r = w::fixed_label(ui, width(i), small(label));
                    if i == 3 {
                        r.on_hover_text(tx!("h.hist.mmrTip"));
                    } else if i == 7 {
                        r.on_hover_text(tx!("h.hist.youTip"));
                    }
                }
            });
            for m in list.iter().take(self.stats.hist_limit) {
                w::row_line(ui);
                ui.horizontal(|ui| {
                    ui.set_min_height(28.0);
                    let at = m["endedAt"].as_i64().unwrap_or(0);
                    w::fixed_label(ui, width(0), RichText::new(text::date(at)).size(12.5));
                    ui.allocate_ui_with_layout(vec2(width(1), 24.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(width(1));
                        let win = m.str_at("result") == "W";
                        w::result_pill(ui, win, m.truthy_at("overtime"));
                        ui.label(RichText::new(tx!(if win { "d.Victory" } else { "d.Defeat" })).size(12.5).family(family(SEMI)));
                        if m.truthy_at("mvp") {
                            w::tag(ui, "MVP", p.accent_text);
                        }
                        if m.truthy_at("abandon") {
                            w::tag(ui, &tx!("d.tagAbandon"), p.muted);
                        }
                    });
                    let sc = if m["scoreFor"].is_number() && !m.truthy_at("manual") { score_of(m) } else { "—".into() };
                    w::fixed_label(ui, width(2), RichText::new(sc).size(12.5));
                    ui.allocate_ui_with_layout(vec2(width(3), 20.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(width(3));
                        match m["mmr"]["delta"].as_f64().filter(|d| d.is_finite()) {
                            Some(d) => {
                                let st = m.str_at("mmr.status");
                                let tip = tx!(match st {
                                    "exact" => "d.mmrExact",
                                    "grouped" => "d.mmrGrouped",
                                    _ => "d.mmrEst",
                                });
                                ui.scope(|ui| mmr_delta(ui, d, st != "exact", 12.5)).response.on_hover_text(tip);
                            }
                            None => {
                                ui.label(RichText::new("—").color(p.faint));
                            }
                        }
                    });
                    w::fixed_label(ui, width(4), RichText::new(m.str_at("playlistName")).size(12.5));
                    w::fixed_label(ui, width(5), RichText::new(m.str_at("arena")).size(12.5).color(p.muted));
                    let dur = m["durationSec"].as_f64().filter(|d| *d > 0.0).map_or_else(|| "—".into(), text::dur);
                    w::fixed_label(ui, width(6), RichText::new(dur).size(12.5));
                    let me = &m["me"];
                    let you = if me.is_object() { format!("{} · {} · {} · {}", me["goals"], me["assists"], me["saves"], me["shots"]) } else { String::new() };
                    w::fixed_label(ui, width(7), RichText::new(you).size(12.5));
                    let x = egui::Button::new(RichText::new("×").size(15.0).color(p.faint)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(22.0, 22.0));
                    if ui.add(x).on_hover_text(tx!("d.delete")).clicked() {
                        del = Some(m.str_at("id").to_owned());
                    }
                });
            }
            if list.len() > self.stats.hist_limit {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if w::ghost(ui, n("more")).clicked() {
                        self.stats.hist_limit += 200;
                    }
                    ui.label(small(format!("{} / {}", self.stats.hist_limit.min(list.len()), list.len())));
                });
            }
        });
        if csv {
            let key = super::overlays::urlencode(self.d["settings"].str_at("apiKey"));
            let url = self.local_url(&format!("/api/history.csv?scope={}&key={key}", self.stats.scope));
            self.open_url(&url);
        }
        if let Some(id) = del {
            self.ask_delete_match(id);
        }
    }
}

/// Ligne « série » : libellé, (valeur, détail, part pour la jauge).
type StreakRow = (String, (String, String, Option<f64>));
/// Ligne de comparaison : libellé, cette session, référence, chiffres après la virgule, type d'écart.
type CmpRow = (String, Option<f64>, Option<f64>, usize, Kind);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Neutral,
    Pct,
    Sign,
    Dur,
}

fn cell(v: Option<f64>, digits: usize, kind: Kind) -> String {
    match v {
        None => "—".into(),
        Some(v) => match kind {
            Kind::Pct => pct(Some(v)),
            Kind::Dur => text::dur(v),
            Kind::Sign => signed(v, 0),
            Kind::Plain | Kind::Neutral => num(v, digits),
        },
    }
}

/// `12 V – 8 D`
fn wl(w: i64, l: i64) -> String {
    format!("{w} {} – {l} {}", tx!("lbl.w"), tx!("lbl.l"))
}

fn delta_color(d: f64) -> Color32 {
    let p = pal();
    if d > 0.0 {
        p.win
    } else if d < 0.0 {
        p.loss
    } else {
        p.muted
    }
}

/// Variation : le sens se lit à la flèche autant qu'à la couleur.
fn delta_label(ui: &mut Ui, v: Option<f64>, digits: usize, unit: &str, neutral: bool) {
    let p = pal();
    let Some(v) = v.filter(|v| v.is_finite()) else {
        ui.label(RichText::new("—").color(p.faint));
        return;
    };
    let f = 10f64.powi(digits as i32);
    let r = (v * f).round() / f;
    if r == 0.0 {
        ui.label(RichText::new(tx!("d.st.same")).size(12.5).color(p.muted));
        return;
    }
    let arrow = if r > 0.0 { "▲" } else { "▼" };
    let mut txt = format!("{arrow} {}", signed(r, digits));
    if !unit.is_empty() {
        txt.push(' ');
        txt.push_str(unit);
    }
    let color = if neutral { p.muted } else { delta_color(r) };
    ui.label(RichText::new(txt).size(12.5).family(family(SEMI)).color(color));
}

/// Jauge horizontale : une part sur 100.
fn meter_bar(ui: &mut Ui, width: f32, v: f64) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 8.0), Sense::hover());
    paint_meter(ui.painter(), rect, v);
}

fn paint_meter(painter: &egui::Painter, rect: egui::Rect, v: f64) {
    let p = pal();
    painter.rect_filled(rect, CornerRadius::same(4), p.well);
    let k = (v / 100.0).clamp(0.0, 1.0) as f32;
    if k > 0.0 {
        painter.rect_filled(egui::Rect::from_min_size(rect.min, vec2(rect.width() * k, rect.height())), CornerRadius::same(4), p.accent);
    }
}

/// Rangée de tuiles, sur autant de colonnes que la largeur permet.
fn tiles(ui: &mut Ui, items: Vec<Tile>) {
    let p = pal();
    let gap = 10.0;
    let width = ui.available_width();
    let per_row = (((width + gap) / (160.0 + gap)).floor() as usize).clamp(1, items.len().max(1));
    let per_row = if per_row >= items.len() {
        items.len()
    } else if per_row >= 3 {
        3
    } else {
        per_row
    };
    for row in items.chunks(per_row.max(1)) {
        ui.columns(per_row.max(1), |cols| {
            for (col, t) in cols.iter_mut().zip(row) {
                egui::Frame::new().fill(p.raised).corner_radius(CornerRadius::same(16)).inner_margin(egui::Margin::symmetric(14, 11)).show(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(egui::Label::new(RichText::new(&t.label).size(11.5).color(p.muted)).truncate());
                    let mut v = w::num(&t.value, 22.0);
                    if let Some(c) = t.color {
                        v = v.color(c);
                    }
                    ui.label(v);
                    if let Some(m) = t.meter {
                        meter_bar(ui, ui.available_width(), m);
                    } else if !t.sub.is_empty() {
                        ui.add(egui::Label::new(small(&t.sub)).truncate());
                    } else {
                        ui.label(small(" "));
                    }
                });
            }
        });
        ui.add_space(gap - 4.0);
    }
}

/// Les dernières parties en pastilles V / D.
fn result_strip(ui: &mut Ui, results: &[Value]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for r in results {
            let win = r.str_at("r") == "W";
            let resp = w::result_pill(ui, win, r.truthy_at("ot"));
            let s = r.str_at("s");
            if !s.is_empty() {
                resp.on_hover_text(s);
            }
        }
    });
}

/// Pas « rond » pour les graduations (1, 2, 5 × 10ⁿ).
fn nice_step(span: f64, count: f64) -> f64 {
    let raw = span / count;
    let mag = 10f64.powf(raw.log10().floor());
    let k = raw / mag;
    (if k <= 1.0 {
        1.0
    } else if k <= 2.0 {
        2.0
    } else if k <= 5.0 {
        5.0
    } else {
        10.0
    }) * mag
}

/// Courbe du MMR : un point par partie, graduations, aire, dernier point plein (réel) ou creux (estimé),
/// repère et bulle au survol.
pub(super) fn mmr_chart(ui: &mut Ui, pts: &[Value], h: f32) {
    let p = pal();
    let width = ui.available_width().max(200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    let painter = ui.painter_at(rect);
    let (pl, pr, pt, pb) = (48.0, 14.0, 14.0, 28.0);
    let vals: Vec<f64> = pts.iter().map(|x| x["mmr"].as_f64().unwrap_or(0.0)).collect();
    let lo0 = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi0 = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let step = nice_step((hi0 - lo0).max(20.0), if h < 200.0 { 3.0 } else { 4.0 });
    let lo = (lo0 / step).floor() * step;
    let hi = (lo + step).max((hi0 / step).ceil() * step);
    let n = pts.len();
    let x = |i: usize| rect.left() + pl + i as f32 * (width - pl - pr) / (n - 1) as f32;
    let y = |v: f64| rect.top() + pt + (1.0 - ((v - lo) / (hi - lo)) as f32) * (h - pt - pb);
    let tick = FontId::proportional(11.0);
    let mut v = lo;
    while v <= hi + 1e-6 {
        let yy = y(v);
        painter.line_segment([pos2(rect.left() + pl, yy), pos2(rect.right() - pr, yy)], Stroke::new(1.0, p.rim_low));
        painter.text(pos2(rect.left() + pl - 8.0, yy), Align2::RIGHT_CENTER, num(v, 0), tick.clone(), p.faint);
        v += step;
    }
    // dates : début, milieu, fin
    let marks: Vec<usize> = if n > 12 { vec![0, (n - 1) / 2, n - 1] } else { vec![0, n - 1] };
    for (k, &i) in marks.iter().enumerate() {
        let anchor = if k == 0 {
            Align2::LEFT_BOTTOM
        } else if k == marks.len() - 1 {
            Align2::RIGHT_BOTTOM
        } else {
            Align2::CENTER_BOTTOM
        };
        painter.text(pos2(x(i), rect.bottom() - 6.0), anchor, day(pts[i]["at"].as_i64().unwrap_or(0), false), tick.clone(), p.faint);
    }
    // aire sous la courbe (maillage de quadrilatères jusqu'à la ligne de base)
    let line: Vec<Pos2> = (0..n).map(|i| pos2(x(i), y(vals[i]))).collect();
    let base = y(lo);
    let mut mesh = Mesh::default();
    for (i, q) in line.iter().enumerate() {
        // plus la courbe est haute, plus l'aire est claire ; transparente à la ligne de base
        mesh.colored_vertex(*q, p.chart1.gamma_multiply(0.06 + 0.24 * ((base - q.y) / (h - pt - pb)).clamp(0.0, 1.0)));
        mesh.colored_vertex(pos2(q.x, base), Color32::TRANSPARENT);
        if i > 0 {
            let k = (i * 2) as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(line.clone(), Stroke::new(2.2, p.chart1)));
    let last = line[n - 1];
    if pts[n - 1].truthy_at("approx") {
        painter.circle(last, 5.0, p.panel, Stroke::new(2.0, p.chart1));
    } else {
        painter.circle_filled(last, 5.0, p.chart1);
    }
    // survol : la partie la plus proche du pointeur
    if let Some(pos) = resp.hover_pos() {
        let i = (((pos.x - rect.left() - pl) / (width - pl - pr)) * (n - 1) as f32).round().clamp(0.0, (n - 1) as f32) as usize;
        painter.line_segment([pos2(x(i), rect.top() + pt), pos2(x(i), rect.bottom() - pb)], Stroke::new(1.0, p.line2));
        painter.circle(line[i], 5.0, p.panel, Stroke::new(2.0, p.chart1));
        let pt_i = &pts[i];
        let mut head = format!("{}{}", if pt_i.truthy_at("approx") { "≈ " } else { "" }, num(vals[i], 0));
        if i > 0 {
            let d = (vals[i] - vals[i - 1]).round();
            if d != 0.0 {
                head.push_str(&format!("   {} {}", if d > 0.0 { "▲" } else { "▼" }, signed(d, 0)));
            }
        }
        let at = pt_i["at"].as_i64().unwrap_or(0);
        let mut sub = format!("{} {}", day(at, false), text::hour(at));
        match pt_i.str_at("result") {
            "W" => sub.push_str(&format!(" · {}", tx!("d.Victory"))),
            "L" => sub.push_str(&format!(" · {}", tx!("d.Defeat"))),
            _ => {}
        }
        if pt_i.truthy_at("approx") {
            sub.push_str(&format!(" · {}", tx!("d.st.mmrEst")));
        }
        resp.on_hover_ui_at_pointer(|ui| {
            ui.label(RichText::new(head).family(family(DISPLAY_BOLD)).size(14.0));
            ui.label(small(sub));
        });
    }
}
