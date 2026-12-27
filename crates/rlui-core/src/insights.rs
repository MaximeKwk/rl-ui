//! Statistiques au-delà du compteur : bilans de session, séries, comparaison de sessions, évolution du MMR.
//! Tout se calcule à partir des parties déjà gardées sur ce PC (rien n'est envoyé nulle part).

use crate::playlists;
use crate::record::{MatchRecord, Session};
use crate::stats::{self, Stats};
use crate::store::Store;
use crate::util::{Num, iso_string, js_num_str, js_round, round1};
use serde::Serialize;
use std::collections::HashMap;

pub const DAY: i64 = 24 * 3_600_000;

fn range_ms(range: &str) -> Option<i64> {
    match range {
        "7d" => Some(7 * DAY),
        "30d" => Some(30 * DAY),
        "90d" => Some(90 * DAY),
        _ => None,
    }
}

/// `Math.round(w / n * 100)`, `null` sans partie.
fn pct(w: i64, n: i64) -> Option<i64> {
    (n != 0).then(|| js_round(w as f64 / n as f64 * 100.0) as i64)
}

/// Clé d'un mode : l'identifiant de playlist quand il est connu, sinon la catégorie (saisie manuelle, hors-ligne…).
pub fn mode_key(r: &MatchRecord) -> String {
    if r.manual {
        return "manual".into();
    }
    match r.playlist_id {
        Some(id) => id.to_string(),
        None => format!("cat:{}", r.category.as_deref().filter(|c| !c.is_empty()).unwrap_or("unknown")),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeStats {
    pub key: String,
    pub name: String,
    pub played: i64,
    pub wins: i64,
    pub losses: i64,
    pub win_rate: Option<i64>,
}

pub fn modes_of(list: &[&MatchRecord]) -> Vec<ModeStats> {
    let mut out: Vec<ModeStats> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for m in list {
        let k = mode_key(m);
        let i = *index.entry(k.clone()).or_insert_with(|| {
            out.push(ModeStats { key: k, name: playlists::label(m), played: 0, wins: 0, losses: 0, win_rate: None });
            out.len() - 1
        });
        let e = &mut out[i];
        e.played += 1;
        if m.is_win() { e.wins += 1 } else { e.losses += 1 }
    }
    for e in &mut out {
        e.win_rate = pct(e.wins, e.played);
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.played));
    out
}

pub struct Selection<'a> {
    pub list: Vec<&'a MatchRecord>,
    pub modes: Vec<ModeStats>,
}

/// Sélection des parties : période (session | 7d | 30d | 90d | all) puis mode.
pub fn select<'a>(store: &'a Store, range: &str, mode: &str, now: i64) -> Selection<'a> {
    let mut list: Vec<&MatchRecord> = if range == "session" {
        store.session_matches(None)
    } else if let Some(ms) = range_ms(range) {
        store.data.matches.iter().filter(|m| m.ended_at >= now - ms).collect()
    } else {
        store.data.matches.iter().collect()
    };
    let modes = modes_of(&list);
    if !mode.is_empty() && mode != "all" {
        list.retain(|m| mode_key(m) == mode);
    }
    Selection { list, modes }
}

/// Rang de chaque partie dans sa session (1 = première partie de la session).
fn positions(list: &[&MatchRecord]) -> Vec<i64> {
    let mut seen: HashMap<Option<&str>, i64> = HashMap::new();
    list.iter()
        .map(|m| {
            let n = seen.entry(m.session_id.as_deref()).or_insert(0);
            *n += 1;
            *n
        })
        .collect()
}

const BUCKETS: [(i64, Option<i64>); 4] = [(1, Some(3)), (4, Some(6)), (7, Some(10)), (11, None)];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Run {
    pub result: String,
    pub n: i64,
    pub from: i64,
    pub to: i64,
}

/// Séries de résultats, dans l'ordre.
pub fn streaks(list: &[&MatchRecord]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for m in list {
        match out.last_mut() {
            Some(last) if last.result == m.result => {
                last.n += 1;
                last.to = m.ended_at;
            }
            _ => out.push(Run { result: m.result.clone(), n: 1, from: m.ended_at, to: m.ended_at }),
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Wl {
    pub played: i64,
    pub wins: i64,
    pub win_rate: Option<i64>,
}

fn wl(rs: &[&MatchRecord]) -> Wl {
    let wins = rs.iter().filter(|m| m.is_win()).count() as i64;
    Wl { played: rs.len() as i64, wins, win_rate: pct(wins, rs.len() as i64) }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bucket {
    pub from: i64,
    pub to: Option<i64>,
    #[serde(flatten)]
    pub wl: Wl,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PerMatch {
    pub goals: Option<Num>,
    pub assists: Option<Num>,
    pub saves: Option<Num>,
    pub shots: Option<Num>,
    pub score: Option<Num>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResultDot {
    pub r: String,
    pub ot: bool,
    pub ab: bool,
    pub at: i64,
    pub s: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    #[serde(flatten)]
    pub stats: Stats,
    pub first_at: Option<i64>,
    pub last_at: Option<i64>,
    pub goal_diff: i64,
    pub per_match: PerMatch,
    pub shot_pct: Option<i64>,
    pub after_win: Wl,
    pub after_loss: Wl,
    pub close: Wl,
    pub wide: Wl,
    pub overtime: Wl,
    pub by_position: Vec<Bucket>,
    pub best_win: Option<Run>,
    pub worst_loss: Option<Run>,
    pub results: Vec<ResultDot>,
}

/// Moyenne par partie d'une de mes stats (`null` si je n'apparais dans aucune partie).
fn per(list: &[&MatchRecord], f: &str) -> Option<Num> {
    let with_me: Vec<&MatchRecord> = list.iter().copied().filter(|m| m.me.is_some()).collect();
    if with_me.is_empty() {
        return None;
    }
    let sum: i64 = with_me.iter().map(|m| m.me.as_ref().map_or(0, |me| me.stat(f))).sum();
    Some(Num(round1(sum as f64 / with_me.len() as f64)))
}

/// Vue d'ensemble d'une liste de parties (dans l'ordre chronologique).
pub fn overview(list: &[&MatchRecord]) -> Overview {
    let mut st = stats::compute(list.iter().copied());
    st.last = None;
    let scored: Vec<&MatchRecord> = list.iter().copied().filter(|m| m.score_for.is_some() && !m.manual).collect();

    // après une victoire / après une défaite (dans la même session)
    let (mut aw, mut al) = (Wl::default(), Wl::default());
    for w in list.windows(2) {
        let (prev, cur) = (w[0], w[1]);
        if prev.session_id != cur.session_id {
            continue;
        }
        let a = if prev.is_win() { &mut aw } else { &mut al };
        a.played += 1;
        if cur.is_win() {
            a.wins += 1;
        }
    }
    aw.win_rate = pct(aw.wins, aw.played);
    al.win_rate = pct(al.wins, al.played);

    // parties serrées (un but d'écart) et larges (trois buts ou plus)
    let gap = |m: &MatchRecord| match (m.score_for, m.score_against) {
        (Some(f), Some(a)) => Some((f - a).abs()),
        _ => None,
    };
    let close: Vec<&MatchRecord> = scored.iter().copied().filter(|m| gap(m) == Some(1) && !m.abandon()).collect();
    let wide: Vec<&MatchRecord> = scored.iter().copied().filter(|m| gap(m).is_some_and(|g| g >= 3) && !m.abandon()).collect();

    // au fil de la session : est-ce que ça baisse après beaucoup de parties ?
    let pos = positions(list);
    let by_position = BUCKETS
        .iter()
        .map(|&(a, b)| {
            let rs: Vec<&MatchRecord> = list.iter().zip(&pos).filter(|(_, p)| **p >= a && b.is_none_or(|b| **p <= b)).map(|(m, _)| *m).collect();
            Bucket { from: a, to: b, wl: wl(&rs) }
        })
        .collect();

    let runs = streaks(list);
    let best = |r: &str| {
        let mut best: Option<&Run> = None;
        for s in runs.iter().filter(|s| s.result == r) {
            if best.is_none_or(|b| s.n > b.n || (s.n == b.n && s.to > b.to)) {
                best = Some(s);
            }
        }
        best.cloned()
    };

    let ot_played = st.ot_wins + st.ot_losses;
    Overview {
        first_at: list.first().map(|m| m.ended_at),
        last_at: list.last().map(|m| m.ended_at),
        goal_diff: st.goals_for - st.goals_against,
        per_match: PerMatch { goals: per(list, "goals"), assists: per(list, "assists"), saves: per(list, "saves"), shots: per(list, "shots"), score: per(list, "score") },
        shot_pct: (st.my_shots != 0).then(|| js_round(st.my_goals as f64 / st.my_shots as f64 * 100.0) as i64),
        after_win: aw,
        after_loss: al,
        close: wl(&close),
        wide: wl(&wide),
        overtime: Wl { played: ot_played, wins: st.ot_wins, win_rate: pct(st.ot_wins, ot_played) },
        by_position,
        best_win: best("W"),
        worst_loss: best("L"),
        results: list[list.len().saturating_sub(60)..].iter().map(|m| ResultDot { r: m.result.clone(), ot: m.overtime, ab: m.abandon(), at: m.ended_at, s: m.score_text() }).collect(),
        stats: st,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MmrSummary {
    pub key: String,
    pub playlist: Option<i64>,
    pub name: String,
    pub delta: Num,
    pub games: i64,
    pub approx: bool,
    pub start: Option<i64>,
    pub end: Option<i64>,
}

/// Variation de MMR d'une liste de parties, par mode suivi.
pub fn mmr_of(list: &[&MatchRecord]) -> Vec<MmrSummary> {
    struct Acc {
        key: String,
        playlist: Option<i64>,
        delta: f64,
        games: i64,
        approx: bool,
        start: Option<f64>,
        end: Option<f64>,
    }
    let mut out: Vec<Acc> = Vec::new();
    for m in list {
        let Some(mm) = m.mmr.as_ref().filter(|x| !x.key.is_empty()) else { continue };
        let i = match out.iter().position(|e| e.key == mm.key) {
            Some(i) => i,
            None => {
                out.push(Acc { key: mm.key.clone(), playlist: mm.playlist, delta: 0.0, games: 0, approx: false, start: None, end: None });
                out.len() - 1
            }
        };
        let e = &mut out[i];
        if e.start.is_none()
            && let Some(b) = mm.before
        {
            e.start = Some(b.0);
        }
        if let Some(a) = mm.after {
            e.end = Some(a.0);
        }
        e.delta += mm.delta.0;
        e.games += 1;
        if !mm.is_sure() {
            e.approx = true;
        }
    }
    let mut res: Vec<MmrSummary> = out
        .into_iter()
        .map(|e| MmrSummary {
            name: playlists::describe(e.playlist, true).name,
            key: e.key,
            playlist: e.playlist,
            delta: Num(round1(e.delta)),
            games: e.games,
            approx: e.approx,
            start: e.start.map(|v| js_round(v) as i64),
            end: e.end.map(|v| js_round(v) as i64),
        })
        .collect();
    res.sort_by_key(|e| std::cmp::Reverse(e.games));
    res
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub id: String,
    pub started_at: i64,
    pub ended_at: i64,
    pub played: i64,
    pub wins: i64,
    pub losses: i64,
    pub win_rate: Option<i64>,
    pub best_win_streak: i64,
    pub worst_loss_streak: i64,
    pub ot_wins: i64,
    pub ot_losses: i64,
    pub mvps: i64,
    pub goals_for: i64,
    pub goals_against: i64,
    pub goals: Option<Num>,
    pub assists: Option<Num>,
    pub saves: Option<Num>,
    pub shots: Option<Num>,
    pub time_played_sec: i64,
    pub mmr_delta: Option<Num>,
    pub mmr_approx: bool,
    pub mmr: Vec<MmrSummary>,
    pub mode: String,
    pub modes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<bool>,
}

fn first_start(list: &[&MatchRecord]) -> i64 {
    list.first().map_or(0, |m| m.started_at.filter(|s| *s != 0).unwrap_or(m.ended_at))
}

/// Résumé d'une session (une ligne de la liste, et la base des comparaisons).
pub fn session_summary(session_id: &str, session_started_at: i64, list: &[&MatchRecord]) -> SessionSummary {
    let st = stats::compute(list.iter().copied());
    let mmr = mmr_of(list);
    let modes = modes_of(list);
    SessionSummary {
        id: session_id.to_owned(),
        started_at: if list.is_empty() { session_started_at } else { session_started_at.min(first_start(list)) },
        ended_at: list.last().map_or(session_started_at, |m| m.ended_at),
        played: st.played,
        wins: st.wins,
        losses: st.losses,
        win_rate: (st.played != 0).then_some(st.win_rate),
        best_win_streak: st.best_win_streak,
        worst_loss_streak: st.worst_loss_streak,
        ot_wins: st.ot_wins,
        ot_losses: st.ot_losses,
        mvps: st.mvps,
        goals_for: st.goals_for,
        goals_against: st.goals_against,
        goals: per(list, "goals"),
        assists: per(list, "assists"),
        saves: per(list, "saves"),
        shots: per(list, "shots"),
        time_played_sec: st.time_played_sec,
        mmr_delta: (!mmr.is_empty()).then(|| Num(round1(mmr.iter().map(|e| e.delta.0).sum()))),
        mmr_approx: mmr.iter().any(|e| e.approx),
        mmr,
        mode: modes.first().map(|m| m.name.clone()).unwrap_or_default(),
        modes: modes.len() as i64,
        current: None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Average {
    pub id: &'static str,
    pub sessions: i64,
    pub played: Option<Num>,
    pub wins: Option<Num>,
    pub losses: Option<Num>,
    pub win_rate: Option<i64>,
    pub best_win_streak: Option<Num>,
    pub worst_loss_streak: Option<Num>,
    pub mvps: Option<Num>,
    pub goals: Option<Num>,
    pub assists: Option<Num>,
    pub saves: Option<Num>,
    pub shots: Option<Num>,
    pub time_played_sec: i64,
    pub mmr_delta: Option<Num>,
}

/// « Ma moyenne » : la session type, sur toutes les sessions jouées.
pub fn average(list: &[SessionSummary]) -> Option<Average> {
    if list.is_empty() {
        return None;
    }
    let mean = |f: &dyn Fn(&SessionSummary) -> Option<f64>| {
        let vs: Vec<f64> = list.iter().filter_map(f).collect();
        (!vs.is_empty()).then(|| round1(vs.iter().sum::<f64>() / vs.len() as f64))
    };
    let n = |v: Option<f64>| v.map(Num);
    let wins: i64 = list.iter().map(|s| s.wins).sum();
    let played: i64 = list.iter().map(|s| s.played).sum();
    Some(Average {
        id: "average",
        sessions: list.len() as i64,
        played: n(mean(&|s| Some(s.played as f64))),
        wins: n(mean(&|s| Some(s.wins as f64))),
        losses: n(mean(&|s| Some(s.losses as f64))),
        win_rate: pct(wins, played),
        best_win_streak: n(mean(&|s| Some(s.best_win_streak as f64))),
        worst_loss_streak: n(mean(&|s| Some(s.worst_loss_streak as f64))),
        mvps: n(mean(&|s| Some(s.mvps as f64))),
        goals: n(mean(&|s| s.goals.map(|x| x.0))),
        assists: n(mean(&|s| s.assists.map(|x| x.0))),
        saves: n(mean(&|s| s.saves.map(|x| x.0))),
        shots: n(mean(&|s| s.shots.map(|x| x.0))),
        time_played_sec: js_round(mean(&|s| Some(s.time_played_sec as f64)).unwrap_or(0.0)) as i64,
        mmr_delta: n(mean(&|s| s.mmr_delta.map(|x| x.0))),
    })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionsList {
    pub current: String,
    pub total: i64,
    pub sessions: Vec<SessionSummary>,
    pub average: Option<Average>,
}

fn group_by_session(matches: &[MatchRecord]) -> Vec<(Option<&str>, Vec<&MatchRecord>)> {
    let mut out: Vec<(Option<&str>, Vec<&MatchRecord>)> = Vec::new();
    let mut index: HashMap<Option<&str>, usize> = HashMap::new();
    for m in matches {
        let k = m.session_id.as_deref();
        let i = *index.entry(k).or_insert_with(|| {
            out.push((k, Vec::new()));
            out.len() - 1
        });
        out[i].1.push(m);
    }
    out
}

fn known_session<'a>(store: &'a Store, id: Option<&str>) -> Option<&'a Session> {
    store.data.sessions.iter().find(|s| Some(s.id.as_str()) == id)
}

/// Sessions qui ont au moins une partie, de la plus récente à la plus ancienne.
pub fn sessions(store: &Store, limit: usize) -> SessionsList {
    let mut out: Vec<SessionSummary> = group_by_session(&store.data.matches)
        .into_iter()
        .map(|(id, list)| {
            // (les très vieilles sessions ne sont plus dans la liste : leurs parties suffisent à les décrire)
            let started = known_session(store, id).map_or_else(|| first_start(&list), |s| s.started_at);
            session_summary(id.unwrap_or(""), started, &list)
        })
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.ended_at));
    let cur = store.current_session_id().to_owned();
    let average = average(&out);
    SessionsList {
        total: out.len() as i64,
        sessions: out
            .into_iter()
            .take(limit)
            .map(|mut s| {
                s.current = Some(s.id == cur);
                s
            })
            .collect(),
        current: cur,
        average,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionDetail {
    pub summary: SessionSummary,
    pub overview: Overview,
    pub modes: Vec<ModeStats>,
    pub player: String,
}

pub fn session_detail(store: &Store, id: &str) -> Option<SessionDetail> {
    let list: Vec<&MatchRecord> = store.data.matches.iter().filter(|m| m.session_id.as_deref() == Some(id)).collect();
    if list.is_empty() {
        return None;
    }
    let started = known_session(store, Some(id)).map_or_else(|| first_start(&list), |s| s.started_at);
    let mut summary = session_summary(id, started, &list);
    summary.current = Some(id == store.current_session_id());
    let player = list.iter().rev().find_map(|m| m.me.as_ref().filter(|me| !me.name.is_empty()).map(|me| me.name.clone())).unwrap_or_default();
    Some(SessionDetail { summary, overview: overview(&list), modes: modes_of(&list), player })
}

// ---------------------------------------------------------------- évolution du MMR

/// Rappel pour chaque vraie valeur de MMR : (clé, playlist, mmr, date).
pub type SampleFn<'a> = dyn FnMut(&str, Option<i64>, f64, i64) + 'a;

/// Ce dont la courbe a besoin du suivi du MMR.
pub trait MmrSource {
    /// Le mode est-il suivi (classé, ou occasionnel si activé) ?
    fn tracks(&self, playlist: Option<i64>) -> bool;
    /// Valeur actuelle d'une clé `compte|playlist` : (valeur, estimation en attente de la vraie valeur).
    fn current(&self, key: &str) -> Option<(f64, bool)>;
    /// Vraies valeurs lues dans le journal du jeu : (clé, playlist, mmr, date).
    fn for_each_sample(&self, f: &mut SampleFn<'_>);
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Point {
    pub at: i64,
    pub mmr: Num,
    pub real: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approx: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    pub key: String,
    pub playlist: Option<i64>,
    pub name: String,
    pub points: Vec<Point>,
    pub start: i64,
    pub current: i64,
    pub current_approx: bool,
    pub min: i64,
    pub max: i64,
    pub peak_at: i64,
    pub delta: i64,
}

/// Une courbe par mode suivi : les vraies valeurs lues dans le journal du jeu, complétées par la valeur
/// après chaque partie quand elle est connue (approx = estimation en attente de la vraie valeur).
pub fn mmr_series(store: &Store, mmr: &dyn MmrSource, account_id: Option<&str>, range: &str, now: i64, max_points: usize) -> Vec<Series> {
    // (session = depuis le début de la session en cours)
    let from = if range == "session" { store.session().started_at } else { range_ms(range).map_or(0, |ms| now - ms) };
    let mut keys: Vec<(String, Option<i64>, Vec<Point>)> = Vec::new();
    let mut push = |key: &str, playlist: Option<i64>, p: Point| {
        if account_id.is_some_and(|a| crate::mmr::account_of(key) != a) || !mmr.tracks(playlist) {
            return;
        }
        match keys.iter_mut().find(|k| k.0 == key) {
            Some(k) => k.2.push(p),
            None => keys.push((key.to_owned(), playlist, vec![p])),
        }
    };
    mmr.for_each_sample(&mut |key, playlist, value, at| push(key, playlist, Point { at, mmr: Num(round1(value)), real: true, approx: None, result: None }));
    for m in &store.data.matches {
        let Some(mm) = m.mmr.as_ref().filter(|x| !x.key.is_empty()) else { continue };
        let Some(after) = mm.after else { continue };
        let sure = mm.is_sure();
        push(&mm.key, mm.playlist, Point { at: m.ended_at, mmr: Num(round1(after.0)), real: sure, approx: Some(!sure), result: Some(m.result.clone()) });
    }
    let mut out: Vec<Series> = Vec::new();
    for (key, playlist, mut all) in keys {
        all.sort_by_key(|p| p.at);
        let mut pts: Vec<Point> = all.iter().filter(|p| p.at >= from).cloned().collect();
        if pts.is_empty() {
            continue;
        }
        // le point juste avant la période sert de départ : la variation affichée couvre toute la période
        let start = all.iter().rfind(|p| p.at < from).map_or(pts[0].mmr.0, |p| p.mmr.0);
        let last_val = pts[pts.len() - 1].mmr.0;
        let max = pts.iter().map(|p| p.mmr.0).fold(f64::NEG_INFINITY, f64::max);
        let min = pts.iter().map(|p| p.mmr.0).fold(f64::INFINITY, f64::min);
        let (top, low) = (pts.iter().position(|p| p.mmr.0 == max).unwrap_or(0), pts.iter().position(|p| p.mmr.0 == min).unwrap_or(0));
        let peak_at = pts[top].at;
        if pts.len() > max_points {
            // courbe allégée, qui garde toujours le plus haut, le plus bas et le dernier point
            let step = pts.len() as f64 / max_points as f64;
            let last = pts.len() - 1;
            let mut keep: Vec<usize> = (0..max_points).map(|i| last.min(js_round(i as f64 * step) as usize)).chain([top, low, last]).collect();
            keep.sort_unstable();
            keep.dedup();
            pts = keep.into_iter().map(|i| pts[i].clone()).collect();
        }
        let cur = mmr.current(&key);
        out.push(Series {
            name: playlists::describe(playlist, true).name,
            current: js_round(cur.map_or(last_val, |c| c.0)) as i64,
            current_approx: cur.is_some_and(|c| c.1),
            min: js_round(min) as i64,
            max: js_round(max) as i64,
            peak_at,
            delta: js_round(cur.map_or(last_val, |c| c.0) - start) as i64,
            start: js_round(start) as i64,
            key,
            playlist,
            points: pts,
        });
    }
    out.sort_by(|a, b| b.points.last().map(|p| p.at).cmp(&a.points.last().map(|p| p.at)));
    out
}

// ---------------------------------------------------------------- export

fn csv_cell(s: String) -> String {
    let first = s.chars().next();
    let numeric = {
        let t = s.strip_prefix('-').unwrap_or(&s);
        let (int, frac) = t.split_once('.').map_or((t, None), |(a, b)| (a, Some(b)));
        !int.is_empty() && int.bytes().all(|b| b.is_ascii_digit()) && frac.is_none_or(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))
    };
    // (un tableur ne doit jamais prendre une cellule pour une formule)
    let s = if matches!(first, Some('=' | '+' | '-' | '@' | '\t' | '\r')) && !numeric { format!("'{s}") } else { s };
    if s.contains(['"', ',', '\n', ';']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

/// Export CSV de l'historique (BOM UTF-8, fins de ligne CRLF, comme la v2).
pub fn csv(list: &[&MatchRecord]) -> String {
    const COLS: [&str; 18] = [
        "date",
        "result",
        "overtime",
        "left",
        "score_for",
        "score_against",
        "mode",
        "ranked",
        "arena",
        "duration_sec",
        "mvp",
        "goals",
        "assists",
        "saves",
        "shots",
        "mmr_change",
        "mmr_after",
        "mmr_status",
    ];
    let b = |v: bool| if v { "1" } else { "0" }.to_owned();
    let opt = |v: Option<i64>| v.map(|x| x.to_string()).unwrap_or_default();
    let mut out = String::from("\u{feff}");
    out.push_str(&COLS.join(","));
    out.push_str("\r\n");
    let rows: Vec<String> = list
        .iter()
        .map(|m| {
            let me = m.me.as_ref();
            [
                iso_string(m.ended_at),
                m.result.clone(),
                b(m.overtime),
                b(m.abandon()),
                if m.manual { String::new() } else { opt(m.score_for) },
                if m.manual { String::new() } else { opt(m.score_against) },
                playlists::label(m),
                b(m.ranked()),
                m.arena.clone().unwrap_or_default(),
                m.duration_sec.filter(|d| *d != 0).map(|d| d.to_string()).unwrap_or_default(),
                b(m.mvp()),
                me.map(|x| x.goals.to_string()).unwrap_or_default(),
                me.map(|x| x.assists.to_string()).unwrap_or_default(),
                me.map(|x| x.saves.to_string()).unwrap_or_default(),
                me.map(|x| x.shots.to_string()).unwrap_or_default(),
                m.mmr.as_ref().map(|x| js_num_str(x.delta.0)).unwrap_or_default(),
                m.mmr.as_ref().and_then(|x| x.after).map(|a| js_num_str(a.0)).unwrap_or_default(),
                m.mmr.as_ref().map(|x| x.status.clone()).unwrap_or_default(),
            ]
            .into_iter()
            .map(csv_cell)
            .collect::<Vec<_>>()
            .join(",")
        })
        .collect();
    out.push_str(&rows.join("\r\n"));
    out.push_str("\r\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_thread_lang};
    use crate::mmr::MmrTracker;
    use crate::record::MeStats;
    use crate::rl_log_watcher::MmrSample;
    use crate::store::tests::TmpDir;
    use crate::vault::Vault;

    const ACC: &str = "Steam|76561190000000002|0";
    const T0: i64 = 1_788_285_600_000; // Date.UTC(2026, 8, 1, 18, 0, 0)
    const MIN: i64 = 60_000;

    #[derive(Default)]
    struct O {
        sf: Option<i64>,
        sa: Option<i64>,
        ot: bool,
        ab: bool,
        pl: Option<i64>,
        goals: Option<i64>,
    }

    struct Setup {
        _dir: TmpDir,
        store: Store,
        mmr: MmrTracker,
        t: i64,
        n: usize,
    }

    impl Setup {
        fn new() -> Setup {
            set_thread_lang(Some(Lang::En));
            let dir = TmpDir::new();
            let mut store = Store::open(&dir.0, Vault::none());
            store.session_mut().started_at = T0;
            let mmr = MmrTracker::new(&mut store);
            Setup { _dir: dir, store, mmr, t: T0, n: 0 }
        }
        /// Vraie valeur de MMR lue 30 s plus tard.
        fn sample(&mut self, value: f64) {
            self.t += 30_000;
            let s =
                MmrSample { account_id: ACC.into(), account_name: "Nitro_42".into(), playlist: 11, mu: (value - 100.0) / 20.0, mmr: value, tier: None, party_size: None, at: Some(self.t), secs: None };
            self.mmr.on_sample(&mut self.store, &s);
        }
        fn series_max(&self, max_points: usize) -> Vec<Series> {
            mmr_series(&self.store, &self.mmr.view(&self.store), None, "all", self.t, max_points)
        }
        fn series(&self, account_id: Option<&str>, range: &str) -> Vec<Series> {
            mmr_series(&self.store, &self.mmr.view(&self.store), account_id, range, self.t, 400)
        }
        fn add(&mut self, result: &str, o: O) -> &MatchRecord {
            self.t += 2 * MIN + 6 * MIN;
            self.n += 1;
            let win = result == "W";
            let r = MatchRecord {
                id: format!("m{}", self.n),
                started_at: Some(self.t - 6 * MIN),
                ended_at: self.t,
                duration_sec: Some(360),
                result: result.into(),
                overtime: o.ot,
                abandon: Some(o.ab),
                score_for: Some(o.sf.unwrap_or(if win { 3 } else { 1 })),
                score_against: Some(o.sa.unwrap_or(if win { 1 } else { 2 })),
                playlist_id: Some(o.pl.unwrap_or(11)),
                category: Some("ranked".into()),
                ranked: Some(true),
                me: Some(MeStats { id: Some(ACC.into()), name: "Nitro_42".into(), goals: o.goals.unwrap_or(1), assists: 1, saves: 2, shots: 4, score: 300, demos: 0 }),
                ..Default::default()
            };
            let id = r.id.clone();
            self.store.add_match(r);
            self.mmr.on_match(&mut self.store, &id, false);
            self.store.get_match(&id).unwrap()
        }
        fn w(&mut self, results: &[&str]) {
            for r in results {
                self.add(r, O::default());
            }
        }
        fn new_session(&mut self, gap_hours: i64) {
            self.t += gap_hours * 3_600_000;
            self.store.new_session();
            self.store.session_mut().started_at = self.t;
        }
        fn all(&self) -> Vec<&MatchRecord> {
            self.store.data.matches.iter().collect()
        }
    }

    #[test]
    fn vue_d_ensemble_bilan_moyennes_apres_victoire_defaite() {
        let mut s = Setup::new();
        s.w(&["W", "W", "L", "W", "L", "L"]);
        let o = overview(&s.all());
        assert_eq!((o.stats.wins, o.stats.losses, o.stats.win_rate), (3, 3, 50));
        assert_eq!((o.stats.best_win_streak, o.stats.worst_loss_streak, o.stats.streak), (2, 2, -2));
        assert_eq!(o.per_match.goals, Some(Num(1.0)));
        assert_eq!(o.per_match.saves, Some(Num(2.0)));
        assert_eq!(o.shot_pct, Some(25));
        // après une victoire : W→W, W→L, W→L = 1 sur 3 ; après une défaite : L→W, L→L = 1 sur 2
        assert_eq!((o.after_win.played, o.after_win.wins, o.after_win.win_rate), (3, 1, Some(33)));
        assert_eq!((o.after_loss.played, o.after_loss.wins, o.after_loss.win_rate), (2, 1, Some(50)));
        assert_eq!(o.best_win.as_ref().unwrap().n, 2);
        assert_eq!(o.worst_loss.as_ref().unwrap().n, 2);
        assert_eq!(o.results.len(), 6);
        assert_eq!(o.results[5].r, "L");
        let j = serde_json::to_value(&o).unwrap();
        assert!(j.get("last").is_none() && j["afterWin"]["winRate"] == 33 && j["perMatch"]["goals"] == 1);
    }

    #[test]
    fn vue_d_ensemble_serrees_larges_prolongations() {
        let mut s = Setup::new();
        s.add("W", O { sf: Some(2), sa: Some(1), ..Default::default() });
        s.add("W", O { sf: Some(5), sa: Some(1), ..Default::default() });
        s.add("L", O { sf: Some(1), sa: Some(2), ot: true, ..Default::default() });
        s.add("L", O { sf: Some(0), sa: Some(4), ..Default::default() });
        s.add("L", O { sf: Some(0), sa: Some(1), ab: true, ..Default::default() }); // ni serrée ni large
        let o = overview(&s.all());
        assert_eq!((o.close.played, o.close.wins, o.close.win_rate), (2, 1, Some(50)));
        assert_eq!((o.wide.played, o.wide.wins), (2, 1));
        assert_eq!((o.overtime.played, o.overtime.wins, o.overtime.win_rate), (1, 0, Some(0)));
        assert_eq!(o.goal_diff, 8 - 9);
    }

    #[test]
    fn au_fil_de_la_session_le_rang_repart_a_1() {
        let mut s = Setup::new();
        s.w(&["W", "W", "W", "L", "L"]);
        s.new_session(20);
        s.w(&["L", "W", "W", "L"]);
        let o = overview(&s.all());
        let b = &o.by_position;
        assert_eq!((b[0].wl.played, b[0].wl.wins, b[0].wl.win_rate), (6, 5, Some(83)));
        assert_eq!((b[1].wl.played, b[1].wl.wins), (3, 0));
        assert_eq!((b[3].wl.played, b[3].wl.win_rate), (0, None));
        // « après une défaite » ne saute pas d'une session à l'autre
        assert_eq!(o.after_loss.played, 2);
        let j = serde_json::to_value(&o).unwrap();
        assert!(j["byPosition"][3]["to"].is_null() && j["byPosition"][3]["winRate"].is_null() && j["byPosition"][0]["from"] == 1);
    }

    #[test]
    fn selection_par_periode_et_par_mode() {
        let mut s = Setup::new();
        s.add("W", O::default());
        s.add("L", O { pl: Some(13), ..Default::default() });
        s.new_session(24 * 10);
        s.add("W", O::default());
        s.add("W", O { pl: Some(13), ..Default::default() });
        let now = s.t;
        let all = select(&s.store, "all", "all", now);
        assert_eq!(all.list.len(), 4);
        assert_eq!(all.modes.iter().map(|m| (m.key.as_str(), m.played)).collect::<Vec<_>>(), vec![("11", 2), ("13", 2)]);
        assert_eq!(all.modes[0].name, "2v2 Ranked");
        assert_eq!(select(&s.store, "7d", "all", now).list.len(), 2);
        assert_eq!(select(&s.store, "session", "all", now).list.len(), 2);
        let threes = select(&s.store, "all", "13", now);
        assert_eq!(threes.list.iter().map(|m| m.result.as_str()).collect::<Vec<_>>(), vec!["L", "W"]);
        assert_eq!(threes.modes.len(), 2, "la liste des modes reste complète quand on filtre");
    }

    #[test]
    fn sessions_du_plus_recent_au_plus_ancien_et_moyenne() {
        let mut s = Setup::new();
        s.sample(1000.0);
        s.w(&["W", "W", "L"]);
        s.sample(1012.0);
        s.new_session(20);
        for r in ["L", "L", "L", "W"] {
            s.add(r, O { goals: Some(2), ..Default::default() });
        }
        s.sample(990.0);
        s.new_session(20); // session vide : elle n'apparaît pas
        let r = sessions(&s.store, 100);
        assert_eq!(r.total, 2);
        let (b, a) = (&r.sessions[0], &r.sessions[1]);
        assert_eq!((a.played, a.wins, a.losses, a.win_rate, a.best_win_streak), (3, 2, 1, Some(67), 2));
        assert_eq!((b.played, b.wins, b.losses, b.win_rate, b.worst_loss_streak), (4, 1, 3, Some(25), 3));
        assert_eq!(a.mmr_delta.map(|d| js_round(d.0)), Some(12.0), "variation réelle répartie sur les parties");
        assert_eq!(b.mmr_delta.map(|d| js_round(d.0)), Some(-22.0));
        assert!(!a.mmr_approx);
        assert_eq!(b.goals, Some(Num(2.0)));
        assert_eq!(a.mode, "2v2 Ranked");
        assert_eq!(a.time_played_sec, 3 * 360);
        assert!(b.started_at > a.ended_at);
        assert_eq!((a.current, b.current), (Some(false), Some(false)));
        let avg = r.average.unwrap();
        assert_eq!(avg.sessions, 2);
        assert_eq!(avg.played, Some(Num(3.5)));
        assert_eq!(avg.win_rate, Some(43), "3 victoires sur 7");
        assert_eq!(avg.mmr_delta.map(|d| js_round(d.0)), Some(-5.0));
    }

    #[test]
    fn sessions_sans_vraie_valeur_mmr_estime() {
        let mut s = Setup::new();
        s.w(&["W", "W", "L"]);
        let r = sessions(&s.store, 100);
        let a = &r.sessions[0];
        assert_eq!(a.mmr_delta, Some(Num(10.0)), "estimations par défaut : +10 +10 -10");
        assert!(a.mmr_approx);
        assert_eq!(a.mmr.len(), 1);
        assert_eq!((a.mmr[0].name.as_str(), a.mmr[0].games, a.mmr[0].start, a.mmr[0].end), ("2v2 Ranked", 3, None, None));
    }

    #[test]
    fn evolution_du_mmr_vraies_valeurs_et_valeur_apres_chaque_partie() {
        let mut s = Setup::new();
        s.sample(1000.0);
        s.add("W", O::default());
        s.sample(1015.0);
        s.add("L", O::default());
        s.sample(1004.0);
        s.add("W", O::default()); // pas encore de vraie valeur : estimation
        let list = s.series(Some(ACC), "all");
        assert_eq!(list.len(), 1);
        let x = &list[0];
        assert_eq!(x.name, "2v2 Ranked");
        assert_eq!(x.start, 1000);
        assert_eq!(x.points[0].mmr, Num(1000.0));
        let last = x.points.last().unwrap();
        assert_eq!(last.approx, Some(true));
        assert!(x.current_approx);
        assert!(x.current > 1004);
        assert!(x.max >= 1015);
        assert_eq!(x.delta, x.current - 1000);
        assert!(x.points.windows(2).all(|w| w[1].at >= w[0].at), "ordre chronologique");
        // un autre compte : rien
        assert!(s.series(Some("Epic|x|0"), "all").is_empty());
        // tous les comptes
        assert_eq!(s.series(None, "all").len(), 1);
        let j = serde_json::to_value(x).unwrap();
        assert_eq!(j["points"][0], serde_json::json!({ "at": T0 + 30_000, "mmr": 1000, "real": true }));
        assert_eq!(j["currentApprox"], true);
    }

    #[test]
    fn evolution_du_mmr_la_periode_garde_le_point_de_depart_d_avant() {
        let mut s = Setup::new();
        s.sample(900.0);
        s.add("W", O::default());
        s.sample(915.0);
        s.new_session(24 * 20);
        s.add("W", O::default());
        s.sample(930.0);
        let list = s.series(Some(ACC), "7d");
        let x = &list[0];
        assert_eq!(x.start, 915, "valeur connue juste avant la période");
        assert_eq!(x.delta, 15);
        assert!(x.points.iter().all(|p| p.at >= s.t - 7 * DAY));
        // depuis le début de la session en cours
        let sess = s.series(Some(ACC), "session");
        assert_eq!((sess[0].start, sess[0].delta, sess[0].current_approx), (915, 15, false));
    }

    #[test]
    fn detail_d_une_session() {
        let mut s = Setup::new();
        s.w(&["W", "L", "W"]);
        let id = s.store.current_session_id().to_owned();
        let d = session_detail(&s.store, &id).unwrap();
        assert_eq!(d.summary.current, Some(true));
        assert_eq!(d.summary.played, 3);
        assert_eq!(d.overview.results.len(), 3);
        assert_eq!(d.modes[0].played, 3);
        assert_eq!(d.player, "Nitro_42");
        assert!(session_detail(&s.store, "nope").is_none());
    }

    #[test]
    fn export_csv_entete_lignes_cellules_protegees() {
        let mut s = Setup::new();
        s.add("W", O { ot: true, ..Default::default() });
        s.add("L", O::default());
        s.store.data.matches[1].arena = Some("=HYPERLINK(\"http://x\")".into());
        let text = csv(&s.all());
        assert!(text.starts_with('\u{feff}'));
        let lines: Vec<&str> = text.trim_start_matches('\u{feff}').trim().split("\r\n").collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("date,result,overtime"));
        assert!(lines[1].contains(",W,1,0,3,1,2v2 Ranked,1,"), "{}", lines[1]);
        assert!(lines[2].contains("\"'=HYPERLINK(\"\"http://x\"\")\""), "pas de formule exécutable dans un tableur");
        assert_eq!(csv_cell("-12.5".into()), "-12.5");
        assert_eq!(csv_cell("-x".into()), "'-x");
    }

    #[test]
    fn courbe_allegee_garde_le_pic_et_le_creux() {
        let mut s = Setup::new();
        for i in 0..60 {
            s.sample(match i {
                31 => 950.0,
                44 => 610.0,
                _ => 800.0 + f64::from(i % 3),
            });
        }
        let (full, light) = (s.series_max(400).remove(0), s.series_max(7).remove(0));
        assert_eq!((light.max, light.min, light.peak_at), (950, 610, full.peak_at));
        assert!(light.points.len() <= 10 && light.points.iter().any(|p| p.at == light.peak_at));
        assert_eq!(light.points.last(), full.points.last());
    }
}
