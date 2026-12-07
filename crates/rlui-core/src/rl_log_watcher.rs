//! Lecture continue de Launch.log (port de `core/rlLogWatcher.js`) : compte connecté, playlist en cours,
//! MMR réel à chaque recherche de partie lancée depuis ce PC. Aucune donnée ne sort du PC.

use serde::{Deserialize, Serialize};

/// Compte Rocket League connecté sur ce PC (`PlayerID` = même format que `PrimaryId` de la Stats API).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub id: String,
    pub platform: String,
    /// Heure de la ligne du log (ms), si l'heure d'ouverture du log est connue.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
}

/// Valeur réelle de MMR lue à une recherche de partie (événement `mmr` de la v2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MmrSample {
    pub account_id: String,
    pub account_name: String,
    pub playlist: i64,
    pub mu: f64,
    pub mmr: f64,
    pub tier: Option<i64>,
    pub party_size: Option<i64>,
    /// ms ; `None` tant que l'heure d'ouverture du log est inconnue.
    pub at: Option<i64>,
    pub secs: Option<f64>,
}
