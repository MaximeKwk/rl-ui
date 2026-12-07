//! Page Accueil : score de la session, partie en direct, premiers pas, avis du diagnostic, parties de la session.

use super::style::{DISPLAY_BOLD, SEMI, family, pal};
use super::text::{self, n};
use super::widgets::{self as w, card, card_head, muted, small};
use super::{App, Page, page_head};
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, RichText, Sense, Stroke, Ui, vec2};
use rlui_core::util::JsonExt;
use serde_json::Value;

/// Deux colonnes côte à côte (empilées si la fenêtre est étroite).
pub(super) fn two_cols(app: &mut App, ui: &mut Ui, ratio: f32, left: impl FnOnce(&mut App, &mut Ui), right: impl FnOnce(&mut App, &mut Ui)) {
    let gap = 16.0;
    let width = ui.available_width();
    if width < 760.0 {
        left(app, ui);
        ui.add_space(gap);
        right(app, ui);
        return;
    }
    let lw = ((width - gap) * ratio).floor();
    let rw = width - gap - lw;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(vec2(lw, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(lw);
            left(app, ui);
        });
        ui.allocate_ui_with_layout(vec2(rw, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(rw);
            right(app, ui);
        });
    });
}

/// `1:23`, `+0:42` en prolongation.
pub(super) fn clock(sec: &Value, ot: bool) -> String {
    let Some(s) = sec.as_f64().filter(|s| s.is_finite()) else { return String::new() };
    let s = s.round().max(0.0) as i64;
    let t = format!("{}:{:02}", s / 60, s % 60);
    if ot { format!("+{t}") } else { t }
}

/// Variation de MMR colorée (`+12`, `≈-9`).
pub(super) fn mmr_delta(ui: &mut Ui, delta: f64, approx: bool, size: f32) {
    let p = pal();
    let d = delta.round() as i64;
    let color = if d > 0 { p.win } else if d < 0 { p.loss } else { p.muted };
    let txt = format!("{}{}{d}", if approx { "≈" } else { "" }, if d > 0 { "+" } else { "" });
    ui.label(RichText::new(txt).size(size).family(family(SEMI)).color(color));
}

impl App {
    pub(super) fn home(&mut self, ui: &mut Ui) {
        let s = self.p["session"].clone();
        let started = s["startedAt"].as_i64().unwrap_or(0);
        let mut sub = tx!("d.since", d = lower_first(&text::date(started)));
        if let Some(t) = s["timePlayedSec"].as_f64().filter(|t| *t > 0.0) {
            sub.push_str(&format!(" · {}", tx!("d.played", t = text::dur(t))));
        }
        let mut undo = false;
        let mut new_session = false;
        page_head(ui, &tx!("h.sess.title"), &sub, |ui| {
            new_session = w::primary(ui, &tx!("h.newSession")).clicked();
            undo = w::button(ui, &tx!("h.undo")).clicked();
        });
        if undo {
            let r = self.act("undo");
            if r.get("ok") == Some(&Value::Bool(false)) && r.get("error").is_none() {
                self.toast_err(tx!("d.nothing"));
            }
        }
        if new_session {
            self.ask(tx!("d.newSessionQ"), String::new(), tx!("d.newSession"), false, |app| {
                app.act("new-session");
                app.toast(tx!("d.newSessionDone"));
            });
        }

        self.setup_card(ui);
        self.notice_card(ui);
        self.identity_card(ui);

        two_cols(self, ui, 0.56, |app, ui| app.score_card(ui, &s), |app, ui| {
            app.live_card(ui);
            ui.add_space(16.0);
            app.stream_card(ui);
        });
        ui.add_space(16.0);
        self.session_list(ui);
    }

    // ------------------------------------------------------------ score

    fn score_card(&mut self, ui: &mut Ui, s: &Value) {
        let p = pal();
        card(ui, |ui| {
            let half = (ui.available_width() - 17.0) / 2.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for win in [true, false] {
                    ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(half);
                        let n = s[if win { "wins" } else { "losses" }].as_i64().unwrap_or(0);
                        ui.label(w::num(n.to_string(), 64.0).color(if win { p.win } else { p.loss }));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(tx!(if win { "h.wins" } else { "h.losses" })).family(family(SEMI)).color(p.muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(14.0);
                                let (add, rm) = if win { ("win", "remove-win") } else { ("loss", "remove-loss") };
                                if w::icon_button(ui, "+", &tx!(if win { "h.addWin" } else { "h.addLoss" })).clicked() {
                                    self.act(add);
                                }
                                if w::icon_button(ui, "−", &tx!(if win { "h.removeWin" } else { "h.removeLoss" })).clicked() {
                                    let r = self.act(rm);
                                    if r.get("ok") == Some(&Value::Bool(false)) {
                                        self.toast_err(tx!("d.nothing"));
                                    }
                                }
                            });
                        });
                    });
                    if win {
                        let (rect, _) = ui.allocate_exact_size(vec2(17.0, 100.0), Sense::hover());
                        ui.painter().vline(rect.center().x, rect.y_range().shrink(10.0), Stroke::new(1.0, p.line));
                    }
                }
            });
            ui.add_space(10.0);

            // barre victoires / défaites
            let (wins, losses) = (s["wins"].as_f64().unwrap_or(0.0), s["losses"].as_f64().unwrap_or(0.0));
            let played = s["played"].as_f64().unwrap_or(0.0);
            ui.horizontal(|ui| {
                let bw = ui.available_width() - 150.0;
                let (rect, _) = ui.allocate_exact_size(vec2(bw, 8.0), Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::same(4), p.well);
                if played > 0.0 {
                    let split = rect.left() + rect.width() * (wins / (wins + losses).max(1.0)) as f32;
                    let mut wr = rect;
                    wr.set_right(split);
                    let mut lr = rect;
                    lr.set_left(split);
                    ui.painter().rect_filled(wr, CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 }, p.win);
                    ui.painter().rect_filled(lr, CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }, p.loss);
                }
                ui.add_space(8.0);
                let wr = if played > 0.0 { format!("{}%", rlui_core::util::js_num_str(s["winRate"].as_f64().unwrap_or(0.0))) } else { "—".into() };
                ui.label(w::num(wr, 15.0));
                ui.label(muted("winrate"));
            });
            ui.add_space(6.0);

            // dernières parties
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                let last = s["last"].as_array().cloned().unwrap_or_default();
                if last.is_empty() {
                    ui.label(small(tx!("d.noMatchYet")));
                }
                for r in last.iter().skip(last.len().saturating_sub(20)) {
                    let win = r.str_at("result") == "W" || r.as_str() == Some("W");
                    let ot = r.truthy_at("ot") || r.truthy_at("overtime");
                    w::result_pill(ui, win, ot);
                }
            });
            ui.add_space(12.0);

            // chiffres clés
            let streak = s["streak"].as_i64().unwrap_or(0);
            let streak_txt = if streak > 0 {
                text::tn("d.nWins", streak as f64)
            } else if streak < 0 {
                text::tn("d.nLosses", (-streak) as f64)
            } else {
                "—".into()
            };
            let streak_color = if streak > 0 { p.win } else if streak < 0 { p.loss } else { p.text };
            let kpis: [(String, String, Color32); 5] = [
                (tx!("h.streak"), streak_txt, streak_color),
                (tx!("h.best"), s["bestWinStreak"].as_i64().unwrap_or(0).to_string(), p.text),
                (tx!("h.otwl"), format!("{}-{}", s["otWins"].as_i64().unwrap_or(0), s["otLosses"].as_i64().unwrap_or(0)), p.ot),
                ("MVP".into(), s["mvps"].as_i64().unwrap_or(0).to_string(), p.text),
                (
                    tx!("h.gas"),
                    format!("{} · {} · {}", s["myGoals"].as_i64().unwrap_or(0), s["myAssists"].as_i64().unwrap_or(0), s["mySaves"].as_i64().unwrap_or(0)),
                    p.text,
                ),
            ];
            let col = (ui.available_width() - 16.0) / 3.0;
            egui::Grid::new("kpis").num_columns(3).min_col_width(col).max_col_width(col).spacing(vec2(8.0, 12.0)).show(ui, |ui| {
                for (i, (k, v, c)) in kpis.iter().enumerate() {
                    kpi(ui, k, |ui| {
                        ui.label(RichText::new(v).size(15.0).family(family(SEMI)).color(*c));
                    });
                    if i == 2 {
                        ui.end_row();
                    }
                }
                let mm = &s["mmr"]["primary"];
                kpi(ui, "MMR", |ui| {
                    if mm.is_object() {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            if let Some(c) = mm["current"].as_f64() {
                                ui.label(RichText::new(rlui_core::util::js_num_str(c.round())).size(15.0).family(family(SEMI)));
                            }
                            let d = mm["delta"].as_f64().unwrap_or(0.0);
                            if d.round() != 0.0 || mm["current"].is_null() {
                                mmr_delta(ui, d, mm.truthy_at("approx"), 14.0);
                            }
                        })
                        .response
                        .on_hover_text(tx!("d.mmrTip", name = mm.str_at("name")));
                    } else {
                        ui.label(RichText::new("—").size(15.0).family(family(SEMI)));
                    }
                });
                ui.end_row();
            });
        });
    }

    // ------------------------------------------------------------ partie en direct

    fn live_card(&mut self, ui: &mut Ui) {
        let p = pal();
        let l = self.d["live"].clone();
        let mut pick: Option<String> = None;
        card(ui, |ui| {
            if !l.truthy_at("inMatch") && !l.truthy_at("ended") {
                ui.horizontal(|ui| {
                    w::dot(ui, w::Dot::Off, 4.0);
                    ui.label(RichText::new(tx!("d.liveMatch")).family(family(SEMI)).size(12.5).color(p.muted));
                });
                ui.add_space(14.0);
                let closed = self.d.str_at("status.rl") == "closed";
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(tx!(if closed { "d.rlClosed" } else { "d.waitingMatch" })).family(family(DISPLAY_BOLD)).size(16.0));
                    ui.label(muted(tx!(if closed { "d.launchGame" } else { "d.launchMatch" })));
                    if let Some(last) = self.d["sessionMatches"].get(0) {
                        let win = last.str_at("result") == "W";
                        let mut r = tx!(if win { "d.victory" } else { "d.defeat" });
                        if last["scoreFor"].is_number() && !last.truthy_at("manual") {
                            r.push_str(&format!(" {}-{}", last["scoreFor"], last["scoreAgainst"]));
                        }
                        if last.truthy_at("overtime") {
                            r.push_str(&tx!("d.inOt"));
                        }
                        r.push_str(&format!(" · {}", text::ago(last["endedAt"].as_i64().unwrap_or(0))));
                        ui.add_space(4.0);
                        ui.label(small(tx!("d.lastMatch", r = r)));
                    }
                });
                ui.add_space(14.0);
                return;
            }
            let in_match = l.truthy_at("inMatch");
            ui.horizontal(|ui| {
                w::dot(ui, if in_match { w::Dot::Live } else { w::Dot::Off }, 4.0);
                ui.label(RichText::new(tx!(if in_match { "d.liveNow" } else { "d.matchEnded" })).family(family(SEMI)).size(12.5));
                let mut sub = l.str_at("playlist.name").to_owned();
                if !l.str_at("arena").is_empty() {
                    sub.push_str(&format!(" · {}", l.str_at("arena")));
                }
                ui.label(small(sub));
            });
            ui.add_space(8.0);
            let team = |num: i64| {
                l["teams"].as_array().and_then(|ts| ts.iter().find(|t| t["num"].as_i64() == Some(num)).cloned()).unwrap_or(Value::Null)
            };
            let (t0, t1) = (team(0), team(1));
            let my_team = l["myTeam"].as_i64();
            let ot = l.truthy_at("overtime");
            let cw = ui.available_width();
            ui.horizontal(|ui| {
                let side = (cw - 110.0) / 2.0;
                for (num, t) in [(0, &t0), (1, &t1)] {
                    if num == 1 {
                        // horloge au milieu
                        ui.allocate_ui_with_layout(vec2(94.0, 60.0), Layout::top_down(Align::Center), |ui| {
                            let c = clock(&l["time"], ot);
                            let txt = if c.is_empty() { if ot { "+0:00".into() } else { "5:00".into() } } else { c };
                            ui.label(w::num(txt, 18.0).color(if ot { p.ot } else { p.text }));
                            let lbl = if ot { "Overtime".to_owned() } else { tx!(if in_match { "d.remaining" } else { "d.ended" }) };
                            ui.label(RichText::new(lbl).size(11.0).color(if ot { p.ot } else { p.muted }));
                        });
                    }
                    let color = if num == 0 { p.blue } else { p.orange };
                    let name = t
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| tx!(if num == 0 { "team.blue" } else { "team.orange" }), str::to_owned);
                    let align = if num == 0 { Align::Min } else { Align::Max };
                    ui.allocate_ui_with_layout(vec2(side, 60.0), Layout::top_down(align), |ui| {
                        ui.set_width(side);
                        let mut nm = RichText::new(&name).family(family(SEMI)).size(12.5).color(color);
                        if my_team == Some(num) {
                            nm = RichText::new(format!("{name} · {}", tx!("d.you"))).family(family(SEMI)).size(12.5).color(color);
                        }
                        ui.label(nm);
                        ui.label(w::num(t["score"].as_i64().unwrap_or(0).to_string(), 34.0).color(color));
                    });
                }
            });
            ui.add_space(6.0);
            // joueurs
            let players = l["players"].as_array().cloned().unwrap_or_default();
            let half = (ui.available_width() - 12.0) / 2.0;
            ui.horizontal_top(|ui| {
                for num in [0, 1] {
                    ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(half);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for pl in players.iter().filter(|pl| pl["team"].as_i64() == Some(num)) {
                            ui.horizontal(|ui| {
                                let me = pl.truthy_at("isMe");
                                let nm = RichText::new(pl.str_at("name")).size(12.5);
                                ui.label(if me { nm.family(family(SEMI)).color(p.accent_text) } else { nm });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let sc = format!(
                                        "{} · {}/{}/{}",
                                        pl["score"].as_i64().unwrap_or(0),
                                        pl["goals"].as_i64().unwrap_or(0),
                                        pl["assists"].as_i64().unwrap_or(0),
                                        pl["saves"].as_i64().unwrap_or(0)
                                    );
                                    ui.label(small(sc)).on_hover_text(tx!("d.plTip"));
                                });
                            });
                        }
                    });
                }
            });
            // remarques
            let paused = self.s_bool("paused");
            let mut notes: Vec<(String, bool)> = Vec::new();
            if paused {
                notes.push((tx!("d.pausedNote"), true));
            } else if !l.truthy_at("counted") {
                notes.push((tx!("d.notCounted", pl = l.str_at("playlist.name")), true));
            }
            if l.str_at("identityState") == "spectator" {
                notes.push((tx!("d.spectator"), false));
            }
            if l.str_at("me.via") == "camera" {
                notes.push((tx!("d.viaCamera"), false));
            }
            for (note, warn) in notes {
                ui.add_space(6.0);
                w::notice(ui, if warn { p.ot } else { p.violet }, |ui| ui.label(RichText::new(note).size(12.5)));
            }
            let res = &l["result"];
            if res.is_object() {
                let win = res.str_at("result") == "W";
                let mut txt = tx!(if win { "d.Victory" } else { "d.Defeat" });
                if res.truthy_at("overtime") {
                    txt.push_str(&tx!("d.inOt"));
                }
                if res.truthy_at("abandon") {
                    txt.push_str(&tx!("d.abandoned"));
                }
                txt.push_str(&format!(" · {}-{}", res["scoreFor"], res["scoreAgainst"]));
                ui.add_space(8.0);
                let (bg, fg) = if win { (p.win, p.on_win) } else { (p.loss, p.on_loss) };
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.vertical_centered(|ui| ui.label(RichText::new(txt).family(family(DISPLAY_BOLD)).size(14.0).color(fg)));
                });
            }
            let _ = &mut pick;
        });
        if let Some(k) = pick {
            self.pick_identity(&k);
        }
    }

    fn pick_identity(&mut self, key: &str) {
        let ok = self.engine.with(|c| c.set_identity(key));
        if ok { self.toast(tx!("d.thanks")) } else { self.toast_err(tx!("d.noPlayer")) }
    }

    // ------------------------------------------------------------ sur ton stream

    fn stream_card(&mut self, ui: &mut Ui) {
        let p = pal();
        let in_obs = self.d["status"]["overlays"]["counter"].as_u64().unwrap_or(0) > 0;
        let cur = self.s_str("overlay.themePack");
        let theme = self.d["themes"]["list"]
            .as_array()
            .and_then(|l| l.iter().find(|t| t.str_at("id") == cur))
            .map_or_else(|| cur.clone(), |t| t.str_at("name").to_owned());
        let mut go = false;
        let mut preview = false;
        card(ui, |ui| {
            card_head(ui, &tx!("h.home.stream"), |ui| {
                w::pill(ui, &tx!(if in_obs { "d.inObs" } else { "d.notInObs" }), if in_obs { p.win } else { p.ot });
            });
            ui.label(small(tx!("d.themeIs", n = theme)));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                go = w::button_small(ui, &tx!("h.home.adjust")).clicked();
                preview = w::button_small(ui, n("preview")).on_hover_text(n("browser")).clicked();
            });
        });
        if go {
            self.go(Page::Overlays);
        }
        if preview {
            let url = self.overlay_url("counter");
            self.open_url(&url);
        }
    }

    // ------------------------------------------------------------ premiers pas, avis, identité

    fn setup_card(&mut self, ui: &mut Ui) {
        let p = pal();
        let st = self.d["status"].clone();
        let cfg = &st["rlConfig"];
        let api_off = cfg.truthy_at("known") && !cfg.truthy_at("enabled");
        let no_cfg = cfg.is_object() && !cfg.truthy_at("known");
        let in_obs = st["overlays"].as_object().is_some_and(|o| o.values().any(|v| v.as_u64().unwrap_or(0) > 0));
        let steps = [
            (tx!("d.stepApi"), !api_off && !no_cfg, false),
            (tx!("d.stepLog"), st.truthy_at("logFound"), false),
            (tx!("d.stepObs"), in_obs, true),
        ];
        let todo: Vec<usize> = (0..3).filter(|i| !steps[*i].1).collect();
        let hidden = self.ov.steps_hidden;
        if todo.is_empty() || (hidden && todo.iter().all(|i| steps[*i].2)) {
            return;
        }
        let can_hide = todo.iter().all(|i| steps[*i].2);
        let next = todo[0];
        let mut enable = false;
        let mut obs = false;
        let mut hide = false;
        card(ui, |ui| {
            card_head(ui, &tx!("d.stepsTitle"), |ui| {
                if can_hide && w::link(ui, &tx!("d.stepsHide")).clicked() {
                    hide = true;
                }
                ui.label(small(tx!("d.stepsCount", n = 3 - todo.len(), t = 3)));
            });
            for (i, (label, done, _)) in steps.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                    let now = i == next;
                    let (bg, fg) = if *done {
                        (p.win, p.on_win)
                    } else if now {
                        (p.violet, Color32::WHITE)
                    } else {
                        (p.raised, p.muted)
                    };
                    ui.painter().circle_filled(rect.center(), 11.0, bg);
                    if *done {
                        w::check(ui.painter(), rect.center(), 5.0, fg);
                    } else {
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, (i + 1).to_string(), egui::FontId::new(11.5, family(SEMI)), fg);
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(label).family(family(SEMI)).color(if *done { p.muted } else { p.text }));
                        if !*done {
                            match i {
                                0 if api_off => {
                                    ui.label(small(text::plain(&tx!("d.setupApiOff", btn = ""))));
                                    enable = w::primary_small(ui, &tx!("d.enable")).clicked();
                                }
                                0 => {
                                    ui.label(small(tx!("d.setupNoCfg")));
                                }
                                1 => {
                                    ui.label(small(tx!("d.setupNoLog")));
                                }
                                _ => {
                                    ui.label(small(tx!("d.stepObsHelp")));
                                    obs = w::primary_small(ui, &tx!("d.stepObsBtn")).clicked();
                                }
                            }
                        }
                    });
                });
                ui.add_space(4.0);
            }
        });
        ui.add_space(16.0);
        if enable {
            self.enable_api(false);
        }
        if obs {
            self.ov.tab = super::overlays::Tab::Counter;
            self.go(Page::Overlays);
        }
        if hide {
            self.ov.steps_hidden = true;
        }
    }

    /// Active la Stats API dans la configuration du jeu (droits administrateur proposés si besoin).
    pub(super) fn enable_api(&mut self, elevated: bool) {
        let engine = self.engine.clone();
        self.spawn(async move { engine.enable_stats_api(elevated, None).await }, move |app, r| {
            if r.truthy_at("ok") {
                app.toast(tx!("d.apiEnabled"));
            } else if r.truthy_at("needsAdmin") && !elevated {
                app.ask(tx!("d.adminQ"), String::new(), tx!("d.retry"), false, |app| app.enable_api(true));
            } else {
                let e = r.str_at("error");
                app.toast_err(if e.is_empty() { tx!(if elevated { "d.failed" } else { "d.cfgFail" }) } else { text::plain(e) });
            }
        });
    }

    fn notice_card(&mut self, ui: &mut Ui) {
        let nt = self.d["diag"]["notice"].clone();
        if !nt.is_object() {
            return;
        }
        let p = pal();
        let direct = nt.truthy_at("canFix") && nt["needs"].as_array().is_none_or(|a| a.is_empty());
        let mut act = None;
        w::notice(ui, p.ot, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 330.0);
                    ui.label(w::bold(tx!("d.dg.noticeTitle")));
                    let score = if nt.str_at("score").is_empty() {
                        String::new()
                    } else if nt.truthy_at("mySide") {
                        nt.str_at("score").to_owned()
                    } else {
                        format!("{} {} {}", tx!("team.blue"), nt.str_at("score"), tx!("team.orange"))
                    };
                    let meta: Vec<String> = [nt.str_at("mode").to_owned(), score, nt.str_at("when").to_owned()].into_iter().filter(|s| !s.is_empty()).collect();
                    ui.label(small(meta.join(" · ")));
                    ui.label(nt.str_at("why"));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if direct {
                        if w::primary(ui, &tx!(if nt.truthy_at("leftDraft") { "d.dg.countLoss" } else { "d.dg.count" })).clicked() {
                            act = Some("count");
                        }
                        if w::button(ui, &tx!("d.dg.noticeWhy")).clicked() {
                            act = Some("why");
                        }
                    } else if w::primary(ui, &tx!(if nt.truthy_at("canFix") { "d.dg.noticeChoose" } else { "d.dg.noticeWhy" })).clicked() {
                        act = Some("why");
                    }
                    if w::link(ui, &tx!("d.dg.noticeHide")).clicked() {
                        act = Some("hide");
                    }
                });
            });
        });
        ui.add_space(16.0);
        let id = nt.str_at("id").to_owned();
        match act {
            Some("hide") => {
                self.engine.with(|c| c.dismiss_notice(&id));
            }
            Some("count") => self.count_skipped(&id, None, None),
            Some(_) => self.go(Page::Diag),
            None => {}
        }
    }

    /// « Compter quand même » une partie vue mais non comptée.
    pub(super) fn count_skipped(&mut self, id: &str, player: Option<i64>, result: Option<&str>) {
        let r = self.engine.with(|c| c.count_skipped(id, player, result));
        if r.truthy_at("ok") {
            let word = tx!(if r.str_at("result") == "W" { "type.win" } else { "type.loss" });
            self.toast(tx!(if r.truthy_at("inSession") { "d.dg.done" } else { "d.dg.doneOld" }, r = word));
        } else {
            self.report(&r);
        }
    }

    fn identity_card(&mut self, ui: &mut Ui) {
        let l = &self.d["live"];
        if !l.truthy_at("needsIdentity") {
            return;
        }
        let players = l["players"].as_array().cloned().unwrap_or_default();
        let mut pick = None;
        w::notice(ui, pal().violet, |ui| {
            ui.label(w::h3(tx!("d.whoAreYou")));
            ui.label(muted(tx!("d.whoHelp")));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for pl in &players {
                    let b = if pl["team"].as_i64() == Some(0) { w::button(ui, pl.str_at("name")) } else { w::ghost(ui, pl.str_at("name")) };
                    if b.clicked() {
                        pick = Some(pl.str_at("key").to_owned());
                    }
                }
            });
        });
        ui.add_space(16.0);
        if let Some(k) = pick {
            self.pick_identity(&k);
        }
    }

    // ------------------------------------------------------------ parties de la session

    fn session_list(&mut self, ui: &mut Ui) {
        let list = self.d["sessionMatches"].as_array().cloned().unwrap_or_default();
        let mut del = None;
        let mut recap = false;
        card(ui, |ui| {
            card_head(ui, &tx!("h.sessMatches"), |ui| {
                recap = w::link(ui, &tx!("h.home.recap")).clicked();
                if !list.is_empty() {
                    ui.label(small(text::tn("d.nMatches", list.len() as f64)));
                }
            });
            if list.is_empty() {
                w::empty(ui, &tx!("d.sessEmpty"));
            }
            for m in &list {
                if let Some(id) = self.match_row(ui, m) {
                    del = Some(id);
                }
            }
        });
        if recap {
            self.stats.tab = super::stats::Tab::Sessions;
            self.go(Page::Stats);
        }
        if let Some(id) = del {
            self.ask_delete_match(id);
        }
    }

    pub(super) fn ask_delete_match(&mut self, id: String) {
        self.ask(tx!("d.deleteMatchQ"), String::new(), tx!("d.delete"), true, move |app| {
            app.engine.with(|c| c.delete_match(&id));
            app.stats.dirty = true;
        });
    }

    /// Une partie (résultat, mode, score, MMR, heure, ×) ; rend l'identifiant si « supprimer » est cliqué.
    pub(super) fn match_row(&mut self, ui: &mut Ui, m: &Value) -> Option<String> {
        let p = pal();
        let mut del = None;
        w::row_line(ui);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let win = m.str_at("result") == "W";
            w::result_pill(ui, win, m.truthy_at("overtime")).on_hover_text(if m.truthy_at("manual") { tx!("manual") } else { score_of(m) });
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(m.str_at("playlistName")).family(family(SEMI)).size(13.0));
                    if m.truthy_at("overtime") {
                        w::tag(ui, "OT", p.ot);
                    }
                    if m.truthy_at("mvp") {
                        w::tag(ui, "MVP", p.accent_text);
                    }
                    if m.truthy_at("abandon") {
                        w::tag(ui, &tx!("d.tagAbandon"), p.muted);
                    }
                });
                let mut sub = m.str_at("arena").to_owned();
                if m["me"].is_object() {
                    if !sub.is_empty() {
                        sub.push_str(" · ");
                    }
                    sub.push_str(&format!(
                        "{}, {}",
                        text::tn("d.goals", m["me"]["goals"].as_f64().unwrap_or(0.0)),
                        text::tn("d.saves", m["me"]["saves"].as_f64().unwrap_or(0.0))
                    ));
                }
                if !sub.is_empty() {
                    ui.label(small(sub));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let x = egui::Button::new(RichText::new("×").size(15.0).color(p.faint)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(22.0, 22.0));
                if ui.add(x).on_hover_text(tx!("d.delete")).clicked() {
                    del = Some(m.str_at("id").to_owned());
                }
                ui.label(small(text::hour(m["endedAt"].as_i64().unwrap_or(0))));
                ui.add_space(12.0);
                if let Some(d) = m["mmr"]["delta"].as_f64().filter(|d| d.is_finite()) {
                    let st = m.str_at("mmr.status");
                    let tip = tx!(match st {
                        "exact" => "d.mmrExact",
                        "grouped" => "d.mmrGrouped",
                        _ => "d.mmrEst",
                    });
                    ui.scope(|ui| mmr_delta(ui, d, st != "exact", 12.5)).response.on_hover_text(tip);
                }
                let sc = if m["scoreFor"].is_number() && !m.truthy_at("manual") { score_of(m) } else { String::new() };
                ui.label(RichText::new(sc).family(family(SEMI)));
            });
        });
        ui.add_space(4.0);
        del
    }
}

pub(super) fn score_of(m: &Value) -> String {
    if m["scoreFor"].is_number() { format!("{}-{}", m["scoreFor"], m["scoreAgainst"]) } else { String::new() }
}

fn kpi(ui: &mut Ui, label: &str, value: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(label).size(11.5).color(pal().muted));
        value(ui);
    });
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
