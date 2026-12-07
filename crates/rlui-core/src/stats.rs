//! Statistiques d'une liste de parties (ordre chronologique) : bilan, séries, buts…

use crate::playlists;
use crate::record::MatchRecord;
use crate::util::js_round;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LastResult {
    pub id: String,
    pub result: String,
    pub ot: bool,
    pub abandon: bool,
    pub manual: bool,
    pub score: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub wins: i64,
    pub losses: i64,
    pub played: i64,
    pub win_rate: i64,
    /// > 0 série de victoires, < 0 série de défaites
    pub streak: i64,
    pub best_win_streak: i64,
    pub worst_loss_streak: i64,
    pub ot_wins: i64,
    pub ot_losses: i64,
    pub abandons: i64,
    pub mvps: i64,
    pub goals_for: i64,
    pub goals_against: i64,
    pub my_goals: i64,
    pub my_assists: i64,
    pub my_saves: i64,
    pub my_shots: i64,
    pub time_played_sec: i64,
    /// Les 20 dernières parties (absent des vues d'ensemble).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<Vec<LastResult>>,
}

/// `Math.round(w / n * 100)` (0 si aucune partie).
pub fn win_rate(wins: i64, played: i64) -> i64 {
    if played == 0 { 0 } else { js_round(wins as f64 / played as f64 * 100.0) as i64 }
}

pub fn compute<'a>(records: impl IntoIterator<Item = &'a MatchRecord>) -> Stats {
    let mut s = Stats::default();
    let mut cur: i64 = 0;
    let mut last: VecDeque<&MatchRecord> = VecDeque::with_capacity(21);
    for r in records {
        let win = r.is_win();
        if win {
            s.wins += 1
        } else {
            s.losses += 1
        }
        if r.overtime {
            if win { s.ot_wins += 1 } else { s.ot_losses += 1 }
        }
        if r.abandon() {
            s.abandons += 1;
        }
        if r.mvp() {
            s.mvps += 1;
        }
        if let Some(f) = r.score_for {
            s.goals_for += f;
        }
        if let Some(a) = r.score_against {
            s.goals_against += a;
        }
        if let Some(me) = &r.me {
            s.my_goals += me.goals;
            s.my_assists += me.assists;
            s.my_saves += me.saves;
            s.my_shots += me.shots;
        }
        if let Some(d) = r.duration_sec {
            s.time_played_sec += d;
        }
        cur = if win {
            if cur > 0 { cur + 1 } else { 1 }
        } else if cur < 0 {
            cur - 1
        } else {
            -1
        };
        s.best_win_streak = s.best_win_streak.max(cur);
        s.worst_loss_streak = s.worst_loss_streak.max(-cur);
        last.push_back(r);
        if last.len() > 20 {
            last.pop_front();
        }
    }
    s.played = s.wins + s.losses;
    s.win_rate = win_rate(s.wins, s.played);
    s.streak = cur;
    s.last = Some(
        last.iter()
            .map(|r| LastResult {
                id: r.id.clone(),
                result: r.result.clone(),
                ot: r.overtime,
                abandon: r.abandon(),
                manual: r.manual,
                score: match r.score_for {
                    Some(f) => format!("{f}-{}", r.score_against.map_or("undefined".into(), |a| a.to_string())),
                    None => String::new(),
                },
            })
            .collect(),
    );
    s
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistStats {
    pub name: String,
    pub wins: i64,
    pub losses: i64,
    pub win_rate: i64,
    pub played: i64,
}

/// Répartition par mode pour l'historique global (du plus joué au moins joué).
pub fn by_playlist<'a>(records: impl IntoIterator<Item = &'a MatchRecord>) -> Vec<PlaylistStats> {
    let mut order: Vec<(String, Vec<&MatchRecord>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for r in records {
        let key = playlists::label(r);
        let i = *index.entry(key.clone()).or_insert_with(|| {
            order.push((key, Vec::new()));
            order.len() - 1
        });
        order[i].1.push(r);
    }
    let mut out: Vec<PlaylistStats> = order
        .into_iter()
        .map(|(name, rs)| {
            let st = compute(rs);
            PlaylistStats { name, wins: st.wins, losses: st.losses, win_rate: st.win_rate, played: st.played }
        })
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.played));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(result: &str, ot: bool) -> MatchRecord {
        MatchRecord { id: format!("{result}{ot}"), result: result.into(), overtime: ot, score_for: Some(2), score_against: Some(1), duration_sec: Some(300), ..Default::default() }
    }

    #[test]
    fn bilan_et_series() {
        let rs = [rec("W", false), rec("W", true), rec("L", false), rec("L", true), rec("L", false), rec("W", false)];
        let s = compute(&rs);
        assert_eq!((s.wins, s.losses, s.played, s.win_rate), (3, 3, 6, 50));
        assert_eq!((s.streak, s.best_win_streak, s.worst_loss_streak), (1, 2, 3));
        assert_eq!((s.ot_wins, s.ot_losses), (1, 1));
        assert_eq!((s.goals_for, s.time_played_sec), (12, 1800));
        assert_eq!(s.last.as_ref().unwrap().len(), 6);
        assert_eq!(s.last.as_ref().unwrap()[0].score, "2-1");
        let empty = compute(&[]);
        assert_eq!((empty.played, empty.win_rate, empty.streak), (0, 0, 0));
        assert_eq!(win_rate(2, 3), 67);
    }

    #[test]
    fn json_comme_la_v2() {
        let v = serde_json::to_value(compute(&[rec("W", false)])).unwrap();
        assert_eq!(v["winRate"], 100);
        assert_eq!(v["last"][0]["ot"], false);
        assert!(v.get("bestWinStreak").is_some());
    }
}
