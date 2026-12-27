//! Lance le tracker sans interface (tests de bout en bout, ou PC de stream sans écran).
//! Variables : RLUI_DATA (dossier des données), RLUI_DOCS (dossier Documents), RLUI_LOG (chemin de Launch.log),
//! RLUI_WEB (dossier des pages web, trouvé tout seul à côté de l'exécutable ou dans le dépôt sinon).

use rlui_core::engine::{Engine, EngineConfig, Hooks};
use rlui_core::vault::Vault;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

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

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let data_dir = env_path("RLUI_DATA").unwrap_or_else(|| env_path("APPDATA").unwrap_or_else(home).join("RL-UI"));
    let documents_dir = env_path("RLUI_DOCS").unwrap_or_else(|| rlui_core::folders::documents_dir(&home()));
    let hooks = Hooks {
        open_path: Some(Arc::new(|p: &Path| Command::new("explorer").arg(p).spawn().is_ok())),
        open_external: Some(Arc::new(|url: &str| Command::new("cmd").args(["/c", "start", "", url]).spawn().is_ok())),
        ..Hooks::default()
    };
    let engine = Engine::new(EngineConfig {
        vault: Vault::system(&data_dir),
        data_dir: data_dir.clone(),
        documents_dir,
        web_dir: web_dir(),
        log_path: env_path("RLUI_LOG"),
        version: rlui_core::VERSION.to_owned(),
        hooks,
    });
    match engine.start().await {
        Ok(port) => {
            println!("RL-UI (sans interface) — tableau de bord : http://127.0.0.1:{port}/");
            println!("Données : {}", data_dir.display());
        }
        Err(e) => {
            eprintln!("Démarrage impossible : {e}");
            std::process::exit(1);
        }
    }
    let _ = tokio::signal::ctrl_c().await;
    engine.stop().await;
}
