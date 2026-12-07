// Fenêtre console masquée dans la version publiée
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rlui_app::ingame;

use eframe::egui;
use std::sync::{Arc, OnceLock};

static CTX: OnceLock<egui::Context> = OnceLock::new();
const OVERLAY_ID: &str = "rlui-ingame";

struct App {
    watch: ingame::watch::Watch,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let g = self.watch.get();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(format!("RL-UI {} — prototype de l'overlay en jeu", rlui_core::VERSION));
            ui.label(format!("{g:?}"));
        });
        if g.found && !g.minimized {
            let watch = self.watch.clone();
            let id = egui::ViewportId::from_hash_of(OVERLAY_ID);
            let builder = egui::ViewportBuilder::default()
                .with_title(ingame::OVERLAY_TITLE)
                .with_decorations(false)
                .with_transparent(true)
                .with_always_on_top()
                .with_mouse_passthrough(true)
                .with_taskbar(false)
                .with_active(false)
                .with_has_shadow(false)
                .with_resizable(false)
                .with_inner_size([400.0, 300.0]);
            ui.ctx().show_viewport_deferred(id, builder, move |ui, _class| {
                let g = watch.get();
                ingame::place_overlay(g.rect, g.found && !g.minimized);
                egui::CentralPanel::no_frame().show(ui, |ui| {
                    let s = g.scale.max(0.5);
                    let plate = egui::Rect::from_min_size(egui::pos2(24.0 / s, 24.0 / s), egui::vec2(320.0, 74.0));
                    let p = ui.painter();
                    p.rect_filled(plate, 10.0, egui::Color32::from_rgba_unmultiplied(12, 18, 22, 235));
                    p.text(plate.left_center() + egui::vec2(18.0, 0.0), egui::Align2::LEFT_CENTER, "3 W   1 L   75 %   +32 MMR", egui::FontId::proportional(26.0), egui::Color32::from_rgb(46, 242, 160));
                    // cadre de contrôle : doit suivre exactement la zone de jeu
                    p.rect_stroke(ui.max_rect().shrink(2.0), 0.0, egui::Stroke::new(3.0, egui::Color32::from_rgb(255, 176, 32)), egui::StrokeKind::Inside);
                });
            });
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
}

fn main() -> eframe::Result {
    let exe = std::env::var("RLUI_GAME_EXE").unwrap_or_else(|_| "RocketLeague.exe".into());
    let watch = ingame::watch::start(&exe, || {
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
            ctx.request_repaint_of(egui::ViewportId::from_hash_of(OVERLAY_ID));
        }
    })
    .expect("suivi de la fenêtre du jeu");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("RL-UI").with_inner_size([900.0, 300.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RL-UI",
        options,
        Box::new(move |cc| {
            let _ = CTX.set(cc.egui_ctx.clone());
            let _ = Arc::new(());
            Ok(Box::new(App { watch }))
        }),
    )
}
