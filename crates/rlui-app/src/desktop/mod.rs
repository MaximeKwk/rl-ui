//! Intégration au bureau Windows : zone de notification, raccourcis globaux, instance unique, démarrage avec
//! Windows, liens `rlui://` et mise à jour. Chaque sous-module expose une petite API que `main.rs` assemble.

pub mod autostart;
pub mod hotkeys;
pub mod links;
#[cfg(windows)]
mod reg;
pub mod single_instance;
pub mod tray;
pub mod updater;
