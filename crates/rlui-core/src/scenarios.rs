//! Générateur de parties réalistes au format Stats API, pour les tests et le simulateur
//! (port de `tools/scenarios.js`, mêmes séquences d'événements).

use serde_json::{Map, Value, json};

use crate::util::random_bytes;

/// Joueur local des scénarios.
pub const DEFAULT_ME_NAME: &str = "Zoxam";
pub const DEFAULT_ME_ID: &str = "Steam|76561190000000001|0";

/// Définition d'un scénario : buts `(seconde de jeu, équipe)`, but en prolongation `(seconde OT, équipe)`…
pub struct ScenarioDef {
    pub kind: &'static str,
    goals: &'static [(i64, i64)],
    ot: Option<(i64, i64)>,
    leave_at: Option<i64>,
    forfeit: Option<(i64, i64)>,
    spectate: bool,
    length: i64,
    pub desc: &'static str,
}

const fn def(kind: &'static str, goals: &'static [(i64, i64)], desc: &'static str) -> ScenarioDef {
    ScenarioDef { kind, goals, ot: None, leave_at: None, forfeit: None, spectate: false, length: 300, desc }
}

pub const SCENARIOS: &[ScenarioDef] = &[
    def("win", &[(260, 0), (190, 1), (120, 0), (45, 0)], "Victoire 3-1"),
    def("loss", &[(250, 1), (140, 0), (30, 1)], "Défaite 1-2"),
    ScenarioDef { ot: Some((37, 0)), ..def("otwin", &[(230, 0), (150, 1), (90, 1), (12, 0)], "Victoire en overtime 3-2") },
    ScenarioDef { ot: Some((81, 1)), ..def("otloss", &[(200, 1), (66, 0)], "Défaite en overtime 1-2") },
    ScenarioDef { leave_at: Some(170), ..def("abandon", &[(240, 1)], "Abandon en cours de partie (0-1)") },
    ScenarioDef { forfeit: Some((120, 0)), ..def("ffwin", &[(250, 0), (200, 0), (150, 0)], "Les adversaires déclarent forfait") },
    ScenarioDef { spectate: true, ..def("spectate", &[(200, 0)], "Spectateur (non compté)") },
    ScenarioDef { length: 8, ..def("quick", &[(4, 0)], "Victoire rapide (démo)") },
    ScenarioDef { length: 4, ot: Some((3, 0)), ..def("quickot", &[], "Overtime rapide (démo)") },
];

/// guid de la partie : aléatoire (par défaut), absent (partie hors ligne) ou imposé.
#[derive(Clone, Debug, Default)]
pub enum Guid {
    #[default]
    Random,
    None,
    Fixed(String),
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub me_name: String,
    pub me_id: String,
    pub my_team: i64,
    pub guid: Guid,
    /// UpdateState par seconde de jeu.
    pub rate: f64,
    pub team_size: usize,
    pub playlist_id: Option<i64>,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts { me_name: DEFAULT_ME_NAME.into(), me_id: DEFAULT_ME_ID.into(), my_team: 0, guid: Guid::Random, rate: 1.0, team_size: 2, playlist_id: None }
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    /// Secondes « réelles » depuis le début.
    pub t: f64,
    pub event: &'static str,
    pub data: Value,
}

#[derive(Clone, Debug)]
pub struct Scenario {
    pub events: Vec<Event>,
    pub guid: Option<String>,
    pub my_team: i64,
    pub desc: &'static str,
    pub kind: &'static str,
}

struct P {
    name: String,
    id: String,
    shortcut: i64,
    team: i64,
    score: i64,
    goals: i64,
    shots: i64,
    assists: i64,
    saves: i64,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Gen<'a> {
    sc: &'a ScenarioDef,
    opts: &'a Opts,
    guid: Option<String>,
    players: Vec<P>,
    teams: [(String, i64, &'static str); 2],
    events: Vec<Event>,
    t: f64,
    time: i64,
    overtime: bool,
    winner_name: String,
    has_winner: bool,
}

impl Gen<'_> {
    fn push(&mut self, event: &'static str, data: Value) {
        let mut out = Map::new();
        if let Some(g) = &self.guid {
            out.insert("MatchGuid".into(), Value::String(g.clone()));
        }
        if let Value::Object(d) = data {
            out.extend(d);
        }
        self.events.push(Event { t: self.t, event, data: Value::Object(out) });
    }

    fn team_json(&self) -> Value {
        Value::Array(
            self.teams
                .iter()
                .enumerate()
                .map(|(i, (name, score, color))| json!({ "Name": name, "TeamNum": i, "Score": score, "ColorPrimary": color, "ColorSecondary": "E5E5E5" }))
                .collect(),
        )
    }

    fn state(&self) -> Value {
        let players: Vec<Value> = self
            .players
            .iter()
            .map(|p| {
                json!({
                    "Name": p.name, "PrimaryId": p.id, "Shortcut": p.shortcut, "TeamNum": p.team, "Score": p.score,
                    "Goals": p.goals, "Shots": p.shots, "Assists": p.assists, "Saves": p.saves, "Touches": 0,
                    "CarTouches": 0, "Demos": 0, "Speed": 0, "Boost": 33, "bBoosting": false, "bOnGround": true,
                    "bOnWall": false, "bPowersliding": false, "bDemolished": false, "bSupersonic": false
                })
            })
            .collect();
        let mut game = Map::new();
        game.insert("Teams".into(), self.team_json());
        if let Some(pl) = self.opts.playlist_id {
            game.insert("PlaylistId".into(), json!(pl));
        }
        game.insert("TimeSeconds".into(), json!(self.time));
        game.insert("bOvertime".into(), json!(self.overtime));
        game.insert("Ball".into(), json!({ "Speed": 0, "TeamNum": 255 }));
        game.insert("bReplay".into(), json!(false));
        game.insert("bHasWinner".into(), json!(self.has_winner));
        game.insert("Winner".into(), json!(self.winner_name));
        game.insert("Arena".into(), json!("Stadium_P"));
        game.insert("bHasTarget".into(), json!(!self.sc.spectate));
        if !self.sc.spectate {
            game.insert("Target".into(), json!({ "Name": self.opts.me_name, "Shortcut": self.players[0].shortcut, "TeamNum": self.opts.my_team }));
        }
        json!({ "Players": players, "Game": game })
    }

    fn scorer(&self, team: i64) -> usize {
        let cands: Vec<usize> = (0..self.players.len()).filter(|&i| self.players[i].team == team).collect();
        let i = ((self.t * 7.0) % cands.len() as f64).floor() as usize;
        cands.get(i).copied().unwrap_or(cands[0])
    }

    fn goal(&mut self, team: i64) {
        let s = self.scorer(team);
        self.players[s].goals += 1;
        self.players[s].score += 100;
        self.players[s].shots += 1;
        let even = self.t % 2.0 == 0.0;
        let mate = (0..self.players.len()).find(|&i| self.players[i].team == team && i != s);
        if let Some(mi) = mate
            && even
        {
            self.players[mi].assists += 1;
            self.players[mi].score += 50;
        }
        if let Some(oi) = (0..self.players.len()).find(|&i| self.players[i].team != team) {
            self.players[oi].saves += if self.t % 3.0 == 0.0 { 1 } else { 0 };
            self.players[oi].score += 10;
        }
        self.teams[team as usize].1 += 1;
        let who = |p: &P| json!({ "Name": p.name, "Shortcut": p.shortcut, "TeamNum": team });
        let scorer = who(&self.players[s]);
        let mut data = json!({
            "GoalSpeed": 92.4,
            "GoalTime": 300 - self.time,
            "ImpactLocation": { "X": 0, "Y": if team == 0 { 5120 } else { -5120 }, "Z": 320 },
            "Scorer": scorer,
            "BallLastTouch": { "Player": scorer, "Speed": 92.4 }
        });
        if let Some(mi) = mate
            && even
        {
            data["Assister"] = who(&self.players[mi]);
        }
        self.push("GoalScored", data);
        self.push("StatfeedEvent", json!({ "EventName": "Goal", "Type": "But", "MainTarget": scorer }));
    }

    fn tick(&mut self) {
        self.push("ClockUpdatedSeconds", json!({ "TimeSeconds": self.time, "bOvertime": self.overtime }));
        let rate = self.opts.rate;
        if rate > 0.0 && (self.t * rate).round() % rate.round().max(1.0) == 0.0 {
            self.update();
        }
    }

    fn update(&mut self) {
        let s = self.state();
        self.push("UpdateState", s);
    }

    fn pick_mvp(&self, team: i64) -> Value {
        let mut cands: Vec<&P> = self.players.iter().filter(|p| p.team == team).collect();
        cands.sort_by_key(|p| std::cmp::Reverse(p.score));
        cands.first().map(|p| json!({ "Name": p.name, "Shortcut": p.shortcut, "TeamNum": p.team })).unwrap_or(Value::Null)
    }

    fn finish(self) -> Scenario {
        Scenario { events: self.events, guid: self.guid, my_team: self.opts.my_team, desc: self.sc.desc, kind: self.sc.kind }
    }
}

/// Construit les événements d'un scénario (`None` si le scénario est inconnu).
pub fn build(kind: &str, opts: &Opts) -> Option<Scenario> {
    let sc = SCENARIOS.iter().find(|s| s.kind == kind)?;
    let guid = match &opts.guid {
        Guid::Random => Some(hex(&random_bytes::<16>()).to_uppercase()),
        Guid::None => None,
        Guid::Fixed(g) => Some(g.clone()),
    };
    let my_team = opts.my_team;
    let mut players: Vec<P> = Vec::new();
    let mut shortcut = 1;
    let mut mk = |name: String, id: String, team: i64| {
        let p = P { name, id, shortcut, team, score: 0, goals: 0, shots: 0, assists: 0, saves: 0 };
        shortcut += 1;
        p
    };
    if !sc.spectate {
        players.push(mk(opts.me_name.clone(), opts.me_id.clone(), my_team));
    }
    let mates = ["Turbo", "Kickoff", "Pinch", "Wavedash", "Aerial", "Demo"];
    let mut mi = 0;
    let epic = || format!("Epic|{}|0", hex(&random_bytes::<16>()));
    for team in [my_team, 1 - my_team] {
        while players.iter().filter(|p| p.team == team).count() < opts.team_size {
            let name = mates.get(mi).copied().unwrap_or("Bot").to_owned();
            mi += 1;
            players.push(mk(name, epic(), team));
        }
    }
    // Noms d'équipe localisés comme dans le jeu en français
    let mut g = Gen {
        sc,
        opts,
        guid,
        players,
        teams: [("Bleu".into(), 0, "1873FF"), ("Orange".into(), 0, "C26418")],
        events: Vec::new(),
        t: 0.0,
        time: sc.length,
        overtime: false,
        winner_name: String::new(),
        has_winner: false,
    };

    g.push("MatchCreated", json!({}));
    g.push("MatchInitialized", json!({}));
    g.t += 1.0;
    g.update();
    g.t += 2.0;
    g.push("CountdownBegin", json!({}));
    g.t += 3.0;
    g.push("RoundStarted", json!({}));

    let goal_at = |time: i64| sc.goals.iter().rev().find(|(s, _)| *s == time).map(|x| x.1);
    loop {
        g.t += 1.0;
        if g.overtime {
            g.time += 1;
        } else {
            g.time -= 1;
        }
        g.tick();
        let mut i = 1.0;
        while i < opts.rate {
            g.update();
            i += 1.0;
        }

        if !g.overtime
            && let Some(team) = goal_at(g.time)
        {
            g.goal(team);
            g.update();
            g.t += 1.0;
            g.push("GoalReplayStart", json!({}));
            g.t += 5.0;
            // Comme le vrai jeu : faux GoalScored (buteur vide) à la fin du replay
            g.push(
                "GoalScored",
                json!({
                    "GoalSpeed": 0, "GoalTime": 0, "ImpactLocation": { "X": 0, "Y": 5120, "Z": 320 },
                    "Scorer": { "Name": "", "Shortcut": 0, "TeamNum": 0 },
                    "BallLastTouch": { "Player": { "Name": "", "Shortcut": 0, "TeamNum": 0 }, "Speed": 0 }
                }),
            );
            g.push("GoalReplayEnd", json!({}));
            g.push("CountdownBegin", json!({}));
            g.t += 3.0;
            g.push("RoundStarted", json!({}));
        }
        if sc.leave_at == Some(g.time) {
            g.t += 1.0;
            g.push("MatchDestroyed", json!({}));
            return Some(g.finish());
        }
        if let Some((at, winner)) = sc.forfeit
            && g.time == at
        {
            g.has_winner = true;
            g.winner_name = g.teams[winner as usize].0.clone();
            g.t += 1.0;
            g.push("MatchEnded", json!({ "WinnerTeamNum": winner }));
            break;
        }
        if !g.overtime && g.time <= 0 {
            if g.teams[0].1 == g.teams[1].1 && sc.ot.is_some() {
                g.overtime = true;
                g.time = 0;
                g.t += 1.0;
                g.push("ClockUpdatedSeconds", json!({ "TimeSeconds": 0, "bOvertime": true }));
                g.update();
                g.push("CountdownBegin", json!({}));
                g.t += 3.0;
                g.push("RoundStarted", json!({}));
            } else {
                let w = if g.teams[0].1 > g.teams[1].1 { 0 } else { 1 };
                g.has_winner = true;
                g.winner_name = g.teams[w].0.clone();
                g.t += 1.0;
                g.push("MatchEnded", json!({ "WinnerTeamNum": w }));
                break;
            }
        }
        if g.overtime
            && let Some((at, team)) = sc.ot
            && g.time == at
        {
            g.goal(team);
            g.has_winner = true;
            g.winner_name = g.teams[team as usize].0.clone();
            g.t += 0.2;
            g.push("MatchEnded", json!({ "WinnerTeamNum": team }));
            break;
        }
        if g.t > 2000.0 {
            break;
        }
    }
    // Podium + écran de fin
    g.t += 1.0;
    g.update();
    g.t += 2.0;
    g.push("PodiumStart", json!({}));
    let mvp_team = if g.has_winner { g.teams.iter().position(|x| x.0 == g.winner_name).map(|i| i as i64).unwrap_or(-1) } else { 0 };
    let mvp = g.pick_mvp(mvp_team);
    g.push("StatfeedEvent", json!({ "EventName": "MVP", "Type": "MVP", "MainTarget": mvp }));
    g.t += 1.0;
    g.update();
    g.t += 6.0;
    g.push("MatchDestroyed", json!({}));
    Some(g.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenarios_complets() {
        for s in SCENARIOS {
            let sc = build(s.kind, &Opts::default()).unwrap();
            assert_eq!(sc.events.first().unwrap().event, "MatchCreated");
            assert_eq!(sc.events.last().unwrap().event, "MatchDestroyed");
            assert!(sc.events.iter().all(|e| e.data["MatchGuid"] == json!(sc.guid.clone().unwrap())));
        }
        let off = build("win", &Opts { guid: Guid::None, ..Opts::default() }).unwrap();
        assert!(off.events.iter().all(|e| e.data.get("MatchGuid").is_none()));
        assert!(build("inconnu", &Opts::default()).is_none());
    }
}
