//! Page En jeu : l'overlay dessiné par-dessus Rocket League (fenêtre transparente qui laisse passer les
//! clics). État de l'overlay, mode d'affichage du jeu (le plein écran exclusif l'empêche) et réglages.

use super::style::{DISPLAY_BOLD, family, pal};
use super::text::n;
use super::widgets::{self as w, card, muted, small};
use super::{App, page_head};
use eframe::egui::{RichText, Ui, vec2};
use rlui_core::rl_config::WindowMode;
use rlui_core::util::JsonExt;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct State {
    /// Mode d'affichage du jeu, relu au plus toutes les 5 s (fichier `TASystemSettings.ini`).
    mode: Option<(WindowMode, Instant)>,
}

impl App {
    pub(super) fn ingame(&mut self, ui: &mut Ui) {
        let p = pal();
        let mode = self.window_mode();
        let code = self.ingame_code(mode);
        page_head(ui, n("ig.title"), "", |_| {});
        ui.label(muted(n("ig.lead")));
        ui.add_space(14.0);

        // état
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot, txt) = match code.as_str() {
                    "shown" => (w::Dot::Live, n("ig.stShown")),
                    "disabled" => (w::Dot::Off, n("ig.stOff")),
                    "noGame" => (w::Dot::Off, n("ig.stNoGame")),
                    "fullscreen" => (w::Dot::Err, n("ig.fullscreen")),
                    "nothing" => (w::Dot::Ok, n("ig.stNothing")),
                    _ => (w::Dot::Warn, n("ig.stHidden")),
                };
                w::dot(ui, dot, 6.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(small(n("ig.status")));
                    ui.label(RichText::new(txt).family(family(DISPLAY_BOLD)).size(16.0));
                });
            });
            ui.add_space(8.0);
            let mode_txt = match mode {
                WindowMode::Borderless => n("ig.modeBorderless"),
                WindowMode::Windowed => n("ig.modeWindowed"),
                WindowMode::Fullscreen => n("ig.modeFullscreen"),
                WindowMode::Unknown => n("ig.modeUnknown"),
            };
            w::setting_row(ui, n("ig.mode"), None, 260.0, |ui| {
                let c = match mode {
                    WindowMode::Fullscreen => p.loss,
                    WindowMode::Unknown => p.muted,
                    _ => p.win,
                };
                w::pill(ui, mode_txt, c);
            });
            if mode == WindowMode::Fullscreen {
                ui.add_space(6.0);
                w::notice(ui, p.loss, |ui| {
                    ui.label(w::bold(n("ig.fullscreen")));
                    ui.label(RichText::new(n("ig.fullscreenHelp")).size(13.0));
                });
            }
        });
        ui.add_space(16.0);

        // réglages
        card(ui, |ui| {
            self.sw(ui, "ingame.enabled", n("ig.enabled"), None);
            w::row_line(ui);
            ui.add_space(4.0);
            self.sw(ui, "ingame.counter", n("ig.counter"), Some(n("ig.counterHelp")));
            let layouts = [("boost", n("ig.boost").to_owned()), ("horizontal", n("ig.horizontal").to_owned()), ("vertical", n("ig.vertical").to_owned())];
            self.seg_row(ui, "ingame.counterLayout", n("ig.layout"), None, &layouts);
            if self.s_str("ingame.counterLayout") != "boost" {
                let corners = [
                    ("top-left", n("ig.tl").to_owned()),
                    ("top-right", n("ig.tr").to_owned()),
                    ("bottom-left", n("ig.bl").to_owned()),
                    ("bottom-right", n("ig.br").to_owned()),
                ];
                self.seg_row(ui, "ingame.position", n("ig.position"), None, &corners);
            }
            self.slider_row(ui, "ingame.scale", n("ig.scale"), None, 0.5..=2.0, 0.05, |v| format!("{:.0} %", v * 100.0));
            w::row_line(ui);
            ui.add_space(4.0);
            self.sw(ui, "ingame.caster", n("ig.caster"), Some(n("ig.casterHelp")));
            self.sw(ui, "ingame.onlyWhenFocused", n("ig.focused"), Some(n("ig.focusedHelp")));
            w::setting_row(ui, n("ig.hotkey"), None, 220.0, |ui| self.hotkey_input(ui, "hotkeys.ingame"));
            ui.add_space(8.0);
            ui.label(small(n("ig.themesNote")));
        });
        ui.add_space(16.0);

        // Stream Deck
        let key = super::overlays::urlencode(self.d["settings"].str_at("apiKey"));
        let url = self.local_url(&format!("/api/action/toggle-ingame?key={key}"));
        let mut copy = false;
        card(ui, |ui| {
            ui.label(w::h3("Stream Deck"));
            ui.label(muted(tx!("h.set.deckHelp")));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                w::fixed_label(ui, 220.0, RichText::new(n("ig.deckUrl")).size(12.5));
                let mut shown = url.clone();
                let tw = (ui.available_width() - 80.0).max(80.0);
                ui.add(eframe::egui::TextEdit::singleline(&mut shown).desired_width(tw).interactive(false).font(eframe::egui::TextStyle::Small).margin(vec2(6.0, 3.0)));
                copy = w::button_small(ui, &tx!("d.copy")).clicked();
            });
        });
        if copy {
            self.copy(&url);
        }
        // l'état de l'overlay bouge sans que le moteur change (jeu au premier plan…)
        self.ctx.request_repaint_after(Duration::from_secs(1));
    }

    /// Mode d'affichage choisi dans le jeu (relu au plus toutes les 5 s).
    fn window_mode(&mut self) -> WindowMode {
        if let Some((m, at)) = self.ingame.mode
            && at.elapsed() < Duration::from_secs(5)
        {
            return m;
        }
        let docs = self.engine.with(|c| c.documents_dir.clone());
        let m = rlui_core::rl_config::window_mode(&docs);
        self.ingame.mode = Some((m, Instant::now()));
        m
    }

    /// État de l'overlay : celui de l'overlay en jeu s'il est branché, sinon déduit des réglages et du jeu.
    fn ingame_code(&self, mode: WindowMode) -> String {
        if let Some(f) = &self.extras.ingame_status {
            return f();
        }
        if !self.s_bool("ingame.enabled") {
            "disabled".into()
        } else if self.d["status"].str_at("rl") == "closed" {
            "noGame".into()
        } else if mode == WindowMode::Fullscreen {
            "fullscreen".into()
        } else {
            "hidden".into()
        }
    }
}
