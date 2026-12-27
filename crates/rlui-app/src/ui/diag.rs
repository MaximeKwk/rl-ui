//! Page Diagnostic : ce que RL-UI voit (bilan de la détection), pourquoi chaque partie est comptée ou non
//! (avec « compter quand même »), le journal de l'application et le rapport à copier ou enregistrer.

use super::home::two_cols;
use super::style::{self, SEMI, family, pal};
use super::text::{self, n};
use super::widgets::{self as w, card, card_head, muted, small};
use super::{App, Page, page_head};
use eframe::egui::{self, Align, CornerRadius, Layout, RichText, Sense, Stroke, Ui, vec2};
use rlui_core::util::JsonExt;
use serde_json::Value;
use std::collections::HashMap;

pub struct State {
    /// Journal des parties vues (lu à la demande : il porte la trace technique de chaque partie).
    journal: Value,
    rev: Option<i64>,
    /// Langue des textes du journal (ils sont écrits par le moteur).
    lang: &'static str,
    /// Joueur choisi pour une partie à compter (« qui étais-tu ? »).
    players: HashMap<String, i64>,
}

impl Default for State {
    fn default() -> State {
        State { journal: Value::Null, rev: None, lang: "", players: HashMap::new() }
    }
}

impl App {
    pub(super) fn diag(&mut self, ui: &mut Ui) {
        let rev = self.d["diag"]["rev"].as_i64();
        let lang = rlui_core::i18n::lang().code();
        if self.diag.rev.is_none() || self.diag.rev != rev || self.diag.lang != lang {
            self.diag.lang = lang;
            self.diag.journal = self.engine.with(|c| c.diagnostic());
            self.diag.rev = self.diag.journal["rev"].as_i64().or(rev).or(Some(0));
        }
        let mut save = false;
        let mut copy = false;
        page_head(ui, &tx!("h.dg.title"), &tx!("h.dg.sub"), |ui| {
            copy = w::primary(ui, &tx!("h.dg.copy")).clicked();
            save = w::button(ui, &tx!("h.dg.save")).clicked();
        });
        if copy {
            let report = self.engine.with(|c| c.diagnostic_report());
            self.ctx.copy_text(report);
            self.toast(tx!("d.dg.reportCopied"));
        }
        if save {
            self.save_report();
        }
        two_cols(self, ui, 0.58, |app, ui| app.dg_journal(ui), |app, ui| app.dg_checks(ui));
        ui.add_space(16.0);
        self.dg_logs(ui);
        ui.add_space(10.0);
        ui.label(small(tx!("h.dg.privacy")));
    }

    /// Enregistre le rapport dans le dossier des fichiers texte de RL-UI et le montre dans l'Explorateur.
    fn save_report(&mut self) {
        let report = self.engine.with(|c| c.diagnostic_report());
        let dir = std::path::PathBuf::from(self.d.str_at("textDir"));
        let l = rlui_core::util::local_ms(text::now());
        let (y, m, d) = rlui_core::util::civil_from_days(l.div_euclid(86_400_000));
        let mins = l.rem_euclid(86_400_000) / 60_000;
        let name = format!("rl-ui-diagnostic-{y}{m:02}{d:02}-{:02}{:02}.txt", mins / 60, mins % 60);
        let path = dir.join(name);
        let ok = !dir.as_os_str().is_empty() && std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&path, report).is_ok();
        if !ok {
            self.toast_err(tx!("d.dg.reportSaveFail"));
            return;
        }
        self.toast(format!("{} · {}", n("saved"), path.display()));
        let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    }

    fn dg_checks(&mut self, ui: &mut Ui) {
        let p = pal();
        let dg = self.d["diag"].clone();
        let level = dg.str_at("level").to_owned();
        let mut act: Option<String> = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("h.dg.health")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let c = match level.as_str() {
                        "ok" => p.win,
                        "bad" => p.loss,
                        _ => p.ot,
                    };
                    w::pill(ui, &tx!(&format!("d.dg.{level}")), c);
                });
            });
            ui.add_space(6.0);
            for c in dg["checks"].as_array().into_iter().flatten() {
                w::row_line(ui);
                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    let lvl = c.str_at("level");
                    level_icon(ui, lvl);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(c.str_at("title")).family(family(SEMI)).size(13.5));
                        ui.label(RichText::new(c.str_at("detail")).size(12.5).color(p.muted));
                        let fix = c.str_at("fix");
                        let label = match fix {
                            "enable-api" => Some("d.dg.enable"),
                            "resume" => Some("d.dg.resume"),
                            "counting" | "identity" => Some("d.dg.toSettings"),
                            "overlays" => Some("d.dg.toOverlays"),
                            _ => None,
                        };
                        if let Some(l) = label
                            && lvl != "ok"
                        {
                            ui.add_space(2.0);
                            if w::button_small(ui, &tx!(l)).clicked() {
                                act = Some(fix.to_owned());
                            }
                        }
                    });
                });
                ui.add_space(4.0);
            }
        });
        match act.as_deref() {
            Some("enable-api") => self.enable_api(false),
            Some("resume") => {
                self.act("resume");
            }
            Some("overlays") => self.go(Page::Overlays),
            Some(_) => {
                self.settings.tab = super::settings::Tab::Tracking;
                self.go(Page::Settings);
            }
            None => {}
        }
    }

    fn dg_journal(&mut self, ui: &mut Ui) {
        let p = pal();
        // (emprunté le temps du dessin : le journal et ses traces ne sont pas recopiés à chaque image)
        let journal = std::mem::take(&mut self.diag.journal);
        let list = journal["journal"].as_array().map(Vec::as_slice).unwrap_or_default();
        let mut count: Option<(String, Option<i64>, Option<&'static str>)> = None;
        let mut remove = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(w::h3(tx!("h.dg.matches")));
                w::help_dot(ui, &tx!("h.tip.dgMatches"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !list.is_empty() {
                        ui.label(small(text::tn("d.dg.nSeen", list.len() as f64)));
                    }
                });
            });
            ui.add_space(6.0);
            if list.is_empty() {
                w::empty(ui, &tx!("d.dg.empty"));
            }
            for e in list {
                let id = e.str_at("id").to_owned();
                let kind = if e.truthy_at("removed") {
                    "rm"
                } else {
                    match e.str_at("result") {
                        "W" => "W",
                        "L" => "L",
                        _ => "no",
                    }
                };
                let color = match kind {
                    "W" => p.win,
                    "L" => p.loss,
                    "rm" => p.faint,
                    _ => p.ot,
                };
                egui::Frame::new().fill(p.raised).stroke(Stroke::new(1.0, p.line)).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let r = ui.max_rect();
                    ui.painter().rect_filled(egui::Rect::from_min_size(r.min - vec2(14.0, 10.0), vec2(3.0, r.height() + 20.0)), 2, color);
                    ui.horizontal(|ui| {
                        w::pill(ui, e.str_at("label"), color);
                        ui.label(RichText::new(e.str_at("mode")).family(family(SEMI)).size(13.5));
                        let sc = score_txt(e);
                        if !sc.is_empty() {
                            ui.label(RichText::new(sc).size(12.5).color(p.muted));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(small(e.str_at("when")));
                        });
                    });
                    ui.label(RichText::new(e.str_at("why")).size(13.0));
                    if !e.str_at("warn").is_empty() {
                        ui.label(RichText::new(e.str_at("warn")).size(12.5).color(p.ot));
                    }
                    let needs: Vec<&str> = e["needs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    if e.truthy_at("canFix") {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if needs.contains(&"player") {
                                let cur = self.diag.players.get(&id).copied();
                                let players = e["players"].as_array().cloned().unwrap_or_default();
                                let shown = cur.and_then(|i| players.iter().find(|pl| pl["i"].as_i64() == Some(i))).map_or_else(|| tx!("d.dg.who"), |pl| pl.str_at("name").to_owned());
                                egui::ComboBox::from_id_salt(("dg-who", &id)).selected_text(shown).width(180.0).truncate().show_ui(ui, |ui| {
                                    for team in [0i64, 1] {
                                        let ps: Vec<&Value> = players.iter().filter(|pl| pl["team"].as_i64() == Some(team)).collect();
                                        if ps.is_empty() {
                                            continue;
                                        }
                                        ui.label(small(tx!(if team == 0 { "team.blue" } else { "team.orange" })));
                                        for pl in ps {
                                            let i = pl["i"].as_i64().unwrap_or(-1);
                                            if ui.selectable_label(cur == Some(i), pl.str_at("name")).clicked() {
                                                self.diag.players.insert(id.clone(), i);
                                            }
                                        }
                                    }
                                });
                            }
                            let player = self.diag.players.get(&id).copied();
                            let blocked = needs.contains(&"player") && player.is_none();
                            let mut go = |res: Option<&'static str>| count = Some((id.clone(), player, res));
                            if needs.contains(&"result") {
                                if w::button_small(ui, &tx!("d.dg.asWin")).clicked() {
                                    go(Some("W"));
                                }
                                if w::button_small(ui, &tx!("d.dg.asLoss")).clicked() {
                                    go(Some("L"));
                                }
                            } else if w::primary_small(ui, &tx!(if e.truthy_at("leftDraft") { "d.dg.countLoss" } else { "d.dg.count" })).clicked() {
                                go(None);
                            }
                            if blocked && count.as_ref().is_some_and(|(cid, _, _)| *cid == id) {
                                count = None;
                                self.toast_err(tx!("d.dg.pickFirst"));
                            }
                        });
                    } else if !e.str_at("warn").is_empty() && e.truthy_at("recorded") {
                        ui.add_space(4.0);
                        if w::button_small(ui, &tx!("d.dg.remove")).clicked() {
                            remove = Some(id.clone());
                        }
                    }
                    let trace = e["trace"].as_array().cloned().unwrap_or_default();
                    if !trace.is_empty() {
                        egui::CollapsingHeader::new(RichText::new(tx!("d.dg.trace")).size(12.5)).id_salt(("dg-trace", &id)).show(ui, |ui| {
                            ui.label(small(tx!("d.dg.traceHelp")));
                            let lines: Vec<String> = trace.iter().map(|l| format!("{:>6.1} s  {}", l["t"].as_f64().unwrap_or(0.0), l.str_at("text"))).collect();
                            let mut txt = lines.join("\n");
                            ui.add(egui::TextEdit::multiline(&mut txt).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).interactive(false).desired_rows(lines.len().min(14)));
                        });
                    }
                });
                ui.add_space(8.0);
            }
        });
        self.diag.journal = journal;
        if let Some((id, player, res)) = count {
            self.count_skipped(&id, player, res);
            self.diag.rev = None;
        }
        if let Some(id) = remove {
            self.ask(tx!("d.dg.removeQ"), String::new(), tx!("d.dg.remove"), true, move |app| {
                app.engine.with(|c| c.delete_match(&id));
                app.diag.rev = None;
                app.stats.dirty = true;
            });
        }
    }

    fn dg_logs(&mut self, ui: &mut Ui) {
        let p = pal();
        let logs = self.d["logs"].as_array().cloned().unwrap_or_default();
        card(ui, |ui| {
            card_head(ui, &tx!("h.log"), |ui| {
                ui.label(small(tx!("h.dg.logSub")));
            });
            if logs.is_empty() {
                ui.label(muted("—"));
            }
            egui::ScrollArea::vertical().id_salt("dg-logs").max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                for l in logs.iter().rev() {
                    let color = match l.str_at("level") {
                        "error" => p.loss,
                        "warn" => p.ot,
                        "ok" | "success" => p.win,
                        _ => p.text,
                    };
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(hms(l["at"].as_i64().unwrap_or(0))).monospace().size(12.0).color(p.faint));
                        ui.add(egui::Label::new(RichText::new(l.str_at("msg")).size(12.5).color(color)).wrap());
                    });
                }
            });
        });
    }
}

/// Score vu d'une partie du journal (« Bleu 2-3 Orange » si je ne suis pas dans la partie).
fn score_txt(e: &Value) -> String {
    let s = e.str_at("score");
    if s.is_empty() {
        String::new()
    } else if e.truthy_at("mySide") {
        s.to_owned()
    } else {
        format!("{} {s} {}", tx!("team.blue"), tx!("team.orange"))
    }
}

/// `14:07:32`
fn hms(ts: i64) -> String {
    let l = rlui_core::util::local_ms(ts).rem_euclid(86_400_000) / 1000;
    format!("{:02}:{:02}:{:02}", l / 3600, (l / 60) % 60, l % 60)
}

/// Pastille d'un point de contrôle : coche, point d'exclamation, croix ou tiret, dessinés.
fn level_icon(ui: &mut Ui, level: &str) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
    let c = rect.center();
    let color = match level {
        "ok" => p.win,
        "warn" => p.ot,
        "bad" => p.loss,
        _ => p.faint,
    };
    ui.painter().circle_filled(c, 11.0, style::mix(p.panel, color, 0.2));
    let s = Stroke::new(2.0, color);
    match level {
        "ok" => w::check(ui.painter(), c, 5.0, color),
        "warn" => {
            ui.painter().line_segment([c + vec2(0.0, -5.0), c + vec2(0.0, 1.5)], s);
            ui.painter().circle_filled(c + vec2(0.0, 5.0), 1.3, color);
        }
        "bad" => {
            ui.painter().line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], s);
            ui.painter().line_segment([c + vec2(4.0, -4.0), c + vec2(-4.0, 4.0)], s);
        }
        _ => {
            ui.painter().line_segment([c + vec2(-4.0, 0.0), c + vec2(4.0, 0.0)], s);
        }
    }
}
