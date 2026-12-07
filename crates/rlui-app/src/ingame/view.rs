//! Ce que l'overlay en jeu affiche, tiré des messages `state` / `caster` et des réglages, avec les mêmes règles que
//! les overlays web (`web/overlay/counter.js`, `web/overlay/caster.js`). Fonctions pures, comparables : l'overlay
//! ne se repeint que si la vue change.

use eframe::egui::Color32;
use rlui_core::tr;
use serde_json::Value;

/// Disposition du compteur (`ingame.counterLayout`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CounterLayout {
    /// Collé à gauche de la jauge de boost du jeu (bas droite)
    Boost,
    Horizontal,
    Vertical,
}

impl CounterLayout {
    pub fn parse(s: &str) -> CounterLayout {
        match s {
            "horizontal" => CounterLayout::Horizontal,
            "vertical" => CounterLayout::Vertical,
            _ => CounterLayout::Boost,
        }
    }
}

/// Coin de l'écran (`ingame.position`) des dispositions horizontale et verticale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub fn parse(s: &str) -> Corner {
        match s {
            "top-right" => Corner::TopRight,
            "bottom-left" => Corner::BottomLeft,
            "bottom-right" => Corner::BottomRight,
            _ => Corner::TopLeft,
        }
    }
}

/// Teinte d'une valeur (classes CSS `hot`, `cold`, `up`, `down` des overlays web).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Hot,
    Cold,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    pub value: String,
    /// Petite valeur après la principale (MMR « les deux » : la variation)
    pub small: String,
    pub small_tone: Tone,
    pub label: String,
    pub tone: Tone,
}

/// Compteur V/D de la session.
#[derive(Clone, Debug, PartialEq)]
pub struct CounterView {
    pub session: String,
    pub wins: i64,
    pub losses: i64,
    pub label_win: String,
    pub label_loss: String,
    pub win_color: Color32,
    pub loss_color: Color32,
    pub ot_color: Color32,
    /// Statistiques affichées, dans l'ordre de la disposition « boost » (MMR, série, winrate, OT)
    pub stats: Vec<Stat>,
    /// Prolongation en cours : horloge du badge OT
    pub overtime: Option<String>,
    /// Couleur de mon équipe (disposition « boost », comme la jauge du jeu)
    pub accent: Color32,
    pub in_match: bool,
}

/// `#rrggbb` → couleur ; `None` si illisible.
pub fn hex(s: &str) -> Option<Color32> {
    let h = s.trim();
    let h = h.strip_prefix('#').unwrap_or(h);
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some(Color32::from_rgb(p(0)?, p(2)?, p(4)?))
}

/// Éclaircit vers le blanc (`v + (255 - v) * t`).
pub fn lighten(c: Color32, t: f32) -> Color32 {
    let f = |v: u8| (f32::from(v) + (255.0 - f32::from(v)) * t).round().min(255.0) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// `OT.fmtClock` : `m:ss`, `+m:ss` en prolongation ; vide si le temps n'est pas un nombre.
pub fn fmt_clock(sec: &Value, overtime: bool) -> String {
    let Some(s) = sec.as_f64().filter(|s| s.is_finite()) else { return String::new() };
    let s = s.round().max(0.0) as i64;
    let t = format!("{}:{:02}", s / 60, s % 60);
    if overtime { format!("+{t}") } else { t }
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn text_or(v: &Value, def: impl FnOnce() -> String) -> String {
    match v.as_str() {
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => def(),
    }
}

/// `cfg.x !== false`
fn not_false(v: &Value) -> bool {
    v != &Value::Bool(false)
}

const BLUE_GAUGE: Color32 = Color32::from_rgb(0x3a, 0x8f, 0xff);
const ORANGE_GAUGE: Color32 = Color32::from_rgb(0xff, 0x7f, 0x22);

/// Couleur de mon équipe, comme `accentColor` du compteur web (couleurs standard du jeu remplacées par celles de
/// la jauge, couleurs de club éclaircies de 25 %).
fn accent(live: &Value, overlay: &Value) -> Color32 {
    let neutral = Color32::from_rgb(0xcf, 0xd8, 0xe3);
    if overlay["boostTeamColor"] == Value::Bool(false) || live["inMatch"] != Value::Bool(true) || live["myTeam"].is_null() {
        return neutral;
    }
    let my = num(&live["myTeam"]);
    let col = live["teams"].as_array().and_then(|t| t.iter().find(|x| num(&x["num"]) == my)).and_then(|t| t["color"].as_str()).unwrap_or("").to_ascii_lowercase();
    match col.as_str() {
        "#1873ff" => BLUE_GAUGE,
        "#c26418" => ORANGE_GAUGE,
        _ => match hex(&col) {
            Some(c) => lighten(c, 0.25),
            None if my == 0.0 => BLUE_GAUGE,
            None => ORANGE_GAUGE,
        },
    }
}

/// Vue du compteur, depuis le message `state` et les réglages complets (`overlay` : couleurs, lettres,
/// statistiques affichées, mode du MMR).
pub fn counter_view(state: &Value, settings: &Value) -> Option<CounterView> {
    let s = &state["session"];
    if !s.is_object() {
        return None;
    }
    let o = &settings["overlay"];
    let live = &state["live"];
    let streak = num(&s["streak"]) as i64;
    let (streak_txt, streak_tone) = match streak {
        n if n > 0 => (n.to_string(), Tone::Hot),
        n if n < 0 => ((-n).to_string(), Tone::Cold),
        _ => ("—".to_owned(), Tone::Plain),
    };
    let played = num(&s["played"]) > 0.0;
    let wr = if played { format!("{}%", num(&s["winRate"]).round()) } else { "—".to_owned() };
    let ot = format!("{}-{}", num(&s["otWins"]).round(), num(&s["otLosses"]).round());

    let mut stats = Vec::new();
    let mm = &s["mmr"]["primary"];
    let show_mmr = mm.is_object() && not_false(&o["showMmr"]) && (!mm["current"].is_null() || num(&mm["games"]) > 0.0);
    if show_mmr {
        let d = num(&mm["delta"]).round() as i64;
        let d_txt = if d > 0 { format!("+{d}") } else { d.to_string() };
        let d_tone = match d {
            d if d > 0 => Tone::Up,
            d if d < 0 => Tone::Down,
            _ => Tone::Plain,
        };
        let cur = mm["current"].as_f64().map(|c| c.round().to_string());
        let (value, small, tone, small_tone) = match (o["mmrMode"].as_str().unwrap_or("session"), cur) {
            ("value", Some(c)) => (c, String::new(), Tone::Plain, Tone::Plain),
            ("both", Some(c)) => (c, d_txt, Tone::Plain, d_tone),
            _ => (d_txt, String::new(), d_tone, Tone::Plain),
        };
        stats.push(Stat { value, small, small_tone, label: "MMR".into(), tone });
    }
    let plain = |value: String, label: String, tone: Tone| Stat { value, small: String::new(), small_tone: Tone::Plain, label, tone };
    if not_false(&o["showStreak"]) {
        stats.push(plain(streak_txt, tr!("ov.streak"), streak_tone));
    }
    if not_false(&o["showWinrate"]) {
        stats.push(plain(wr, tr!("ov.winrate"), Tone::Plain));
    }
    if not_false(&o["showOt"]) {
        stats.push(plain(ot, "OT".into(), Tone::Plain));
    }
    let in_match = live["inMatch"] == Value::Bool(true);
    let in_ot = in_match && live["overtime"] == Value::Bool(true) && live["counted"] == Value::Bool(true) && !live["me"].is_null() && not_false(&o["showOtBadge"]);
    Some(CounterView {
        session: s["id"].as_str().unwrap_or("").to_owned(),
        wins: num(&s["wins"]) as i64,
        losses: num(&s["losses"]) as i64,
        label_win: text_or(&o["labelWin"], || tr!("lbl.w")),
        label_loss: text_or(&o["labelLoss"], || tr!("lbl.l")),
        win_color: o["winColor"].as_str().and_then(hex).unwrap_or(Color32::from_rgb(0x2e, 0xf2, 0xa0)),
        loss_color: o["lossColor"].as_str().and_then(hex).unwrap_or(Color32::from_rgb(0xff, 0x4d, 0x6d)),
        ot_color: o["otColor"].as_str().and_then(hex).unwrap_or(Color32::from_rgb(0xff, 0xb0, 0x20)),
        stats,
        overtime: in_ot.then(|| fmt_clock(&live["time"], true)),
        accent: accent(live, o),
        in_match,
    })
}

// ---------------------------------------------------------------- caster

#[derive(Clone, Debug, PartialEq)]
pub struct TeamView {
    pub name: String,
    pub score: i64,
    pub color: Color32,
    pub series_wins: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerView {
    pub key: String,
    pub name: String,
    pub team: usize,
    pub boost: i64,
    pub demolished: bool,
    pub supersonic: bool,
    /// Joueur suivi par la caméra
    pub target: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TargetView {
    pub name: String,
    pub team: usize,
    pub team_name: String,
    pub boost: i64,
    /// (valeur, libellé) : score, buts, passes, arrêts, tirs, démos
    pub stats: Vec<(i64, String)>,
}

/// HUD caster (spectateur).
#[derive(Clone, Debug, PartialEq)]
pub struct CasterView {
    pub teams: [TeamView; 2],
    pub clock: String,
    pub overtime: bool,
    /// REPLAY / FINAL / OVERTIME sous l'horloge
    pub sub: String,
    /// Points de série par équipe, 0 si la série n'est pas affichée
    pub need: i64,
    /// Titre · match n · BOn
    pub line: String,
    /// Joueurs (équipe 0 puis 1), vide si les boosts sont masqués
    pub players: Vec<PlayerView>,
    pub target: Option<TargetView>,
    pub show_goals: bool,
    pub speed_mph: bool,
}

/// Couleurs du jeu éclaircies de 12 % (`brighten` de l'overlay caster) ; bleu / orange par défaut.
fn team_color(c: &Value, n: usize) -> Color32 {
    let def = [Color32::from_rgb(0x18, 0x73, 0xff), Color32::from_rgb(0xff, 0x7a, 0x1a)];
    match c.as_str() {
        Some(s) if !s.is_empty() && s != "#" => hex(s).map_or(def[n], |c| lighten(c, 0.12)),
        _ => def[n],
    }
}

/// Vue du HUD caster, depuis le message `caster` ; `None` hors match (overlay caster web masqué).
pub fn caster_view(c: &Value) -> Option<CasterView> {
    let m = &c["match"];
    if m["active"] != Value::Bool(true) {
        return None;
    }
    let o = &c["options"];
    let ser = &c["series"];
    let teams_v = m["teams"].as_array().cloned().unwrap_or_default();
    let team = |n: usize| {
        let t = teams_v.iter().find(|t| num(&t["num"]) as usize == n).cloned().unwrap_or(Value::Null);
        TeamView {
            name: text_or(&t["name"], || tr!(if n == 0 { "team.blue" } else { "team.orange" })),
            score: num(&t["score"]) as i64,
            color: team_color(&t["color"], n),
            series_wins: num(&t["seriesWins"]) as i64,
        }
    };
    let teams = [team(0), team(1)];
    let overtime = m["overtime"] == Value::Bool(true);
    let replay = m["replay"] == Value::Bool(true);
    let ended = m["ended"] == Value::Bool(true);
    let clock = fmt_clock(&Value::from(num(&m["time"])), overtime);
    let sub = if replay {
        tr!("c.replay")
    } else if ended {
        tr!("c.final")
    } else if overtime {
        tr!("c.ot")
    } else {
        String::new()
    };
    let best_of = num(&ser["bestOf"]) as i64;
    let show_series = o["showSeries"] == Value::Bool(true) && best_of > 1;
    let mut bits = Vec::new();
    if let Some(t) = ser["title"].as_str().filter(|t| !t.is_empty()) {
        bits.push(t.to_owned());
    }
    if show_series {
        bits.push(format!("{} · {}", tr!("c.game", n = num(&ser["game"]) as i64), tr!("c.bestOf", n = best_of)));
    }
    let players_v = m["players"].as_array().cloned().unwrap_or_default();
    let target_key = m["target"].as_str().unwrap_or("");
    let mut players: Vec<PlayerView> = players_v
        .iter()
        .map(|p| {
            let key = p["key"].as_str().unwrap_or("").to_owned();
            PlayerView {
                target: !key.is_empty() && key == target_key,
                key,
                name: p["name"].as_str().unwrap_or("").to_owned(),
                team: (num(&p["team"]) as usize).min(1),
                boost: num(&p["boost"]).round().clamp(0.0, 100.0) as i64,
                demolished: p["demolished"] == Value::Bool(true),
                supersonic: p["supersonic"] == Value::Bool(true),
            }
        })
        .collect();
    players.sort_by_key(|p| p.team);
    let target = (o["showTarget"] == Value::Bool(true) && !replay && !ended)
        .then(|| players_v.iter().find(|p| !target_key.is_empty() && p["key"].as_str() == Some(target_key)))
        .flatten()
        .map(|p| {
            let t = (num(&p["team"]) as usize).min(1);
            let st = |k: &str, l: &str| (num(&p[k]) as i64, tr!(l));
            TargetView {
                name: p["name"].as_str().unwrap_or("").to_owned(),
                team: t,
                team_name: teams[t].name.clone(),
                boost: num(&p["boost"]).round().clamp(0.0, 100.0) as i64,
                stats: vec![st("score", "c.score"), st("goals", "c.goals"), st("assists", "c.assists"), st("saves", "c.saves"), st("shots", "c.shots"), st("demos", "c.demos")],
            }
        });
    if o["showBoosts"] != Value::Bool(true) {
        players.clear();
    }
    Some(CasterView {
        teams,
        clock,
        overtime,
        sub,
        need: if show_series { num(&ser["need"]) as i64 } else { 0 },
        line: bits.join(" · "),
        players,
        target,
        show_goals: o["showGoals"] == Value::Bool(true),
        speed_mph: o["speedUnit"] == "mph",
    })
}

/// Bandeau de but : événement `casterEvent` (`kind: goal`) quand l'application le transmet, sinon déduit d'un
/// score qui monte (nom de l'équipe seulement).
#[derive(Clone, Debug, PartialEq)]
pub struct GoalView {
    pub team: usize,
    pub scorer: String,
    pub assist: String,
    /// « 118 km/h », vide si inconnue
    pub speed: String,
}

impl GoalView {
    /// Depuis un événement `{ kind: "goal", team, scorer, assister, speed }`.
    pub fn from_event(e: &Value, mph: bool) -> Option<GoalView> {
        if e["kind"] != "goal" {
            return None;
        }
        let speed = num(&e["speed"]);
        let sp = if speed > 0.0 {
            let v = if mph { speed * 0.621371 } else { speed };
            format!("{} {}", v.round(), tr!(if mph { "c.mph" } else { "c.kmh" }))
        } else {
            String::new()
        };
        Some(GoalView {
            team: (num(&e["team"]) as usize).min(1),
            scorer: e["scorer"].as_str().unwrap_or("").to_owned(),
            assist: e["assister"].as_str().filter(|a| !a.is_empty()).map(|a| tr!("c.assist", n = a)).unwrap_or_default(),
            speed: sp,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rlui_core::i18n::{Lang, set_thread_lang};
    use serde_json::json;

    fn settings() -> Value {
        rlui_core::settings::default_settings()
    }

    #[test]
    fn couleurs_et_horloge() {
        assert_eq!(hex("#2ef2a0"), Some(Color32::from_rgb(0x2e, 0xf2, 0xa0)));
        assert_eq!(hex("2EF2A0"), Some(Color32::from_rgb(0x2e, 0xf2, 0xa0)));
        assert_eq!(hex("#fff"), None);
        assert_eq!(lighten(Color32::from_rgb(0, 100, 255), 0.25), Color32::from_rgb(64, 139, 255));
        assert_eq!(fmt_clock(&json!(187.4), false), "3:07");
        assert_eq!(fmt_clock(&json!(5), true), "+0:05");
        assert_eq!(fmt_clock(&json!(-3), false), "0:00");
        assert_eq!(fmt_clock(&Value::Null, false), "");
        assert_eq!(CounterLayout::parse("vertical"), CounterLayout::Vertical);
        assert_eq!(CounterLayout::parse("x"), CounterLayout::Boost);
        assert_eq!(Corner::parse("bottom-right"), Corner::BottomRight);
        assert_eq!(Corner::parse(""), Corner::TopLeft);
    }

    #[test]
    fn compteur_comme_l_overlay_web() {
        set_thread_lang(Some(Lang::Fr));
        let st = json!({
            "session": { "id": "s1", "wins": 3, "losses": 1, "played": 4, "winRate": 75, "streak": -2, "otWins": 1, "otLosses": 0,
                "mmr": { "primary": { "current": 1175, "delta": 32.4, "games": 4 } } },
            "live": { "inMatch": true, "overtime": true, "counted": true, "me": { "name": "x", "team": 1 }, "time": 65, "myTeam": 1,
                "teams": [{ "num": 0, "color": "#1873FF" }, { "num": 1, "color": "#C26418" }] }
        });
        let v = counter_view(&st, &settings()).unwrap();
        assert_eq!((v.wins, v.losses, v.label_win.as_str(), v.label_loss.as_str()), (3, 1, "V", "D"));
        assert_eq!(v.win_color, Color32::from_rgb(0x2e, 0xf2, 0xa0));
        let s: Vec<(&str, &str, Tone)> = v.stats.iter().map(|s| (s.value.as_str(), s.label.as_str(), s.tone)).collect();
        assert_eq!(s, [("+32", "MMR", Tone::Up), ("2", "série", Tone::Cold), ("75%", "winrate", Tone::Plain), ("1-0", "OT", Tone::Plain)]);
        assert_eq!(v.overtime.as_deref(), Some("+1:05"));
        assert_eq!(v.accent, ORANGE_GAUGE, "orange de la jauge");

        // réglages : MMR en valeur + variation, série et OT masqués, lettres perso, pas de couleur d'équipe
        let mut set = settings();
        set["overlay"]["mmrMode"] = json!("both");
        set["overlay"]["showStreak"] = json!(false);
        set["overlay"]["showOt"] = json!(false);
        set["overlay"]["labelWin"] = json!("G");
        set["overlay"]["boostTeamColor"] = json!(false);
        set["overlay"]["winColor"] = json!("#112233");
        let v = counter_view(&st, &set).unwrap();
        assert_eq!(v.label_win, "G");
        assert_eq!(v.win_color, Color32::from_rgb(0x11, 0x22, 0x33));
        assert_eq!(v.stats.len(), 2);
        assert_eq!((v.stats[0].value.as_str(), v.stats[0].small.as_str(), v.stats[0].small_tone), ("1175", "+32", Tone::Up));
        assert_eq!(v.accent, Color32::from_rgb(0xcf, 0xd8, 0xe3));

        // hors partie, session vide, pas de MMR
        let st = json!({ "session": { "id": "s2", "wins": 0, "losses": 0, "played": 0, "winRate": 0, "streak": 0, "otWins": 0, "otLosses": 0, "mmr": null },
            "live": { "inMatch": false, "ended": false } });
        let v = counter_view(&st, &settings()).unwrap();
        assert_eq!(v.stats.iter().map(|s| s.value.as_str()).collect::<Vec<_>>(), ["—", "—", "0-0"]);
        assert!(v.overtime.is_none() && !v.in_match);
        assert!(counter_view(&json!({}), &settings()).is_none());
        set_thread_lang(None);
    }

    pub(crate) fn caster() -> Value {
        let mk = |team: i64, name: &str, boost: i64| {
            json!({ "key": format!("{team}:{name}"), "name": name, "team": team, "boost": boost, "supersonic": boost > 90,
                "demolished": false, "score": 300, "goals": 1, "assists": 2, "saves": 3, "shots": 4, "demos": 0 })
        };
        json!({
            "match": { "active": true, "time": 187, "overtime": false, "replay": false, "ended": false, "winner": null, "target": "0:Flick",
                "teams": [{ "num": 1, "name": "Apex", "score": 1, "color": "#e2621a", "seriesWins": 1 }, { "num": 0, "name": "Nova", "score": 2, "color": "#1873ff", "seriesWins": 2 }],
                "players": [mk(1, "Blaze", 40), mk(0, "Nova", 95), mk(0, "Flick", 12)] },
            "series": { "title": "RL-UI Cup", "bestOf": 5, "need": 3, "wins": [2, 1], "game": 4 },
            "options": { "showSeries": true, "showBoosts": true, "showTarget": true, "showGoals": true, "speedUnit": "kmh" }
        })
    }

    #[test]
    fn hud_caster() {
        set_thread_lang(Some(Lang::En));
        let v = caster_view(&caster()).unwrap();
        assert_eq!((v.teams[0].name.as_str(), v.teams[0].score, v.teams[0].series_wins), ("Nova", 2, 2));
        assert_eq!(v.teams[1].name, "Apex");
        assert_eq!(v.teams[0].color, lighten(Color32::from_rgb(0x18, 0x73, 0xff), 0.12));
        assert_eq!((v.clock.as_str(), v.sub.as_str(), v.need), ("3:07", "", 3));
        assert_eq!(v.line, "RL-UI Cup · GAME 4 · BEST OF 5");
        assert_eq!(v.players.iter().map(|p| (p.name.as_str(), p.team, p.target)).collect::<Vec<_>>(), [("Nova", 0, false), ("Flick", 0, true), ("Blaze", 1, false)]);
        assert!(v.players[0].supersonic);
        let t = v.target.as_ref().unwrap();
        assert_eq!((t.name.as_str(), t.team_name.as_str(), t.boost, t.stats.len()), ("Flick", "Nova", 12, 6));
        assert_eq!(t.stats[1], (1, "Goals".to_owned()));

        // replay : pas de joueur suivi ; options masquées
        let mut c = caster();
        c["match"]["replay"] = json!(true);
        c["options"]["showBoosts"] = json!(false);
        c["options"]["showSeries"] = json!(false);
        c["series"]["title"] = json!("");
        let v = caster_view(&c).unwrap();
        assert_eq!((v.sub.as_str(), v.need, v.line.as_str()), ("REPLAY", 0, ""));
        assert!(v.players.is_empty() && v.target.is_none());
        // hors match
        let mut c = caster();
        c["match"]["active"] = json!(false);
        assert!(caster_view(&c).is_none());
        assert!(caster_view(&Value::Null).is_none());
        set_thread_lang(None);
    }

    #[test]
    fn bandeau_de_but() {
        set_thread_lang(Some(Lang::Fr));
        let g = GoalView::from_event(&json!({ "kind": "goal", "team": 1, "scorer": "A", "assister": "B", "speed": 92.4 }), false).unwrap();
        assert_eq!(g, GoalView { team: 1, scorer: "A".into(), assist: "Passe : B".into(), speed: "92 km/h".into() });
        let g = GoalView::from_event(&json!({ "kind": "goal", "team": 0, "scorer": "A", "assister": null, "speed": 100 }), true).unwrap();
        assert_eq!((g.assist.as_str(), g.speed.as_str()), ("", "62 mph"));
        assert!(GoalView::from_event(&json!({ "kind": "feed" }), false).is_none());
        set_thread_lang(None);
    }
}
