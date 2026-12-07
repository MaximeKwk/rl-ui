//! Lecture continue de Launch.log (port de `core/rlLogWatcher.js`) : compte connecté, playlist en cours,
//! MMR réel à chaque recherche de partie lancée depuis ce PC. Aucune donnée ne sort du PC.
//!
//! - le compte connecté sur ce PC (`PlayerID` = même format que `PrimaryId` de la Stats API) ;
//! - la playlist de la partie en cours (2v2 classé, 3v3 occasionnel, ...) ;
//! - le MMR réel : à chaque recherche de partie lancée depuis ce PC, le jeu écrit
//!   `Matchmaking: Pre-divide PartyLeaderMMR: 53.1329` (μ TrueSkill ; MMR affiché = μ × 20 + 100).
//!
//! Découpage :
//! - [`parse_line`] / [`LogSession`] : analyse pure d'une ligne, d'un fichier de log ;
//! - [`LogState`] : l'état connu (compte, playlist, présence, dernière recherche), seul propriétaire,
//!   mis à jour par [`LogState::handle`] avec les messages du lecteur ;
//! - [`LogTail`] (synchrone) et [`LogWatcher`] (tâche tokio) : lecture des octets ajoutés au fichier
//!   toutes les secondes, messages [`LogMsg`] envoyés sur un canal ;
//! - [`scan_backups`] : MMR des sessions de jeu précédentes (`Launch-backup-*.log`).

use crate::tracker::LogInfo;
use crate::util::{Num, js_round, now_ms};
use regex_lite::Regex;
use serde::{Deserialize, Serialize, Serializer};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, TryLockError};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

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

/// Intervalle de lecture du log (ms), comme la v2.
pub const POLL_MS: u64 = 1000;
/// Tolérance de [`LogState::playlist_for`] : recherche de partie + chargement.
const PLAYLIST_TOLERANCE_MS: i64 = 3 * 60_000;
/// Taille maximale d'une lecture du fichier.
const READ_CHUNK: u64 = 4 * 1024 * 1024;
/// Une date d'ouverture du log ne peut pas être plus de 5 min après la dernière écriture du fichier.
const OPEN_TIME_SLACK_MS: f64 = 5.0 * 60_000.0;

/// Chemin de Launch.log dans le dossier Documents de l'utilisateur
/// (`Documents\My Games\Rocket League\TAGame\Logs\Launch.log`).
pub fn default_log_path(documents_dir: &Path) -> PathBuf {
    documents_dir.join("My Games").join("Rocket League").join("TAGame").join("Logs").join("Launch.log")
}

// ---------------------------------------------------------------- analyse d'une ligne

/// `\s` de JavaScript (les classes Perl de regex-lite sont limitées à l'ASCII).
const JS_WS: &str = r"\t\n\x0B\x0C\r \xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
/// `.` de JavaScript : tout sauf les fins de ligne (un `\r` isolé n'est pas pris).
const JS_DOT: &str = r"[^\n\r\x{2028}\x{2029}]";

/// Compile un motif écrit avec `{WS}` (contenu de `\s`) et `{DOT}` (`.`) façon JavaScript.
fn js_re(pattern: &str) -> Regex {
    Regex::new(&pattern.replace("{WS}", JS_WS).replace("{DOT}", JS_DOT)).expect("expression régulière valide")
}

static RE_TIME: LazyLock<Regex> = LazyLock::new(|| js_re(r"^\[([0-9]+(?:\.[0-9]+)?)\]"));
static RE_OPEN: LazyLock<Regex> = LazyLock::new(|| js_re(r"Log file open,[{WS}]*({DOT}+)$"));
static RE_ACCOUNT: LazyLock<Regex> = LazyLock::new(|| {
    js_re(r"HandleLocalPlayerLoginStatusChanged PlayerName=({DOT}*?) PlayerID=([^{WS}]+) LoginStatus=([^{WS}]+) IsPrimary=(True|False)")
});
static RE_PRESENCE: LazyLock<Regex> = LazyLock::new(|| js_re(r"Set rich presence to: ({DOT}*?) data: ([^{WS}]+)[{WS}]*$"));
static RE_PRESENCE_PLAYLIST: LazyLock<Regex> = LazyLock::new(|| js_re(r"^Playlist-([0-9]+)$"));
static RE_JOIN: LazyLock<Regex> = LazyLock::new(|| {
    js_re(r"(?:StartJoin Reservation|HandleServerReserved|Received game server|HandlePartyJoinGame){DOT}*?Playlist(?:Id)?=([0-9]+)")
});
static RE_MM_MMR: LazyLock<Regex> = LazyLock::new(|| js_re(r"Matchmaking: Pre-divide PartyLeaderMMR: (-?[0-9]+(?:\.[0-9]+)?)"));
static RE_MM_TIER: LazyLock<Regex> = LazyLock::new(|| js_re(r"Matchmaking: PartyLeaderTier=\(([0-9]+)\)"));
static RE_MM_START: LazyLock<Regex> = LazyLock::new(|| js_re(r"Matchmaking: StartMatchmaking at {DOT}*? for playlists ([0-9,{WS}]+)"));
static RE_MM_PARTY: LazyLock<Regex> = LazyLock::new(|| {
    js_re(r"PreferredPlaylists\.Length=\(([0-9]+)\) Party\.GetOrderedPartyMemberIDs\(\)\.Length=\(([0-9]+)\)")
});
static RE_LIST_SEP: LazyLock<Regex> = LazyLock::new(|| js_re(r"[,{WS}]+"));
static RE_OPEN_TIME: LazyLock<Regex> =
    LazyLock::new(|| js_re(r"([0-9]{1,4})[/.-]([0-9]{1,2})[/.-]([0-9]{1,4})[{WS}T,]+([0-9]{1,2}):([0-9]{2}):([0-9]{2})"));

/// `Number(x)` pour une suite de chiffres.
fn js_int(s: &str) -> i64 {
    s.parse::<f64>().map_or(0, |f| f as i64)
}

/// `Number(x)` pour un nombre décimal reconnu par une expression.
fn js_f64(s: &str) -> f64 {
    s.parse().unwrap_or(f64::NAN)
}

/// Origine d'une playlist connue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaylistSource {
    /// Présence Discord / plateforme (`data: Playlist-11`, `OFP`, `Tutorial`).
    Presence,
    /// Réservation d'un serveur de jeu (`Playlist=13`, `PlaylistId=10`).
    Join,
}

/// Ce que contient une ligne du log (`parseLine` de la v2).
#[derive(Clone, Debug, PartialEq)]
pub enum ParsedLine {
    Account { name: String, id: String, status: String, primary: bool },
    /// `text` : texte de la présence (seulement pour une playlist lue dans la présence).
    Playlist { id: i64, source: PlaylistSource, text: Option<String> },
    Presence { data: String, text: String },
    MmMmr { mu: f64 },
    MmTier { tier: i64 },
    MmStart { playlists: Vec<i64> },
    MmParty { playlist_count: i64, party_size: i64 },
    Open { text: String },
}

/// Analyse d'une ligne du log ; `None` si elle ne nous intéresse pas.
pub fn parse_line(line: &str) -> Option<ParsedLine> {
    // (les recherches de texte simples évitent de lancer les expressions sur chaque ligne)
    if line.contains("HandleLocalPlayerLoginStatusChanged PlayerName=")
        && let Some(m) = RE_ACCOUNT.captures(line)
    {
        return Some(ParsedLine::Account {
            name: m[1].to_owned(),
            id: m[2].to_owned(),
            status: m[3].to_owned(),
            primary: &m[4] == "True",
        });
    }
    if line.contains("Set rich presence to: ")
        && let Some(m) = RE_PRESENCE.captures(line)
    {
        return Some(match RE_PRESENCE_PLAYLIST.captures(&m[2]) {
            Some(pm) => ParsedLine::Playlist { id: js_int(&pm[1]), source: PlaylistSource::Presence, text: Some(m[1].to_owned()) },
            None => ParsedLine::Presence { data: m[2].to_owned(), text: m[1].to_owned() },
        });
    }
    if line.contains("Matchmaking:") {
        if let Some(m) = RE_MM_MMR.captures(line) {
            return Some(ParsedLine::MmMmr { mu: js_f64(&m[1]) });
        }
        if let Some(m) = RE_MM_TIER.captures(line) {
            return Some(ParsedLine::MmTier { tier: js_int(&m[1]) });
        }
        if let Some(m) = RE_MM_START.captures(line) {
            let playlists = RE_LIST_SEP.split(&m[1]).filter(|s| !s.is_empty()).map(js_int).collect();
            return Some(ParsedLine::MmStart { playlists });
        }
        if let Some(m) = RE_MM_PARTY.captures(line) {
            return Some(ParsedLine::MmParty { playlist_count: js_int(&m[1]), party_size: js_int(&m[2]) });
        }
    }
    if line.contains("Playlist")
        && let Some(m) = RE_JOIN.captures(line)
    {
        return Some(ParsedLine::Playlist { id: js_int(&m[1]), source: PlaylistSource::Join, text: None });
    }
    if line.contains("Log file open,")
        && let Some(m) = RE_OPEN.captures(line)
    {
        return Some(ParsedLine::Open { text: m[1].to_owned() });
    }
    None
}

/// Plateforme d'un identifiant (`Steam|7656…|0` → `Steam`), `Inconnu` si absente.
pub fn platform_of(id: &str) -> String {
    match id.split('|').next() {
        Some(p) if !p.is_empty() => p.to_owned(),
        _ => "Inconnu".to_owned(),
    }
}

/// MMR affiché à partir du μ TrueSkill : `Math.round((μ × 20 + 100) × 10) / 10`.
pub fn mmr_from_mu(mu: f64) -> f64 {
    js_round((mu * 20.0 + 100.0) * 10.0) / 10.0
}

// ---------------------------------------------------------------- heure d'ouverture du log

pub mod local_time {
    use crate::util::{civil_from_days, days_from_civil};

    pub const DAY_MS: i64 = 86_400_000;

    /// `new Date(y, mo - 1, d, h, mi, s)` sans le fuseau : heure « murale » exprimée comme si elle était UTC,
    /// avec les mêmes débordements (mois 13 → janvier suivant, 14:75 → 15:15, années 0 à 99 → 1900 + a).
    pub fn wall_ms(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
        let y = if (0..=99).contains(&y) { 1900 + y } else { y };
        let m0 = mo - 1;
        let first = days_from_civil(y + m0.div_euclid(12), (m0.rem_euclid(12) + 1) as u32, 1);
        (first + d - 1) * DAY_MS + h * 3_600_000 + mi * 60_000 + s * 1000
    }

    /// (année, mois 1-12, jour) d'une heure murale.
    pub fn wall_date(wall: i64) -> (i64, u32, u32) {
        civil_from_days(wall.div_euclid(DAY_MS))
    }

    /// Heure murale → instant UTC, comme `new Date(...)` : une heure inexistante (passage à l'heure d'été)
    /// ou en double (retour à l'heure d'hiver) prend le décalage d'avant le changement.
    /// `offset_at(utc)` = heure locale − UTC (ms) à cet instant.
    pub fn local_to_utc(wall: i64, offset_at: impl Fn(i64) -> i64) -> i64 {
        let before = offset_at(wall - DAY_MS);
        let after = offset_at(wall + DAY_MS);
        let u1 = wall - before;
        if before == after || offset_at(u1) == before {
            return u1;
        }
        let u2 = wall - after;
        if offset_at(u2) == after { u2 } else { u1 }
    }

    /// Fuseau horaire du système, avec ses règles par année (comme l'heure locale de Node).
    pub struct LocalZone {
        #[cfg(windows)]
        tz: Option<windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION>,
    }

    #[cfg(windows)]
    impl LocalZone {
        pub fn current() -> Self {
            use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation};
            const TIME_ZONE_ID_INVALID: u32 = u32::MAX;
            let mut tz = DYNAMIC_TIME_ZONE_INFORMATION::default();
            // SAFETY : `tz` est une structure valide et modifiable pendant tout l'appel.
            let r = unsafe { GetDynamicTimeZoneInformation(&mut tz) };
            LocalZone { tz: (r != TIME_ZONE_ID_INVALID).then_some(tz) }
        }

        /// Heure locale − UTC (ms) à l'instant `utc_ms`.
        pub fn offset_at(&self, utc_ms: i64) -> i64 {
            use windows::Win32::Foundation::SYSTEMTIME;
            use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTimeEx;
            let Some(tz) = &self.tz else { return 0 };
            // (hors des années gérées par Windows : décalage d'hiver)
            let fallback = -(tz.Bias as i64) * 60_000;
            let days = utc_ms.div_euclid(DAY_MS);
            let rem = utc_ms.rem_euclid(DAY_MS);
            let (y, m, d) = civil_from_days(days);
            if !(1601..=30827).contains(&y) {
                return fallback;
            }
            let utc = SYSTEMTIME {
                wYear: y as u16,
                wMonth: m as u16,
                wDayOfWeek: (days + 4).rem_euclid(7) as u16, // 1er janvier 1970 = jeudi
                wDay: d as u16,
                wHour: (rem / 3_600_000) as u16,
                wMinute: (rem / 60_000 % 60) as u16,
                wSecond: (rem / 1000 % 60) as u16,
                wMilliseconds: (rem % 1000) as u16,
            };
            let mut local = SYSTEMTIME::default();
            // SAFETY : pointeurs vers des structures valides, vivantes pendant tout l'appel.
            if unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(tz as *const _), &utc, &mut local) }.is_err() {
                return fallback;
            }
            let local_ms = days_from_civil(local.wYear as i64, local.wMonth as u32, local.wDay as u32) * DAY_MS
                + local.wHour as i64 * 3_600_000
                + local.wMinute as i64 * 60_000
                + local.wSecond as i64 * 1000
                + local.wMilliseconds as i64;
            local_ms - utc_ms
        }
    }

    /// Hors Windows : pas de base de fuseaux embarquée, l'heure locale est prise égale à UTC.
    #[cfg(not(windows))]
    impl LocalZone {
        pub fn current() -> Self {
            LocalZone {}
        }
        pub fn offset_at(&self, _utc_ms: i64) -> i64 {
            0
        }
    }
}

/// `new Date(y, mo - 1, d, h, mi, s).getTime()` dans le fuseau du système, ou `None` si la date
/// déborde (31 février, 25 h…) : même contrôle que la v2 (`getMonth()` / `getDate()` inchangés).
fn local_date_ms(zone: &local_time::LocalZone, y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    let wall = local_time::wall_ms(y, mo, d, h, mi, s);
    let t = local_time::local_to_utc(wall, |u| zone.offset_at(u));
    if t.unsigned_abs() > 8_640_000_000_000_000 {
        return None; // date invalide pour JavaScript
    }
    let (_, lm, ld) = local_time::wall_date(t + zone.offset_at(t));
    (lm as i64 == mo && ld as i64 == d).then_some(t)
}

/// `30/09/2026 14:07:07` (FR) ou `09/30/26 14:07:07` (US) → heure locale en ms.
/// En cas d'ambiguïté jour/mois, on garde la date la plus proche (et pas après) de `ref_ms`
/// (dernière écriture du fichier, à 5 min près).
pub fn parse_open_time(text: &str, ref_ms: f64) -> Option<i64> {
    let m = RE_OPEN_TIME.captures(text)?;
    let n = |i: usize| js_int(&m[i]);
    let (a, b, c) = (n(1), n(2), n(3));
    let (hh, mi, ss) = (n(4), n(5), n(6));
    let yr = |y: i64| if y < 100 { 2000 + y } else { y };
    // [année, mois, jour]
    let cands: Vec<(i64, i64, i64)> = if m[1].len() == 4 { vec![(a, b, c)] } else { vec![(yr(c), b, a), (yr(c), a, b)] };
    let zone = local_time::LocalZone::current();
    let mut best: Option<i64> = None;
    for (y, mo, d) in cands {
        let Some(t) = local_date_ms(&zone, y, mo, d, hh, mi, ss) else { continue };
        if t as f64 > ref_ms + OPEN_TIME_SLACK_MS {
            continue;
        }
        if best.is_none_or(|b| t > b) {
            best = Some(t);
        }
    }
    best
}

// ---------------------------------------------------------------- session de log

/// Pourquoi une recherche de partie vue n'a pas donné de MMR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SkipReason {
    /// Recherche lancée avant que le compte soit connu.
    NoAccount,
    /// Plusieurs playlists en file : on ne sait pas à quel mode correspond la valeur.
    Multi,
    /// Valeur absente ou nulle (pas chef de groupe…).
    NoValue,
}

impl SkipReason {
    pub fn as_str(self) -> &'static str {
        match self {
            SkipReason::NoAccount => "no-account",
            SkipReason::Multi => "multi",
            SkipReason::NoValue => "no-value",
        }
    }
}

fn ser_num<S: Serializer>(x: &f64, s: S) -> Result<S::Ok, S::Error> {
    Num(*x).serialize(s)
}

fn ser_opt_num<S: Serializer>(x: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    x.map(Num).serialize(s)
}

/// Recherche de partie vue mais MMR inutilisable (événement `mmr-skip` de la v2).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MmrSkip {
    pub why: SkipReason,
    pub playlists: Vec<i64>,
    pub at: Option<i64>,
    #[serde(serialize_with = "ser_opt_num")]
    pub secs: Option<f64>,
}

/// Événement daté trouvé dans le log. `at` vaut `None` si l'heure de début du log est inconnue
/// ([`LogTail`] le complète avant de l'envoyer) ; `secs` = horodatage de la ligne (s depuis le lancement).
#[derive(Clone, Debug, PartialEq)]
pub enum LogEvent {
    Account { name: String, id: String, status: String, primary: bool, at: Option<i64>, secs: Option<f64> },
    Playlist { id: i64, source: PlaylistSource, text: Option<String>, at: Option<i64>, secs: Option<f64> },
    Presence { data: String, text: String, at: Option<i64>, secs: Option<f64> },
    Mmr(MmrSample),
    MmrSkip(MmrSkip),
}

impl LogEvent {
    pub fn at(&self) -> Option<i64> {
        match self {
            LogEvent::Account { at, .. } | LogEvent::Playlist { at, .. } | LogEvent::Presence { at, .. } => *at,
            LogEvent::Mmr(s) => s.at,
            LogEvent::MmrSkip(s) => s.at,
        }
    }

    pub fn secs(&self) -> Option<f64> {
        match self {
            LogEvent::Account { secs, .. } | LogEvent::Playlist { secs, .. } | LogEvent::Presence { secs, .. } => *secs,
            LogEvent::Mmr(s) => s.secs,
            LogEvent::MmrSkip(s) => s.secs,
        }
    }

    fn set_at(&mut self, v: i64) {
        match self {
            LogEvent::Account { at, .. } | LogEvent::Playlist { at, .. } | LogEvent::Presence { at, .. } => *at = Some(v),
            LogEvent::Mmr(s) => s.at = Some(v),
            LogEvent::MmrSkip(s) => s.at = Some(v),
        }
    }
}

/// Recherche de partie en cours d'assemblage (lignes `Matchmaking:` successives).
#[derive(Clone, Debug)]
struct PendingSearch {
    mu: f64,
    at: Option<i64>,
    secs: Option<f64>,
    tier: Option<i64>,
    playlists: Option<Vec<i64>>,
    /// Compte (nom, identifiant) connu au moment de la recherche.
    account: Option<(String, String)>,
}

/// Lecture d'un fichier de log (état propre à une session de jeu) : date les lignes et assemble
/// les blocs de matchmaking.
#[derive(Clone, Debug)]
pub struct LogSession {
    /// Dernière écriture du fichier (ms, avec les fractions comme `mtimeMs`).
    pub ref_ms: f64,
    /// Heure d'ouverture du log (ligne `Log file open, …`), si elle est connue.
    pub open_time: Option<i64>,
    /// Horodatage de la dernière ligne datée (`[0054.84]`).
    pub last_secs: Option<f64>,
    account: Option<(String, String)>,
    mm: Option<PendingSearch>,
}

impl LogSession {
    pub fn new(ref_ms: f64) -> Self {
        LogSession { ref_ms, open_time: None, last_secs: None, account: None, mm: None }
    }

    /// Renvoie les événements trouvés dans la ligne.
    pub fn feed(&mut self, line: &str) -> Vec<LogEvent> {
        let tm = if line.starts_with('[') { RE_TIME.captures(line).map(|m| js_f64(&m[1])) } else { None };
        let secs = tm.or(self.last_secs);
        if tm.is_some() {
            self.last_secs = secs;
        }
        let Some(ev) = parse_line(line) else { return Vec::new() };
        if let ParsedLine::Open { text } = &ev {
            self.open_time = parse_open_time(text, self.ref_ms);
            return Vec::new();
        }
        let at = match (self.open_time, secs) {
            (Some(o), Some(s)) => Some(js_round(o as f64 + s * 1000.0) as i64),
            _ => None,
        };
        let mut out = Vec::new();
        match ev {
            ParsedLine::MmMmr { mu } => {
                self.mm = Some(PendingSearch { mu, at, secs, tier: None, playlists: None, account: self.account.clone() });
            }
            ParsedLine::MmTier { tier } => {
                if let Some(mm) = &mut self.mm {
                    mm.tier = Some(tier);
                }
            }
            ParsedLine::MmStart { playlists } => {
                if let Some(mm) = &mut self.mm {
                    mm.playlists = Some(playlists);
                }
            }
            ParsedLine::MmParty { playlist_count, party_size } => {
                if self.mm.as_ref().is_some_and(|mm| mm.playlists.is_some())
                    && let Some(s) = self.mm.take()
                {
                    let playlists = s.playlists.unwrap_or_default();
                    // une seule playlist en file : sinon on ne sait pas à quel mode correspond la valeur
                    let why = if s.account.is_none() {
                        Some(SkipReason::NoAccount)
                    } else if playlist_count != 1 || playlists.len() != 1 {
                        Some(SkipReason::Multi)
                    } else if !(s.mu.is_finite() && s.mu > 0.0) {
                        Some(SkipReason::NoValue)
                    } else {
                        None
                    };
                    match (why, s.account) {
                        (None, Some((name, id))) => out.push(LogEvent::Mmr(MmrSample {
                            account_id: id,
                            account_name: name,
                            playlist: playlists[0],
                            mu: s.mu,
                            mmr: mmr_from_mu(s.mu),
                            tier: s.tier,
                            party_size: Some(party_size),
                            at: s.at,
                            secs: s.secs,
                        })),
                        // recherche vue mais MMR inutilisable : on le dit (diagnostic) au lieu de l'ignorer en silence
                        (why, _) => out.push(LogEvent::MmrSkip(MmrSkip {
                            why: why.unwrap_or(SkipReason::NoAccount),
                            playlists,
                            at: s.at,
                            secs: s.secs,
                        })),
                    }
                }
            }
            ParsedLine::Account { name, id, status, primary } => {
                if status == "LS_LoggedIn" && primary {
                    self.account = Some((name.clone(), id.clone()));
                }
                out.push(LogEvent::Account { name, id, status, primary, at, secs });
            }
            ParsedLine::Playlist { id, source, text } => out.push(LogEvent::Playlist { id, source, text, at, secs }),
            ParsedLine::Presence { data, text } => out.push(LogEvent::Presence { data, text, at, secs }),
            ParsedLine::Open { .. } => {}
        }
        out
    }
}

/// `text.split(/\r?\n/)` : le dernier morceau (sans fin de ligne) garde son éventuel `\r`.
fn js_lines(text: &str) -> impl Iterator<Item = &str> {
    let n = text.split('\n').count();
    text.split('\n').enumerate().map(move |(i, l)| if i + 1 < n { l.strip_suffix('\r').unwrap_or(l) } else { l })
}

/// Octets latin1 → texte (comme `buf.toString('latin1')`).
fn latin1(bytes: &[u8]) -> impl Iterator<Item = char> + '_ {
    bytes.iter().map(|&b| b as char)
}

/// `stat.mtimeMs` : ms depuis 1970, avec la fraction (même calcul que Node).
fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs() as f64 * 1000.0 + d.subsec_nanos() as f64 / 1e6)
}

// ---------------------------------------------------------------- état connu

/// Playlist connue : `{ id, source, at }`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlaylistInfo {
    pub id: i64,
    pub source: PlaylistSource,
    pub at: Option<i64>,
}

/// Dernière présence vue : `{ data, text, at }`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Presence {
    pub data: String,
    pub text: String,
    pub at: Option<i64>,
}

/// Dernière recherche de partie vue : `{ at, ok, playlist, mmr }` ou `{ at, ok, why, playlists }`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LastSearch {
    pub at: Option<i64>,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playlist: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "ser_opt_num")]
    pub mmr: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<SkipReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playlists: Option<Vec<i64>>,
}

/// Ce qui a changé après un message du lecteur (événements de la v2).
#[derive(Clone, Debug, PartialEq)]
pub enum LogNotice {
    /// Nouveau compte connecté (ou nom changé) — `account`.
    Account(Account),
    /// Playlist changée, `None` = oubliée (retour au menu) — `playlist`.
    Playlist(Option<PlaylistInfo>),
    /// Valeur réelle de MMR — `mmr`.
    Mmr(MmrSample),
    /// Recherche vue mais MMR inutilisable — `mmr-skip`.
    MmrSkip(MmrSkip),
    /// Launch.log apparu ou disparu — `change`.
    Change,
}

/// Présences sans `Playlist-N` : OFP = jeu libre en ligne, Tutorial = entraînement.
fn presence_playlist(data: &str) -> Option<i64> {
    match data {
        "OFP" => Some(73),
        "Tutorial" => Some(9),
        _ => None,
    }
}

/// État tiré de Launch.log (champs publics de `RlLogWatcher` en v2). Il n'a qu'un propriétaire
/// (le moteur), qui lui applique les messages du lecteur avec [`handle`](Self::handle).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogState {
    pub account: Option<Account>,
    pub playlist: Option<PlaylistInfo>,
    pub presence: Option<Presence>,
    pub last_search: Option<LastSearch>,
    /// Launch.log existe.
    pub exists: bool,
    /// Dernière écriture du fichier (ms).
    #[serde(serialize_with = "ser_num")]
    pub last_write_at: f64,
}

impl LogState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applique un message du lecteur.
    pub fn handle(&mut self, msg: LogMsg) -> Vec<LogNotice> {
        match msg {
            LogMsg::Exists(e) => {
                if self.exists == e {
                    return Vec::new();
                }
                self.exists = e;
                vec![LogNotice::Change]
            }
            LogMsg::LastWrite(t) => {
                self.last_write_at = t;
                Vec::new()
            }
            LogMsg::Event(ev) => self.apply(ev),
            LogMsg::NewSession | LogMsg::Error(_) => Vec::new(),
        }
    }

    /// Applique un événement daté (`_apply` de la v2).
    pub fn apply(&mut self, ev: LogEvent) -> Vec<LogNotice> {
        let mut out = Vec::new();
        self.apply_into(ev, &mut out);
        out
    }

    fn apply_into(&mut self, ev: LogEvent, out: &mut Vec<LogNotice>) {
        match ev {
            LogEvent::Account { name, id, status, primary, at, .. } => {
                if status != "LS_LoggedIn" || !primary {
                    return;
                }
                let changed = self.account.as_ref().is_none_or(|a| a.id != id || a.name != name);
                let platform = platform_of(&id);
                let account = Account { name, id, platform, at };
                self.account = Some(account.clone());
                if changed {
                    out.push(LogNotice::Account(account));
                }
            }
            LogEvent::Playlist { id, source, at, .. } => {
                let changed = self.playlist.as_ref().is_none_or(|p| p.id != id);
                let p = PlaylistInfo { id, source, at };
                self.playlist = Some(p.clone());
                if changed {
                    out.push(LogNotice::Playlist(Some(p)));
                }
            }
            LogEvent::Presence { data, text, at, .. } => {
                let mapped = presence_playlist(&data);
                self.presence = Some(Presence { data, text, at });
                // Hors partie : on oublie la playlist (sinon une partie hors-ligne hériterait de la précédente)
                if let Some(id) = mapped {
                    self.apply_into(LogEvent::Playlist { id, source: PlaylistSource::Presence, text: None, at, secs: None }, out);
                } else if self.playlist.is_some() {
                    self.playlist = None;
                    out.push(LogNotice::Playlist(None));
                }
            }
            LogEvent::Mmr(s) => {
                self.last_search = Some(LastSearch {
                    at: s.at,
                    ok: true,
                    playlist: Some(s.playlist),
                    mmr: Some(s.mmr),
                    why: None,
                    playlists: None,
                });
                out.push(LogNotice::Mmr(s));
            }
            LogEvent::MmrSkip(s) => {
                self.last_search = Some(LastSearch {
                    at: s.at,
                    ok: false,
                    playlist: None,
                    mmr: None,
                    why: Some(s.why),
                    playlists: Some(s.playlists.clone()),
                });
                out.push(LogNotice::MmrSkip(s));
            }
        }
    }
}

impl LogInfo for LogState {
    fn account(&self) -> Option<&Account> {
        self.account.as_ref()
    }

    /// Playlist probable d'une partie démarrée à `since_ms` (tolérance : recherche de partie + chargement).
    fn playlist_for(&self, since_ms: i64) -> Option<i64> {
        let p = self.playlist.as_ref()?;
        // (`null >= x` en JavaScript : null vaut 0)
        (p.at.unwrap_or(0) >= since_ms - PLAYLIST_TOLERANCE_MS).then_some(p.id)
    }
}

// ---------------------------------------------------------------- lecture du fichier

/// Message du lecteur de Launch.log vers le propriétaire de [`LogState`].
#[derive(Clone, Debug, PartialEq)]
pub enum LogMsg {
    /// Launch.log est apparu (`true`) ou a disparu (`false`).
    Exists(bool),
    /// Nouvelle session de log : premier fichier lu, ou fichier recréé (jeu relancé).
    /// L'état connu (compte, playlist…) est gardé, comme en v2.
    NewSession,
    /// Dernière écriture du fichier (ms, `mtimeMs`), envoyée quand elle change.
    LastWrite(f64),
    /// Événement trouvé dans les lignes ajoutées ; `at` est toujours renseigné.
    Event(LogEvent),
    /// Lecture impossible (les événements de cette lecture sont perdus, comme en v2).
    Error(String),
}

/// Lecture des octets ajoutés à Launch.log depuis la dernière fois (`_poll` de la v2), sans tâche :
/// [`LogWatcher`] l'appelle toutes les secondes.
#[derive(Debug)]
pub struct LogTail {
    path: PathBuf,
    exists: bool,
    last_write: Option<f64>,
    offset: u64,
    partial: String,
    session: Option<LogSession>,
    initial_done: bool,
}

impl LogTail {
    pub fn new(path: PathBuf) -> Self {
        LogTail { path, exists: false, last_write: None, offset: 0, partial: String::new(), session: None, initial_done: false }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Une lecture : renvoie les messages dans l'ordre où la v2 émettait ses événements.
    pub fn poll(&mut self) -> Vec<LogMsg> {
        let mut out = Vec::new();
        let Ok(meta) = std::fs::metadata(&self.path) else {
            if self.exists {
                self.exists = false;
                out.push(LogMsg::Exists(false));
            }
            return out;
        };
        if !self.exists {
            self.exists = true;
            out.push(LogMsg::Exists(true));
        }
        let size = meta.len();
        let mtime = mtime_ms(&meta);
        // Fichier plus petit qu'avant = le jeu a été relancé (Launch.log recréé)
        if size < self.offset || self.session.is_none() {
            self.offset = 0;
            self.partial.clear();
            self.session = Some(LogSession::new(mtime));
            out.push(LogMsg::NewSession);
        }
        let Some(session) = self.session.as_mut() else { return out };
        session.ref_ms = mtime;
        if self.last_write != Some(mtime) {
            self.last_write = Some(mtime);
            out.push(LogMsg::LastWrite(mtime));
        }
        if size <= self.offset {
            return out;
        }
        let initial = !self.initial_done;
        let mut pending = Vec::new();
        if let Err(e) = read_appended(&self.path, size, &mut self.offset, &mut self.partial, session, &mut pending) {
            out.push(LogMsg::Error(e.to_string()));
            return out;
        }
        self.initial_done = true;
        let last_secs = session.last_secs;
        for mut ev in pending {
            if ev.at().is_none() {
                // heure de début inconnue : lecture initiale -> relatif à la dernière écriture, sinon maintenant
                let at = match (initial, ev.secs(), last_secs) {
                    (true, Some(secs), Some(last)) => js_round(mtime - (last - secs) * 1000.0) as i64,
                    _ => now_ms(),
                };
                ev.set_at(at);
            }
            out.push(LogMsg::Event(ev));
        }
        out
    }
}

/// Lit `[offset, size)` par morceaux de 4 Mio, découpe en lignes (latin1) et les passe à la session.
fn read_appended(
    path: &Path,
    size: u64,
    offset: &mut u64,
    partial: &mut String,
    session: &mut LogSession,
    pending: &mut Vec<LogEvent>,
) -> std::io::Result<()> {
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; (size - *offset).min(READ_CHUNK) as usize];
    while *offset < size {
        let len = (size - *offset).min(READ_CHUNK) as usize;
        f.seek(SeekFrom::Start(*offset))?;
        let n = f.read(&mut buf[..len])?;
        if n == 0 {
            break;
        }
        *offset += n as u64;
        let mut text = std::mem::take(partial);
        text.extend(latin1(&buf[..n]));
        let mut rest = text.as_str();
        while let Some(i) = rest.find('\n') {
            let line = &rest[..i];
            pending.extend(session.feed(line.strip_suffix('\r').unwrap_or(line)));
            rest = &rest[i + 1..];
        }
        *partial = rest.to_owned();
    }
    Ok(())
}

/// Lecteur de Launch.log en tâche tokio : une lecture toutes les `poll_ms` (1 s en v2), messages
/// [`LogMsg`] envoyés sur le canal rendu par [`new`](Self::new). Arrêté par [`stop`](Self::stop) ou à la destruction.
pub struct LogWatcher {
    path: PathBuf,
    tail: Arc<Mutex<LogTail>>,
    tx: UnboundedSender<LogMsg>,
    poll: Duration,
    rt: Handle,
    task: Option<JoinHandle<()>>,
}

impl LogWatcher {
    /// À créer depuis le runtime tokio de l'application (sinon : [`with_runtime`](Self::with_runtime)).
    pub fn new(log_path: PathBuf, poll_ms: u64) -> (Self, UnboundedReceiver<LogMsg>) {
        Self::with_runtime(Handle::current(), log_path, poll_ms)
    }

    pub fn with_runtime(rt: Handle, log_path: PathBuf, poll_ms: u64) -> (Self, UnboundedReceiver<LogMsg>) {
        let (tx, rx) = unbounded_channel();
        let w = LogWatcher {
            path: log_path.clone(),
            tail: Arc::new(Mutex::new(LogTail::new(log_path))),
            tx,
            poll: Duration::from_millis(poll_ms.max(1)),
            rt,
            task: None,
        };
        (w, rx)
    }

    pub fn log_path(&self) -> &Path {
        &self.path
    }

    pub fn is_running(&self) -> bool {
        self.task.is_some()
    }

    /// Première lecture immédiate, puis toutes les `poll_ms`. Sans effet si déjà lancé.
    pub fn start(&mut self) {
        if self.task.is_some() {
            return;
        }
        let (tail, tx, poll) = (self.tail.clone(), self.tx.clone(), self.poll);
        self.task = Some(self.rt.spawn(async move {
            let mut every = tokio::time::interval(poll);
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                every.tick().await;
                let (tail, tx) = (tail.clone(), tx.clone());
                // (la lecture envoie elle-même ses messages : un arrêt pendant la lecture ne les perd pas)
                let _ = tokio::task::spawn_blocking(move || {
                    let mut t = match tail.try_lock() {
                        Ok(t) => t,
                        Err(TryLockError::Poisoned(p)) => p.into_inner(),
                        Err(TryLockError::WouldBlock) => return, // lecture précédente pas finie
                    };
                    for m in t.poll() {
                        let _ = tx.send(m);
                    }
                })
                .await;
            }
        }));
    }

    /// Arrête les lectures ; l'état de lecture (position dans le fichier) est gardé pour un `start` suivant.
    pub fn stop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

impl Drop for LogWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---------------------------------------------------------------- anciens logs

/// `^Launch-backup-.*\.log$` sans tenir compte de la casse.
fn is_backup_name(name: &str) -> bool {
    const PREFIX: &str = "launch-backup-";
    const SUFFIX: &str = ".log";
    let Some(end) = name.len().checked_sub(SUFFIX.len()).filter(|&e| e >= PREFIX.len()) else { return false };
    name.get(..PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
        && name.get(end..).is_some_and(|s| s.eq_ignore_ascii_case(SUFFIX))
        && name.get(PREFIX.len()..end).is_some_and(|mid| !mid.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
}

/// MMR des sessions de jeu précédentes (`Launch-backup-*.log` à côté de `log_path`), pour connaître
/// ton MMR dès le lancement : les `max_files` fichiers les plus récents modifiés après `newer_than` (ms),
/// valeurs triées par date. Lecture synchrone : depuis le runtime, l'appeler dans `spawn_blocking`.
pub fn scan_backups(log_path: &Path, max_files: usize, newer_than: f64) -> Vec<MmrSample> {
    let dir = match log_path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<(PathBuf, f64)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !is_backup_name(&name.to_string_lossy()) {
            continue;
        }
        let file = dir.join(&name);
        if let Ok(meta) = std::fs::metadata(&file) {
            let mtime = mtime_ms(&meta);
            if mtime > newer_than {
                files.push((file, mtime));
            }
        }
    }
    files.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut samples = Vec::new();
    for (file, mtime) in files.into_iter().take(max_files) {
        let Ok(bytes) = std::fs::read(&file) else { continue };
        let text: String = latin1(&bytes).collect();
        let mut sess = LogSession::new(mtime);
        let mut found = Vec::new();
        for line in js_lines(&text) {
            for ev in sess.feed(line) {
                if let LogEvent::Mmr(s) = ev {
                    found.push(s);
                }
            }
        }
        let last = sess.last_secs.unwrap_or(0.0);
        for mut s in found {
            if s.at.is_none() {
                s.at = Some(js_round(mtime - (last - s.secs.unwrap_or(0.0)) * 1000.0) as i64);
            }
            samples.push(s);
        }
    }
    samples.sort_by_key(|s| s.at.unwrap_or(0));
    samples
}

#[cfg(test)]
mod tests {
    use super::local_time::{LocalZone, local_to_utc, wall_ms};
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};

    const ACC: &str = "Steam|76561190000000002|0";

    /// `new Date(y, mo - 1, d, h, mi, s).getTime()` dans le fuseau du système.
    fn local(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
        let zone = LocalZone::current();
        local_to_utc(wall_ms(y, mo, d, h, mi, s), |u| zone.offset_at(u))
    }

    /// Dossier temporaire unique, supprimé à la fin du test (même en cas d'échec).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let d = std::env::temp_dir().join(format!(
                "rlui-test-{tag}-{}-{}-{}",
                std::process::id(),
                now_ms(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&d).unwrap();
            TempDir(d)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn feed_all(sess: &mut LogSession, lines: &[String]) -> Vec<LogEvent> {
        lines.iter().flat_map(|l| sess.feed(l)).collect()
    }

    fn block(secs: &str, mu: &str, playlists: &str, party: u32, count: u32) -> Vec<String> {
        vec![
            format!("[{secs}] Matchmaking: OnlineGameMatchmaking_X::RecordStart"),
            format!("[{secs}] Matchmaking: Pre-divide PartyLeaderMMR: {mu}"),
            format!("[{secs}] Matchmaking: Post-divide PartyLeaderMMR: {mu}"),
            format!("[{secs}] Matchmaking: PartyLeaderTier=(10)"),
            format!("[{secs}] Matchmaking: StartMatchmaking at 2026-09-30 10:29:42 in EU9,EU5 for playlists {playlists} on game server "),
            format!("[{secs}] Matchmaking: Creating RPC_StartMatchmaking_X"),
            format!("[{secs}] Matchmaking: PreferredRegions.Length=(12) PreferredPlaylists.Length=({count}) Party.GetOrderedPartyMemberIDs().Length=({party})"),
        ]
    }

    fn account_line(secs: &str, name: &str, id: &str) -> String {
        format!(
            "[{secs}] Party: HandleLocalPlayerLoginStatusChanged PlayerName={name} PlayerID={id} LoginStatus=LS_LoggedIn IsPrimary=True IsInParty=False"
        )
    }

    // ------------------------------------------------ test/parsing.test.js

    #[test]
    fn compte_local() {
        let ev = parse_line(
            "[0015.83] Party: HandleLocalPlayerLoginStatusChanged PlayerName=Zoxam PlayerID=Steam|76561190000000001|0 LoginStatus=LS_LoggedIn IsPrimary=True IsInParty=False",
        );
        assert_eq!(
            ev,
            Some(ParsedLine::Account {
                name: "Zoxam".into(),
                id: "Steam|76561190000000001|0".into(),
                status: "LS_LoggedIn".into(),
                primary: true
            })
        );
        let ev2 = parse_line(
            "[0015.93] Party: HandleLocalPlayerLoginStatusChanged PlayerName=Le Boss 2 PlayerID=Epic|0f0f0f0f0f0f4f0f8f0f0f0f0f0f0f0f|0 LoginStatus=LS_LoggedIn IsPrimary=True IsInParty=True",
        );
        let Some(ParsedLine::Account { name, id, .. }) = ev2 else { panic!("compte attendu") };
        assert_eq!(name, "Le Boss 2");
        assert_eq!(id, "Epic|0f0f0f0f0f0f4f0f8f0f0f0f0f0f0f0f|0");
    }

    fn playlist_id(line: &str) -> Option<i64> {
        match parse_line(line) {
            Some(ParsedLine::Playlist { id, .. }) => Some(id),
            _ => None,
        }
    }

    #[test]
    fn playlist() {
        assert_eq!(playlist_id("[1047.74] DevOnline: Set rich presence to: Double in Farmstead (Pitched) 5:00 (0 - 0) data: Playlist-11"), Some(11));
        assert_eq!(playlist_id("[1041.11] JoinGame: StartJoin Reservation=((ServerName=\"EU9-bb65b430-Ballistic\",Playlist=13,Region=\"EU\")"), Some(13));
        assert_eq!(playlist_id("[1041.86] Party: HandlePartyJoinGame MatchSettings=((ServerName=\"EU9\",PlaylistId=10,CustomPassword=\"X\")"), Some(10));
        assert_eq!(parse_line("[0019.95] DevOnline: WebRequest_X_35 SEND: https://rl-cdn.psyonix.com/Playlists/Images/x.jpg"), None);
        assert_eq!(parse_line("[0017.28] XPGatedPlaylists: Not currently in a party."), None);
        assert!(matches!(parse_line("DevOnline: Set rich presence to: Menu principal data: Menu"), Some(ParsedLine::Presence { .. })));
    }

    #[test]
    fn details_des_lignes() {
        // présence : texte et source
        assert_eq!(
            parse_line("DevOnline: Set rich presence to: Double in X 5:00 (0 - 0) data: Playlist-11  "),
            Some(ParsedLine::Playlist { id: 11, source: PlaylistSource::Presence, text: Some("Double in X 5:00 (0 - 0)".into()) })
        );
        assert_eq!(
            parse_line("Set rich presence to: a data: b data: OFP"),
            Some(ParsedLine::Presence { data: "OFP".into(), text: "a data: b".into() })
        );
        // espace insécable : un blanc pour JavaScript
        assert_eq!(
            parse_line("Set rich presence to: Menu data: Menu\u{A0}"),
            Some(ParsedLine::Presence { data: "Menu".into(), text: "Menu".into() })
        );
        // matchmaking
        assert_eq!(parse_line("[1.0] Matchmaking: Pre-divide PartyLeaderMMR: -3.5"), Some(ParsedLine::MmMmr { mu: -3.5 }));
        assert_eq!(parse_line("Matchmaking: PartyLeaderTier=(17)"), Some(ParsedLine::MmTier { tier: 17 }));
        assert_eq!(
            parse_line("Matchmaking: StartMatchmaking at X for playlists 1, 2,3 on"),
            Some(ParsedLine::MmStart { playlists: vec![1, 2, 3] })
        );
        assert_eq!(parse_line("Matchmaking: StartMatchmaking at X for playlists  on"), Some(ParsedLine::MmStart { playlists: vec![] }));
        // ouverture du log ; un `\r` isolé n'est pas pris par `.`
        assert_eq!(parse_line("Log: Log file open, 30/09/2026 14:07:07"), Some(ParsedLine::Open { text: "30/09/2026 14:07:07".into() }));
        assert_eq!(parse_line("Log: Log file open, 30/09/2026 14:07:07\r"), None);
        assert_eq!(platform_of("Epic|abc|0"), "Epic");
        assert_eq!(platform_of(""), "Inconnu");
        assert_eq!(platform_of("|x"), "Inconnu");
        assert_eq!(mmr_from_mu(29.3723), 687.4);
        // valeurs de référence calculées par la v2 (Node)
        assert_eq!(mmr_from_mu(-5.0025), -0.1);
        assert_eq!(mmr_from_mu(2.5025), 150.1);
        assert_eq!(mmr_from_mu(53.1329), 1162.7);
    }

    // ------------------------------------------------ test/mmr.test.js (partie log)

    #[test]
    fn date_d_ouverture_du_log() {
        let r#ref = local(2026, 9, 30, 15, 0, 0) as f64;
        assert_eq!(parse_open_time("30/09/2026 14:07:07", r#ref), Some(local(2026, 9, 30, 14, 7, 7)));
        assert_eq!(parse_open_time("09/30/26 14:07:07", r#ref), Some(local(2026, 9, 30, 14, 7, 7)));
        // 05/09 : 5 septembre (proche) plutôt que 9 mai
        let ref2 = local(2026, 9, 5, 20, 0, 0) as f64;
        assert_eq!(parse_open_time("05/09/2026 18:00:00", ref2), Some(local(2026, 9, 5, 18, 0, 0)));
        assert_eq!(parse_open_time("pas une date", r#ref), None);
        // année en tête, date après la référence, date impossible
        assert_eq!(parse_open_time("2026-09-30T14:07:07", r#ref), Some(local(2026, 9, 30, 14, 7, 7)));
        assert_eq!(parse_open_time("30/09/2026 15:06:00", r#ref), None);
        assert_eq!(parse_open_time("30/09/2026 15:04:59", r#ref), Some(local(2026, 9, 30, 15, 4, 59)));
        assert_eq!(parse_open_time("31/02/2026 10:00:00", r#ref), None);
        assert_eq!(parse_open_time("30/09/2026 24:00:00", r#ref), None);
        // 13/09 : un seul sens possible ; minutes qui débordent sans changer de jour : acceptées
        assert_eq!(parse_open_time("13/09/2026 10:00:00", r#ref), Some(local(2026, 9, 13, 10, 0, 0)));
        assert_eq!(parse_open_time("13/09/2026 10:75:00", r#ref), Some(local(2026, 9, 13, 11, 15, 0)));
    }

    #[test]
    fn heure_locale_aux_changements_d_heure() {
        // Fuseau fictif : UTC+1, UTC+2 à partir du 29/03/2026 01:00 UTC, UTC+1 à partir du 25/10/2026 01:00 UTC.
        let spring = wall_ms(2026, 3, 29, 1, 0, 0);
        let autumn = wall_ms(2026, 10, 25, 1, 0, 0);
        let off = |u: i64| if (spring..autumn).contains(&u) { 2 * 3_600_000 } else { 3_600_000 };
        // heure normale
        assert_eq!(local_to_utc(wall_ms(2026, 6, 1, 12, 0, 0), off), wall_ms(2026, 6, 1, 10, 0, 0));
        assert_eq!(local_to_utc(wall_ms(2026, 1, 1, 12, 0, 0), off), wall_ms(2026, 1, 1, 11, 0, 0));
        // 02:30 n'existe pas : décalage d'avant (UTC+1) -> 01:30 UTC = 03:30 heure d'été
        assert_eq!(local_to_utc(wall_ms(2026, 3, 29, 2, 30, 0), off), wall_ms(2026, 3, 29, 1, 30, 0));
        // 02:30 existe deux fois : la première (heure d'été) -> 00:30 UTC
        assert_eq!(local_to_utc(wall_ms(2026, 10, 25, 2, 30, 0), off), wall_ms(2026, 10, 25, 0, 30, 0));
        assert_eq!(local_to_utc(wall_ms(2026, 10, 25, 3, 30, 0), off), wall_ms(2026, 10, 25, 2, 30, 0));
        // débordements façon JavaScript
        assert_eq!(wall_ms(2026, 13, 1, 0, 0, 0), wall_ms(2027, 1, 1, 0, 0, 0));
        assert_eq!(wall_ms(99, 1, 1, 0, 0, 0), wall_ms(1999, 1, 1, 0, 0, 0));
    }

    #[test]
    fn bloc_de_matchmaking_vers_mmr_reel_date() {
        let mut sess = LogSession::new(local(2026, 9, 30, 15, 0, 0) as f64);
        let mut lines = vec![
            "Log: Log file open, 30/09/2026 14:07:07".to_owned(),
            "[0014.43] Party: HandleLocalPlayerLoginStatusChanged PlayerName=Nitro_42 PlayerID=Steam|76561190000000002|0 LoginStatus=LS_LoggedIn IsPrimary=True IsInParty=False".to_owned(),
        ];
        lines.extend(block("0054.84", "29.3723", "11", 1, 1));
        lines.extend(block("0100.00", "30.0000", "1,2,3", 1, 3)); // plusieurs playlists : ignoré
        let out = feed_all(&mut sess, &lines);
        let s: Vec<&MmrSample> = out.iter().filter_map(|e| if let LogEvent::Mmr(s) = e { Some(s) } else { None }).collect();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].mmr, 687.4);
        assert_eq!(s[0].playlist, 11);
        assert_eq!(s[0].account_id, ACC);
        assert_eq!(s[0].account_name, "Nitro_42");
        assert_eq!(s[0].party_size, Some(1));
        assert_eq!(s[0].tier, Some(10));
        assert_eq!(s[0].at, Some(local(2026, 9, 30, 14, 7, 7) + 54840));
        // la recherche sur plusieurs modes n'est plus ignorée en silence : elle est signalée avec sa raison
        let skipped: Vec<&MmrSkip> = out.iter().filter_map(|e| if let LogEvent::MmrSkip(s) = e { Some(s) } else { None }).collect();
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].why, SkipReason::Multi);
        assert_eq!(skipped[0].playlists, [1, 2, 3]);
        assert_eq!(serde_json::to_value(skipped[0]).unwrap()["why"], "multi");
    }

    #[test]
    fn recherche_avant_que_le_compte_soit_connu() {
        let mut sess = LogSession::new(local(2026, 9, 30, 15, 0, 0) as f64);
        let mut lines = vec!["Log: Log file open, 30/09/2026 14:07:07".to_owned()];
        lines.extend(block("0054.84", "29.3723", "11", 1, 1));
        let out = feed_all(&mut sess, &lines);
        assert!(!out.iter().any(|e| matches!(e, LogEvent::Mmr(_))));
        assert!(out.iter().any(|e| matches!(e, LogEvent::MmrSkip(s) if s.why == SkipReason::NoAccount)));
    }

    #[test]
    fn session_sans_heure_d_ouverture_et_valeur_nulle() {
        let mut sess = LogSession::new(0.0);
        let mut lines = vec![account_line("0010.00", "Nitro_42", ACC)];
        lines.extend(block("0020.00", "0", "11", 1, 1));
        // ligne non datée : reprend l'horodatage précédent
        lines.push("Matchmaking: Pre-divide PartyLeaderMMR: 30".to_owned());
        lines.push("Matchmaking: StartMatchmaking at X for playlists 13 on".to_owned());
        lines.push("Matchmaking: PreferredPlaylists.Length=(1) Party.GetOrderedPartyMemberIDs().Length=(2)".to_owned());
        let out = feed_all(&mut sess, &lines);
        assert!(matches!(&out[0], LogEvent::Account { at: None, secs: Some(s), .. } if *s == 10.0));
        assert!(matches!(&out[1], LogEvent::MmrSkip(s) if s.why == SkipReason::NoValue && s.at.is_none()));
        let LogEvent::Mmr(s) = &out[2] else { panic!("mmr attendu") };
        assert_eq!((s.playlist, s.mmr, s.tier, s.party_size, s.at, s.secs), (13, 700.0, None, Some(2), None, Some(20.0)));
        // fin de bloc sans liste de playlists : rien
        let mut sess = LogSession::new(0.0);
        let lines = [account_line("1", "A", ACC), "Matchmaking: Pre-divide PartyLeaderMMR: 30".into(), block("2", "1", "11", 1, 1)[6].clone()];
        assert_eq!(feed_all(&mut sess, &lines).len(), 1);
    }

    // ------------------------------------------------ état connu

    fn ev_account(name: &str, id: &str, at: i64) -> LogEvent {
        LogEvent::Account { name: name.into(), id: id.into(), status: "LS_LoggedIn".into(), primary: true, at: Some(at), secs: None }
    }

    fn ev_presence(data: &str, at: i64) -> LogEvent {
        LogEvent::Presence { data: data.into(), text: "x".into(), at: Some(at), secs: None }
    }

    fn ev_playlist(id: i64, at: i64) -> LogEvent {
        LogEvent::Playlist { id, source: PlaylistSource::Join, text: None, at: Some(at), secs: None }
    }

    #[test]
    fn etat_compte_et_playlist() {
        let mut st = LogState::new();
        let n = st.apply(ev_account("Zoxam", ACC, 1000));
        assert_eq!(n, [LogNotice::Account(Account { name: "Zoxam".into(), id: ACC.into(), platform: "Steam".into(), at: Some(1000) })]);
        // même compte : pas de nouvelle annonce, mais l'heure suit
        assert!(st.apply(ev_account("Zoxam", ACC, 2000)).is_empty());
        assert_eq!(st.account.as_ref().unwrap().at, Some(2000));
        // compte secondaire ou déconnecté : ignoré
        let mut sec = ev_account("Autre", "Epic|1|0", 3000);
        if let LogEvent::Account { primary, .. } = &mut sec {
            *primary = false;
        }
        assert!(st.apply(sec).is_empty());
        assert_eq!(st.account().unwrap().name, "Zoxam");
        // playlist, puis la même : une seule annonce
        let n = st.apply(ev_playlist(11, 10_000));
        assert_eq!(n, [LogNotice::Playlist(Some(PlaylistInfo { id: 11, source: PlaylistSource::Join, at: Some(10_000) }))]);
        assert!(st.apply(ev_playlist(11, 11_000)).is_empty());
        assert_eq!(st.playlist_for(11_000 + 180_000), Some(11));
        assert_eq!(st.playlist_for(11_001 + 180_000), None);
        // présence OFP : jeu libre (73) ; présence menu : playlist oubliée (une fois)
        assert_eq!(st.apply(ev_presence("OFP", 12_000)), [LogNotice::Playlist(Some(PlaylistInfo { id: 73, source: PlaylistSource::Presence, at: Some(12_000) }))]);
        assert_eq!(st.apply(ev_presence("Menu", 13_000)), [LogNotice::Playlist(None)]);
        assert!(st.apply(ev_presence("Menu", 14_000)).is_empty());
        assert_eq!(st.presence.as_ref().unwrap().at, Some(14_000));
        assert_eq!(st.playlist_for(0), None);
        assert_eq!(st.apply(ev_presence("Tutorial", 15_000)).len(), 1);
        assert_eq!(st.playlist.as_ref().unwrap().id, 9);
    }

    #[test]
    fn etat_recherches_et_existence() {
        let mut st = LogState::new();
        let sample = MmrSample {
            account_id: ACC.into(),
            account_name: "N".into(),
            playlist: 11,
            mu: 50.0,
            mmr: 1100.0,
            tier: Some(10),
            party_size: Some(1),
            at: Some(5),
            secs: Some(1.0),
        };
        assert_eq!(st.apply(LogEvent::Mmr(sample.clone())), [LogNotice::Mmr(sample)]);
        assert_eq!(serde_json::to_value(&st.last_search).unwrap(), serde_json::json!({ "at": 5, "ok": true, "playlist": 11, "mmr": 1100 }));
        let skip = MmrSkip { why: SkipReason::Multi, playlists: vec![1, 2], at: Some(6), secs: None };
        assert_eq!(st.apply(LogEvent::MmrSkip(skip.clone())), [LogNotice::MmrSkip(skip)]);
        assert_eq!(
            serde_json::to_value(&st.last_search).unwrap(),
            serde_json::json!({ "at": 6, "ok": false, "why": "multi", "playlists": [1, 2] })
        );
        assert_eq!(st.handle(LogMsg::Exists(true)), [LogNotice::Change]);
        assert!(st.handle(LogMsg::Exists(true)).is_empty());
        assert!(st.handle(LogMsg::LastWrite(12.5)).is_empty());
        assert_eq!(st.last_write_at, 12.5);
        assert_eq!(st.handle(LogMsg::Exists(false)), [LogNotice::Change]);
        let v = serde_json::to_value(&st).unwrap();
        assert_eq!((v["exists"].clone(), v["lastWriteAt"].clone()), (serde_json::json!(false), serde_json::json!(12.5)));
    }

    // ------------------------------------------------ lecture du fichier

    fn write(path: &Path, lines: &[&str]) {
        std::fs::write(path, lines.join("\r\n")).unwrap();
    }

    fn append(path: &Path, text: &str) {
        std::fs::OpenOptions::new().append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
    }

    fn apply_all(st: &mut LogState, msgs: Vec<LogMsg>) -> Vec<LogNotice> {
        msgs.into_iter().flat_map(|m| st.handle(m)).collect()
    }

    const INITIAL: [&str; 5] = [
        "[0010.00] Log: hello",
        "[0015.27] Party: HandleLocalPlayerLoginStatusChanged PlayerName=Nitro_42 PlayerID=Steam|76561190000000002|0 LoginStatus=LS_LoggedIn IsPrimary=True IsInParty=False",
        "[0020.00] DevOnline: Set rich presence to: Double in X 5:00 (0 - 0) data: Playlist-11",
        "[0400.00] DevOnline: Set rich presence to: Menu principal data: Menu",
        "",
    ];

    #[test]
    fn lecture_initiale_suivi_et_relance_du_jeu() {
        let dir = TempDir::new("log");
        let file = dir.path("Launch.log");
        let mut tail = LogTail::new(file.clone());
        let mut st = LogState::new();
        // pas encore de fichier
        assert!(tail.poll().is_empty());
        write(&file, &INITIAL);
        let msgs = tail.poll();
        assert_eq!(&msgs[..2], [LogMsg::Exists(true), LogMsg::NewSession]);
        let mtime = mtime_ms(&std::fs::metadata(&file).unwrap());
        assert_eq!(msgs[2], LogMsg::LastWrite(mtime));
        // lecture initiale sans heure d'ouverture : heure relative à la dernière écriture
        let LogMsg::Event(LogEvent::Account { at, .. }) = &msgs[3] else { panic!("compte attendu : {msgs:?}") };
        assert_eq!(*at, Some(js_round(mtime - (400.0 - 15.27) * 1000.0) as i64));
        let notices = apply_all(&mut st, msgs);
        assert_eq!(notices[0], LogNotice::Change);
        assert_eq!(st.account.as_ref().unwrap().name, "Nitro_42");
        assert!(notices.contains(&LogNotice::Playlist(None)));
        // retour au menu : la playlist précédente est oubliée
        assert_eq!(st.playlist, None);
        assert_eq!(st.playlist_for(now_ms()), None);
        assert!(st.exists);
        // rien de neuf
        assert!(tail.poll().iter().all(|m| matches!(m, LogMsg::LastWrite(_))));
        // ligne ajoutée en deux fois : la moitié reste en attente
        append(&file, "[0420.00] JoinGame: StartJoin Reservation=((ServerName=\"EU\",");
        assert!(!tail.poll().iter().any(|m| matches!(m, LogMsg::Event(_))));
        append(&file, "Playlist=10,Region=\"EU\")\r\n");
        let before = now_ms();
        let msgs = tail.poll();
        let Some(LogMsg::Event(LogEvent::Playlist { id: 10, at: Some(at), .. })) = msgs.last() else { panic!("{msgs:?}") };
        assert!(*at >= before, "après la lecture initiale, heure inconnue = maintenant");
        apply_all(&mut st, msgs);
        assert_eq!(st.playlist_for(now_ms()), Some(10));
        // relance du jeu : nouveau fichier plus petit
        std::fs::write(&file, format!("{}\r\n", account_line("0015.00", "Zoxam", "Steam|1|0"))).unwrap();
        let msgs = tail.poll();
        assert!(msgs.contains(&LogMsg::NewSession));
        apply_all(&mut st, msgs);
        assert_eq!(st.account.as_ref().unwrap().name, "Zoxam");
        // fichier supprimé puis recréé
        std::fs::remove_file(&file).unwrap();
        assert_eq!(apply_all(&mut st, tail.poll()), [LogNotice::Change]);
        assert!(!st.exists);
        assert!(tail.poll().is_empty());
        // recréé plus petit : nouvelle session (recréé plus grand : la v2 continue à l'ancienne position)
        std::fs::write(&file, format!("{}\r\n", account_line("0001.00", "Z", "Steam|1|0"))).unwrap();
        let msgs = tail.poll();
        assert_eq!(&msgs[..2], [LogMsg::Exists(true), LogMsg::NewSession]);
        apply_all(&mut st, msgs);
        assert_eq!(st.account.as_ref().unwrap().name, "Z");
        assert!(st.exists);
    }

    #[test]
    fn heure_d_ouverture_connue() {
        let dir = TempDir::new("open");
        let file = dir.path("Launch.log");
        write(&file, &["Log: Log file open, 30/09/2026 14:07:07", &account_line("0010.00", "Nitro_42", ACC), ""]);
        let msgs = LogTail::new(file).poll();
        let Some(LogMsg::Event(ev)) = msgs.last() else { panic!("{msgs:?}") };
        // (si l'horloge du PC est avant cette date, la v2 ne la retient pas non plus)
        if now_ms() > local(2026, 9, 30, 14, 12, 7) {
            assert_eq!(ev.at(), Some(local(2026, 9, 30, 14, 7, 7) + 10_000));
        }
    }

    #[test]
    fn lignes_latin1_et_morceaux() {
        let dir = TempDir::new("latin1");
        let file = dir.path("Launch.log");
        // « Joueur Éric » en latin1 (É = 0xC9)
        let mut bytes = b"[0001.00] Party: HandleLocalPlayerLoginStatusChanged PlayerName=\xC9ric PlayerID=Epic|e|0 LoginStatus=LS_LoggedIn IsPrimary=True IsInParty=False\r".to_vec();
        std::fs::write(&file, &bytes).unwrap();
        let mut tail = LogTail::new(file.clone());
        assert!(!tail.poll().iter().any(|m| matches!(m, LogMsg::Event(_))), "ligne pas encore finie");
        bytes.clear();
        bytes.extend_from_slice(b"\n");
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(&bytes).unwrap();
        let msgs = tail.poll();
        let Some(LogMsg::Event(LogEvent::Account { name, .. })) = msgs.last() else { panic!("{msgs:?}") };
        assert_eq!(name, "Éric");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn lecteur_en_tache() {
        let dir = TempDir::new("watch");
        let file = dir.path("Launch.log");
        write(&file, &INITIAL);
        let (mut w, mut rx) = LogWatcher::new(file.clone(), 50);
        assert_eq!(w.log_path(), file.as_path());
        w.start();
        w.start(); // sans effet
        assert!(w.is_running());
        let mut st = LogState::new();
        let recv = |rx: &mut UnboundedReceiver<LogMsg>, st: &mut LogState| {
            while let Ok(m) = rx.try_recv() {
                st.handle(m);
            }
        };
        tokio::time::sleep(Duration::from_millis(150)).await;
        recv(&mut rx, &mut st);
        assert_eq!(st.account.as_ref().unwrap().name, "Nitro_42");
        assert_eq!(st.playlist, None);
        append(&file, "[0420.00] JoinGame: StartJoin Reservation=((ServerName=\"EU\",Playlist=10,Region=\"EU\")\r\n");
        tokio::time::sleep(Duration::from_millis(150)).await;
        recv(&mut rx, &mut st);
        assert_eq!(st.playlist_for(now_ms()), Some(10));
        std::fs::write(&file, format!("{}\r\n", account_line("0015.00", "Zoxam", "Steam|1|0"))).unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        recv(&mut rx, &mut st);
        assert_eq!(st.account.as_ref().unwrap().name, "Zoxam");
        // arrêté : plus rien n'arrive
        w.stop();
        assert!(!w.is_running());
        tokio::time::sleep(Duration::from_millis(80)).await;
        while rx.try_recv().is_ok() {}
        append(&file, &format!("{}\r\n", account_line("0016.00", "Autre", "Steam|2|0")));
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(rx.try_recv().is_err());
        // relancé : reprend là où il en était
        w.start();
        tokio::time::sleep(Duration::from_millis(150)).await;
        recv(&mut rx, &mut st);
        assert_eq!(st.account.as_ref().unwrap().name, "Autre");
    }

    // ------------------------------------------------ anciens logs

    fn backup(dir: &TempDir, name: &str, lines: &[String], mtime_ms: i64) {
        let p = dir.path(name);
        std::fs::write(&p, lines.join("\r\n")).unwrap();
        let f = File::options().write(true).open(&p).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + Duration::from_millis(mtime_ms as u64)).unwrap();
    }

    #[test]
    fn mmr_des_anciens_logs() {
        let dir = TempDir::new("backups");
        let log = dir.path("Launch.log");
        let t0 = 1_788_000_000_000_i64;
        // sans heure d'ouverture : date = écriture du fichier - (dernier horodatage - horodatage de la valeur)
        let mut a = vec![account_line("0010.00", "Nitro_42", ACC)];
        a.extend(block("0100.00", "29.3723", "11", 1, 1));
        a.push("[0160.00] Log: fin".into());
        backup(&dir, "Launch-backup-2026.09.01-10.00.00.log", &a, t0);
        // plus récent, deux valeurs
        let mut b = vec![account_line("0001.00", "Nitro_42", ACC)];
        b.extend(block("0010.00", "30", "13", 2, 1));
        b.extend(block("0020.00", "31", "11", 1, 1));
        backup(&dir, "LAUNCH-BACKUP-x.LOG", &b, t0 + 3_600_000);
        // trop ancien, et noms qui ne correspondent pas
        backup(&dir, "Launch-backup-old.log", &a, t0 - 3_600_000);
        backup(&dir, "Launch-backup-x.txt", &a, t0 + 1);
        backup(&dir, "Launch.log", &a, t0 + 1);

        let s = scan_backups(&log, 6, (t0 - 1000) as f64);
        assert_eq!(s.len(), 3);
        assert_eq!((s[0].playlist, s[0].mmr, s[0].at), (11, 687.4, Some(t0 - 60_000)));
        assert_eq!((s[1].playlist, s[1].party_size, s[1].at), (13, Some(2), Some(t0 + 3_600_000 - 10_000)));
        assert_eq!((s[2].playlist, s[2].mmr, s[2].at), (11, 720.0, Some(t0 + 3_600_000)));
        // le plus récent seulement
        assert_eq!(scan_backups(&log, 1, 0.0).len(), 2);
        // tout, y compris le trop ancien : trié par date
        let all = scan_backups(&log, 10, 0.0);
        assert_eq!(all.len(), 4);
        assert!(all.windows(2).all(|w| w[0].at <= w[1].at));
        assert!(scan_backups(&dir.path("absent").join("Launch.log"), 6, 0.0).is_empty());
        assert!(is_backup_name("launch-backup-.log") && !is_backup_name("Launch-backup.log") && !is_backup_name("Launch-backup-a\rb.log"));
    }
}
