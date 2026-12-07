//! RL-UI : l'application de bureau. Le moteur (suivi des parties, serveur des overlays OBS) tourne dans le
//! runtime tokio ; l'interface native (egui) le lit et le pilote en direct.
//!
//! Variables (développement et tests) : RLUI_DATA (dossier des données), RLUI_DOCS (dossier Documents),
//! RLUI_LOG (Launch.log), RLUI_WEB (pages web), RLUI_PAGE (page ouverte au démarrage), RLUI_SIZE (`1280x800`),
//! RLUI_SHOTS (dossier : capture chaque page puis quitte).

// Fenêtre console masquée dans la version publiée
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use eframe::egui;
use rlui_core::engine::{Engine, EngineConfig, Hooks};
use rlui_core::vault::Vault;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home() -> PathBuf {
    env_path("USERPROFILE").or_else(|| env_path("HOME")).unwrap_or_else(|| PathBuf::from("."))
}

/// Dossier `web` : variable, à côté de l'exécutable, ou dans un dossier parent (dépôt en développement).
fn web_dir() -> PathBuf {
    if let Some(p) = env_path("RLUI_WEB") {
        return p;
    }
    let looks_right = |p: &Path| p.join("overlay").join("counter.html").is_file();
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1) {
            let w = dir.join("web");
            if looks_right(&w) {
                return w;
            }
        }
    }
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web"))
}

/// Taille de la fenêtre au démarrage (`RLUI_SIZE=1280x800`).
fn window_size() -> [f32; 2] {
    std::env::var("RLUI_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some([w.trim().parse().ok()?, h.trim().parse().ok()?])
        })
        .unwrap_or([1240.0, 800.0])
}

fn main() -> eframe::Result {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().thread_name("rlui").build().expect("runtime tokio");
    let data_dir = env_path("RLUI_DATA").unwrap_or_else(|| env_path("APPDATA").unwrap_or_else(home).join("RL-UI"));
    let documents_dir = env_path("RLUI_DOCS").unwrap_or_else(|| home().join("Documents"));

    // le moteur prévient l'interface (au plus toutes les 120 ms) : elle relit l'état et se redessine
    let ctx_cell: Arc<OnceLock<egui::Context>> = Arc::default();
    let dirty = Arc::new(AtomicBool::new(true));
    let hooks = Hooks {
        on_changed: Some({
            let (cell, dirty) = (ctx_cell.clone(), dirty.clone());
            Arc::new(move || {
                dirty.store(true, Ordering::Release);
                if let Some(ctx) = cell.get() {
                    ctx.request_repaint();
                }
            })
        }),
        open_path: Some(Arc::new(|p: &Path| ui::open_target(&p.to_string_lossy()))),
        open_external: Some(Arc::new(ui::open_target)),
        ..Hooks::default()
    };
    let engine = {
        let _guard = rt.enter();
        Engine::new(EngineConfig {
            vault: Vault::system(&data_dir),
            data_dir,
            documents_dir,
            web_dir: web_dir(),
            log_path: env_path("RLUI_LOG"),
            version: rlui_core::VERSION.to_owned(),
            hooks,
        })
    };
    if let Err(e) = rt.block_on(engine.start()) {
        eprintln!("Serveur des overlays : {e}");
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("RL-UI").with_inner_size(window_size()).with_min_inner_size([900.0, 580.0]),
        ..Default::default()
    };
    let (ui_engine, handle) = (engine.clone(), rt.handle().clone());
    let res = eframe::run_native(
        "RL-UI",
        options,
        Box::new(move |cc| {
            let _ = ctx_cell.set(cc.egui_ctx.clone());
            Ok(Box::new(ui::App::new(cc, ui_engine, handle, dirty, ui::Extras::default())))
        }),
    );
    rt.block_on(engine.stop());
    res
}
