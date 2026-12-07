//! Mode caster (spectateur) : état complet de la partie observée, pour l'overlay des casteurs
//! (port de `core/caster.js`). Indépendant du suivi V/D : tous les joueurs, boost, stats, joueur suivi,
//! buts et statfeed.
//!
//! Comme le suivi des parties, le flux est synchrone : l'heure est passée à chaque appel, la minuterie
//! du tableau final devient une échéance ([`CasterFeed::next_deadline`] / [`CasterFeed::tick`]).

use std::cmp::Ordering;

use serde::Serialize;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::tr;
use crate::util::{Num, js_num_str, js_round, truthy};

/// Durée du tableau final après la fermeture de la partie.
const POSTGAME_MS: i64 = 25_000;
/// Événements du statfeed déjà montrés ailleurs (bannière de but, tableau final) ou trop fréquents.
const QUIET_FEED: &[&str] = &["Goal", "Assist", "Shot", "Win", "MVP", "Clear", "Center", "PoolShot", "LowFive", "HighFive"];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CasterTeam {
    pub num: i64,
    pub name: String,
    pub score: i64,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CasterPlayer {
    pub key: String,
    pub name: String,
    pub team: i64,
    pub boost: i64,
    pub speed: i64,
    pub supersonic: bool,
    pub boosting: bool,
    pub demolished: bool,
    pub score: i64,
    pub goals: i64,
    pub shots: i64,
    pub assists: i64,
    pub saves: i64,
    pub touches: i64,
    pub demos: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ball {
    pub speed: Num,
    pub team: Option<i64>,
}

/// État de la partie observée (même forme JSON que la v2, envoyée à l'overlay caster).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CasterState {
    pub active: bool,
    pub guid: Option<String>,
    pub arena: String,
    pub playlist_id: Option<i64>,
    pub time: Num,
    pub overtime: bool,
    pub replay: bool,
    pub ended: bool,
    pub winner: Option<i64>,
    pub mvp: Option<String>,
    pub teams: [CasterTeam; 2],
    pub players: Vec<CasterPlayer>,
    pub target: Option<String>,
    pub ball: Ball,
    pub updated_at: i64,
}

impl CasterState {
    fn new(guid: Option<String>) -> CasterState {
        let team = |num| CasterTeam { num, name: String::new(), score: 0, color: String::new() };
        CasterState {
            active: false,
            guid,
            arena: String::new(),
            playlist_id: None,
            time: Num(300.0),
            overtime: false,
            replay: false,
            ended: false,
            winner: None,
            mvp: None,
            teams: [team(0), team(1)],
            players: Vec::new(),
            target: None,
            ball: Ball { speed: Num(0.0), team: None },
            updated_at: 0,
        }
    }
}

/// Événement ponctuel pour l'overlay (`casterEvent`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum CasterEvent {
    Goal {
        team: i64,
        scorer: String,
        assister: Option<String>,
        speed: i64,
        time: Num,
    },
    Feed {
        event: String,
        label: String,
        team: i64,
        main: String,
        secondary: Option<String>,
        secondary_team: Option<i64>,
        /// Déduit des compteurs (le jeu n'a pas envoyé de statfeed).
        #[serde(skip_serializing_if = "Option::is_none")]
        derived: Option<bool>,
    },
}

/// Fin de partie avec un vainqueur (sert à compter la série).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ended {
    pub winner: i64,
    pub guid: Option<String>,
    pub teams: [CasterTeam; 2],
}

/// Ce que le flux annonce.
#[derive(Clone, Debug, PartialEq)]
pub enum CasterOut {
    /// L'état a changé : relire [`CasterFeed::state`].
    Update,
    Event(CasterEvent),
    Ended(Ended),
}

#[derive(Clone, Debug)]
struct Counters {
    key: String,
    demos: f64,
    saves: f64,
    dead: bool,
    attacker: Option<String>,
    name: String,
    team: i64,
}

/// Flux du mode caster.
pub struct CasterFeed {
    guid: Option<String>,
    m: CasterState,
    /// Génération de l'état (remplace la comparaison d'objets de la v2 pour la minuterie du tableau final).
    generation: u64,
    hide_due: Option<(i64, u64)>,
    counted: bool,
    /// Compteurs de chaque joueur à la mise à jour précédente.
    prev: Option<Vec<Counters>>,
    /// Le jeu envoie-t-il lui-même le statfeed dans cette partie ?
    feed_seen: bool,
    out: Vec<CasterOut>,
}

impl Default for CasterFeed {
    fn default() -> Self {
        CasterFeed::new()
    }
}

// ---------------------------------------------------------------- aides façon JavaScript

fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => js_num_str(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => serde_json::to_string(v.unwrap_or(&Value::Null)).unwrap_or_default(),
    }
}

/// `Number(v)` fini, sinon la valeur par défaut.
fn num_or(v: Option<&Value>, d: f64) -> f64 {
    let n = match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { 0.0 } else { t.parse().unwrap_or(f64::NAN) }
        }
        Some(_) => f64::NAN,
    };
    if n.is_finite() { n } else { d }
}

fn num(v: Option<&Value>) -> f64 {
    num_or(v, 0.0)
}

fn is_truthy(v: Option<&Value>) -> bool {
    v.is_some_and(truthy)
}

fn obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}

fn color(c: Option<&Value>) -> String {
    if !is_truthy(c) {
        return String::new();
    }
    let s = js_string(c).replacen('#', "", 1);
    format!("#{}", s.chars().take(6).collect::<String>())
}

/// Clé d'un joueur : `équipe:nom`.
fn pkey(p: &Map<String, Value>) -> String {
    let name = if is_truthy(p.get("Name")) { js_string(p.get("Name")) } else { String::new() };
    format!("{}:{name}", js_num_str(num_or(p.get("TeamNum"), 9.0)))
}

/// Comparaison de noms proche de `localeCompare` : lettres d'abord sans accent ni casse, puis accents, puis casse.
fn locale_cmp(a: &str, b: &str) -> Ordering {
    let base = |s: &str| s.nfd().filter(|c| !is_combining_mark(*c)).collect::<String>().to_lowercase();
    base(a).cmp(&base(b)).then_with(|| a.to_lowercase().cmp(&b.to_lowercase())).then_with(|| b.cmp(a))
}

impl CasterFeed {
    pub fn new() -> CasterFeed {
        CasterFeed { guid: None, m: CasterState::new(None), generation: 0, hide_due: None, counted: false, prev: None, feed_seen: false, out: Vec::new() }
    }

    /// État courant de la partie observée.
    pub fn state(&self) -> &CasterState {
        &self.m
    }

    /// Événements produits depuis le dernier appel.
    pub fn drain_events(&mut self) -> Vec<CasterOut> {
        std::mem::take(&mut self.out)
    }

    /// Échéance (ms) du masquage du tableau final, s'il y en a une.
    pub fn next_deadline(&self) -> Option<i64> {
        self.hide_due.map(|x| x.0)
    }

    pub fn tick(&mut self, now: i64) {
        if let Some((due, generation)) = self.hide_due
            && due <= now
        {
            self.hide_due = None;
            if generation == self.generation {
                self.m.active = false;
                self.changed();
            }
        }
    }

    fn changed(&mut self) {
        self.out.push(CasterOut::Update);
    }

    fn emit(&mut self, e: CasterEvent) {
        self.out.push(CasterOut::Event(e));
    }

    pub fn reset(&mut self, guid: Option<String>) {
        self.hide_due = None;
        self.guid = guid.clone();
        self.m = CasterState::new(guid);
        self.generation += 1;
        self.counted = false;
        self.prev = None;
        self.feed_seen = false;
    }

    /// Un événement de la Stats API.
    pub fn handle(&mut self, now: i64, event: &str, data: &Value) {
        let empty = Map::new();
        let d = data.as_object().unwrap_or(&empty);
        let guid = d.get("MatchGuid").filter(|v| truthy(v)).or_else(|| obj(d.get("Game")).and_then(|g| g.get("MatchGuid")).filter(|v| truthy(v))).map(|v| js_string(Some(v)));
        match event {
            "MatchCreated" | "MatchInitialized" => {
                if guid != self.guid || self.m.ended {
                    self.reset(guid);
                }
                self.m.active = true;
                self.changed();
            }
            "UpdateState" => {
                if guid.is_some() && self.guid.is_some() && guid != self.guid && !self.m.active {
                    self.reset(guid);
                }
                self.update(now, d);
            }
            "ClockUpdatedSeconds" => {
                self.m.time = Num(num_or(d.get("TimeSeconds"), self.m.time.0));
                self.m.overtime = is_truthy(d.get("bOvertime"));
                self.changed();
            }
            "GoalReplayStart" => {
                self.m.replay = true;
                self.changed();
            }
            "GoalReplayEnd" | "CountdownBegin" | "RoundStarted" => {
                self.m.replay = false;
                self.changed();
            }
            "GoalScored" => self.goal(d),
            "StatfeedEvent" => self.feed(d),
            "MatchEnded" => {
                self.m.ended = true;
                if d.get("WinnerTeamNum").is_some_and(|v| !v.is_null()) {
                    self.m.winner = Some(num(d.get("WinnerTeamNum")) as i64);
                }
                self.changed();
                if !self.counted
                    && let Some(w @ (0 | 1)) = self.m.winner
                {
                    self.counted = true;
                    let ended = Ended { winner: w, guid: self.guid.clone(), teams: self.m.teams.clone() };
                    self.out.push(CasterOut::Ended(ended));
                }
            }
            "PodiumStart" => {
                self.m.ended = true;
                self.changed();
            }
            "MatchDestroyed" => {
                // partie terminée : on laisse le tableau final à l'écran un moment avant de tout masquer
                self.hide_due = None;
                if self.m.ended {
                    self.hide_due = Some((now + POSTGAME_MS, self.generation));
                } else {
                    self.m.active = false;
                    self.changed();
                }
            }
            _ => {}
        }
    }

    /// Le jeu est fermé / la connexion est perdue.
    pub fn on_disconnected(&mut self) {
        self.m.active = false;
        self.changed();
    }

    fn update(&mut self, now: i64, d: &Map<String, Value>) {
        let empty = Map::new();
        let g = obj(d.get("Game")).unwrap_or(&empty);
        self.m.active = true;
        self.m.updated_at = now;
        if is_truthy(g.get("Arena")) {
            self.m.arena = js_string(g.get("Arena"));
        }
        if g.get("PlaylistId").is_some_and(|v| !v.is_null()) {
            let n = num_or(g.get("PlaylistId"), f64::NAN);
            self.m.playlist_id = n.is_finite().then_some(n as i64);
        }
        if let Some(teams) = g.get("Teams").and_then(Value::as_array) {
            for t in teams {
                let t = t.as_object().unwrap_or(&empty);
                let n = num(t.get("TeamNum"));
                if n != 0.0 && n != 1.0 {
                    continue;
                }
                let name = if is_truthy(t.get("Name")) { js_string(t.get("Name")) } else { String::new() };
                self.m.teams[n as usize] = CasterTeam { num: n as i64, name, score: num(t.get("Score")) as i64, color: color(t.get("ColorPrimary")) };
            }
        }
        if g.get("TimeSeconds").is_some_and(|v| !v.is_null()) {
            self.m.time = Num(num_or(g.get("TimeSeconds"), self.m.time.0));
        }
        if let Some(Value::Bool(b)) = g.get("bOvertime") {
            self.m.overtime = *b;
        }
        if let Some(Value::Bool(b)) = g.get("bReplay") {
            self.m.replay = *b;
        }
        if is_truthy(g.get("Ball")) {
            let ball = obj(g.get("Ball")).unwrap_or(&empty);
            let team = ball.get("TeamNum").and_then(Value::as_f64).filter(|t| *t == 0.0 || *t == 1.0).map(|t| t as i64);
            self.m.ball = Ball { speed: Num(num(ball.get("Speed"))), team };
        }
        let target = obj(g.get("Target"));
        self.m.target = match target {
            Some(t) if is_truthy(g.get("bHasTarget")) && is_truthy(t.get("Name")) => Some(pkey(t)),
            _ => None,
        };
        if is_truthy(g.get("bHasWinner"))
            && let Some(Value::String(w)) = g.get("Winner")
            && !w.is_empty()
            && let Some(t) = self.m.teams.iter().find(|t| &t.name == w)
        {
            self.m.winner = Some(t.num);
        }
        if let Some(players) = d.get("Players").and_then(Value::as_array) {
            let list: Vec<&Map<String, Value>> = players.iter().filter_map(Value::as_object).filter(|p| p.get("Name").is_some_and(|n| !n.is_null())).collect();
            self.derive_feed(&list);
            let mut out: Vec<CasterPlayer> = list
                .iter()
                .map(|p| CasterPlayer {
                    key: pkey(p),
                    name: js_string(p.get("Name")),
                    team: num(p.get("TeamNum")) as i64,
                    boost: (js_round(num(p.get("Boost"))) as i64).clamp(0, 100),
                    speed: js_round(num(p.get("Speed"))) as i64,
                    supersonic: is_truthy(p.get("bSupersonic")),
                    boosting: is_truthy(p.get("bBoosting")),
                    demolished: is_truthy(p.get("bDemolished")),
                    score: num(p.get("Score")) as i64,
                    goals: num(p.get("Goals")) as i64,
                    shots: num(p.get("Shots")) as i64,
                    assists: num(p.get("Assists")) as i64,
                    saves: num(p.get("Saves")) as i64,
                    touches: num(p.get("Touches")) as i64,
                    demos: num(p.get("Demos")) as i64,
                })
                .collect();
            out.sort_by(|a, b| a.team.cmp(&b.team).then_with(|| locale_cmp(&a.name, &b.name)));
            self.m.players = out;
        }
        self.changed();
    }

    /// Le jeu n'envoie pas toujours de StatfeedEvent : on déduit démolitions et arrêts de l'évolution des
    /// compteurs de chaque joueur (Demos, Saves) et de bDemolished / Attacker.
    fn derive_feed(&mut self, players: &[&Map<String, Value>]) {
        let mut next: Vec<Counters> = Vec::with_capacity(players.len());
        for p in players {
            let key = pkey(p);
            let attacker = obj(p.get("Attacker")).and_then(|a| a.get("Name")).filter(|n| truthy(n)).map(|n| js_string(Some(n)));
            let c = Counters {
                key: key.clone(),
                demos: num(p.get("Demos")),
                saves: num(p.get("Saves")),
                dead: is_truthy(p.get("bDemolished")),
                attacker,
                name: js_string(p.get("Name")),
                team: num(p.get("TeamNum")) as i64,
            };
            match next.iter_mut().find(|x| x.key == key) {
                Some(x) => *x = c,
                None => next.push(c),
            }
        }
        let prev = self.prev.replace(next.clone());
        let Some(prev) = prev else { return };
        if self.m.replay || self.m.ended || self.feed_seen {
            return;
        }
        let was_dead = |key: &str| prev.iter().find(|x| x.key == key).is_some_and(|x| x.dead);
        for p in &next {
            let Some(before) = prev.iter().find(|x| x.key == p.key) else { continue };
            if p.demos > before.demos {
                // victime : joueur adverse qui vient d'exploser, de préférence avec ce joueur comme attaquant
                let fresh: Vec<&Counters> = next.iter().filter(|q| q.team != p.team && q.dead && !was_dead(&q.key)).collect();
                let victim = fresh.iter().find(|q| q.attacker.as_deref() == Some(p.name.as_str())).or(fresh.first());
                self.emit(CasterEvent::Feed {
                    event: "Demolish".into(),
                    label: tr!("c.demoFeed"),
                    team: p.team,
                    main: p.name.clone(),
                    secondary: victim.map(|v| v.name.clone()),
                    secondary_team: victim.map(|v| v.team),
                    derived: Some(true),
                });
            }
            if p.saves > before.saves {
                self.emit(CasterEvent::Feed {
                    event: "Save".into(),
                    label: tr!("c.save"),
                    team: p.team,
                    main: p.name.clone(),
                    secondary: None,
                    secondary_team: None,
                    derived: Some(true),
                });
            }
        }
    }

    fn goal(&mut self, d: &Map<String, Value>) {
        let empty = Map::new();
        let s = obj(d.get("Scorer")).unwrap_or(&empty);
        // faux but envoyé par le jeu à la fin de chaque replay (buteur vide)
        if !is_truthy(s.get("Name")) {
            return;
        }
        let assister = obj(d.get("Assister")).and_then(|a| a.get("Name")).filter(|n| truthy(n)).map(|n| js_string(Some(n)));
        self.emit(CasterEvent::Goal {
            team: num(s.get("TeamNum")) as i64,
            scorer: js_string(s.get("Name")),
            assister,
            speed: js_round(num(d.get("GoalSpeed"))) as i64,
            time: Num(num(d.get("GoalTime"))),
        });
    }

    fn feed(&mut self, d: &Map<String, Value>) {
        let name = if is_truthy(d.get("EventName")) { js_string(d.get("EventName")) } else { String::new() };
        let main = obj(d.get("MainTarget")).filter(|m| is_truthy(m.get("Name")));
        if name == "MVP"
            && let Some(m) = main
        {
            self.m.mvp = Some(pkey(m));
            self.changed();
        }
        let Some(main) = main else { return };
        if QUIET_FEED.contains(&name.as_str()) {
            return;
        }
        // le jeu envoie le statfeed : on n'utilise plus les événements déduits pour cette partie
        let lower = name.to_ascii_lowercase();
        if lower.contains("demolish") || lower.contains("save") {
            self.feed_seen = true;
        }
        let sec = obj(d.get("SecondaryTarget")).filter(|s| is_truthy(s.get("Name")));
        let label = if is_truthy(d.get("Type")) { js_string(d.get("Type")) } else { name.clone() };
        self.emit(CasterEvent::Feed {
            event: name,
            label,
            team: num(main.get("TeamNum")) as i64,
            main: js_string(main.get("Name")),
            secondary: sec.map(|s| js_string(s.get("Name"))),
            secondary_team: sec.map(|s| num(s.get("TeamNum")) as i64),
            derived: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::i18n::{Lang, set_thread_lang};
    use crate::scenarios::{self, Opts};

    struct Run {
        feed: CasterFeed,
        events: Vec<CasterEvent>,
        ended: Vec<Ended>,
    }

    fn collect(feed: &mut CasterFeed, events: &mut Vec<CasterEvent>, ended: &mut Vec<Ended>) {
        for o in feed.drain_events() {
            match o {
                CasterOut::Event(e) => events.push(e),
                CasterOut::Ended(e) => ended.push(e),
                CasterOut::Update => {}
            }
        }
    }

    fn run(kind: &str) -> Run {
        set_thread_lang(Some(Lang::En));
        let mut feed = CasterFeed::new();
        let (mut events, mut ended) = (Vec::new(), Vec::new());
        let sc = scenarios::build(kind, &Opts { team_size: 3, ..Opts::default() }).unwrap();
        for e in &sc.events {
            feed.handle(1_000_000 + js_round(e.t * 1000.0) as i64, e.event, &e.data);
            collect(&mut feed, &mut events, &mut ended);
        }
        Run { feed, events, ended }
    }

    #[test]
    fn tous_les_joueurs_score_boost_et_joueur_suivi() {
        let mut feed = CasterFeed::new();
        let sc = scenarios::build("win", &Opts { team_size: 3, ..Opts::default() }).unwrap();
        let upd = sc.events.iter().find(|e| e.event == "UpdateState").unwrap();
        feed.handle(0, "MatchCreated", &json!({ "MatchGuid": "G1" }));
        feed.handle(0, "UpdateState", &upd.data);
        let m = feed.state();
        assert!(m.active);
        assert_eq!(m.players.len(), 6);
        assert_eq!(m.players.iter().filter(|p| p.team == 0).count(), 3);
        assert_eq!(m.players[0].boost, 33);
        assert!(m.target.as_deref().is_some_and(|t| t.starts_with("0:")));
        assert_eq!(m.teams[0].color, "#1873FF");
    }

    #[test]
    fn buts_fin_de_partie_et_vainqueur() {
        let r = run("win");
        let goals: Vec<&CasterEvent> = r.events.iter().filter(|e| matches!(e, CasterEvent::Goal { .. })).collect();
        assert_eq!(goals.len(), 4, "les 4 vrais buts, sans les faux buts de replay");
        assert!(goals.iter().all(|g| matches!(g, CasterEvent::Goal { scorer, speed, .. } if !scorer.is_empty() && *speed > 0)));
        assert_eq!(r.ended.iter().map(|e| e.winner).collect::<Vec<_>>(), vec![0]);
        assert!(r.feed.state().ended);
        assert_eq!(r.feed.state().winner, Some(0));
        // le tableau final reste affiché un moment après la fermeture de la partie
        assert!(r.feed.state().active);
    }

    #[test]
    fn le_tableau_final_disparait_apres_25_s() {
        let mut r = run("win");
        let due = r.feed.next_deadline().unwrap();
        r.feed.tick(due - 1);
        assert!(r.feed.state().active);
        r.feed.tick(due);
        assert!(!r.feed.state().active);
        assert_eq!(r.feed.drain_events(), vec![CasterOut::Update]);
    }

    #[test]
    fn nouvelle_partie_annule_le_masquage_de_la_precedente() {
        let mut r = run("win");
        let due = r.feed.next_deadline().unwrap();
        r.feed.handle(due - 1000, "MatchCreated", &json!({ "MatchGuid": "AUTRE" }));
        r.feed.tick(due);
        assert!(r.feed.state().active);
        assert_eq!(r.feed.state().guid.as_deref(), Some("AUTRE"));
    }

    #[test]
    fn partie_en_spectateur_suivie_normalement() {
        let r = run("spectate");
        assert_eq!(r.ended.len(), 1);
        assert_eq!(r.feed.state().teams[0].score, 1);
    }

    #[test]
    fn statfeed_demolition_transmis_evenements_courants_filtres() {
        let mut feed = CasterFeed::new();
        feed.handle(0, "StatfeedEvent", &json!({ "EventName": "Demolish", "Type": "Démolition", "MainTarget": { "Name": "A", "TeamNum": 0 }, "SecondaryTarget": { "Name": "B", "TeamNum": 1 } }));
        feed.handle(0, "StatfeedEvent", &json!({ "EventName": "Shot", "Type": "Tir", "MainTarget": { "Name": "A", "TeamNum": 0 } }));
        feed.handle(0, "StatfeedEvent", &json!({ "EventName": "MVP", "Type": "MVP", "MainTarget": { "Name": "A", "TeamNum": 0 } }));
        let ev: Vec<(String, String, Option<String>)> = feed
            .drain_events()
            .into_iter()
            .filter_map(|o| match o {
                CasterOut::Event(CasterEvent::Feed { label, main, secondary, .. }) => Some((label, main, secondary)),
                _ => None,
            })
            .collect();
        assert_eq!(ev, vec![("Démolition".to_owned(), "A".to_owned(), Some("B".to_owned()))]);
        assert_eq!(feed.state().mvp.as_deref(), Some("0:A"));
    }

    #[test]
    fn demolitions_et_arrets_deduits_des_compteurs() {
        set_thread_lang(Some(Lang::En));
        let mut feed = CasterFeed::new();
        let p = |name: &str, team: i64, extra: Value| {
            let mut o = json!({ "Name": name, "TeamNum": team, "Demos": 0, "Saves": 0 });
            if let (Value::Object(o), Value::Object(e)) = (&mut o, extra) {
                o.extend(e);
            }
            o
        };
        let up = |feed: &mut CasterFeed, players: Value| feed.handle(0, "UpdateState", &json!({ "Game": { "TimeSeconds": 200 }, "Players": players }));
        up(&mut feed, json!([p("A", 0, json!({})), p("B", 1, json!({})), p("C", 1, json!({}))]));
        up(&mut feed, json!([p("A", 0, json!({ "Demos": 1 })), p("B", 1, json!({ "bDemolished": true, "Attacker": { "Name": "A", "TeamNum": 0 } })), p("C", 1, json!({}))]));
        up(&mut feed, json!([p("A", 0, json!({ "Demos": 1 })), p("B", 1, json!({})), p("C", 1, json!({ "Saves": 1 }))]));
        let feeds = |evs: Vec<CasterOut>| -> Vec<(String, String, Option<String>, Option<bool>)> {
            evs.into_iter()
                .filter_map(|o| match o {
                    CasterOut::Event(CasterEvent::Feed { event, main, secondary, derived, .. }) => Some((event, main, secondary, derived)),
                    _ => None,
                })
                .collect()
        };
        let ev = feeds(feed.drain_events());
        assert_eq!(ev, vec![("Demolish".into(), "A".into(), Some("B".into()), Some(true)), ("Save".into(), "C".into(), None, Some(true))]);
        // dès que le jeu envoie son propre statfeed, on ne double plus
        feed.handle(0, "StatfeedEvent", &json!({ "EventName": "Save", "Type": "Save", "MainTarget": { "Name": "A", "TeamNum": 0 } }));
        up(&mut feed, json!([p("A", 0, json!({ "Demos": 1, "Saves": 1 })), p("B", 1, json!({})), p("C", 1, json!({ "Saves": 1 }))]));
        assert_eq!(feeds(feed.drain_events()).iter().filter(|e| e.3 == Some(true)).count(), 0);
    }

    #[test]
    fn forme_json_des_evenements() {
        let goal = CasterEvent::Goal { team: 1, scorer: "A".into(), assister: None, speed: 92, time: Num(12.0) };
        assert_eq!(serde_json::to_value(&goal).unwrap(), json!({ "kind": "goal", "team": 1, "scorer": "A", "assister": null, "speed": 92, "time": 12 }));
        let feed = CasterEvent::Feed { event: "Save".into(), label: "Arrêt".into(), team: 0, main: "B".into(), secondary: None, secondary_team: None, derived: None };
        assert_eq!(
            serde_json::to_value(&feed).unwrap(),
            json!({ "kind": "feed", "event": "Save", "label": "Arrêt", "team": 0, "main": "B", "secondary": null, "secondaryTeam": null })
        );
        let state = serde_json::to_value(CasterState::new(None)).unwrap();
        let keys: Vec<&str> = state.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["active", "guid", "arena", "playlistId", "time", "overtime", "replay", "ended", "winner", "mvp", "teams", "players", "target", "ball", "updatedAt"]);
    }

    #[test]
    fn tri_des_noms_facon_locale_compare() {
        let mut v = vec!["bob", "Alice", "émile", "Zed", "eve"];
        v.sort_by(|a, b| locale_cmp(a, b));
        assert_eq!(v, ["Alice", "bob", "émile", "eve", "Zed"]);
    }
}
