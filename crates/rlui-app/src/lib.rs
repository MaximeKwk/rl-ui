//! RL-UI — partie bibliothèque de l'application native : intégration au bureau Windows (zone de notification,
//! raccourcis globaux, instance unique, démarrage avec Windows, liens `rlui://`, mise à jour) et overlay en
//! surcouche du jeu. Les pages de l'interface et l'assemblage vivent dans le binaire (`main.rs`).

pub mod desktop;
pub mod ingame;
