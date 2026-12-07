//! Outil de développement : vérifie la reprise d'un dossier de données de la v2.
//!
//! cargo run -p rlui-core --example reprise_v2 -- <COPIE du dossier de données> <sortie.json>
//!
//! À lancer uniquement sur une copie : les secrets de la v2 relus y sont rescellés au format v3.
//! N'affiche jamais la valeur d'un secret, seulement s'il a pu être relu.

use rlui_core::store::Store;
use rlui_core::vault::Vault;
use rlui_core::{insights, stats};
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(dir), Some(out)) = (args.next().map(PathBuf::from), args.next().map(PathBuf::from)) else {
        eprintln!("usage : reprise_v2 <copie du dossier de données> <sortie.json>");
        std::process::exit(2);
    };
    let before = std::fs::read_to_string(dir.join("data.json")).unwrap_or_default();
    let sealed_v1 = before.matches("enc:v1:").count();
    let t0 = std::time::Instant::now();
    let st = Store::open(&dir, Vault::system(&dir));
    let load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let secret = |k: &str| if st.settings()["obs"][k].as_str().unwrap_or("").is_empty() { "vide" } else { "relu" };
    let all: Vec<_> = st.data.matches.iter().collect();
    let report = serde_json::json!({
        "loadMs": (load_ms * 10.0).round() / 10.0,
        "matches": st.data.matches.len(),
        "sessions": st.data.sessions.len(),
        "journal": st.data.journal.len(),
        "extraKeys": st.data.extra.keys().collect::<Vec<_>>(),
        "secretsV1": sealed_v1,
        "obsPassword": secret("password"),
        "slToken": secret("slToken"),
        "statsAll": stats::compute(all.iter().copied()),
        "statsSession": stats::compute(st.session_matches(None)),
        "sessionsTotal": insights::sessions(&st, 5).total,
        "byPlaylist": stats::by_playlist(all.iter().copied()),
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    std::fs::write(&out, st.to_json().unwrap()).unwrap();
}
