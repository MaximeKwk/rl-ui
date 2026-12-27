//! Page Accueil : bilan de la session, partie en direct, courbe du MMR, activité par heure, dernières parties,
//! premiers pas et avis du diagnostic.

use super::style::{self, DISPLAY_BOLD, SEMI, family, pal};
use super::text::{self, n};
use super::widgets::{self as w, Icon, card, card_head, muted, small};
use super::{App, Page};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use rlui_core::util::JsonExt;
use serde_json::Value;

/// Parties par tranche de quatre heures (de 8 h à 8 h) et par jour (de lundi à dimanche) : jouées, gagnées.
type Heat = [[(u32, u32); 7]; 6];

/// Données de l'accueil tirées de l'historique, recalculées quand une partie change (pas à chaque image).
#[derive(Default)]
pub struct State {
    key: Option<String>,
    heat: Heat,
    mmr: Value,
}

/// Dernières parties montrées sur l'accueil (toutes sont dans Stats).
const RECENT: usize = 6;

/// Deux colonnes côte à côte (empilées si la fenêtre est étroite).
pub(super) fn two_cols(app: &mut App, ui: &mut Ui, ratio: f32, left: impl FnOnce(&mut App, &mut Ui), right: impl FnOnce(&mut App, &mut Ui)) {
    two_cols_from(app, ui, 880.0, ratio, left, right);
}

/// [`two_cols`], empilées sous la largeur `min`.
fn two_cols_from(app: &mut App, ui: &mut Ui, min: f32, ratio: f32, left: impl FnOnce(&mut App, &mut Ui), right: impl FnOnce(&mut App, &mut Ui)) {
    let gap = 16.0;
    let width = ui.available_width();
    if width < min {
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
            ui.spacing_mut().item_spacing.x = 8.0;
            left(app, ui);
        });
        ui.allocate_ui_with_layout(vec2(rw, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(rw);
            ui.spacing_mut().item_spacing.x = 8.0;
            right(app, ui);
        });
    });
}

/// Trois colonnes de même largeur (empilées si la fenêtre est étroite).
fn three_cols(app: &mut App, ui: &mut Ui, cols: [fn(&mut App, &mut Ui); 3]) {
    let gap = 14.0;
    let width = ui.available_width();
    if width < 800.0 {
        for (i, col) in cols.into_iter().enumerate() {
            if i > 0 {
                ui.add_space(gap);
            }
            col(app, ui);
        }
        return;
    }
    let cw = ((width - gap * 2.0) / 3.0).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for col in cols {
            ui.allocate_ui_with_layout(vec2(cw, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(cw);
                ui.spacing_mut().item_spacing.x = 8.0;
                col(app, ui);
            });
        }
    });
}

/// Titre de carte avec une icône au trait.
fn icon_head(ui: &mut Ui, icon: Icon, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(20.0, 24.0), Sense::hover());
        w::icon(ui.painter(), icon, r.center(), pal().text);
        ui.label(w::h3(title));
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    ui.add_space(6.0);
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
    let color = if d > 0 {
        p.win
    } else if d < 0 {
        p.loss
    } else {
        p.muted
    };
    let txt = format!("{}{}{d}", if approx { "≈" } else { "" }, if d > 0 { "+" } else { "" });
    ui.label(RichText::new(txt).size(size).family(family(SEMI)).color(color));
}

impl App {
    pub(super) fn home(&mut self, ui: &mut Ui) {
        self.home_data();
        let s = self.p["session"].clone();
        let new_session = self.home_head(ui, &s);
        if new_session {
            self.ask(tx!("d.newSessionQ"), String::new(), tx!("d.newSession"), false, |app| {
                app.act("new-session");
                app.toast(tx!("d.newSessionDone"));
            });
        }

        self.setup_card(ui);
        self.notice_card(ui);
        self.identity_card(ui);

        self.hero(ui, &s);
        ui.add_space(20.0);
        // pendant une partie (ou juste après), elle passe en premier
        let live = self.d["live"].truthy_at("inMatch") || self.d["live"].truthy_at("ended");
        if live {
            two_cols_from(self, ui, 760.0, 0.62, |app, ui| app.live_card(ui), |app, ui| app.stream_card(ui));
            ui.add_space(14.0);
        }
        three_cols(self, ui, [App::mmr_card, App::heat_card, App::recent_card]);
        if !live {
            ui.add_space(14.0);
            two_cols_from(self, ui, 760.0, 0.62, |app, ui| app.live_card(ui), |app, ui| app.stream_card(ui));
        }
    }

    /// « Bon retour, <compte> » et « Nouvelle session » ; rend vrai si une nouvelle session est demandée.
    fn home_head(&mut self, ui: &mut Ui, s: &Value) -> bool {
        let p = pal();
        let mut sub = format!("{} · {}", tx!("h.sess.title"), tx!("d.since", d = lower_first(&text::date(s["startedAt"].as_i64().unwrap_or(0)))));
        if let Some(t) = s["timePlayedSec"].as_f64().filter(|t| *t > 0.0) {
            sub.push_str(&format!(" · {}", tx!("d.played", t = text::dur(t))));
        }
        let name = self.d.str_at("status.account.name").to_owned();
        let mut new_session = false;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = vec2(9.0, 2.0);
                if name.is_empty() {
                    ui.label(w::h2(tx!("h.sess.title")).size(34.0));
                } else {
                    ui.horizontal(|ui| {
                        ui.label(w::h2(n("home.welcome")).size(34.0));
                        ui.label(w::h2(&name).size(34.0).color(p.muted));
                    });
                }
                ui.label(muted(sub));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| new_session = w::button(ui, &tx!("h.newSession")).clicked());
        });
        ui.add_space(18.0);
        new_session
    }

    /// Relit la courbe du MMR et l'activité quand la liste des parties a changé.
    fn home_data(&mut self) {
        let list = &self.d["sessionMatches"];
        let key = format!("{} {} {}", self.d["allTime"]["played"], list.as_array().map_or(0, Vec::len), list.get(0).unwrap_or(&Value::Null));
        if self.home.key.as_ref() == Some(&key) {
            return;
        }
        let since = text::now() - 30 * 86_400_000;
        let (mmr, heat) = self.engine.with(|c| {
            let played = c.store.data.matches.iter().filter(|m| m.ended_at >= since).map(|m| (m.ended_at, m.is_win()));
            (c.mmr_series("30d"), heat_of(played.map(|(at, win)| (text::weekday_hour(at), win))))
        });
        self.home = State { key: Some(key), heat, mmr };
    }

    // ------------------------------------------------------------ bilan de la session

    /// Le bilan en grand à gauche, posé sur le fond ; à droite, winrate, série et prolongations en barres.
    fn hero(&mut self, ui: &mut Ui, s: &Value) {
        two_cols_from(self, ui, 760.0, 0.32, |app, ui| app.record(ui, s), |_, ui| session_bars(ui, s));
    }

    fn record(&mut self, ui: &mut Ui, s: &Value) {
        let p = pal();
        let (wins, losses) = (s["wins"].as_i64().unwrap_or(0), s["losses"].as_i64().unwrap_or(0));
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new(tx!("d.st.record")).size(15.0).color(p.muted));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(w::num(wins.to_string(), 58.0)).on_hover_text(tx!("h.wins"));
            ui.label(w::num("–", 44.0).color(p.faint));
            ui.label(w::num(losses.to_string(), 58.0).color(p.muted)).on_hover_text(tx!("h.losses"));
            let mm = &s["mmr"]["primary"];
            if mm.is_object() {
                ui.add_space(6.0);
                let tip = tx!("d.mmrTip", name = mm.str_at("name"));
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    mmr_delta(ui, mm["delta"].as_f64().unwrap_or(0.0), mm.truthy_at("approx"), 14.0);
                    ui.label(small("MMR"));
                })
                .response
                .on_hover_text(tip);
            }
        });
        let n_of = |k: &str| s[k].as_i64().unwrap_or(0).to_string();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.label(small(tx!("h.gas")));
            ui.label(RichText::new([n_of("myGoals"), n_of("myAssists"), n_of("mySaves")].join(" · ")).size(12.5).family(family(SEMI)));
        });
        ui.add_space(12.0);
        let mut act = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if w::primary(ui, &format!("+1 {}", tx!("type.win").to_lowercase())).on_hover_text(tx!("h.addWin")).clicked() {
                act = Some("win");
            }
            if w::primary(ui, &format!("+1 {}", tx!("type.loss").to_lowercase())).on_hover_text(tx!("h.addLoss")).clicked() {
                act = Some("loss");
            }
            if w::round_icon(ui, Icon::Undo, 32.0, false, &tx!("h.undo")).clicked() {
                act = Some("undo");
            }
            let more = w::round_icon(ui, Icon::More, 32.0, false, n("home.moreActions"));
            egui::Popup::menu(&more).show(|ui| {
                for (key, name) in [("h.removeWin", "remove-win"), ("h.removeLoss", "remove-loss")] {
                    if ui.button(tx!(key)).clicked() {
                        act = Some(name);
                    }
                }
            });
        });
        if let Some(name) = act {
            let r = self.act(name);
            if r.get("ok") == Some(&Value::Bool(false)) && r.get("error").is_none() {
                self.toast_err(tx!("d.nothing"));
            }
        }
    }

    // ------------------------------------------------------------ MMR, activité, dernières parties

    fn mmr_card(&mut self, ui: &mut Ui) {
        // la courbe du mode de la session, sinon la première
        let playlist = &self.p["session"]["mmr"]["primary"]["playlist"];
        let series = self.home.mmr["series"].as_array().and_then(|l| l.iter().find(|s| s["playlist"] == *playlist).or(l.first())).cloned().unwrap_or(Value::Null);
        let mut open = false;
        card(ui, |ui| {
            ui.set_min_height(CARD_H);
            icon_head(ui, Icon::Curve, "MMR", |ui| open = w::link(ui, &tx!("h.nav.history")).clicked());
            let pts = series["points"].as_array().cloned().unwrap_or_default();
            if pts.len() < 2 {
                ui.label(muted(tx!("d.st.mmrEmpty")));
                return;
            }
            ui.horizontal(|ui| {
                ui.label(w::num(text::num(series["current"].as_f64().unwrap_or(f64::NAN), 0), 26.0));
                mmr_delta(ui, series["delta"].as_f64().unwrap_or(0.0), false, 13.0);
            });
            ui.add(egui::Label::new(small(format!("{} · {}", series.str_at("name"), n("home.month")))).truncate());
            ui.add_space(4.0);
            super::stats::mmr_chart(ui, &pts, (ui.min_rect().top() + CARD_H - ui.cursor().top()).max(120.0));
        });
        if open {
            self.stats.tab = super::stats::Tab::Overview;
            self.go(Page::Stats);
        }
    }

    fn heat_card(&mut self, ui: &mut Ui) {
        let heat = self.home.heat;
        card(ui, |ui| {
            ui.set_min_height(CARD_H);
            icon_head(ui, Icon::Clock, n("home.byTime"), |ui| {
                ui.label(small(n("home.month")));
            });
            heat_map(ui, &heat);
        });
    }

    fn recent_card(&mut self, ui: &mut Ui) {
        let list = self.d["sessionMatches"].as_array().cloned().unwrap_or_default();
        let mut del = None;
        let mut recap = false;
        card(ui, |ui| {
            ui.set_min_height(CARD_H);
            icon_head(ui, Icon::List, n("home.form"), |ui| {
                recap = w::link(ui, &if list.len() > RECENT { text::tn("d.nMatches", list.len() as f64) } else { tx!("h.nav.history") }).on_hover_text(tx!("h.home.recap")).clicked();
            });
            if list.is_empty() {
                w::empty(ui, &tx!("d.sessEmpty"));
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            for m in list.iter().take(RECENT) {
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
            let team = |num: i64| l["teams"].as_array().and_then(|ts| ts.iter().find(|t| t["num"].as_i64() == Some(num)).cloned()).unwrap_or(Value::Null);
            let (t0, t1) = (team(0), team(1));
            let my_team = l["myTeam"].as_i64();
            let ot = l.truthy_at("overtime");
            let cw = ui.available_width();
            ui.horizontal_top(|ui| {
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
                    let name = t.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).map_or_else(|| tx!(if num == 0 { "team.blue" } else { "team.orange" }), str::to_owned);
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
            let half = (ui.available_width() - 32.0) / 2.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 32.0;
                for num in [0, 1] {
                    ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(half);
                        ui.spacing_mut().item_spacing = vec2(8.0, 3.0);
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
        let theme = self.d["themes"]["list"].as_array().and_then(|l| l.iter().find(|t| t.str_at("id") == cur)).map_or_else(|| cur.clone(), |t| t.str_at("name").to_owned());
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
        let steps = [(tx!("d.stepApi"), !api_off && !no_cfg, false), (tx!("d.stepLog"), st.truthy_at("logFound"), false), (tx!("d.stepObs"), in_obs, true)];
        let todo: Vec<usize> = (0..3).filter(|i| !steps[*i].1).collect();
        let hidden = self.s_bool("app.stepsHidden");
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
            // côte à côte quand il y a la place, sinon l'une sous l'autre
            let cols = if ui.available_width() >= 760.0 { 3 } else { 1 };
            let mut step = |ui: &mut Ui, i: usize| {
                let (label, done, _) = &steps[i];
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
            };
            if cols == 3 {
                ui.columns(3, |c| c.iter_mut().enumerate().for_each(|(i, ui)| step(ui, i)));
            } else {
                for i in 0..3 {
                    step(ui, i);
                    ui.add_space(4.0);
                }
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
            self.set("app.stepsHidden", Value::Bool(true));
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

    pub(super) fn ask_delete_match(&mut self, id: String) {
        self.ask(tx!("d.deleteMatchQ"), String::new(), tx!("d.delete"), true, move |app| {
            app.engine.with(|c| c.delete_match(&id));
            app.stats.dirty = true;
        });
    }

    /// Une partie (résultat, mode, heure, score, MMR, ×) ; rend l'identifiant si « supprimer » est cliqué.
    fn match_row(&mut self, ui: &mut Ui, m: &Value) -> Option<String> {
        let p = pal();
        let mut del = None;
        let h = 44.0;
        let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)));
        let win = m.str_at("result") == "W";
        w::result_pill(&mut ui, win, m.truthy_at("overtime")).on_hover_text(if m.truthy_at("manual") { tx!("manual") } else { score_of(m) });
        // à droite d'abord : le texte de gauche prend la place qui reste
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Center)));
        right.spacing_mut().item_spacing.x = 8.0;
        let x = egui::Button::new(RichText::new("×").size(15.0).color(p.faint)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(20.0, 22.0));
        right.spacing_mut().button_padding = vec2(4.0, 0.0);
        if right.add(x).on_hover_text(tx!("d.delete")).clicked() {
            del = Some(m.str_at("id").to_owned());
        }
        if let Some(d) = m["mmr"]["delta"].as_f64().filter(|d| d.is_finite()) {
            let st = m.str_at("mmr.status");
            let tip = tx!(match st {
                "exact" => "d.mmrExact",
                "grouped" => "d.mmrGrouped",
                _ => "d.mmrEst",
            });
            right.scope(|ui| mmr_delta(ui, d, st != "exact", 12.5)).response.on_hover_text(tip);
        }
        if m["scoreFor"].is_number() && !m.truthy_at("manual") {
            right.label(RichText::new(score_of(m)).family(family(SEMI)));
        }
        let to = right.min_rect().left() - 8.0;
        let mid = Rect::from_min_max(pos2(row.left() + 34.0, row.top() + 3.0), pos2(to, row.bottom()));
        let mut mid = ui.new_child(egui::UiBuilder::new().max_rect(mid).layout(Layout::top_down(Align::Min)));
        mid.spacing_mut().item_spacing = vec2(6.0, 0.0);
        mid.horizontal(|ui| {
            // étiquettes à droite du mode, tronqué s'il manque de la place
            let mut tags: Vec<(String, Color32)> = Vec::new();
            if m.truthy_at("overtime") {
                tags.push(("OT".into(), p.ot));
            }
            if m.truthy_at("mvp") {
                tags.push(("MVP".into(), p.accent_text));
            }
            if m.truthy_at("abandon") {
                tags.push((tx!("d.tagAbandon"), p.muted));
            }
            let used: f32 = tags.iter().map(|(t, _)| t.chars().count() as f32 * 8.0 + 6.0).sum();
            ui.scope(|ui| {
                ui.set_max_width((ui.available_width() - used).max(30.0));
                ui.add(egui::Label::new(RichText::new(m.str_at("playlistName")).family(family(SEMI)).size(13.0)).truncate());
            });
            for (t, c) in &tags {
                w::tag(ui, t, *c);
            }
        });
        let mut sub = text::hour(m["endedAt"].as_i64().unwrap_or(0));
        if !m.str_at("arena").is_empty() {
            sub.push_str(&format!(" · {}", m.str_at("arena")));
        }
        mid.add(egui::Label::new(small(sub)).truncate());
        if m["me"].is_object() {
            resp.on_hover_text(format!("{}, {}", text::tn("d.goals", m["me"]["goals"].as_f64().unwrap_or(0.0)), text::tn("d.saves", m["me"]["saves"].as_f64().unwrap_or(0.0))));
        }
        del
    }
}

pub(super) fn score_of(m: &Value) -> String {
    if m["scoreFor"].is_number() { format!("{}-{}", m["scoreFor"], m["scoreAgainst"]) } else { String::new() }
}

/// Hauteur commune du contenu des trois cartes de l'accueil.
const CARD_H: f32 = 300.0;

/// Range des parties (jour de la semaine à partir de dimanche, heure) dans la grille d'activité.
fn heat_of(played: impl Iterator<Item = ((usize, usize), bool)>) -> Heat {
    let mut heat = Heat::default();
    for ((wd, hour), win) in played {
        let cell = &mut heat[((hour + 24 - 8) % 24) / 4][(wd + 6) % 7];
        cell.0 += 1;
        cell.1 += u32::from(win);
    }
    heat
}

/// Grille jour × heure : plus la case est claire, plus il y a eu de parties.
fn heat_map(ui: &mut Ui, heat: &Heat) {
    let p = pal();
    let max = heat.iter().flatten().map(|c| c.0).max().unwrap_or(0).max(1);
    // cinq teintes, de « rien » au plus joué
    let shade = |k: usize| match k {
        0 => p.raised,
        1 => p.accent.gamma_multiply(0.38),
        2 => p.accent.gamma_multiply(0.68),
        3 => p.accent,
        _ => style::mix(p.accent, if style::is_dark() { Color32::WHITE } else { Color32::BLACK }, 0.4),
    };
    let hour = |h: usize| if text::fr() { format!("{h} h") } else { format!("{h:02}:00") };
    let names = if text::fr() { text::WEEKDAYS_FR } else { text::WEEKDAYS_EN };
    let font = FontId::proportional(11.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 230.0), Sense::hover());
    let (ox, oy, gap) = (36.0, 22.0, 4.0);
    let (cw, ch) = ((rect.width() - ox + gap) / 7.0 - gap, (rect.height() - oy + gap) / 6.0 - gap);
    for d in 0..7 {
        let x = rect.left() + ox + d as f32 * (cw + gap) + cw / 2.0;
        ui.painter().text(pos2(x, rect.top() + 7.0), Align2::CENTER_CENTER, names[(d + 1) % 7].trim_end_matches('.'), font.clone(), p.muted);
    }
    for (h, line) in heat.iter().enumerate() {
        let from = (8 + h * 4) % 24;
        let y = rect.top() + oy + h as f32 * (ch + gap);
        ui.painter().text(pos2(rect.left(), y + ch / 2.0), Align2::LEFT_CENTER, hour(from), font.clone(), p.muted);
        for (d, (played, wins)) in line.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(rect.left() + ox + d as f32 * (cw + gap), y), vec2(cw, ch));
            let k = if *played == 0 { 0 } else { 1 + ((played * 4 - 1) / max).min(3) as usize };
            ui.painter().rect_filled(cell, CornerRadius::same(8), shade(k));
            if *played > 0 {
                let tip = format!("{} {} – {}\n{} · {} %", names[(d + 1) % 7], hour(from), hour((from + 4) % 24), text::tn("d.nMatches", *played as f64), wins * 100 / played);
                ui.interact(cell, ui.scope_id().with(("heat", h, d)), Sense::hover()).on_hover_text(tip);
            }
        }
    }
    ui.add_space(4.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(small(n("home.more")).size(11.0));
        for k in (0..5).rev() {
            let (r, _) = ui.allocate_exact_size(vec2(13.0, 11.0), Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(3), shade(k));
        }
        ui.label(small(n("home.less")).size(11.0));
    });
}

/// Winrate, série et prolongations de la session : trois colonnes de barres séparées par des traits.
fn session_bars(ui: &mut Ui, s: &Value) {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 186.0), Sense::hover());
    let painter = ui.painter_at(rect.expand(2.0));
    let played = s["played"].as_i64().unwrap_or(0);
    let wr = s["winRate"].as_f64().unwrap_or(0.0);
    let streak = s["streak"].as_i64().unwrap_or(0);
    let streak_txt = match streak {
        0 => "—".to_owned(),
        k if k > 0 => text::tn("d.nWins", k as f64),
        k => text::tn("d.nLosses", -k as f64),
    };
    let ot = (s["otWins"].as_i64().unwrap_or(0), s["otLosses"].as_i64().unwrap_or(0));
    let last = s["last"].as_array().cloned().unwrap_or_default();
    let results: Vec<(bool, bool)> =
        last.iter().skip(last.len().saturating_sub(20)).map(|r| (r.str_at("result") == "W" || r.as_str() == Some("W"), r.truthy_at("ot") || r.truthy_at("overtime"))).collect();

    let cols = [0.36, 0.40, 0.24].map(|k| k * rect.width());
    let mut x = rect.left();
    let base = rect.bottom() - 26.0;
    let bar_h = 46.0;
    let head = [
        (if played > 0 { format!("{} %", rlui_core::util::js_num_str(wr)) } else { "—".into() }, tx!("d.st.winrate"), p.text, 26.0),
        (streak_txt, format!("{} · {} {}", tx!("h.streak"), tx!("h.best").to_lowercase(), s["bestWinStreak"].as_i64().unwrap_or(0)), if streak < 0 { p.loss } else { p.text }, 0.0),
        (format!("{}–{}", ot.0, ot.1), "Overtime".to_owned(), p.text, 52.0),
    ];
    for (i, ((value, label, color, drop), cw)) in head.into_iter().zip(cols).enumerate() {
        let top = rect.top() + drop;
        painter.vline(x + 0.5, top..=base, Stroke::new(1.0, p.rim_low));
        let clip = painter.with_clip_rect(Rect::from_min_max(pos2(x, rect.top()), pos2(x + cw - 6.0, rect.bottom())));
        clip.text(pos2(x + 14.0, top), Align2::LEFT_TOP, value, FontId::new(20.0, family(DISPLAY_BOLD)), color);
        clip.text(pos2(x + 14.0, base - bar_h - 14.0), Align2::LEFT_BOTTOM, label, FontId::proportional(12.5), p.muted);
        let area = Rect::from_min_max(pos2(x + 14.0, base - bar_h), pos2(x + cw - 14.0, base));
        match i {
            // la part de victoires, en plein
            0 => {
                let r = CornerRadius::same(10);
                painter.rect_filled(area, r, p.accent.gamma_multiply(0.22));
                if played > 0 && wr > 0.0 {
                    let w = (area.width() * (wr / 100.0) as f32).max(20.0);
                    painter.rect_filled(Rect::from_min_size(area.min, vec2(w, bar_h)), r, p.accent);
                }
            }
            // les dernières parties, de la plus ancienne à la plus récente : une défaite est plus courte
            1 => {
                let n = results.len().max(14);
                bars(&painter, area, n, |k| match results.get(k) {
                    Some((true, _)) => (p.win, 1.0),
                    Some((false, _)) => (p.loss, 0.55),
                    None => (p.raised2, 1.0),
                });
                for (k, (_, ot)) in results.iter().enumerate() {
                    if *ot {
                        let step = area.width() / n as f32;
                        painter.circle_filled(pos2(area.left() + step * (k as f32 + 0.5), base + 8.0), 2.5, p.ot);
                    }
                }
            }
            // prolongations gagnées puis perdues
            _ => {
                let n = (ot.0 + ot.1).max(8) as usize;
                bars(&painter, area, n, |k| match k as i64 {
                    k if k < ot.0 => (p.ot, 1.0),
                    k if k < ot.0 + ot.1 => (p.ot.gamma_multiply(0.45), 0.55),
                    _ => (p.raised2, 1.0),
                });
            }
        }
        x += cw;
    }
    // repère des 50 %, comme une moyenne
    let y = rect.top() + 78.0;
    painter.add(Shape::Vec(Shape::dashed_line(&[pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, p.line2), 4.0, 4.0)));
    let mvp = format!("{} MVP", s["mvps"].as_i64().unwrap_or(0));
    let g = painter.layout_no_wrap(mvp, FontId::new(12.0, family(SEMI)), p.text);
    let tag = Rect::from_center_size(pos2(rect.left() + cols[0] + cols[1] * 0.78, y), g.size() + vec2(20.0, 9.0));
    painter.rect(tag, CornerRadius::same(12), p.panel, Stroke::new(1.0, p.line2), egui::StrokeKind::Inside);
    painter.galley(tag.center() - g.size() / 2.0, g, p.text);
    if results.is_empty() {
        resp.on_hover_text(tx!("d.noMatchYet"));
    }
}

/// `n` barres verticales arrondies, alignées en bas ; `f` rend la couleur et la hauteur (0 à 1) de chacune.
fn bars(painter: &egui::Painter, area: Rect, n: usize, f: impl Fn(usize) -> (Color32, f32)) {
    let step = area.width() / n as f32;
    let bw = (step * 0.5).clamp(3.0, 9.0);
    for k in 0..n {
        let (color, h) = f(k);
        let cx = area.left() + step * (k as f32 + 0.5);
        painter.rect_filled(Rect::from_min_max(pos2(cx - bw / 2.0, area.bottom() - area.height() * h), pos2(cx + bw / 2.0, area.bottom())), CornerRadius::same(4), color);
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activite_rangee_par_jour_et_tranche() {
        // dimanche 9 h (gagnée), lundi 23 h (perdue), lundi 2 h (gagnée), mercredi 7 h (perdue)
        let heat = heat_of([((0, 9), true), ((1, 23), false), ((1, 2), true), ((3, 7), false)].into_iter());
        assert_eq!(heat[0][6], (1, 1), "8 h – 12 h, dimanche en dernier");
        assert_eq!(heat[3][0], (1, 0), "20 h – 0 h, lundi en premier");
        assert_eq!(heat[4][0], (1, 1), "0 h – 4 h");
        assert_eq!(heat[5][2], (1, 0), "4 h – 8 h");
        assert_eq!(heat.iter().flatten().map(|c| c.0).sum::<u32>(), 4);
    }
}
