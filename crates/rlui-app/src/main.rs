//! RL-UI : l'application de bureau. Le moteur (suivi des parties, serveur des overlays OBS) tourne dans le
//! runtime tokio ; l'interface native (egui) le lit et le pilote en direct.
//!
//! Variables (développement et tests) : RLUI_DATA (dossier des données), RLUI_DOCS (dossier Documents),
//! RLUI_LOG (Launch.log), RLUI_WEB (pages web, sinon celles embarquées), RLUI_PAGE (page ouverte au démarrage),
//! RLUI_SIZE (`1280x800`), RLUI_SHOTS (dossier : capture chaque page puis quitte, sans zone de notification,
//! raccourcis ni overlay en jeu), RLUI_GAME_EXE (fenêtre suivie par l'overlay en jeu à la place de RocketLeague.exe ;
//! avec RLUI_DATA, l'overlay en jeu ne suit que cette fenêtre, jamais le vrai jeu).
//!
//! Avec RLUI_DATA, l'instance unique est séparée de celle de la vraie application, le dossier local (pages extraites,
//! mises à jour) est `RLUI_DATA\local` et rien n'est écrit dans le registre (démarrage avec Windows, liens `rlui://`).

// Fenêtre console masquée dans la version publiée
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod shell;
mod ui;
mod web;

use eframe::egui;
use rlui_app::desktop::single_instance::{self, Acquired};
use rlui_app::desktop::updater::{Mode, Updater, UpdaterOptions};
use rlui_app::desktop::{autostart, hotkeys::Hotkeys, links, tray};
use rlui_app::ingame::watch;
use rlui_core::engine::{Engine, EngineConfig, Hooks, UpdateHook};
use rlui_core::fetch::HttpClient;
use rlui_core::vault::Vault;
use serde_json::{Value, json};
use shell::{Desk, Shell, Signals};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home() -> PathBuf {
    env_path("USERPROFILE").or_else(|| env_path("HOME")).unwrap_or_else(|| PathBuf::from("."))
}

/// Dossier local de l'application (pages web extraites, mises à jour téléchargées) ; dans les données de test sous
/// RLUI_DATA, pour ne jamais toucher à celui de la vraie application.
fn local_dir() -> PathBuf {
    match env_path("RLUI_DATA") {
        Some(data) => data.join("local"),
        None => env_path("LOCALAPPDATA").unwrap_or_else(home).join("RL-UI-v3"),
    }
}

/// Pages web : RLUI_WEB, celles du dépôt en développement, sinon celles embarquées dans l'exécutable (extraites
/// dans le dossier local au premier lancement).
fn web_dir(local: &Path) -> PathBuf {
    if let Some(p) = env_path("RLUI_WEB") {
        return p;
    }
    let repo = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web"));
    if cfg!(debug_assertions) && repo.join("overlay").join("counter.html").is_file() {
        return repo;
    }
    web::extract(local).unwrap_or_else(|e| {
        eprintln!("Pages web : {e}");
        repo
    })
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

/// Réveille l'interface depuis un autre fil (moteur, suivi du jeu, zone de notification…).
fn waker(cell: &Arc<OnceLock<egui::Context>>, wake: &Arc<AtomicBool>) -> impl Fn() + Send + Sync + 'static {
    let (cell, wake) = (cell.clone(), wake.clone());
    move || {
        wake.store(true, Ordering::Release);
        if let Some(ctx) = cell.get() {
            ctx.request_repaint();
        }
    }
}

/// Icône de la fenêtre (web/assets/icon.png).
fn window_icon() -> Option<egui::IconData> {
    let (rgba, width, height) = tray::decode_png(tray::APP_ICON_PNG)?;
    Some(egui::IconData { rgba, width, height })
}

/// `check` / `install` des pages Réglages (et de l'API) : l'installation se fait après l'arrêt du moteur.
fn update_hook(updater: Arc<OnceLock<Arc<Updater>>>, install: Arc<AtomicBool>, cell: Arc<OnceLock<egui::Context>>) -> UpdateHook {
    Arc::new(move |name: &str| {
        let (updater, install, cell, name) = (updater.clone(), install.clone(), cell.clone(), name.to_owned());
        Box::pin(async move {
            let Some(u) = updater.get().cloned() else { return json!({ "ok": false }) };
            match name.as_str() {
                "check" => json!({ "ok": true, "update": u.check(true, true).await }),
                "install" => {
                    let ready = u.status()["state"] == "ready";
                    if ready {
                        install.store(true, Ordering::Release);
                        if let Some(ctx) = cell.get() {
                            ctx.request_repaint();
                        }
                    }
                    json!({ "ok": ready })
                }
                _ => json!({ "ok": false }),
            }
        })
    })
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let test_data = env_path("RLUI_DATA").is_some();
    let shots = env_path("RLUI_SHOTS").is_some();
    let ctx_cell: Arc<OnceLock<egui::Context>> = Arc::default();
    let sig = Signals::default();
    // même identifiant que la v2 et que les raccourcis de l'installeur (pas en test : la fenêtre resterait à part)
    if !test_data && !shots {
        rlui_app::desktop::set_app_user_model_id();
    }

    // instance unique : une seconde instance passe ses arguments (lien rlui://) à la première et s'arrête
    let primary = if shots {
        None
    } else {
        let id = if test_data { format!("{}-test", single_instance::APP_ID) } else { single_instance::APP_ID.to_owned() };
        match single_instance::acquire_notify(&id, &args, waker(&ctx_cell, &sig.wake)) {
            Acquired::First(p) => Some(p),
            Acquired::Other { .. } => return Ok(()),
        }
    };

    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().thread_name("rlui").build().expect("runtime tokio");
    let data_dir = env_path("RLUI_DATA").unwrap_or_else(|| env_path("APPDATA").unwrap_or_else(home).join("RL-UI"));
    let documents_dir = env_path("RLUI_DOCS").unwrap_or_else(|| rlui_core::folders::documents_dir(&home()));
    let exe = std::env::current_exe().unwrap_or_default();
    let dev = cfg!(debug_assertions);
    let local = local_dir();

    // le moteur prévient l'interface (au plus toutes les 120 ms) : elle relit l'état et se redessine
    let dirty = Arc::new(AtomicBool::new(true));
    let updater_cell: Arc<OnceLock<Arc<Updater>>> = Arc::default();
    let hooks = Hooks {
        on_changed: Some({
            let (dirty, wake) = (dirty.clone(), waker(&ctx_cell, &sig.wake));
            Arc::new(move || {
                dirty.store(true, Ordering::Release);
                wake();
            })
        }),
        open_path: Some(Arc::new(|p: &Path| ui::open_target(&p.to_string_lossy()))),
        open_external: Some(Arc::new(ui::open_target)),
        update_action: Some(update_hook(updater_cell.clone(), sig.install.clone(), ctx_cell.clone())),
        no_donate: Mode::detect(&exe, dev) == Mode::Store,
        ..Hooks::default()
    };
    let engine = {
        let _guard = rt.enter();
        Engine::new(EngineConfig {
            vault: Vault::system(&data_dir),
            data_dir,
            documents_dir: documents_dir.clone(),
            web_dir: web_dir(&local),
            log_path: env_path("RLUI_LOG"),
            version: rlui_core::VERSION.to_owned(),
            hooks,
        })
    };
    if let Err(e) = rt.block_on(engine.start()) {
        eprintln!("Serveur des overlays : {e}");
        engine.with(|c| c.log(rlui_core::tr!("s.restartFail", e = e.to_string()), "error"));
    }

    // mises à jour depuis les releases (rien en développement ni pour le Store)
    let updates_dir = local.join("updates");
    let on_status = {
        let engine = engine.clone();
        move |st: &Value| engine.with(|c| c.set_update_status(st.clone()))
    };
    let updater = Arc::new(Updater::new(UpdaterOptions::new(Arc::new(HttpClient::new()), rlui_core::VERSION, Mode::detect(&exe, dev), updates_dir, on_status)));
    let _ = updater_cell.set(updater.clone());
    updater.start();
    if !shots {
        let engine = engine.clone();
        rt.spawn(updater.clone().run(move || engine.with(|c| c.store.settings()["app"]["autoUpdate"] != Value::Bool(false))));
    }

    // liens rlui:// : inscrits pour cet exécutable sans écraser ceux d'une autre installation (la v2)
    let registry = !dev && !test_data && !shots && Mode::detect(&exe, dev) != Mode::Store;
    let exe_s = exe.to_string_lossy().into_owned();
    if registry && let Err(e) = links::register(links::PROTOCOL_KEY, &exe_s, false) {
        eprintln!("Liens rlui:// : {e}");
    }

    let link = links::link_in(&args);
    let start_hidden = !shots && link.is_none() && (args.iter().any(|a| a == autostart::HIDDEN_ARG) || engine.with(|c| c.store.settings()["app"]["startMinimized"] == Value::Bool(true)));
    let mut viewport = egui::ViewportBuilder::default().with_title("RL-UI").with_inner_size(window_size()).with_min_inner_size([900.0, 580.0]);
    if start_hidden {
        // eframe montre la fenêtre après sa première image : hors de l'écran, elle est cachée à la suivante (shell)
        viewport = viewport.with_position([-32000.0, -32000.0]);
    }
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let (ui_engine, handle, ui_sig) = (engine.clone(), rt.handle().clone(), sig.clone());
    let res = eframe::run_native(
        "RL-UI",
        options,
        Box::new(move |cc| {
            let _ = ctx_cell.set(cc.egui_ctx.clone());
            // zone de notification, raccourcis et suivi du jeu : créés sur le fil de l'interface
            let desk = (!shots).then(|| {
                let notify = waker(&ctx_cell, &ui_sig.wake);
                let tray = tray::Tray::new(tray::TRAY_ICON_PNG, waker(&ctx_cell, &ui_sig.wake)).map_err(|e| eprintln!("Zone de notification : {e}")).ok();
                let hotkeys = Hotkeys::new(waker(&ctx_cell, &ui_sig.wake)).map_err(|e| eprintln!("Raccourcis globaux : {e}")).ok();
                // avec des données de test, jamais par-dessus le vrai jeu : seulement la fenêtre de RLUI_GAME_EXE, sinon aucune
                let game = std::env::var("RLUI_GAME_EXE").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| if test_data { String::new() } else { "RocketLeague.exe".into() });
                Desk { primary, tray, hotkeys, watch: watch::start(&game, notify), registry, exe: exe_s }
            });
            let extras = ui::Extras {
                ingame_status: desk.as_ref().is_some_and(|d| d.watch.is_some()).then(|| {
                    let st = ui_sig.ingame.clone();
                    Arc::new(move || st.lock().map(|s| (*s).to_owned()).unwrap_or_default()) as Arc<dyn Fn() -> String + Send + Sync>
                }),
            };
            let app = ui::App::new(cc, ui_engine.clone(), handle, dirty, extras);
            let mut shell = Shell::new(app, ui_engine, ui_sig, desk, documents_dir, !start_hidden);
            if let Some(l) = link {
                shell.open_link(&l);
            }
            Ok(Box::new(shell))
        }),
    );
    rt.block_on(engine.stop());
    // « Redémarrer pour installer » : l'installeur (silencieux) relance l'application une fois fini
    if sig.install.load(Ordering::Acquire) && !updater.install() {
        eprintln!("Mise à jour : installeur introuvable");
    }
    res
}
