//! Enregistrements de data.json : parties, sessions.
//!
//! Types serrés (bien plus légers en mémoire qu'un arbre JSON : 20 000 parties tiennent en quelques Mo),
//! lus avec tolérance (un champ d'un type inattendu est ignoré, jamais une erreur de chargement) et
//! réécrits avec les mêmes noms de champs que la v2. Les champs inconnus sont gardés tels quels.

use crate::util::{Num, field};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

fn is_false(b: &bool) -> bool {
    !*b
}

/// Ma ligne de stats dans une partie.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MeStats {
    pub name: String,
    pub id: Option<String>,
    pub score: i64,
    pub goals: i64,
    pub assists: i64,
    pub saves: i64,
    pub shots: i64,
    pub demos: i64,
}

impl MeStats {
    pub fn from_value(v: &Value) -> Option<MeStats> {
        let o = v.as_object()?;
        Some(MeStats {
            name: field::str(o, "name").unwrap_or_default(),
            id: field::str(o, "id"),
            score: field::i64(o, "score").unwrap_or(0),
            goals: field::i64(o, "goals").unwrap_or(0),
            assists: field::i64(o, "assists").unwrap_or(0),
            saves: field::i64(o, "saves").unwrap_or(0),
            shots: field::i64(o, "shots").unwrap_or(0),
            demos: field::i64(o, "demos").unwrap_or(0),
        })
    }

    /// `m.me[f] || 0` pour les moyennes par partie.
    pub fn stat(&self, f: &str) -> i64 {
        match f {
            "score" => self.score,
            "goals" => self.goals,
            "assists" => self.assists,
            "saves" => self.saves,
            "shots" => self.shots,
            "demos" => self.demos,
            _ => 0,
        }
    }
}

/// Un joueur dans le tableau d'une partie.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerLine {
    pub name: String,
    pub team: i64,
    pub score: i64,
    pub goals: i64,
    pub assists: i64,
    pub saves: i64,
    pub shots: i64,
    pub is_me: bool,
    pub left: bool,
}

impl PlayerLine {
    pub fn from_value(v: &Value) -> Option<PlayerLine> {
        let o = v.as_object()?;
        Some(PlayerLine {
            name: field::str(o, "name").unwrap_or_default(),
            team: field::i64(o, "team").unwrap_or(0),
            score: field::i64(o, "score").unwrap_or(0),
            goals: field::i64(o, "goals").unwrap_or(0),
            assists: field::i64(o, "assists").unwrap_or(0),
            saves: field::i64(o, "saves").unwrap_or(0),
            shots: field::i64(o, "shots").unwrap_or(0),
            is_me: field::truthy(o, "isMe"),
            left: field::truthy(o, "left"),
        })
    }
}

/// Variation de MMR attribuée à une partie.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MatchMmr {
    pub key: String,
    pub playlist: Option<i64>,
    pub before: Option<Num>,
    pub after: Option<Num>,
    pub delta: Num,
    /// estimated | exact | grouped | unknown
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub learned: Option<bool>,
}

impl MatchMmr {
    pub fn from_value(v: &Value) -> Option<MatchMmr> {
        let o = v.as_object()?;
        Some(MatchMmr {
            key: field::str(o, "key").unwrap_or_default(),
            playlist: field::i64(o, "playlist"),
            before: field::f64(o, "before").map(Num),
            after: field::f64(o, "after").map(Num),
            delta: Num(field::f64(o, "delta").unwrap_or(0.0)),
            status: field::str(o, "status").unwrap_or_default(),
            learned: o.get("learned").and_then(Value::as_bool),
        })
    }

    /// Variation réelle (lue dans le journal du jeu), seule ou partagée entre parties enchaînées.
    pub fn is_sure(&self) -> bool {
        self.status == "exact" || self.status == "grouped"
    }
}

/// Une partie gardée dans l'historique.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchRecord {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    pub ended_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_sec: Option<i64>,
    /// `W` | `L`
    pub result: String,
    pub overtime: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ot_seconds: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abandon: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub my_team: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score_for: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score_against: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playlist_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playlist_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ranked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arena: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub me: Option<MeStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mvp: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub players: Option<Vec<PlayerLine>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mmr: Option<MatchMmr>,
    #[serde(skip_serializing_if = "is_false")]
    pub manual: bool,
    /// Champs inconnus de cette version : gardés et réécrits tels quels.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

const KNOWN: &[&str] = &[
    "id",
    "startedAt",
    "endedAt",
    "durationSec",
    "result",
    "overtime",
    "otSeconds",
    "abandon",
    "reason",
    "myTeam",
    "scoreFor",
    "scoreAgainst",
    "playlistId",
    "playlistName",
    "category",
    "ranked",
    "arena",
    "identity",
    "me",
    "mvp",
    "players",
    "sessionId",
    "mmr",
    "manual",
];

impl MatchRecord {
    pub fn from_value(v: &Value) -> Option<MatchRecord> {
        let o = v.as_object()?;
        Some(MatchRecord {
            id: match o.get("id") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => String::new(),
            },
            started_at: field::i64(o, "startedAt"),
            ended_at: field::i64(o, "endedAt").unwrap_or(0),
            duration_sec: field::i64(o, "durationSec"),
            result: field::str(o, "result").unwrap_or_default(),
            overtime: field::truthy(o, "overtime"),
            ot_seconds: field::i64(o, "otSeconds"),
            abandon: o.get("abandon").map(crate::util::truthy),
            reason: field::str(o, "reason"),
            my_team: field::i64(o, "myTeam"),
            score_for: field::i64(o, "scoreFor"),
            score_against: field::i64(o, "scoreAgainst"),
            playlist_id: field::i64(o, "playlistId"),
            playlist_name: field::str(o, "playlistName"),
            category: field::str(o, "category"),
            ranked: o.get("ranked").map(crate::util::truthy),
            arena: field::str(o, "arena"),
            identity: field::str(o, "identity"),
            me: o.get("me").and_then(MeStats::from_value),
            mvp: o.get("mvp").map(crate::util::truthy),
            players: o.get("players").and_then(Value::as_array).map(|a| a.iter().filter_map(PlayerLine::from_value).collect()),
            session_id: field::str(o, "sessionId"),
            mmr: o.get("mmr").and_then(MatchMmr::from_value),
            manual: field::truthy(o, "manual"),
            extra: o.iter().filter(|(k, _)| !KNOWN.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
        })
    }

    /// Partie quittée avant la fin.
    pub fn abandon(&self) -> bool {
        self.abandon == Some(true)
    }

    pub fn mvp(&self) -> bool {
        self.mvp == Some(true)
    }

    pub fn ranked(&self) -> bool {
        self.ranked == Some(true)
    }

    pub fn is_win(&self) -> bool {
        self.result == "W"
    }

    /// Score affichable (`3-1`) quand il est connu, sinon vide.
    pub fn score_text(&self) -> String {
        match (self.score_for, self.manual) {
            (Some(f), false) => format!("{f}-{}", self.score_against.map_or("undefined".into(), |a| a.to_string())),
            _ => String::new(),
        }
    }
}

impl<'de> Deserialize<'de> for MatchRecord {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        MatchRecord::from_value(&v).ok_or_else(|| serde::de::Error::custom("partie : objet attendu"))
    }
}

/// Une session de jeu (le compteur repart de zéro à chaque nouvelle session).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub started_at: i64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Session {
    pub fn from_value(v: &Value) -> Option<Session> {
        let o = v.as_object()?;
        Some(Session {
            id: field::str(o, "id")?,
            started_at: field::i64(o, "startedAt").unwrap_or(0),
            extra: o.iter().filter(|(k, _)| *k != "id" && *k != "startedAt").map(|(k, v)| (k.clone(), v.clone())).collect(),
        })
    }
}

impl<'de> Deserialize<'de> for Session {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        Session::from_value(&v).ok_or_else(|| serde::de::Error::custom("session : objet avec un id attendu"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn partie_relue_et_reecrite_a_l_identique() {
        let src = json!({
            "id": "a1", "startedAt": 1000, "endedAt": 361000, "durationSec": 360, "result": "W", "overtime": true,
            "otSeconds": 42, "abandon": true, "reason": "", "myTeam": 0, "scoreFor": 3, "scoreAgainst": 2, "playlistId": 11,
            "playlistName": "2v2 Ranked", "category": "ranked", "ranked": true, "arena": "Mannfield", "identity": "account",
            "me": { "name": "Moi", "id": "Steam|1|0", "score": 400, "goals": 2, "assists": 1, "saves": 0, "shots": 4, "demos": 1 },
            "mvp": true,
            "players": [{ "name": "Moi", "team": 0, "score": 400, "goals": 2, "assists": 1, "saves": 0, "shots": 4, "isMe": true, "left": false }],
            "sessionId": "s1",
            "mmr": { "key": "Steam|1|0|11", "playlist": 11, "before": 1186.2, "after": 1195, "delta": 8.8, "status": "estimated", "learned": false },
            "futur": { "x": 1 }
        });
        let r = MatchRecord::from_value(&src).unwrap();
        assert_eq!(serde_json::to_value(&r).unwrap(), src);
    }

    #[test]
    fn partie_manuelle_sans_les_champs_du_jeu() {
        let src = json!({ "id": "m", "startedAt": 5, "endedAt": 5, "result": "L", "overtime": false, "manual": true,
            "playlistName": "Manual entry", "category": "manual", "sessionId": "s" });
        let r = MatchRecord::from_value(&src).unwrap();
        assert!(r.manual && r.players.is_none() && r.score_for.is_none());
        assert_eq!(serde_json::to_value(&r).unwrap(), src);
    }

    #[test]
    fn types_inattendus_ignores_sans_erreur() {
        let r = MatchRecord::from_value(&json!({ "id": 7, "endedAt": "hier", "scoreFor": "3", "me": null, "players": {} })).unwrap();
        assert_eq!(r.id, "7");
        assert_eq!(r.ended_at, 0);
        assert!(r.score_for.is_none() && r.me.is_none() && r.players.is_none());
    }
}
