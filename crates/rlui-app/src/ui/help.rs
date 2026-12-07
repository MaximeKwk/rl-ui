//! Page Aide : ce que RL-UI sait faire (cartes qui mènent aux pages), premiers pas, questions fréquentes.

use super::home::two_cols;
use super::style::{SEMI, family, pal};
use super::text::n;
use super::widgets::{self as w, card, card_head, small};
use super::{App, Page, overlays, page_head, settings, stats, stream};
use eframe::egui::{self, CornerRadius, RichText, Sense, Stroke, Ui, vec2};
use rlui_core::util::JsonExt;

/// Où mène une carte « ce que RL-UI sait faire ».
#[derive(Clone, Copy)]
enum Go {
    Overlays(overlays::Tab),
    InGame,
    Stats,
    Diag,
    Stream(stream::Tab),
    Caster,
    SettingsLinks,
}

impl App {
    pub(super) fn help(&mut self, ui: &mut Ui) {
        let mut to_diag = false;
        page_head(ui, &tx!("h.nav.help"), &tx!("h.help.sub"), |ui| {
            to_diag = w::button(ui, &tx!("h.help.toDiag")).clicked();
        });
        if to_diag {
            self.go(Page::Diag);
        }
        self.discover(ui);
        ui.add_space(16.0);
        two_cols(self, ui, 0.5, |_, ui| start(ui), |_, ui| faq(ui));
        ui.add_space(16.0);
        let donate = self.d.str_at("donate").to_owned();
        if !donate.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(small(tx!("h.support")));
                if w::link(ui, &tx!("h.supportBtn")).clicked() {
                    self.open_url(&donate);
                }
            });
            ui.add_space(6.0);
        }
        ui.label(small(tx!("h.legal")));
    }

    fn discover(&mut self, ui: &mut Ui) {
        let p = pal();
        let cards: Vec<(String, String, Go)> = vec![
            (tx!("h.disc.counter"), tx!("h.disc.counterText"), Go::Overlays(overlays::Tab::Counter)),
            (tx!("h.disc.alerts"), tx!("h.disc.alertsText"), Go::Overlays(overlays::Tab::Alerts)),
            (n("nav.ingame").to_owned(), n("disc.ingame").to_owned(), Go::InGame),
            (tx!("h.disc.themes"), tx!("h.disc.themesText"), Go::Overlays(overlays::Tab::Themes)),
            (tx!("h.disc.market"), tx!("h.disc.marketText"), Go::Overlays(overlays::Tab::Market)),
            (tx!("h.disc.stats"), tx!("h.disc.statsText"), Go::Stats),
            (tx!("h.disc.diag"), tx!("h.disc.diagText"), Go::Diag),
            (tx!("h.disc.obs"), tx!("h.disc.obsText"), Go::Stream(stream::Tab::Obs)),
            (tx!("h.disc.chat"), tx!("h.disc.chatText"), Go::Stream(stream::Tab::Twitch)),
            (tx!("h.disc.caster"), tx!("h.disc.casterText"), Go::Caster),
            (tx!("h.disc.deck"), tx!("h.disc.deckText"), Go::SettingsLinks),
        ];
        let mut pick = None;
        card(ui, |ui| {
            card_head(ui, &tx!("h.disc.title"), |ui| {
                ui.label(small(tx!("h.disc.sub")));
            });
            let gap = 10.0;
            let width = ui.available_width();
            let per_row = (((width + gap) / (220.0 + gap)).floor() as usize).clamp(1, 4);
            let cw = (width - gap * (per_row as f32 - 1.0)) / per_row as f32;
            for row in cards.chunks(per_row) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (title, body, go) in row {
                        let (rect, resp) = ui.allocate_exact_size(vec2(cw, 74.0), Sense::click());
                        let hov = resp.hovered();
                        ui.painter().rect(
                            rect,
                            CornerRadius::same(12),
                            if hov { p.raised2 } else { p.raised },
                            Stroke::new(1.0, if hov { p.accent } else { p.line }),
                            egui::StrokeKind::Inside,
                        );
                        let inner = rect.shrink2(vec2(14.0, 11.0));
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
                        child.spacing_mut().item_spacing.y = 3.0;
                        child.add(egui::Label::new(RichText::new(title).family(family(SEMI)).size(13.5)).truncate());
                        child.add(egui::Label::new(RichText::new(body).size(12.0).color(p.muted)).wrap());
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            pick = Some(*go);
                        }
                    }
                });
                ui.add_space(gap);
            }
        });
        match pick {
            Some(Go::Overlays(t)) => {
                self.ov.tab = t;
                self.go(Page::Overlays);
            }
            Some(Go::InGame) => self.go(Page::InGame),
            Some(Go::Stats) => {
                self.stats.tab = stats::Tab::Overview;
                self.go(Page::Stats);
            }
            Some(Go::Diag) => self.go(Page::Diag),
            Some(Go::Stream(t)) => {
                self.stream.tab = t;
                self.go(Page::Stream);
            }
            Some(Go::Caster) => self.go(Page::Caster),
            Some(Go::SettingsLinks) => {
                self.settings.tab = settings::Tab::Links;
                self.go(Page::Settings);
            }
            None => {}
        }
    }
}

fn start(ui: &mut Ui) {
    let p = pal();
    card(ui, |ui| {
        ui.label(w::h3(tx!("h.help.start")));
        ui.add_space(6.0);
        for (i, k) in ["h.help.s1", "h.help.s2", "h.help.s3"].iter().enumerate() {
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 11.0, p.accent_soft);
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, (i + 1).to_string(), egui::FontId::new(12.0, family(SEMI)), p.accent_text);
                ui.add(egui::Label::new(RichText::new(tx!(k)).size(13.0)).wrap());
            });
            ui.add_space(8.0);
        }
    });
}

fn faq(ui: &mut Ui) {
    card(ui, |ui| {
        ui.label(w::h3(tx!("h.help.faq")));
        ui.add_space(4.0);
        for i in 1..=8 {
            egui::CollapsingHeader::new(RichText::new(tx!(&format!("h.faq.q{i}"))).size(13.0).family(family(SEMI))).id_salt(("faq", i)).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(tx!(&format!("h.faq.a{i}"))).size(12.5).color(pal().muted)).wrap());
            });
        }
    });
}
