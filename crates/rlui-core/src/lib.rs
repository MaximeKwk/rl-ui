//! RL-UI — cœur sans interface : suivi des parties via la Stats API de Rocket League, MMR, sessions,
//! serveur local des overlays OBS (HTTP + WebSocket) et intégrations (OBS, Streamlabs, Twitch, thèmes).

pub mod caster;
pub mod caster_assets;
pub mod compose;
pub mod diagnostic;
pub mod engine;
pub mod fetch;
pub mod folders;
pub mod hub;
pub mod i18n;
pub mod insights;
pub mod journal;
pub mod json_framer;
pub mod jsval;
pub mod market;
pub mod migrate;
pub mod mmr;
pub mod playlists;
pub mod record;
pub mod rl_config;
pub mod rl_log_watcher;
pub mod scenarios;
pub mod server;
pub mod settings;
pub mod stats;
pub mod stats_api;
pub mod store;
pub mod stream_bridge;
pub mod text_export;
pub mod theme_format;
pub mod theme_starters;
pub mod themes;
pub mod tracker;
pub mod twitch;
pub mod util;
pub mod vault;
pub mod zip;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
