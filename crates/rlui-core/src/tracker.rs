//! Machine à états d'une partie Rocket League à partir des événements de la Stats API
//! (port de `core/tracker.js`, mêmes règles).
//!
//! Le suivi est synchrone et sans horloge propre : chaque appel reçoit un [`Ctx`] (store, lecteur du log,
//! heure courante). Les minuteries de la v2 (`setTimeout`) deviennent des échéances : le moteur appelle
//! [`Tracker::tick`] à l'heure donnée par [`Tracker::next_deadline`]. Les événements de la v2
//! (`live`, `overtime`, `goal`, `result`, `decision`…) sont accumulés et lus avec [`Tracker::drain_events`].

use serde::Serialize;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use crate::playlists::{self, PlaylistInfo};
use crate::record::{MatchRecord, MeStats, PlayerLine};
use crate::rl_log_watcher::Account;
use crate::store::Store;
use crate::tr;
use crate::util::{JsonExt, Num, js_num_str, js_round, new_uuid, truthy};

/// Ce que le suivi des parties lit de Launch.log (implémenté par le lecteur du log, ou par un faux dans les tests).
pub trait LogInfo {
    /// Compte connecté sur ce PC, s'il est connu.
    fn account(&self) -> Option<&Account>;
    /// Playlist probable d'une partie démarrée à `since_ms` (tolérance : recherche de partie + chargement).
    fn playlist_for(&self, since_ms: i64) -> Option<i64>;
}

/// L'état `live` est envoyé 150 ms après le dernier changement (regroupe les rafales d'événements).
const LIVE_DEBOUNCE_MS: i64 = 150;
/// `bHasWinner` vu sans `MatchEnded` : on laisse 2 s à `MatchEnded` pour arriver.
const HINT_WAIT_MS: i64 = 2000;
/// Connexion au jeu perdue pendant une partie : on attend 5 min une reconnexion avant de la clore.
const LOST_WAIT_MS: i64 = 5 * 60_000;
/// Nombre de parties closes dont on se souvient (événements tardifs, retours dans une partie).
const CLOSED_MAX: usize = 30;
/// Lignes de trace gardées par partie.
const TRACE_MAX: usize = 90;

/// Ce dont le suivi a besoin pour traiter un événement.
pub struct Ctx<'a> {
    pub store: &'a mut Store,
    pub log: Option<&'a dyn LogInfo>,
    pub now: i64,
}

impl Ctx<'_> {
    fn settings(&self) -> &Value {
        self.store.settings()
    }
    fn account(&self) -> Option<&Account> {
        self.log.and_then(|l| l.account())
    }
    fn playlist_for(&self, since_ms: i64) -> Option<i64> {
        self.log.and_then(|l| l.playlist_for(since_ms))
    }
}

// ---------------------------------------------------------------- événements émis

/// Ce que le suivi annonce (équivalents des événements de la v2).
#[derive(Clone, Debug)]
pub enum TrackerEvent {
    /// L'état en direct a changé : relire [`Tracker::live`].
    Live,
    Log(String),
    Overtime(Summary),
    Goal(GoalEvent),
    Identity(IdentityEvent),
    /// Nouvelle session ouverte automatiquement après une longue inactivité.
    Session,
    /// Partie enregistrée (déjà ajoutée au store).
    Result(Box<MatchRecord>),
    /// Abandon remplacé par le vrai résultat après un retour dans la partie (enregistrement corrigé, état d'avant).
    Corrected(Box<MatchRecord>, Before),
    /// Une par partie vue : comptée ou non, et pourquoi (journal de diagnostic).
    Decision(Box<Decision>),
    /// Stats de fin de partie arrivées après coup : l'enregistrement a été mis à jour.
    RecordUpdated(Box<MatchRecord>),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub playlist: PlaylistInfo,
    pub score_for: Option<i64>,
    pub score_against: Option<i64>,
    pub time: Option<Num>,
    pub overtime: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalEvent {
    pub team: i64,
    pub scorer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assister: Option<String>,
    pub mine: bool,
    pub by_me: bool,
    pub overtime: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<Num>,
    pub tracked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct IdentityEvent {
    pub name: String,
    pub id: String,
    pub via: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Before {
    pub result: String,
    pub abandon: bool,
    pub score_for: Option<i64>,
    pub score_against: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DecisionPlayer {
    pub key: String,
    pub name: String,
    pub team: i64,
    pub score: i64,
}

/// Décision du journal de diagnostic (même forme que la v2).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub id: String,
    pub at: i64,
    pub started_at: i64,
    /// `counted` | `skipped`
    pub outcome: String,
    pub code: String,
    pub how: String,
    pub result: Option<String>,
    pub abandon: bool,
    pub corrected: bool,
    pub playlist_id: Option<i64>,
    pub online: bool,
    pub category: String,
    pub score: [i64; 2],
    pub overtime: bool,
    pub winner: Option<i64>,
    pub my_team: Option<i64>,
    pub me: Option<String>,
    pub via: Option<String>,
    /// Reconnu par la caméra alors que le compte du jeu n'était pas parmi les joueurs : peut-être un spectateur.
    pub account_absent: bool,
    /// Ce qu'il manque pour compter la partie après coup : `player`, `result`.
    pub needs: Vec<&'static str>,
    pub players: Vec<DecisionPlayer>,
    pub draft: Option<Snapshot>,
    pub trace: Vec<(Num, String)>,
}

impl Decision {
    /// Forme JSON pour le journal du store.
    pub fn to_map(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        }
    }
}

// ---------------------------------------------------------------- photo d'une partie

/// Joueur dans la photo d'une partie.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SnapPlayer {
    pub key: String,
    pub id: String,
    pub name: String,
    pub team: i64,
    pub score: i64,
    pub goals: i64,
    pub assists: i64,
    pub saves: i64,
    pub shots: i64,
    pub demos: i64,
    pub left: bool,
}

/// Photo de la partie en données simples : de quoi construire l'enregistrement, tout de suite ou plus tard
/// (« compter quand même » depuis le journal de diagnostic, où elle est gardée sous `draft`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: String,
    pub online: bool,
    pub started_at: i64,
    pub ended_at: i64,
    pub playlist_id: Option<i64>,
    pub arena: String,
    pub overtime: bool,
    pub ot_seconds: i64,
    pub scores: [i64; 2],
    pub winner: Option<i64>,
    pub abandon: bool,
    pub reason: String,
    pub me_key: Option<String>,
    pub via: Option<String>,
    pub mvp_feed: bool,
    pub players: Vec<SnapPlayer>,
}

fn int_of(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_f64).filter(|x| x.is_finite()).map(|x| js_round(x) as i64).unwrap_or(0)
}

fn opt_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_owned)
}

impl Snapshot {
    /// Relit une photo gardée dans le journal (écrite par la v2 ou la v3). `None` si elle est inutilisable.
    pub fn from_value(v: &Value) -> Option<Snapshot> {
        let o = v.as_object()?;
        let players = o.get("players")?.as_array()?;
        let scores = o.get("scores").and_then(Value::as_array);
        let score = |i: usize| int_of(scores.and_then(|s| s.get(i)));
        Some(Snapshot {
            id: o.get("id").map(|x| js_string(Some(x))).unwrap_or_default(),
            online: o.truthy_at("online"),
            started_at: int_of(o.get("startedAt")),
            ended_at: int_of(o.get("endedAt")),
            playlist_id: o.get("playlistId").and_then(Value::as_f64).map(|x| x as i64),
            arena: opt_str(o.get("arena")).unwrap_or_default(),
            overtime: o.truthy_at("overtime"),
            ot_seconds: int_of(o.get("otSeconds")),
            scores: [score(0), score(1)],
            winner: o.get("winner").and_then(Value::as_f64).map(|x| x as i64),
            abandon: o.truthy_at("abandon"),
            reason: opt_str(o.get("reason")).unwrap_or_default(),
            me_key: opt_str(o.get("meKey")),
            via: opt_str(o.get("via")),
            mvp_feed: o.truthy_at("mvpFeed"),
            players: players
                .iter()
                .filter_map(Value::as_object)
                .map(|p| SnapPlayer {
                    key: p.get("key").map(|x| js_string(Some(x))).unwrap_or_default(),
                    id: opt_str(p.get("id")).unwrap_or_default(),
                    name: opt_str(p.get("name")).unwrap_or_default(),
                    team: int_of(p.get("team")),
                    score: int_of(p.get("score")),
                    goals: int_of(p.get("goals")),
                    assists: int_of(p.get("assists")),
                    saves: int_of(p.get("saves")),
                    shots: int_of(p.get("shots")),
                    demos: int_of(p.get("demos")),
                    left: p.truthy_at("left"),
                })
                .collect(),
        })
    }
}

/// Ce qui complète une photo incomplète : clé du joueur « moi », résultat `W` | `L`.
#[derive(Clone, Debug, Default)]
pub struct Choice {
    pub player: Option<String>,
    pub result: Option<String>,
}

fn score_of(scores: &[i64; 2], team: i64) -> Option<i64> {
    usize::try_from(team).ok().and_then(|i| scores.get(i).copied())
}

/// Remplit les stats des joueurs et le MVP d'un enregistrement à partir d'une photo de partie.
pub fn fill_players(record: &mut MatchRecord, snap: &Snapshot, me: &SnapPlayer) {
    record.me = Some(MeStats {
        name: me.name.clone(),
        id: Some(me.id.clone()),
        score: me.score,
        goals: me.goals,
        assists: me.assists,
        saves: me.saves,
        shots: me.shots,
        demos: me.demos,
    });
    let players: Vec<PlayerLine> = snap
        .players
        .iter()
        .map(|p| PlayerLine {
            name: p.name.clone(),
            team: p.team,
            score: p.score,
            goals: p.goals,
            assists: p.assists,
            saves: p.saves,
            shots: p.shots,
            is_me: p.key == me.key,
            left: p.left,
        })
        .collect();
    // MVP = meilleur score de l'équipe gagnante (ou annoncé par le jeu pour le joueur reconnu pendant la partie)
    let mut mvp = snap.mvp_feed && snap.me_key.as_deref() == Some(me.key.as_str());
    if record.result == "W" && !record.abandon() {
        let best = players.iter().filter(|p| p.team == me.team && !p.left).map(|p| p.score).max().unwrap_or(0).max(0);
        if best > 0 && me.score >= best {
            mvp = true;
        }
    }
    record.mvp = Some(mvp && record.result == "W");
    record.players = Some(players);
}

/// Construit l'enregistrement d'une partie à partir de sa photo. `None` s'il manque encore le joueur ou le résultat.
pub fn build_record(snap: &Snapshot, choice: &Choice) -> Option<MatchRecord> {
    let key = choice.player.as_ref().filter(|k| !k.is_empty()).or(snap.me_key.as_ref())?;
    let me = snap.players.iter().find(|p| &p.key == key)?;
    let mut winner = snap.winner;
    match choice.result.as_deref() {
        Some("W") => winner = Some(me.team),
        Some("L") => winner = Some(1 - me.team),
        // partie quittée = défaite
        _ if !matches!(winner, Some(0 | 1)) && snap.abandon => winner = Some(1 - me.team),
        _ => {}
    }
    let winner = winner.filter(|w| matches!(w, 0 | 1))?;
    let pl = playlists::describe(snap.playlist_id, snap.online);
    let via_ok = snap.me_key.as_deref() == Some(me.key.as_str()) && snap.via.as_deref().is_some_and(|v| !v.is_empty());
    let mut record = MatchRecord {
        id: snap.id.clone(),
        started_at: Some(snap.started_at),
        ended_at: snap.ended_at,
        duration_sec: Some((js_round((snap.ended_at - snap.started_at) as f64 / 1000.0) as i64).max(0)),
        result: if winner == me.team { "W" } else { "L" }.into(),
        overtime: snap.overtime,
        ot_seconds: Some(snap.ot_seconds),
        abandon: Some(snap.abandon),
        reason: Some(snap.reason.clone()),
        my_team: Some(me.team),
        score_for: score_of(&snap.scores, me.team),
        score_against: score_of(&snap.scores, 1 - me.team),
        playlist_id: snap.playlist_id,
        playlist_name: Some(pl.name),
        category: Some(pl.cat.into()),
        ranked: Some(pl.ranked),
        arena: Some(snap.arena.clone()),
        identity: Some(if via_ok { snap.via.clone().unwrap_or_default() } else { "manual".into() }),
        mvp: Some(false),
        players: Some(Vec::new()),
        ..Default::default()
    };
    fill_players(&mut record, snap, me);
    Some(record)
}

// ---------------------------------------------------------------- état en direct (pour l'interface)

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Team {
    pub num: i64,
    pub name: String,
    pub score: i64,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LiveMe {
    pub key: String,
    pub name: String,
    pub team: i64,
    pub via: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePlayer {
    pub key: String,
    pub name: String,
    pub team: i64,
    pub score: i64,
    pub goals: i64,
    pub assists: i64,
    pub saves: i64,
    pub shots: i64,
    pub is_me: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveResult {
    pub result: String,
    pub score_for: Option<i64>,
    pub score_against: Option<i64>,
    pub overtime: bool,
    pub abandon: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveMatch {
    pub online: bool,
    pub playlist: PlaylistInfo,
    pub counted: bool,
    pub why_not: Option<&'static str>,
    pub rejoined: bool,
    pub arena: String,
    pub teams: Vec<Team>,
    pub time: Option<Num>,
    pub overtime: bool,
    pub my_team: Option<i64>,
    pub me: Option<LiveMe>,
    pub identity_state: &'static str,
    pub needs_identity: bool,
    pub players: Vec<LivePlayer>,
    pub result: Option<LiveResult>,
}

/// État en direct : `{ inMatch, ended }` hors partie, plus le détail pendant une partie.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveState {
    pub in_match: bool,
    pub ended: bool,
    #[serde(flatten)]
    pub detail: Option<LiveMatch>,
}

// ---------------------------------------------------------------- aides façon JavaScript

/// `String(v)` de JavaScript (valeur absente = `undefined`).
fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => js_num_str(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().map(|x| if x.is_null() { String::new() } else { js_string(Some(x)) }).collect::<Vec<_>>().join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `Number(v)` de JavaScript (NaN si non convertible).
fn js_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { 0.0 } else { t.parse().unwrap_or(f64::NAN) }
        }
        Some(Value::Array(a)) if a.is_empty() => 0.0,
        Some(Value::Array(a)) if a.len() == 1 => js_number(Some(&Value::String(js_string(a.first())))),
        Some(_) => f64::NAN,
    }
}

/// `num()` de la v2 : nombre fini, sinon 0.
fn num(v: Option<&Value>) -> f64 {
    let n = js_number(v);
    if n.is_finite() { n } else { 0.0 }
}

fn num_i(v: Option<&Value>) -> i64 {
    num(v) as i64
}

fn is_truthy(v: Option<&Value>) -> bool {
    v.is_some_and(truthy)
}

fn obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}

/// `a === b` de JavaScript pour des valeurs JSON.
fn js_strict_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Null, Value::Null) => true,
        _ => false,
    }
}

/// Pseudo comparable : NFKC, minuscules, espaces réduits.
pub fn norm(s: &str) -> String {
    let lower = s.nfkc().collect::<String>().to_lowercase();
    lower.split(|c: char| c.is_whitespace() || c == '\u{feff}').filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Vrai identifiant de compte (`Plateforme|id|…`), pas un bot ni un compte inconnu.
pub fn is_real_id(id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    let mut parts = id.split('|');
    let p0 = parts.next().unwrap_or("");
    let p1 = parts.next().unwrap_or("");
    !p0.eq_ignore_ascii_case("unknown") && !p1.is_empty() && p1 != "0"
}

/// Même compte : identifiants égaux (casse ignorée) ou même partie centrale.
pub fn same_id(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a.to_lowercase() == b.to_lowercase() {
        return true;
    }
    let ub = b.split('|').nth(1).unwrap_or("");
    a.split('|').nth(1).is_some_and(|ua| !ua.is_empty() && ua != "0" && ua.to_lowercase() == ub.to_lowercase())
}

/// Clé d'un joueur dans une partie : son identifiant, ou une clé de bot.
pub fn player_key(p: &Map<String, Value>) -> String {
    let id = p.get("PrimaryId");
    if is_truthy(id) && is_real_id(&js_string(id)) {
        return js_string(id);
    }
    format!("bot:{}:{}:{}", js_string(p.get("TeamNum")), js_string(p.get("Shortcut")), js_string(p.get("Name")))
}

/// `Stadium_P` → `Stadium`, `TrainStation_Night_P` → `TrainStation Night`.
pub fn pretty_arena(a: &str) -> String {
    if a.is_empty() {
        return String::new();
    }
    let base = match a.len().checked_sub(2).and_then(|i| a.get(i..)) {
        Some(tail) if tail.eq_ignore_ascii_case("_p") => &a[..a.len() - 2],
        _ => a,
    };
    let spaced = base.replace('_', " ");
    let mut out = String::with_capacity(spaced.len());
    let mut prev_word = false;
    for c in spaced.chars() {
        let word = c.is_ascii_alphanumeric() || c == '_';
        out.push(if word && !prev_word { c.to_ascii_uppercase() } else { c });
        prev_word = word;
    }
    out
}

fn counts(settings: &Value, cat: &str) -> bool {
    cat != "training" && settings.get("counting").and_then(|c| c.get(cat)) != Some(&Value::Bool(false))
}

// ---------------------------------------------------------------- partie en cours

#[derive(Clone, Debug)]
struct Player {
    key: String,
    name: String,
    id: String,
    team: i64,
    shortcut: Option<Value>,
    score: i64,
    goals: i64,
    shots: i64,
    assists: i64,
    saves: i64,
    #[allow(dead_code)]
    touches: i64,
    demos: i64,
    left: bool,
}

impl Player {
    fn new(key: String) -> Player {
        Player {
            key,
            name: String::new(),
            id: String::new(),
            team: 0,
            shortcut: None,
            score: 0,
            goals: 0,
            shots: 0,
            assists: 0,
            saves: 0,
            touches: 0,
            demos: 0,
            left: false,
        }
    }
    fn snap(&self) -> SnapPlayer {
        SnapPlayer {
            key: self.key.clone(),
            id: self.id.clone(),
            name: self.name.clone(),
            team: self.team,
            score: self.score,
            goals: self.goals,
            assists: self.assists,
            saves: self.saves,
            shots: self.shots,
            demos: self.demos,
            left: self.left,
        }
    }
}

#[derive(Clone, Debug)]
struct MeRef {
    key: String,
    via: String,
}

#[derive(Clone, Debug)]
struct PendingResult {
    winner: i64,
    reason: String,
}

#[derive(Clone, Debug)]
struct Match {
    guid: Option<String>,
    local_id: String,
    created_at: i64,
    t0: i64,
    trace: Vec<(f64, String)>,
    trace_dropped: u32,
    playlist_id: Option<i64>,
    playlist_from_api: bool,
    arena: String,
    teams: Vec<Team>,
    goal_count: [i64; 2],
    time: Option<f64>,
    first_time: Option<f64>,
    overtime: bool,
    ot_started_at: i64,
    ot_alert_pending: bool,
    replay: bool,
    in_replay: bool,
    podium: bool,
    progressed: bool,
    seen_start: bool,
    players: Vec<Player>,
    target_votes: Vec<(String, u32)>,
    me: Option<MeRef>,
    /// `pending` | `spectator` | `unknown` | `ok`
    identity_state: &'static str,
    winner_hint: Option<i64>,
    winner_unmatched: bool,
    hint_due: Option<i64>,
    mvp_feed: bool,
    ended: bool,
    ended_at: i64,
    winner: Option<i64>,
    /// Partie finie sans vainqueur annoncé : on attend l'état suivant (raison de la fin).
    need_winner: Option<String>,
    pending_result: Option<PendingResult>,
    record: Option<MatchRecord>,
    reopened: bool,
    ghost: bool,
    decided: bool,
    last_update_at: i64,
}

impl Match {
    fn new(guid: Option<&str>, now: i64, playlist_id: Option<i64>) -> Match {
        Match {
            guid: guid.map(str::to_owned),
            local_id: format!("local-{}", new_uuid()),
            created_at: now,
            t0: now,
            trace: Vec::new(),
            trace_dropped: 0,
            playlist_id,
            playlist_from_api: false,
            arena: String::new(),
            teams: vec![
                Team { num: 0, name: tr!("team.blue"), score: 0, color: String::new() },
                Team { num: 1, name: tr!("team.orange"), score: 0, color: String::new() },
            ],
            goal_count: [0, 0],
            time: None,
            first_time: None,
            overtime: false,
            ot_started_at: 0,
            ot_alert_pending: false,
            replay: false,
            in_replay: false,
            podium: false,
            progressed: false,
            seen_start: false,
            players: Vec::new(),
            target_votes: Vec::new(),
            me: None,
            identity_state: "pending",
            winner_hint: None,
            winner_unmatched: false,
            hint_due: None,
            mvp_feed: false,
            ended: false,
            ended_at: 0,
            winner: None,
            need_winner: None,
            pending_result: None,
            record: None,
            reopened: false,
            ghost: false,
            decided: false,
            last_update_at: 0,
        }
    }

    /// Trace technique de la partie (compacte, sans nom de joueur) : ce que le jeu a envoyé et ce qu'on en a déduit.
    fn trace(&mut self, now: i64, text: impl Into<String>) {
        if self.trace.len() >= TRACE_MAX {
            self.trace_dropped += 1;
            return;
        }
        let secs = (js_round((now - self.t0) as f64 / 100.0) / 10.0).max(0.0);
        self.trace.push((secs, text.into()));
    }

    fn player(&self, key: &str) -> Option<&Player> {
        self.players.iter().find(|p| p.key == key)
    }

    fn me_player(&self) -> Option<&Player> {
        self.me.as_ref().and_then(|r| self.player(&r.key))
    }

    fn scores(&self) -> [i64; 2] {
        let mut s = [0, 0];
        for t in &self.teams {
            if t.num == 0 || t.num == 1 {
                s[t.num as usize] = t.score;
            }
        }
        [s[0].max(self.goal_count[0]), s[1].max(self.goal_count[1])]
    }

    fn leader(&self) -> Option<i64> {
        let [a, b] = self.scores();
        if a == b { None } else if a > b { Some(0) } else { Some(1) }
    }

    fn team_by_name(&self, name: &str) -> Option<i64> {
        let mut hits = self.teams.iter().filter(|t| t.name == name);
        match (hits.next(), hits.next()) {
            (Some(t), None) => Some(t.num),
            _ => None,
        }
    }

    fn category(&self) -> &'static str {
        playlists::describe(self.playlist_id, self.guid.is_some()).cat
    }

    fn snapshot(&self, now: i64) -> Snapshot {
        Snapshot {
            id: self.guid.clone().unwrap_or_else(|| self.local_id.clone()),
            online: self.guid.is_some(),
            started_at: self.created_at,
            ended_at: if self.ended_at != 0 { self.ended_at } else { now },
            playlist_id: self.playlist_id,
            arena: pretty_arena(&self.arena),
            overtime: self.overtime,
            ot_seconds: match (self.overtime, self.time) {
                (true, Some(t)) => js_round(t) as i64,
                _ => 0,
            },
            scores: self.scores(),
            winner: self.winner,
            abandon: false,
            reason: String::new(),
            me_key: self.me.as_ref().map(|r| r.key.clone()),
            via: self.me.as_ref().map(|r| r.via.clone()),
            mvp_feed: self.mvp_feed,
            players: self.players.iter().map(Player::snap).collect(),
        }
    }

    fn summary(&self) -> Summary {
        let scores = self.scores();
        let my_team = self.me_player().map(|p| p.team).unwrap_or(0);
        Summary {
            playlist: playlists::describe(self.playlist_id, self.guid.is_some()),
            score_for: score_of(&scores, my_team),
            score_against: score_of(&scores, 1 - my_team),
            time: self.time.map(Num),
            overtime: self.overtime,
        }
    }
}

/// Raison générale de ne pas compter (indépendante du résultat).
fn why_not(settings: &Value, m: &Match) -> Option<&'static str> {
    if settings.truthy_at("paused") {
        return Some("paused");
    }
    if !counts(settings, m.category()) {
        return Some("mode-off");
    }
    None
}

fn tracked(settings: &Value, m: &Match) -> bool {
    !settings.truthy_at("paused") && m.me.is_some() && counts(settings, m.category())
}

fn vote_target(m: &mut Match, target: &Value) {
    let empty = Map::new();
    let t = target.as_object().unwrap_or(&empty);
    let team = num_i(t.get("TeamNum"));
    let shortcut = t.get("Shortcut").filter(|v| !v.is_null());
    let name = t.get("Name").filter(|v| truthy(v));
    let mut hit: Option<&str> = None;
    for p in &m.players {
        if p.team != team {
            continue;
        }
        if let Some(sc) = shortcut
            && p.shortcut.as_ref().is_some_and(|ps| js_strict_eq(ps, sc))
        {
            hit = Some(&p.key);
            break;
        }
        if let Some(n) = name
            && n.as_str() == Some(p.name.as_str())
        {
            hit = Some(&p.key);
        }
    }
    if let Some(key) = hit.map(str::to_owned) {
        match m.target_votes.iter_mut().find(|v| v.0 == key) {
            Some(v) => v.1 += 1,
            None => m.target_votes.push((key, 1)),
        }
    }
}

#[derive(Default)]
struct DecideOpts {
    snap: Option<Snapshot>,
    how: String,
    result: Option<String>,
    not_fixable: bool,
    corrected: bool,
}

impl DecideOpts {
    fn snap(snap: Snapshot) -> DecideOpts {
        DecideOpts { snap: Some(snap), ..Default::default() }
    }
}

// ---------------------------------------------------------------- suivi

/// Ce qui ne dépend pas de la partie en cours (séparé pour emprunter la partie et le reste en même temps).
#[derive(Default)]
struct Core {
    live_due: Option<i64>,
    lost: bool,
    /// Échéance de clôture d'une partie dont la connexion a été perdue (et identifiant de cette partie).
    lost_due: Option<(i64, String)>,
    /// guid → partie déjà terminée quand elle a été close (dernières parties, la plus récente à la fin).
    closed: Vec<(String, bool)>,
    events: Vec<TrackerEvent>,
}

/// Suivi des parties.
#[derive(Default)]
pub struct Tracker {
    m: Option<Match>,
    core: Core,
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker::default()
    }

    /// Événements produits depuis le dernier appel.
    pub fn drain_events(&mut self) -> Vec<TrackerEvent> {
        std::mem::take(&mut self.core.events)
    }

    /// Prochaine échéance (ms) à laquelle appeler [`Tracker::tick`].
    pub fn next_deadline(&self) -> Option<i64> {
        [self.core.live_due, self.core.lost_due.as_ref().map(|x| x.0), self.m.as_ref().and_then(|m| m.hint_due)].into_iter().flatten().min()
    }

    /// L'état en direct est à renvoyer (réglages de comptage changés) : `_touch` de la v2.
    pub fn touch(&mut self, now: i64) {
        self.core.touch(now);
    }

    /// Une partie est en cours (pas encore terminée).
    pub fn in_match(&self) -> bool {
        self.m.as_ref().is_some_and(|m| !m.ended)
    }

    /// Fait avancer les minuteries arrivées à échéance.
    pub fn tick(&mut self, cx: &mut Ctx) {
        let now = cx.now;
        if let Some(m) = self.m.as_mut()
            && m.hint_due.is_some_and(|t| t <= now)
        {
            m.hint_due = None;
            if !m.ended
                && let Some(h) = m.winner_hint
            {
                self.core.finalize(cx, m, Some(h), "winner-flag");
            }
            self.core.touch(now);
        }
        if let Some((due, id)) = &self.core.lost_due
            && *due <= now
        {
            let id = id.clone();
            self.core.lost_due = None;
            if self.m.as_ref().is_some_and(|m| m.local_id == id && !m.ended) {
                self.core.log(tr!("s.interrupted"));
                if let Some(mut m) = self.m.take() {
                    self.core.close_match(cx, &mut m, "lost");
                }
                self.core.touch(now);
            }
        }
        if self.core.live_due.is_some_and(|t| t <= now) {
            self.core.live_due = None;
            self.core.emit(TrackerEvent::Live);
        }
    }

    /// Un événement de la Stats API.
    pub fn handle(&mut self, cx: &mut Ctx, event: &str, data: &Value) {
        self.core.lost_due = None;
        self.core.lost = false;
        let empty = Map::new();
        let d = data.as_object().unwrap_or(&empty);
        self.dispatch(cx, event, d);
        self.core.touch(cx.now);
    }

    fn dispatch(&mut self, cx: &mut Ctx, event: &str, d: &Map<String, Value>) {
        let now = cx.now;
        let guid_v = d.get("MatchGuid").filter(|v| truthy(v)).or_else(|| obj(d.get("Game")).and_then(|g| g.get("MatchGuid")).filter(|v| truthy(v)));
        let guid = guid_v.map(|v| js_string(Some(v)));
        let guid = guid.as_deref();
        match event {
            "MatchCreated" => {
                let m = self.ensure(cx, guid, true);
                m.seen_start = true;
                m.trace(now, "MatchCreated");
            }
            "MatchInitialized" => {
                let m = self.ensure(cx, guid, false);
                m.seen_start = true;
                m.trace(now, "MatchInitialized");
            }
            "CountdownBegin" | "RoundStarted" => {
                let m = self.ensure(cx, guid, false);
                if !m.progressed {
                    m.trace(now, event);
                }
                m.progressed = true;
                m.in_replay = false;
            }
            "UpdateState" => self.on_update(cx, d, guid),
            "ClockUpdatedSeconds" => {
                self.ensure(cx, guid, false);
                let (m, core) = self.parts();
                core.clock(cx, m, d.get("TimeSeconds"), d.get("bOvertime"));
            }
            "GoalScored" => self.on_goal(cx, d, guid),
            "GoalReplayStart" => self.ensure(cx, guid, false).in_replay = true,
            "GoalReplayEnd" => {
                if let Some(m) = self.m.as_mut() {
                    m.in_replay = false;
                }
            }
            "MatchEnded" => self.on_ended(cx, d, guid),
            "PodiumStart" => {
                if let Some(m) = self.m.as_mut() {
                    m.podium = true;
                    m.trace(now, "PodiumStart");
                    if !m.ended
                        && let Some(h) = m.winner_hint
                    {
                        self.core.finalize(cx, m, Some(h), "podium");
                    }
                }
            }
            "MatchDestroyed" => self.on_destroyed(cx, guid),
            "StatfeedEvent" => self.on_statfeed(cx, d, guid),
            _ => {}
        }
    }

    fn parts(&mut self) -> (&mut Match, &mut Core) {
        (self.m.as_mut().expect("partie créée par ensure"), &mut self.core)
    }

    // ---------------------------------------------------------------- cycle de vie
    fn ensure(&mut self, cx: &mut Ctx, guid: Option<&str>, created: bool) -> &mut Match {
        let now = cx.now;
        let replace = match self.m.as_mut() {
            None => false,
            Some(m) => {
                let mut replace = matches!((guid, m.guid.as_deref()), (Some(a), Some(b)) if a != b);
                if created && !replace {
                    // MatchCreated = nouvelle partie, sauf si c'est la même (même guid) ou une partie à peine créée
                    let same = guid.is_some() && m.guid.as_deref() == guid;
                    let just_created = !m.ended && !m.progressed && now - m.created_at < 5000;
                    replace = !same && !just_created;
                }
                if !replace && m.ended && guid.is_none() && m.guid.is_none() && created {
                    replace = true;
                }
                if !replace
                    && let (Some(g), None) = (guid, &m.guid)
                {
                    m.guid = Some(g.to_owned());
                }
                replace
            }
        };
        if replace && let Some(mut old) = self.m.take() {
            self.core.close_match(cx, &mut old, "replaced");
        }
        if self.m.is_none() {
            let m = self.core.open_match(cx, guid);
            self.m = Some(m);
        }
        self.m.as_mut().expect("partie créée juste avant")
    }

    // ---------------------------------------------------------------- événements
    fn on_update(&mut self, cx: &mut Ctx, d: &Map<String, Value>, guid: Option<&str>) {
        self.ensure(cx, guid, false);
        let now = cx.now;
        let (m, core) = self.parts();
        let empty = Map::new();
        let g = obj(d.get("Game")).unwrap_or(&empty);
        let first = m.last_update_at == 0;
        let score_before = m.scores();
        let pl_before = m.playlist_id;
        m.last_update_at = now;
        if is_truthy(g.get("Arena")) {
            m.arena = js_string(g.get("Arena"));
        }
        if let Some(teams) = g.get("Teams").and_then(Value::as_array).filter(|a| !a.is_empty()) {
            let mut list: Vec<Team> = teams
                .iter()
                .map(|t| {
                    let t = t.as_object().unwrap_or(&empty);
                    let n = num_i(t.get("TeamNum"));
                    Team {
                        num: n,
                        name: if is_truthy(t.get("Name")) { js_string(t.get("Name")) } else { tr!(if n == 0 { "team.blue" } else { "team.orange" }) },
                        score: num_i(t.get("Score")),
                        color: if is_truthy(t.get("ColorPrimary")) { format!("#{}", js_string(t.get("ColorPrimary")).replacen('#', "", 1)) } else { String::new() },
                    }
                })
                .collect();
            list.sort_by_key(|t| t.num);
            // le score officiel fait foi ; goalCount ne sert qu'à anticiper un but pas encore dans UpdateState
            for t in &list {
                if t.num == 0 || t.num == 1 {
                    m.goal_count[t.num as usize] = t.score;
                }
            }
            m.teams = list;
        }
        if let Some(Value::Bool(b)) = g.get("bReplay") {
            m.replay = *b;
        }
        core.clock(cx, m, g.get("TimeSeconds"), g.get("bOvertime"));

        if let Some(list) = d.get("Players").and_then(Value::as_array) {
            let mut seen: Vec<String> = Vec::with_capacity(list.len());
            for p in list {
                let p = p.as_object().unwrap_or(&empty);
                let key = player_key(p);
                seen.push(key.clone());
                let idx = match m.players.iter().position(|x| x.key == key) {
                    Some(i) => i,
                    None => {
                        m.players.push(Player::new(key));
                        m.players.len() - 1
                    }
                };
                let cur = &mut m.players[idx];
                if is_truthy(p.get("Name")) {
                    cur.name = js_string(p.get("Name"));
                } else if cur.name.is_empty() {
                    cur.name = "?".into();
                }
                if is_truthy(p.get("PrimaryId")) {
                    cur.id = js_string(p.get("PrimaryId"));
                }
                cur.team = num_i(p.get("TeamNum"));
                cur.shortcut = p.get("Shortcut").cloned();
                cur.score = num_i(p.get("Score"));
                cur.goals = num_i(p.get("Goals"));
                cur.shots = num_i(p.get("Shots"));
                cur.assists = num_i(p.get("Assists"));
                cur.saves = num_i(p.get("Saves"));
                cur.touches = num_i(p.get("Touches"));
                cur.demos = num_i(p.get("Demos"));
                cur.left = false;
            }
            for p in &mut m.players {
                if !seen.contains(&p.key) {
                    p.left = true;
                }
            }
        }

        if is_truthy(g.get("bHasTarget"))
            && let Some(target) = g.get("Target").filter(|t| truthy(t))
            && !m.replay
            && !m.in_replay
            && !m.ended
        {
            vote_target(m, target);
        }

        if first {
            let clock = m.time.map(|t| js_num_str(js_round(t))).unwrap_or_else(|| "?".into());
            let text = format!("first state: {} players, clock {clock}{}", m.players.len(), if m.overtime { " OT" } else { "" });
            m.trace(now, text);
        }
        let score_now = m.scores();
        if score_now != score_before {
            m.trace(now, format!("score {}-{}", score_now[0], score_now[1]));
        }

        if is_truthy(g.get("bHasWinner"))
            && let Some(wv) = g.get("Winner")
            && !wv.is_null()
            && wv.as_str() != Some("")
        {
            let w = wv.as_str().and_then(|s| m.team_by_name(s));
            match w {
                Some(w) if m.winner_hint != Some(w) => m.trace(now, format!("winner flag: team {w}")),
                None if !m.winner_unmatched => {
                    m.winner_unmatched = true;
                    m.trace(now, "winner flag: team name not matched");
                }
                _ => {}
            }
            if w.is_some() {
                m.winner_hint = w;
            }
        }

        if !m.ended {
            // Le jeu envoie PlaylistId dans UpdateState (versions récentes) ; sinon on se rabat sur Launch.log
            let api = g.get("PlaylistId");
            let api_pl = js_number(api);
            if api.is_some_and(|v| !v.is_null()) && api_pl.is_finite() && api_pl > 0.0 {
                m.playlist_id = Some(api_pl as i64);
                m.playlist_from_api = true;
            } else if !m.playlist_from_api
                && let Some(pl) = cx.playlist_for(m.created_at)
            {
                m.playlist_id = Some(pl);
            }
            if m.teams.iter().any(|t| t.score > 0) {
                m.progressed = true;
            }
            if m.playlist_id != pl_before || first {
                let id = m.playlist_id.map(|x| x.to_string()).unwrap_or_else(|| "unknown".into());
                let text = format!("mode {id} ({})", if m.playlist_from_api { "from the game" } else { "from the log" });
                m.trace(now, text);
            }
        }

        if m.me.is_none() {
            core.resolve_identity(cx, m);
        }

        if m.ended
            && let Some(reason) = m.need_winner.clone()
        {
            // MatchEnded sans vainqueur (score encore à égalité) : le but en or ou l'annonce arrive juste après
            if let Some(w) = m.winner_hint.or_else(|| m.leader()) {
                core.settle(cx, m, w, &reason);
            }
        }

        if m.ended && m.record.is_some() && now - m.ended_at < 8000 {
            core.refresh_record(cx, m);
        }

        if !m.ended && m.winner_hint.is_some() && m.hint_due.is_none() {
            m.hint_due = Some(now + HINT_WAIT_MS);
        }
    }

    fn on_goal(&mut self, cx: &mut Ctx, d: &Map<String, Value>, guid: Option<&str>) {
        self.ensure(cx, guid, false);
        let now = cx.now;
        let (m, core) = self.parts();
        m.progressed = true;
        if m.in_replay || m.replay || m.ended {
            return;
        }
        // Le jeu renvoie un faux GoalScored (buteur vide, vitesse 0) à la fin de chaque replay de but
        let Some(scorer) = obj(d.get("Scorer")).filter(|s| is_truthy(s.get("Name"))) else { return };
        let team = num(scorer.get("TeamNum"));
        if team != 0.0 && team != 1.0 {
            return;
        }
        let team = team as i64;
        m.goal_count[team as usize] += 1;
        let text = format!("goal: team {team}{}", if m.overtime { " (overtime)" } else { "" });
        m.trace(now, text);
        let scorer_name = js_string(scorer.get("Name"));
        let me = m.me_player();
        let goal = GoalEvent {
            team,
            assister: obj(d.get("Assister")).and_then(|a| a.get("Name")).filter(|v| !v.is_null()).map(|v| js_string(Some(v))),
            mine: me.is_some_and(|p| p.team == team),
            by_me: me.is_some_and(|p| scorer_name == p.name && team == p.team),
            scorer: scorer_name,
            overtime: m.overtime,
            speed: d.get("GoalSpeed").and_then(Value::as_f64).map(Num),
            tracked: tracked(cx.settings(), m),
        };
        core.emit(TrackerEvent::Goal(goal));
        if m.overtime && !m.ended {
            m.winner_hint = Some(team); // but en or = fin du match
        }
    }

    fn on_ended(&mut self, cx: &mut Ctx, d: &Map<String, Value>, guid: Option<&str>) {
        self.ensure(cx, guid, false);
        let now = cx.now;
        let (m, core) = self.parts();
        let w = match d.get("WinnerTeamNum") {
            Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Some(0),
            Some(Value::Number(n)) if n.as_f64() == Some(1.0) => Some(1),
            Some(Value::String(s)) if s == "0" => Some(0),
            Some(Value::String(s)) if s == "1" => Some(1),
            _ => None,
        };
        if !m.ended {
            let text = match w {
                Some(w) => format!("MatchEnded: winner team {w}"),
                None => "MatchEnded: no winner given".into(),
            };
            m.trace(now, text);
        }
        let w = w.or(m.winner_hint).or_else(|| m.leader());
        core.finalize(cx, m, w, "ended");
    }

    fn on_destroyed(&mut self, cx: &mut Ctx, guid: Option<&str>) {
        let Some(m) = self.m.as_ref() else { return };
        if let (Some(g), Some(mg)) = (guid, m.guid.as_deref())
            && g != mg
        {
            return;
        }
        if let Some(mut m) = self.m.take() {
            m.trace(cx.now, "MatchDestroyed");
            self.core.close_match(cx, &mut m, "left");
        }
    }

    fn on_statfeed(&mut self, cx: &mut Ctx, d: &Map<String, Value>, guid: Option<&str>) {
        self.ensure(cx, guid, false);
        let (m, core) = self.parts();
        let name = if is_truthy(d.get("EventName")) { js_string(d.get("EventName")) } else { String::new() };
        if m.me.is_none() || !is_truthy(d.get("MainTarget")) {
            return;
        }
        let empty = Map::new();
        let target = obj(d.get("MainTarget")).unwrap_or(&empty);
        let hit = m.me_player().is_some_and(|me| {
            target.get("Name").and_then(Value::as_str) == Some(me.name.as_str()) && num_i(target.get("TeamNum")) == me.team && name.to_ascii_lowercase().contains("mvp")
        });
        if hit {
            m.mvp_feed = true;
            if m.record.is_some() {
                core.refresh_record(cx, m);
            }
        }
    }

    /// Connexion à la Stats API perdue (jeu fermé/crash) : on attend une éventuelle reconnexion.
    pub fn on_disconnected(&mut self, cx: &mut Ctx) {
        let Some(m) = self.m.as_mut() else { return };
        if m.ended {
            return;
        }
        self.core.lost = true;
        m.trace(cx.now, "connection to the game lost");
        self.core.lost_due = Some((cx.now + LOST_WAIT_MS, m.local_id.clone()));
    }

    /// Fermeture de l'app. Si le jeu a disparu en pleine partie, on la clôt maintenant (sinon elle serait
    /// oubliée) ; si le jeu tourne encore, on ne touche à rien : la partie reprendra au prochain lancement.
    pub fn shutdown(&mut self, cx: &mut Ctx) {
        self.core.lost_due = None;
        self.core.live_due = None;
        if self.core.lost
            && self.m.as_ref().is_some_and(|m| !m.ended)
            && let Some(mut m) = self.m.take()
        {
            self.core.close_match(cx, &mut m, "lost");
        }
        self.core.lost = false;
    }

    /// Choix manuel depuis le tableau de bord (« c'est moi »).
    pub fn set_identity(&mut self, cx: &mut Ctx, key: &str) -> bool {
        let Some(m) = self.m.as_mut() else { return false };
        let ok = self.core.set_me(cx, m, key, "manual");
        self.core.touch(cx.now);
        ok
    }

    // ---------------------------------------------------------------- état pour l'interface
    pub fn live(&self, store: &Store) -> LiveState {
        let Some(m) = &self.m else { return LiveState { in_match: false, ended: false, detail: None } };
        let s = store.settings();
        let pl = playlists::describe(m.playlist_id, m.guid.is_some());
        let counted = counts(s, pl.cat) && !s.truthy_at("paused");
        let scores = m.scores();
        let me = m.me_player();
        let mut players: Vec<LivePlayer> = m
            .players
            .iter()
            .filter(|p| !p.left)
            .map(|p| LivePlayer {
                key: p.key.clone(),
                name: p.name.clone(),
                team: p.team,
                score: p.score,
                goals: p.goals,
                assists: p.assists,
                saves: p.saves,
                shots: p.shots,
                is_me: m.me.as_ref().is_some_and(|r| r.key == p.key),
            })
            .collect();
        players.sort_by(|a, b| a.team.cmp(&b.team).then(b.score.cmp(&a.score)));
        LiveState {
            in_match: !m.ended,
            ended: m.ended,
            detail: Some(LiveMatch {
                online: m.guid.is_some(),
                playlist: pl,
                counted,
                why_not: why_not(s, m),
                rejoined: m.reopened,
                arena: pretty_arena(&m.arena),
                teams: m.teams.iter().map(|t| Team { score: score_of(&scores, t.num).unwrap_or(t.score), ..t.clone() }).collect(),
                time: m.time.map(Num),
                overtime: m.overtime,
                my_team: me.map(|p| p.team),
                me: me.zip(m.me.as_ref()).map(|(p, r)| LiveMe { key: p.key.clone(), name: p.name.clone(), team: p.team, via: r.via.clone() }),
                identity_state: if m.me.is_some() { "ok" } else { m.identity_state },
                needs_identity: m.me.is_none() && m.identity_state == "unknown" && !m.players.is_empty() && (!m.ended || m.pending_result.is_some()),
                players,
                result: m.record.as_ref().map(|r| LiveResult {
                    result: r.result.clone(),
                    score_for: r.score_for,
                    score_against: r.score_against,
                    overtime: r.overtime,
                    abandon: r.abandon,
                }),
            }),
        }
    }

    #[cfg(test)]
    fn winner_hint(&self) -> Option<i64> {
        self.m.as_ref().and_then(|m| m.winner_hint)
    }
}

impl Core {
    fn emit(&mut self, e: TrackerEvent) {
        self.events.push(e);
    }

    fn log(&mut self, text: String) {
        self.emit(TrackerEvent::Log(text));
    }

    fn touch(&mut self, now: i64) {
        if self.live_due.is_none() {
            self.live_due = Some(now + LIVE_DEBOUNCE_MS);
        }
    }

    fn open_match(&mut self, cx: &mut Ctx, guid: Option<&str>) -> Match {
        let now = cx.now;
        let mut m = Match::new(guid, now, cx.playlist_for(now));
        if let Some(g) = guid {
            let settled = self.closed.iter().find(|(k, _)| k == g).map(|x| x.1);
            match cx.store.get_match(g) {
                // partie quittée (ou connexion perdue) puis rejointe : le vrai résultat remplacera l'abandon
                Some(r) if r.abandon() => m.reopened = true,
                // partie déjà enregistrée (ex. l'app a redémarré pendant le podium)
                Some(r) => {
                    m.ended = true;
                    m.ended_at = now;
                    m.record = Some(r.clone());
                }
                // événements tardifs d'une partie déjà terminée (et non comptée) : rien à refaire
                None if settled == Some(true) => {
                    m.ended = true;
                    m.ended_at = now;
                    m.ghost = true;
                }
                None => {}
            }
        }
        let note = if m.reopened {
            " (rejoined: recorded as a leave)"
        } else if m.record.is_some() {
            " (already recorded)"
        } else if m.ghost {
            " (late events of a finished match)"
        } else {
            ""
        };
        m.trace(now, format!("match {}{note}", if guid.is_some() { "online" } else { "offline" }));
        if !m.ghost {
            self.log(tr!(if guid.is_some() { "s.newMatch" } else { "s.newMatchOff" }));
        }
        m
    }

    fn close_match(&mut self, cx: &mut Ctx, m: &mut Match, why: &str) {
        let settled = m.ended;
        if m.ended {
            self.close_ended(cx, m);
        } else {
            self.finalize_unfinished(cx, m, why);
        }
        m.hint_due = None;
        if let Some(g) = &m.guid {
            self.closed.retain(|(k, _)| k != g);
            self.closed.push((g.clone(), settled));
            if self.closed.len() > CLOSED_MAX {
                self.closed.remove(0);
            }
        }
    }

    /// Partie terminée mais jamais enregistrée (vainqueur ou joueur inconnu) : on note pourquoi.
    fn close_ended(&mut self, cx: &mut Ctx, m: &mut Match) {
        if m.record.is_some() || m.ghost || m.decided {
            return;
        }
        if let Some(reason) = m.need_winner.clone() {
            let code = why_not(cx.settings(), m).unwrap_or("no-winner");
            let mut snap = m.snapshot(cx.now);
            snap.reason = reason;
            self.decide(cx, m, "skipped", code, DecideOpts::snap(snap));
        } else if let Some(pr) = m.pending_result.clone() {
            let code = why_not(cx.settings(), m).unwrap_or(if m.identity_state == "spectator" { "spectator" } else { "identity" });
            let mut snap = m.snapshot(cx.now);
            snap.winner = Some(pr.winner);
            snap.reason = pr.reason;
            self.decide(cx, m, "skipped", code, DecideOpts::snap(snap));
        }
    }

    fn clock(&mut self, cx: &mut Ctx, m: &mut Match, t: Option<&Value>, ot: Option<&Value>) {
        let tn = t.and_then(Value::as_f64).filter(|x| x.is_finite());
        if let Some(tv) = tn {
            match m.first_time {
                None => {
                    m.first_time = Some(tv);
                    // connexion en cours de partie : on estime le début grâce au chrono (5:00 au coup d'envoi)
                    if !m.seen_start && !is_truthy(ot) && tv < 300.0 {
                        m.created_at -= js_round((300.0 - tv) * 1000.0) as i64;
                    }
                }
                Some(f) if tv != f => m.progressed = true,
                Some(_) => {}
            }
            m.time = Some(tv);
        }
        if ot == Some(&Value::Bool(true)) && !m.overtime && !m.ended {
            m.overtime = true;
            m.progressed = true;
            m.ot_started_at = cx.now;
            m.trace(cx.now, "overtime");
            // pas d'alerte si on se connecte en plein overtime
            let seen_start = !t.is_some_and(Value::is_number) || tn.is_some_and(|x| x <= 5.0);
            if seen_start {
                if m.me.is_some() {
                    self.emit_overtime(cx, m);
                } else {
                    m.ot_alert_pending = true;
                }
            }
        }
    }

    fn emit_overtime(&mut self, cx: &Ctx, m: &mut Match) {
        m.ot_alert_pending = false;
        if !tracked(cx.settings(), m) {
            return;
        }
        self.emit(TrackerEvent::Overtime(m.summary()));
    }

    // ---------------------------------------------------------------- identité
    fn resolve_identity(&mut self, cx: &mut Ctx, m: &mut Match) {
        let present: Vec<&Player> = m.players.iter().filter(|p| !p.left).collect();
        if present.is_empty() {
            return;
        }
        let acct = cx.account().filter(|a| !a.id.is_empty()).cloned();
        let ident = cx.settings().at("identity");
        let list = |k: &str| -> Vec<String> {
            ident.get(k).and_then(Value::as_array).map(|a| a.iter().filter(|v| truthy(v)).map(|v| js_string(Some(v))).collect()).unwrap_or_default()
        };
        let known = list("knownIds");
        let names: Vec<String> = list("names").iter().map(|n| norm(n)).filter(|n| !n.is_empty()).collect();
        let use_camera = ident.truthy_at("useCameraTarget");
        let mut found: Option<String> = None;
        let mut via = "";
        if let Some(a) = &acct {
            found = present.iter().find(|p| same_id(&p.id, &a.id)).map(|p| p.key.clone());
            if found.is_none() && !a.name.is_empty() {
                let n = norm(&a.name);
                found = present.iter().find(|p| norm(&p.name) == n).map(|p| p.key.clone());
            }
            if found.is_some() {
                via = "account";
            }
        }
        if found.is_none() && !known.is_empty() {
            found = present.iter().find(|p| known.iter().any(|k| same_id(&p.id, k))).map(|p| p.key.clone());
            if found.is_some() {
                via = "known";
            }
        }
        if found.is_none() && !names.is_empty() {
            found = present.iter().find(|p| names.contains(&norm(&p.name))).map(|p| p.key.clone());
            if found.is_some() {
                via = "name";
            }
        }
        if found.is_none() && use_camera && !m.target_votes.is_empty() {
            // en jeu, la caméra suit toujours la voiture du joueur local
            let mut votes = m.target_votes.clone();
            votes.sort_by_key(|v| std::cmp::Reverse(v.1));
            let total: u32 = votes.iter().map(|v| v.1).sum();
            let (key, n) = &votes[0];
            if *n >= 4 && f64::from(*n) / f64::from(total) >= 0.9 && m.player(key).is_some() {
                found = Some(key.clone());
                via = "camera";
            }
        }
        match found {
            Some(key) => {
                self.set_me(cx, m, &key, via);
            }
            None => m.identity_state = if acct.is_some() { "spectator" } else { "unknown" },
        }
    }

    fn set_me(&mut self, cx: &mut Ctx, m: &mut Match, key: &str, via: &str) -> bool {
        let Some(p) = m.player(key) else { return false };
        let (name, id, team) = (p.name.clone(), p.id.clone(), p.team);
        let changed = m.me.as_ref().is_none_or(|r| r.key != key);
        m.me = Some(MeRef { key: key.into(), via: via.into() });
        m.identity_state = "ok";
        m.trace(cx.now, format!("me: found by {via} (team {team})"));
        if via != "camera" && via != "known" {
            cx.store.learn_id(&id);
        }
        if changed {
            self.emit(TrackerEvent::Identity(IdentityEvent { name, id, via: via.into() }));
        }
        if m.ot_alert_pending && m.overtime && cx.now - m.ot_started_at < 15_000 {
            self.emit_overtime(cx, m);
        }
        if let Some(pr) = m.pending_result.take() {
            self.record(cx, m, pr.winner, &pr.reason, false);
        }
        true
    }

    // ---------------------------------------------------------------- résultat
    fn finalize(&mut self, cx: &mut Ctx, m: &mut Match, winner: Option<i64>, reason: &str) {
        if m.ended {
            return;
        }
        m.ended = true;
        m.ended_at = cx.now;
        m.hint_due = None;
        match winner {
            Some(w @ (0 | 1)) => self.settle(cx, m, w, reason),
            _ => {
                m.need_winner = Some(reason.into());
                self.log(tr!("s.noWinner"));
            }
        }
    }

    fn settle(&mut self, cx: &mut Ctx, m: &mut Match, winner: i64, reason: &str) {
        m.need_winner = None;
        m.winner = Some(winner);
        if m.me.is_none() {
            m.pending_result = Some(PendingResult { winner, reason: reason.into() });
            self.log(tr!("s.waitId"));
            return;
        }
        self.record(cx, m, winner, reason, false);
    }

    /// Partie quittée / interrompue sans MatchEnded.
    fn finalize_unfinished(&mut self, cx: &mut Ctx, m: &mut Match, why: &str) {
        if m.ended {
            return;
        }
        let mut w = m.winner_hint;
        if w.is_none()
            && let Some(leader) = m.leader()
            && (m.overtime || m.podium || m.time.is_some_and(|t| t <= 0.0))
        {
            w = Some(leader);
        }
        if w.is_some() {
            return self.finalize(cx, m, w, &format!("{why}-inferred"));
        }
        m.ended = true;
        m.ended_at = cx.now;
        if !m.progressed {
            // quittée avant le coup d'envoi : rien à compter (on ne le note que pour une vraie partie en ligne)
            if m.guid.is_some() && !m.players.is_empty() && !m.reopened {
                self.decide(cx, m, "skipped", "not-started", DecideOpts { not_fixable: true, ..Default::default() });
            }
            return;
        }
        let abandoned = |m: &Match, now: i64| {
            let mut snap = m.snapshot(now);
            snap.abandon = true;
            snap.reason = why.into();
            snap
        };
        let Some(team) = m.me_player().map(|p| p.team) else {
            if m.players.is_empty() || m.reopened {
                return;
            }
            let code = why_not(cx.settings(), m).unwrap_or(if m.identity_state == "spectator" { "spectator" } else { "identity" });
            let snap = abandoned(m, cx.now);
            self.decide(cx, m, "skipped", code, DecideOpts::snap(snap));
            return;
        };
        let policy = cx.settings().str_at("abandonAsLoss");
        if !(policy == "always" || (policy == "ranked" && m.category() == "ranked")) {
            if m.reopened {
                return;
            }
            self.log(tr!("s.leftEarly"));
            let code = why_not(cx.settings(), m).unwrap_or("left");
            let snap = abandoned(m, cx.now);
            self.decide(cx, m, "skipped", code, DecideOpts::snap(snap));
            return;
        }
        self.record(cx, m, 1 - team, why, true);
    }

    /// Une décision par partie vue : comptée ou non, et pourquoi. Une partie non comptée garde sa photo
    /// (`draft`) pour pouvoir être comptée après coup ; `needs` dit ce qu'il manque (joueur, résultat).
    fn decide(&mut self, cx: &Ctx, m: &mut Match, outcome: &str, code: &str, o: DecideOpts) {
        m.decided = true;
        let snap = o.snap.unwrap_or_else(|| m.snapshot(cx.now));
        let pl = playlists::describe(snap.playlist_id, snap.online);
        if pl.cat == "training" {
            return; // l'entraînement ne remplit pas le journal
        }
        let me = snap.me_key.as_ref().and_then(|k| snap.players.iter().find(|p| &p.key == k));
        let account_real = cx.account().is_some_and(|a| is_real_id(&a.id));
        let label = if outcome == "counted" {
            format!(
                "counted {}{}{}",
                o.result.as_deref().unwrap_or("null"),
                if snap.abandon { " (left)" } else { "" },
                if o.corrected { " (replaces the leave)" } else { "" }
            )
        } else {
            format!("not counted ({code})")
        };
        m.trace(cx.now, format!("decision: {label}"));
        let mut trace: Vec<(Num, String)> = m.trace.iter().map(|(t, s)| (Num(*t), s.clone())).collect();
        if m.trace_dropped > 0 {
            let last = trace.last().map(|x| x.0).unwrap_or(Num(0.0));
            trace.push((last, format!("… {} more lines", m.trace_dropped)));
        }
        let mut d = Decision {
            id: snap.id.clone(),
            at: snap.ended_at,
            started_at: snap.started_at,
            outcome: outcome.into(),
            code: code.into(),
            how: if o.how.is_empty() { snap.reason.clone() } else { o.how },
            result: o.result,
            abandon: snap.abandon,
            corrected: o.corrected,
            playlist_id: snap.playlist_id,
            online: snap.online,
            category: pl.cat.into(),
            score: snap.scores,
            overtime: snap.overtime,
            winner: snap.winner.filter(|w| matches!(w, 0 | 1)),
            my_team: me.map(|p| p.team),
            me: me.map(|p| p.name.clone()),
            via: snap.via.clone(),
            account_absent: me.is_some() && snap.via.as_deref() == Some("camera") && account_real,
            needs: Vec::new(),
            players: Vec::new(),
            draft: None,
            trace,
        };
        if outcome == "skipped" && !o.not_fixable {
            d.players = snap.players.iter().map(|p| DecisionPlayer { key: p.key.clone(), name: p.name.clone(), team: p.team, score: p.score }).collect();
            if me.is_none() {
                d.needs.push("player");
            }
            if d.winner.is_none() && !snap.abandon {
                d.needs.push("result");
            }
            d.draft = Some(snap.clone());
        }
        self.emit(TrackerEvent::Decision(Box::new(d)));
    }

    fn record(&mut self, cx: &mut Ctx, m: &mut Match, winner: i64, reason: &str, abandon: bool) {
        let mut snap = m.snapshot(cx.now);
        snap.winner = Some(winner);
        snap.reason = reason.into();
        snap.abandon = abandon;
        let has_prev = cx.store.has_match(&snap.id);
        if has_prev && !m.reopened {
            return; // déjà enregistrée
        }
        if let Some(why) = why_not(cx.settings(), m) {
            let text = if why == "paused" { tr!("s.pausedMatch") } else { tr!("s.ignored", pl = playlists::describe(m.playlist_id, m.guid.is_some()).name) };
            self.log(text);
            if !has_prev {
                self.decide(cx, m, "skipped", why, DecideOpts::snap(snap));
            }
            return;
        }
        let Some(record) = build_record(&snap, &Choice::default()) else { return };
        if has_prev {
            return self.correct(cx, m, record);
        }
        if cx.store.auto_reset_if_idle(cx.now) {
            self.emit(TrackerEvent::Session);
        }
        let stored = cx.store.add_match(record).clone();
        m.record = Some(stored.clone());
        let result = stored.result.clone();
        self.emit(TrackerEvent::Result(Box::new(stored)));
        self.decide(cx, m, "counted", "counted", DecideOpts { snap: Some(snap), result: Some(result), ..Default::default() });
    }

    /// Retour dans une partie déjà notée comme abandon : le vrai résultat remplace l'abandon (même partie, même session).
    fn correct(&mut self, cx: &mut Ctx, m: &mut Match, record: MatchRecord) {
        let Some(prev) = cx.store.get_match_mut(&record.id) else { return };
        if record.abandon() {
            m.record = Some(prev.clone()); // quittée à nouveau : l'abandon déjà noté reste tel quel
            return;
        }
        let before = Before { result: prev.result.clone(), abandon: prev.abandon(), score_for: prev.score_for, score_against: prev.score_against };
        // (l'estimation de MMR de l'abandon part avec : elle est refaite)
        let started_at = match (prev.started_at, record.started_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => b.or(a),
        };
        let how = record.reason.clone().unwrap_or_default();
        let mut next = record;
        next.session_id = prev.session_id.clone();
        next.started_at = started_at;
        next.extra.insert("rejoined".into(), Value::Bool(true));
        let start = next.started_at.unwrap_or(next.ended_at);
        next.duration_sec = Some((js_round((next.ended_at - start) as f64 / 1000.0) as i64).max(0));
        *prev = next.clone();
        m.record = Some(next.clone());
        m.reopened = false;
        cx.store.save();
        let result = next.result.clone();
        self.emit(TrackerEvent::Corrected(Box::new(next), before));
        self.decide(cx, m, "counted", "counted", DecideOpts { how, result: Some(result), corrected: true, ..Default::default() });
    }

    /// Les stats de fin de partie arrivent parfois juste après MatchEnded : on met à jour l'enregistrement.
    fn refresh_record(&mut self, cx: &mut Ctx, m: &mut Match) {
        let Some(id) = m.record.as_ref().map(|r| r.id.clone()) else { return };
        if m.me.is_none() || !cx.store.has_match(&id) {
            return;
        }
        let scores = m.scores();
        let snap = m.snapshot(cx.now);
        let Some(r) = cx.store.get_match_mut(&id) else { return };
        let sig = |r: &MatchRecord| serde_json::to_string(&(&r.me, r.mvp, r.score_for, r.score_against)).unwrap_or_default();
        let before = sig(r);
        if !r.abandon() {
            r.score_for = r.my_team.and_then(|t| score_of(&scores, t));
            r.score_against = r.my_team.and_then(|t| score_of(&scores, 1 - t));
        }
        if let Some(me) = snap.me_key.as_ref().and_then(|k| snap.players.iter().find(|p| &p.key == k)) {
            fill_players(r, &snap, me);
        }
        let changed = sig(r) != before;
        let updated = r.clone();
        m.record = Some(updated.clone());
        if changed {
            cx.store.save();
            self.emit(TrackerEvent::RecordUpdated(Box::new(updated)));
        }
    }
}

#[cfg(test)]
mod tests;
