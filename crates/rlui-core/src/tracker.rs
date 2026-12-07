//! Machine à états d'une partie Rocket League à partir des événements de la Stats API
//! (port de `core/tracker.js`).

use crate::rl_log_watcher::Account;

/// Ce que le suivi des parties lit de Launch.log (implémenté par le lecteur du log, ou par un faux dans les tests).
pub trait LogInfo {
    /// Compte connecté sur ce PC, s'il est connu.
    fn account(&self) -> Option<&Account>;
    /// Playlist probable d'une partie démarrée à `since_ms` (tolérance : recherche de partie + chargement).
    fn playlist_for(&self, since_ms: i64) -> Option<i64>;
}
