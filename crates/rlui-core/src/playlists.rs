//! Identifiants de playlists Rocket League (lus dans Launch.log : `Playlist-11`, `PlaylistId=11`…).
//! Catégories : ranked | casual | extra | tournament | private | offline | training.

use crate::i18n::{self, Lang};
use crate::record::MatchRecord;
use crate::tr;
use serde::Serialize;

pub struct PlaylistDef {
    pub id: i64,
    /// [anglais, français]
    pub name: [&'static str; 2],
    pub short: [&'static str; 2],
    pub cat: &'static str,
}

const fn p(id: i64, name: [&'static str; 2], short: [&'static str; 2], cat: &'static str) -> PlaylistDef {
    PlaylistDef { id, name, short, cat }
}

pub static PLAYLISTS: &[PlaylistDef] = &[
    p(1, ["1v1 Casual", "1v1 Occasionnel"], ["1v1", "1v1"], "casual"),
    p(2, ["2v2 Casual", "2v2 Occasionnel"], ["2v2", "2v2"], "casual"),
    p(3, ["3v3 Casual", "3v3 Occasionnel"], ["3v3", "3v3"], "casual"),
    p(4, ["Chaos 4v4", "Chaos 4v4"], ["4v4", "4v4"], "casual"),
    p(6, ["Private match", "Partie privée"], ["Private", "Privée"], "private"),
    p(7, ["Season (offline)", "Saison (hors-ligne)"], ["Season", "Saison"], "offline"),
    p(8, ["Split screen", "Écran partagé"], ["Local", "Local"], "offline"),
    p(9, ["Training", "Entraînement"], ["Training", "Training"], "training"),
    p(10, ["1v1 Ranked", "1v1 Classé"], ["1v1", "1v1"], "ranked"),
    p(11, ["2v2 Ranked", "2v2 Classé"], ["2v2", "2v2"], "ranked"),
    p(12, ["Solo 3v3 Ranked", "Solo 3v3 Classé"], ["3v3", "3v3"], "ranked"),
    p(13, ["3v3 Ranked", "3v3 Classé"], ["3v3", "3v3"], "ranked"),
    p(15, ["Snow Day", "Snow Day"], ["Snow Day", "Snow Day"], "extra"),
    p(16, ["Rocket Labs", "Rocket Labs"], ["Labs", "Labs"], "extra"),
    p(17, ["Hoops", "Hoops"], ["Hoops", "Hoops"], "extra"),
    p(18, ["Rumble", "Rumble"], ["Rumble", "Rumble"], "extra"),
    p(19, ["Workshop", "Workshop"], ["Workshop", "Workshop"], "offline"),
    p(20, ["Training editor", "Éditeur d'entraînement"], ["Training", "Training"], "training"),
    p(21, ["Custom training", "Entraînement perso"], ["Training", "Training"], "training"),
    p(22, ["Tournament", "Tournoi"], ["Tournament", "Tournoi"], "tournament"),
    p(23, ["Dropshot", "Dropshot"], ["Dropshot", "Dropshot"], "extra"),
    p(24, ["LAN match", "Partie LAN"], ["LAN", "LAN"], "private"),
    p(26, ["FACEIT", "FACEIT"], ["FACEIT", "FACEIT"], "private"),
    p(27, ["Hoops Ranked", "Hoops Classé"], ["Hoops", "Hoops"], "ranked"),
    p(28, ["Rumble Ranked", "Rumble Classé"], ["Rumble", "Rumble"], "ranked"),
    p(29, ["Dropshot Ranked", "Dropshot Classé"], ["Dropshot", "Dropshot"], "ranked"),
    p(30, ["Snow Day Ranked", "Snow Day Classé"], ["Snow Day", "Snow Day"], "ranked"),
    p(34, ["Tournament", "Tournoi"], ["Tournament", "Tournoi"], "tournament"),
    p(73, ["Online freeplay", "Jeu libre en ligne"], ["Freeplay", "Freeplay"], "training"),
];

pub static CATEGORY_LABELS: &[(&str, [&str; 2])] = &[
    ("ranked", ["Ranked", "Classé"]),
    ("casual", ["Casual", "Occasionnel"]),
    ("extra", ["Extra modes", "Modes extra"]),
    ("tournament", ["Tournaments", "Tournois"]),
    ("private", ["Private matches", "Parties privées"]),
    ("offline", ["Offline", "Hors-ligne"]),
    ("training", ["Training", "Entraînement"]),
    ("unknown", ["Unknown mode", "Mode inconnu"]),
];

fn pick(v: &[&'static str; 2]) -> &'static str {
    v[if i18n::lang() == Lang::Fr { 1 } else { 0 }]
}

pub fn find(id: i64) -> Option<&'static PlaylistDef> {
    PLAYLISTS.iter().find(|p| p.id == id)
}

/// Catégories → libellé dans la langue actuelle (ordre fixe).
pub fn category_labels() -> serde_json::Map<String, serde_json::Value> {
    CATEGORY_LABELS.iter().map(|(k, v)| (k.to_string(), serde_json::Value::from(pick(v)))).collect()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlaylistInfo {
    pub id: Option<i64>,
    pub name: String,
    pub short: String,
    pub cat: &'static str,
    pub ranked: bool,
}

/// `online` = la partie a un MatchGuid (en ligne / LAN).
pub fn describe(id: Option<i64>, online: bool) -> PlaylistInfo {
    let Some(n) = id else {
        return PlaylistInfo {
            id: None,
            name: tr!(if online { "s.pl.online" } else { "s.pl.offline" }),
            short: String::new(),
            cat: if online { "unknown" } else { "offline" },
            ranked: false,
        };
    };
    match find(n) {
        Some(p) => PlaylistInfo { id: Some(n), name: pick(&p.name).into(), short: pick(&p.short).into(), cat: p.cat, ranked: p.cat == "ranked" },
        // playlists inconnues = modes temporaires / événements
        None => PlaylistInfo { id: Some(n), name: tr!("s.pl.special", n = n), short: tr!("s.pl.specialShort"), cat: "extra", ranked: false },
    }
}

/// Nom du mode d'une partie enregistrée, dans la langue actuelle.
pub fn label(r: &MatchRecord) -> String {
    if r.manual {
        return tr!("manual");
    }
    if r.playlist_id.is_some() {
        return describe(r.playlist_id, true).name;
    }
    match r.category.as_deref() {
        Some("offline") => tr!("s.pl.offline"),
        Some("unknown") => tr!("s.pl.online"),
        _ => match r.playlist_name.as_deref() {
            Some(n) if !n.is_empty() => n.to_owned(),
            _ => tr!("unknown"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlists() {
        crate::i18n::set_thread_lang(Some(Lang::En));
        assert_eq!(describe(Some(11), true).name, "2v2 Ranked");
        assert!(describe(Some(11), true).ranked);
        assert_eq!(describe(Some(2), true).cat, "casual");
        assert_eq!(describe(Some(999), true).cat, "extra");
        assert_eq!(describe(None, true).cat, "unknown");
        assert_eq!(describe(None, false).cat, "offline");
        crate::i18n::set_thread_lang(Some(Lang::Fr));
        assert_eq!(describe(Some(11), true).name, "2v2 Classé");
    }
}
