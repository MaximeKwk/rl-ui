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

/// AppUserModelID de RL-UI : celui de la v2 (`appId` d'electron-builder), posé aussi par l'installeur sur ses
/// raccourcis (`build/installer.nsi`). La barre des tâches regroupe ainsi la fenêtre avec les raccourcis et les
/// épingles existants, y compris ceux créés par la v2.
pub const APP_USER_MODEL_ID: &str = "com.zoxam.rlui";

/// Donne au processus l'AppUserModelID de RL-UI (avant la première fenêtre). Rien n'est écrit dans le registre.
pub fn set_app_user_model_id() {
    #[cfg(windows)]
    {
        let id = windows::core::HSTRING::from(APP_USER_MODEL_ID);
        // SAFETY : chaîne terminée par un zéro, valide pendant l'appel (Windows en garde une copie).
        let _ = unsafe { windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&id) };
    }
}
