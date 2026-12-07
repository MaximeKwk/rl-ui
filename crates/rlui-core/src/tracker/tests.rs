//! Tests du suivi des parties (port de `test/tracker.test.js` et de la partie suivi de `test/reliability.test.js`).

use serde_json::{Value, json};

use super::*;
use crate::i18n::{Lang, set_thread_lang};
use crate::scenarios::{self, DEFAULT_ME_ID, Guid, Opts, Scenario};
use crate::stats;
use crate::store::tests::TmpDir;
use crate::vault::Vault;

struct FakeLog {
    account: Option<Account>,
    playlist: Option<i64>,
}

impl LogInfo for FakeLog {
    fn account(&self) -> Option<&Account> {
        self.account.as_ref()
    }
    fn playlist_for(&self, _since_ms: i64) -> Option<i64> {
        self.playlist
    }
}

#[derive(Default)]
struct Out {
    results: Vec<MatchRecord>,
    overtimes: Vec<Summary>,
    goals: Vec<GoalEvent>,
    logs: Vec<String>,
    corrected: Vec<(MatchRecord, Before)>,
    decisions: Vec<Decision>,
}

struct Rig {
    store: Store,
    log: FakeLog,
    tracker: Tracker,
    clock: i64,
    out: Out,
    _dir: TmpDir,
}

fn me_account() -> Account {
    Account { name: "Zoxam".into(), id: DEFAULT_ME_ID.into(), platform: "Steam".into(), at: None }
}

struct Setup {
    account: Option<Account>,
    playlist: Option<i64>,
    settings: Value,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup { account: Some(me_account()), playlist: Some(11), settings: json!({}) }
    }
}

fn rig(s: Setup) -> Rig {
    set_thread_lang(Some(Lang::En));
    let dir = TmpDir::new();
    let mut store = Store::open(&dir.0, Vault::none());
    store.patch_settings(&s.settings);
    Rig { store, log: FakeLog { account: s.account, playlist: s.playlist }, tracker: Tracker::new(), clock: 1_000_000, out: Out::default(), _dir: dir }
}

fn setup() -> Rig {
    rig(Setup::default())
}

fn sc(kind: &str) -> Scenario {
    scenarios::build(kind, &Opts::default()).unwrap()
}

fn sc_with(kind: &str, opts: Opts) -> Scenario {
    scenarios::build(kind, &opts).unwrap()
}

fn with_guid(g: &str) -> Opts {
    Opts { guid: Guid::Fixed(g.into()), ..Opts::default() }
}

impl Rig {
    fn handle(&mut self, event: &str, data: Value) {
        let mut cx = Ctx { store: &mut self.store, log: Some(&self.log), now: self.clock };
        self.tracker.handle(&mut cx, event, &data);
        self.collect();
    }
    fn play(&mut self, sc: &Scenario) {
        self.play_until(sc, None);
    }
    fn play_until(&mut self, sc: &Scenario, until: Option<&str>) {
        let base = self.clock;
        for e in &sc.events {
            if until == Some(e.event) {
                break;
            }
            self.clock = base + js_round(e.t * 1000.0) as i64;
            self.handle(e.event, e.data.clone());
        }
        self.clock += 1000;
    }
    fn set_identity(&mut self, key: &str) -> bool {
        let mut cx = Ctx { store: &mut self.store, log: Some(&self.log), now: self.clock };
        let ok = self.tracker.set_identity(&mut cx, key);
        self.collect();
        ok
    }
    fn on_disconnected(&mut self) {
        let mut cx = Ctx { store: &mut self.store, log: Some(&self.log), now: self.clock };
        self.tracker.on_disconnected(&mut cx);
        self.collect();
    }
    fn shutdown(&mut self) {
        let mut cx = Ctx { store: &mut self.store, log: Some(&self.log), now: self.clock };
        self.tracker.shutdown(&mut cx);
        self.collect();
    }
    fn tick(&mut self) {
        let mut cx = Ctx { store: &mut self.store, log: Some(&self.log), now: self.clock };
        self.tracker.tick(&mut cx);
        self.collect();
    }
    fn collect(&mut self) {
        for e in self.tracker.drain_events() {
            match e {
                TrackerEvent::Result(r) => self.out.results.push(*r),
                TrackerEvent::Overtime(o) => self.out.overtimes.push(o),
                TrackerEvent::Goal(g) => self.out.goals.push(g),
                TrackerEvent::Log(l) => self.out.logs.push(l),
                TrackerEvent::Corrected(r, b) => self.out.corrected.push((*r, b)),
                TrackerEvent::Decision(d) => self.out.decisions.push(*d),
                _ => {}
            }
        }
    }
    fn last(&self) -> &Decision {
        self.out.decisions.last().expect("une décision")
    }
    fn detail(&self) -> LiveMatch {
        self.tracker.live(&self.store).detail.expect("une partie")
    }
    fn known_ids(&self) -> Vec<Value> {
        self.store.settings()["identity"]["knownIds"].as_array().cloned().unwrap_or_default()
    }
}

fn p(name: &str, id: &str, team: i64, shortcut: i64, score: i64) -> Value {
    json!({ "Name": name, "PrimaryId": id, "TeamNum": team, "Shortcut": shortcut, "Score": score })
}

fn teams(a: i64, b: i64) -> Value {
    json!([{ "TeamNum": 0, "Score": a, "Name": "Bleu" }, { "TeamNum": 1, "Score": b, "Name": "Orange" }])
}

// ------------------------------------------------------------------ tracker.test.js

#[test]
fn victoire_classique_3_1() {
    let mut t = setup();
    t.play(&sc("win"));
    assert_eq!(t.out.results.len(), 1);
    let r = &t.out.results[0];
    assert_eq!(r.result, "W");
    assert!(!r.overtime);
    assert_eq!(r.score_for, Some(3));
    assert_eq!(r.score_against, Some(1));
    assert_eq!(r.playlist_name.as_deref(), Some("2v2 Ranked"));
    assert_eq!(r.identity.as_deref(), Some("account"));
    assert_eq!(t.out.overtimes.len(), 0);
    assert_eq!(stats::compute(t.store.session_matches(None)).wins, 1);
    assert!(t.out.goals.iter().all(|g| g.tracked));
    assert_eq!(t.out.goals.len(), 4, "les faux buts de fin de replay sont ignorés");
}

#[test]
fn equipe_orange_le_resultat_suit_mon_equipe() {
    let mut t = setup();
    t.play(&sc_with("loss", Opts { my_team: 1, ..Opts::default() }));
    assert_eq!(t.out.results.len(), 1);
    // Les buts du scénario sont donnés pour l'équipe 0/1 : équipe orange = inversé
    let r = &t.out.results[0];
    assert_eq!(r.my_team, Some(1));
    assert_eq!(r.result, "W");
    assert_eq!(r.score_for, Some(2));
    assert_eq!(r.score_against, Some(1));
}

#[test]
fn defaite_1_2() {
    let mut t = setup();
    t.play(&sc("loss"));
    assert_eq!(t.out.results[0].result, "L");
    assert_eq!(t.out.results[0].score_for, Some(1));
    assert_eq!(t.out.results[0].score_against, Some(2));
}

#[test]
fn victoire_en_overtime_alerte_puis_resultat() {
    let mut t = setup();
    t.play(&sc("otwin"));
    assert_eq!(t.out.overtimes.len(), 1, "une alerte overtime");
    assert_eq!(t.out.results.len(), 1);
    let r = &t.out.results[0];
    assert_eq!(r.result, "W");
    assert!(r.overtime);
    assert_eq!(r.score_for, Some(3));
    assert_eq!(r.score_against, Some(2));
    assert!(r.ot_seconds.unwrap() >= 30, "durée OT {:?}", r.ot_seconds);
}

#[test]
fn defaite_en_overtime() {
    let mut t = setup();
    t.play(&sc("otloss"));
    assert_eq!(t.out.overtimes.len(), 1);
    assert_eq!(t.out.results[0].result, "L");
    assert!(t.out.results[0].overtime);
    assert_eq!(t.out.results[0].score_against, Some(2));
}

#[test]
fn abandon_en_classe_defaite() {
    let mut t = setup();
    t.play(&sc("abandon"));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].result, "L");
    assert_eq!(t.out.results[0].abandon, Some(true));
}

#[test]
fn abandon_en_occasionnel_non_compte() {
    let mut t = rig(Setup { playlist: Some(2), ..Setup::default() });
    t.play(&sc("abandon"));
    assert_eq!(t.out.results.len(), 0);
}

#[test]
fn abandon_compte_si_toujours() {
    let mut t = rig(Setup { playlist: Some(2), settings: json!({ "abandonAsLoss": "always" }), ..Setup::default() });
    t.play(&sc("abandon"));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].abandon, Some(true));
}

#[test]
fn forfait_adverse_victoire() {
    let mut t = setup();
    t.play(&sc("ffwin"));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].result, "W");
}

#[test]
fn spectateur_rien_n_est_compte() {
    let mut t = rig(Setup { playlist: Some(6), settings: json!({ "counting": { "private": true } }), ..Setup::default() });
    t.play(&sc("spectate"));
    assert_eq!(t.out.results.len(), 0);
    assert_eq!(t.out.overtimes.len(), 0);
    assert!(!t.tracker.live(&t.store).in_match);
}

#[test]
fn partie_privee_ignoree_par_defaut() {
    let mut t = rig(Setup { playlist: Some(6), ..Setup::default() });
    t.play(&sc("otwin"));
    assert_eq!(t.out.results.len(), 0);
    assert_eq!(t.out.overtimes.len(), 0);
}

#[test]
fn hors_ligne_ignore_par_defaut() {
    let mut t = rig(Setup { playlist: None, ..Setup::default() });
    t.play(&sc_with("win", Opts { guid: Guid::None, ..Opts::default() }));
    assert_eq!(t.out.results.len(), 0);
}

#[test]
fn pas_de_double_comptage_si_match_ended_rejoue() {
    let mut t = setup();
    let s = sc("win");
    t.play(&s);
    t.handle("MatchEnded", json!({ "MatchGuid": s.guid, "WinnerTeamNum": 0 }));
    t.play(&s);
    assert_eq!(t.out.results.len(), 1);
}

#[test]
fn identification_par_pseudo_sans_log() {
    let mut t = rig(Setup { account: None, settings: json!({ "identity": { "names": ["zoxam"] } }), ..Setup::default() });
    t.play(&sc("win"));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].identity.as_deref(), Some("name"));
}

#[test]
fn identification_par_la_camera_en_dernier_recours() {
    let mut t = rig(Setup { account: None, ..Setup::default() });
    t.play(&sc("win"));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].identity.as_deref(), Some("camera"));
    assert!(t.known_ids().is_empty(), "la caméra ne mémorise pas");
}

#[test]
fn identite_inconnue_resultat_en_attente_puis_choix_manuel() {
    let mut t = rig(Setup { account: None, settings: json!({ "identity": { "useCameraTarget": false } }), ..Setup::default() });
    let s = sc("otwin");
    for e in &s.events {
        if e.event == "MatchDestroyed" {
            break;
        }
        t.handle(e.event, e.data.clone());
    }
    assert_eq!(t.out.results.len(), 0);
    let live = t.detail();
    assert!(live.needs_identity);
    let me = live.players.iter().find(|p| p.name == "Zoxam").unwrap().key.clone();
    assert!(t.set_identity(&me));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].identity.as_deref(), Some("manual"));
    assert!(t.known_ids().contains(&json!(DEFAULT_ME_ID)), "id mémorisé");
}

#[test]
fn but_en_or_pris_en_compte_meme_si_match_ended_avant_update_state() {
    let mut t = setup();
    t.play(&sc("quickot"));
    assert_eq!(t.out.results[0].score_for, Some(1));
    assert_eq!(t.out.results[0].score_against, Some(0));
    assert!(t.out.results[0].overtime);
}

#[test]
fn mvp_calcule() {
    let mut t = setup();
    t.play(&sc_with("win", Opts { team_size: 1, ..Opts::default() }));
    assert_eq!(t.out.results[0].mvp, Some(true));
}

#[test]
fn pause_rien_n_est_compte() {
    let mut t = rig(Setup { settings: json!({ "paused": true }), ..Setup::default() });
    t.play(&sc("otwin"));
    assert_eq!(t.out.results.len(), 0);
    assert_eq!(t.out.overtimes.len(), 0);
}

#[test]
fn connexion_en_plein_overtime_pas_d_alerte_tardive() {
    let mut t = setup();
    t.handle(
        "UpdateState",
        json!({
            "MatchGuid": "ABC",
            "Players": [{ "Name": "Zoxam", "PrimaryId": DEFAULT_ME_ID, "TeamNum": 0, "Shortcut": 1, "Score": 0 }],
            "Game": { "Teams": [{ "TeamNum": 0, "Score": 1, "Name": "Blue" }, { "TeamNum": 1, "Score": 1, "Name": "Orange" }], "TimeSeconds": 74, "bOvertime": true }
        }),
    );
    assert_eq!(t.out.overtimes.len(), 0);
    t.handle("GoalScored", json!({ "MatchGuid": "ABC", "Scorer": { "Name": "X", "TeamNum": 1 } }));
    t.handle("MatchEnded", json!({ "MatchGuid": "ABC", "WinnerTeamNum": 1 }));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].result, "L");
    assert!(t.out.results[0].overtime);
    assert_eq!(t.out.results[0].score_against, Some(2));
}

#[test]
fn serie_et_stats_de_session() {
    let mut t = setup();
    for k in ["win", "otwin", "loss", "win", "win", "otloss"] {
        t.play(&sc(k));
    }
    let s = stats::compute(t.store.session_matches(None));
    assert_eq!(s.wins, 4);
    assert_eq!(s.losses, 2);
    assert_eq!(s.ot_wins, 1);
    assert_eq!(s.ot_losses, 1);
    assert_eq!(s.best_win_streak, 2);
    assert_eq!(s.streak, -1);
    assert_eq!(s.win_rate, 67);
}

#[test]
fn nouvelle_session_automatique_apres_inactivite() {
    let mut t = setup();
    t.play(&sc("win"));
    let first = t.store.current_session_id().to_owned();
    t.clock += 7 * 3_600_000;
    t.play(&sc("loss"));
    assert_ne!(t.store.current_session_id(), first);
    assert_eq!(t.store.session_matches(None).len(), 1);
}

#[test]
fn faux_goal_scored_de_fin_de_replay_ignore_meme_hors_replay() {
    let mut t = setup();
    t.handle(
        "UpdateState",
        json!({
            "MatchGuid": "G",
            "Players": [{ "Name": "Zoxam", "PrimaryId": DEFAULT_ME_ID, "TeamNum": 1, "Shortcut": 1 }],
            "Game": { "TimeSeconds": 100, "bOvertime": true, "Teams": [{ "TeamNum": 0, "Score": 1, "Name": "Bleu" }, { "TeamNum": 1, "Score": 1, "Name": "Orange" }] }
        }),
    );
    t.handle("GoalScored", json!({ "MatchGuid": "G", "GoalSpeed": 0, "GoalTime": 0, "Scorer": { "Name": "", "Shortcut": 0, "TeamNum": 0 } }));
    assert_eq!(t.detail().teams[0].score, 1);
    assert_eq!(t.tracker.winner_hint(), None);
}

#[test]
fn playlist_id_du_jeu_prioritaire_sur_le_log() {
    let mut t = rig(Setup { playlist: Some(2), ..Setup::default() });
    t.play(&sc_with("win", Opts { playlist_id: Some(13), ..Opts::default() }));
    assert_eq!(t.out.results[0].playlist_name.as_deref(), Some("3v3 Ranked"));
    assert_eq!(t.out.results[0].ranked, Some(true));
}

#[test]
fn partie_privee_detectee_par_playlist_id_du_jeu() {
    let mut t = rig(Setup { playlist: None, ..Setup::default() });
    t.play(&sc_with("otwin", Opts { playlist_id: Some(6), ..Opts::default() }));
    assert_eq!(t.out.results.len(), 0);
    assert_eq!(t.out.overtimes.len(), 0);
}

#[test]
fn donnees_reelles_format_capture_sur_le_jeu() {
    let mut t = rig(Setup { account: None, playlist: None, ..Setup::default() });
    let us = json!({
        "MatchGuid": "32BE65BE11F1BCBDC93AA89E0A64CABC",
        "Players": [
            { "Name": "Nitro_42", "PrimaryId": "Steam|76561190000000002|0", "Shortcut": 1, "TeamNum": 0, "Score": 338, "Goals": 1, "Shots": 1, "Assists": 2, "Saves": 0, "Touches": 36, "CarTouches": 16, "Demos": 0, "Loadout": ["Body_Octane"], "bHasCar": true, "Speed": 32.6, "Boost": 17 },
            { "Name": "Coequipier", "PrimaryId": "Steam|76561190000000003|0", "Shortcut": 2, "TeamNum": 0, "Score": 200, "Goals": 2 },
            { "Name": "Adversaire", "PrimaryId": "Epic|0123456789abcdef0123456789abcdef|0", "Shortcut": 5, "TeamNum": 1, "Score": 150, "Goals": 1 }
        ],
        "Game": {
            "Teams": [
                { "Name": "Bleu", "TeamNum": 0, "Score": 3, "ColorPrimary": "1873FF", "ColorSecondary": "E5E5E5" },
                { "Name": "Orange", "TeamNum": 1, "Score": 1, "ColorPrimary": "C26418", "ColorSecondary": "E5E5E5" }
            ],
            "PlaylistId": 11, "TimeSeconds": 216, "bOvertime": false, "Ball": { "Speed": 16.8, "TeamNum": 0 },
            "bReplay": false, "bHasWinner": false, "Winner": "", "Arena": "TrainStation_Night_P",
            "bHasTarget": true, "Target": { "Name": "Nitro_42", "Shortcut": 1, "TeamNum": 0 }
        }
    });
    for _ in 0..5 {
        t.handle("UpdateState", us.clone());
    }
    let live = t.detail();
    assert_eq!(live.playlist.name, "2v2 Ranked");
    assert_eq!(live.arena, "TrainStation Night");
    let me = live.me.unwrap();
    assert_eq!(me.name, "Nitro_42");
    assert_eq!(me.via, "camera");
    assert_eq!(live.teams[0].score, 3);
    assert_eq!(live.teams[0].color, "#1873FF");
}

#[test]
fn nouvelle_partie_autre_guid_pendant_une_partie_non_finie_abandon() {
    let mut t = setup();
    let base =
        |g: &str| json!({ "MatchGuid": g, "Players": [{ "Name": "Zoxam", "PrimaryId": DEFAULT_ME_ID, "TeamNum": 0, "Shortcut": 1 }], "Game": { "TimeSeconds": 200, "bOvertime": false, "Teams": [] } });
    t.handle("MatchCreated", json!({ "MatchGuid": "A" }));
    t.handle("RoundStarted", json!({ "MatchGuid": "A" }));
    t.handle("UpdateState", base("A"));
    t.handle("MatchCreated", json!({ "MatchGuid": "B" }));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].abandon, Some(true));
    assert_eq!(t.out.results[0].id, "A");
}

// ------------------------------------------------------------------ reliability.test.js : retour dans une partie quittée

#[test]
fn retour_dans_une_partie_classee_quittee_l_abandon_est_remplace() {
    let mut t = setup();
    let guid = "REJOIN01";
    t.play(&sc_with("abandon", with_guid(guid)));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].abandon, Some(true));
    assert_eq!(t.out.results[0].result, "L");
    let session = t.out.results[0].session_id.clone();

    t.play(&sc_with("win", with_guid(guid)));
    assert_eq!(t.store.data.matches.len(), 1, "toujours une seule partie");
    let r = &t.store.data.matches[0];
    assert_eq!(r.id, guid);
    assert_eq!(r.result, "W");
    assert_eq!(r.abandon, Some(false));
    assert_eq!(r.score_for, Some(3));
    assert_eq!(r.session_id, session, "reste dans sa session");
    assert_eq!(r.extra.get("rejoined"), Some(&json!(true)));
    assert_eq!(t.out.results.len(), 1, "pas de second « result »");
    assert_eq!(t.out.corrected.len(), 1);
    assert_eq!(t.out.corrected[0].1.result, "L");
    assert!(t.out.corrected[0].1.abandon);
}

#[test]
fn retour_puis_quittee_a_nouveau_l_abandon_reste_sans_doublon() {
    let mut t = setup();
    t.play(&sc_with("abandon", with_guid("REJOIN02")));
    t.play(&sc_with("abandon", with_guid("REJOIN02")));
    assert_eq!(t.store.data.matches.len(), 1);
    assert_eq!(t.store.data.matches[0].abandon, Some(true));
    assert_eq!(t.out.corrected.len(), 0);
}

#[test]
fn partie_finie_normalement_puis_evenements_rejoues_resultat_intact() {
    let mut t = setup();
    t.play(&sc_with("win", with_guid("REPLAY01")));
    t.play(&sc_with("loss", with_guid("REPLAY01")));
    assert_eq!(t.store.data.matches.len(), 1);
    assert_eq!(t.store.data.matches[0].result, "W");
    assert_eq!(t.out.corrected.len(), 0);
}

#[test]
fn retour_dans_une_partie_occasionnelle_quittee_elle_compte_a_la_fin() {
    let mut t = rig(Setup { playlist: Some(2), ..Setup::default() });
    t.play(&sc_with("abandon", with_guid("REJOIN03")));
    assert_eq!(t.out.results.len(), 0);
    assert_eq!(t.last().code, "left");
    t.play(&sc_with("loss", with_guid("REJOIN03")));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].abandon, Some(false));
    assert_eq!(t.last().code, "counted");
    assert_eq!(t.last().id, "REJOIN03", "même entrée de journal");
}

// ------------------------------------------------------------------ fin de partie sans vainqueur annoncé

#[test]
fn match_ended_sans_vainqueur_le_resultat_arrive_avec_l_etat_suivant() {
    let mut t = setup();
    let players = json!([p("Zoxam", DEFAULT_ME_ID, 0, 1, 0), p("Rival", "Epic|aaaa|0", 1, 2, 0)]);
    t.handle("MatchCreated", json!({ "MatchGuid": "NOWIN1" }));
    t.handle("UpdateState", json!({ "MatchGuid": "NOWIN1", "Players": players, "Game": { "TimeSeconds": 0, "bOvertime": true, "Teams": teams(1, 1) } }));
    t.handle("MatchEnded", json!({ "MatchGuid": "NOWIN1" }));
    assert_eq!(t.out.results.len(), 0, "rien tant que le vainqueur est inconnu");
    t.handle("UpdateState", json!({ "MatchGuid": "NOWIN1", "Players": players, "Game": { "TimeSeconds": 12, "bOvertime": true, "bHasWinner": true, "Winner": "Bleu", "Teams": teams(2, 1) } }));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].result, "W");
    assert!(t.out.results[0].overtime);
    assert_eq!(t.out.results[0].score_for, Some(2));
}

#[test]
fn vainqueur_jamais_connu_decision_no_winner_corrigeable() {
    let mut t = setup();
    let players = json!([p("Zoxam", DEFAULT_ME_ID, 0, 1, 0), p("Rival", "Epic|aaaa|0", 1, 2, 0)]);
    t.handle("MatchCreated", json!({ "MatchGuid": "NOWIN2" }));
    t.handle("UpdateState", json!({ "MatchGuid": "NOWIN2", "Players": players, "Game": { "TimeSeconds": 0, "bOvertime": false, "Teams": teams(1, 1) } }));
    t.handle("MatchEnded", json!({ "MatchGuid": "NOWIN2" }));
    t.handle("MatchDestroyed", json!({ "MatchGuid": "NOWIN2" }));
    assert_eq!(t.out.results.len(), 0);
    let d = t.last();
    assert_eq!(d.outcome, "skipped");
    assert_eq!(d.code, "no-winner");
    assert_eq!(d.needs, vec!["result"]);
    let rec = build_record(d.draft.as_ref().unwrap(), &Choice { result: Some("W".into()), ..Choice::default() }).unwrap();
    assert_eq!(rec.result, "W");
    assert_eq!(rec.me.unwrap().name, "Zoxam");
}

// ------------------------------------------------------------------ identité

#[test]
fn identite_inconnue_a_la_sortie_le_resultat_reste_recuperable() {
    let mut t = rig(Setup { account: None, settings: json!({ "identity": { "useCameraTarget": false } }), ..Setup::default() });
    t.play(&sc("otwin"));
    assert_eq!(t.out.results.len(), 0);
    let d = t.last().clone();
    assert_eq!(d.code, "identity");
    assert_eq!(d.needs, vec!["player"]);
    assert!(d.players.len() >= 4);
    let me = d.players.iter().find(|p| p.name == "Zoxam").unwrap();
    let draft = d.draft.as_ref().unwrap();
    let rec = build_record(draft, &Choice { player: Some(me.key.clone()), ..Choice::default() }).unwrap();
    assert_eq!(rec.result, "W");
    assert!(rec.overtime);
    assert_eq!(rec.score_for, Some(3));
    assert_eq!(rec.score_against, Some(2));
    assert_eq!(rec.identity.as_deref(), Some("manual"));
    assert_eq!(rec.me.unwrap().id.as_deref(), Some(DEFAULT_ME_ID));
    let other = d.players.iter().find(|p| p.team == 1).unwrap();
    assert_eq!(build_record(draft, &Choice { player: Some(other.key.clone()), ..Choice::default() }).unwrap().result, "L");
    // la photo survit à un aller-retour JSON (journal relu depuis data.json)
    let back = Snapshot::from_value(&serde_json::to_value(draft).unwrap()).unwrap();
    assert_eq!(&back, draft);
}

#[test]
fn reconnu_par_la_camera_compte_absent_compte_mais_signale() {
    let mut t = rig(Setup { playlist: Some(6), settings: json!({ "counting": { "private": true } }), ..Setup::default() });
    let players = json!([p("ProA", "Epic|aaaa|0", 0, 1, 300), p("ProB", "Epic|bbbb|0", 1, 2, 100)]);
    let state = |time: i64| json!({ "MatchGuid": "SPEC1", "Players": players, "Game": { "TimeSeconds": time, "bOvertime": false, "Teams": teams(1, 0), "bHasTarget": true, "Target": { "Name": "ProA", "Shortcut": 1, "TeamNum": 0 } } });
    t.handle("MatchCreated", json!({ "MatchGuid": "SPEC1" }));
    for i in 0..12 {
        t.handle("UpdateState", state(200 - i));
    }
    t.handle("MatchEnded", json!({ "MatchGuid": "SPEC1", "WinnerTeamNum": 0 }));
    t.handle("MatchDestroyed", json!({ "MatchGuid": "SPEC1" }));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.last().via.as_deref(), Some("camera"));
    assert!(t.last().account_absent, "le journal prévient : peut-être un spectateur");
}

#[test]
fn spectateur_camera_libre_decision_spectator() {
    let mut t = rig(Setup { playlist: Some(6), settings: json!({ "counting": { "private": true } }), ..Setup::default() });
    t.play(&sc("spectate"));
    assert_eq!(t.out.results.len(), 0);
    assert_eq!(t.last().code, "spectator");
    assert_eq!(t.last().needs, vec!["player"]);
}

#[test]
fn sans_compte_connu_la_camera_identifie_toujours() {
    let mut t = rig(Setup { account: None, ..Setup::default() });
    t.play(&sc("win"));
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].identity.as_deref(), Some("camera"));
    assert!(!t.last().account_absent);
}

// ------------------------------------------------------------------ journal des décisions

#[test]
fn journal_une_victoire_donne_counted() {
    let mut t = setup();
    let s = sc("otwin");
    t.play(&s);
    assert_eq!(t.out.decisions.len(), 1);
    let d = t.last();
    assert_eq!(d.outcome, "counted");
    assert_eq!(d.code, "counted");
    assert_eq!(Some(d.id.clone()), s.guid);
    assert_eq!(d.result.as_deref(), Some("W"));
    assert!(d.overtime);
    assert_eq!(d.score, [3, 2]);
    assert_eq!(d.my_team, Some(0));
    assert_eq!(d.playlist_id, Some(11));
    assert_eq!(d.how, "ended");
    assert!(d.draft.is_none());
    assert!(d.trace.iter().any(|(_, s)| s == "overtime"));
    // forme JSON du journal (mêmes clés que la v2)
    let m = d.to_map();
    let keys: Vec<&str> = m.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "id",
            "at",
            "startedAt",
            "outcome",
            "code",
            "how",
            "result",
            "abandon",
            "corrected",
            "playlistId",
            "online",
            "category",
            "score",
            "overtime",
            "winner",
            "myTeam",
            "me",
            "via",
            "accountAbsent",
            "needs",
            "players",
            "draft",
            "trace"
        ]
    );
}

#[test]
fn journal_suivi_en_pause() {
    let mut t = rig(Setup { settings: json!({ "paused": true }), ..Setup::default() });
    t.play(&sc("win"));
    assert_eq!(t.out.results.len(), 0);
    let d = t.last();
    assert_eq!(d.outcome, "skipped");
    assert_eq!(d.code, "paused");
    assert!(d.needs.is_empty());
    let rec = build_record(d.draft.as_ref().unwrap(), &Choice::default()).unwrap();
    assert_eq!(rec.result, "W");
    assert_eq!(rec.score_for, Some(3));
    assert_eq!(rec.identity.as_deref(), Some("account"));
}

#[test]
fn journal_mode_exclu_partie_privee() {
    let mut t = rig(Setup { playlist: Some(6), ..Setup::default() });
    t.play(&sc("loss"));
    let d = t.last();
    assert_eq!(d.code, "mode-off");
    assert_eq!(d.category, "private");
    assert_eq!(build_record(d.draft.as_ref().unwrap(), &Choice::default()).unwrap().result, "L");
}

#[test]
fn journal_partie_quittee_en_occasionnel_corrigeable_en_defaite() {
    let mut t = rig(Setup { playlist: Some(2), ..Setup::default() });
    t.play(&sc("abandon"));
    let d = t.last();
    assert_eq!(d.code, "left");
    assert!(d.needs.is_empty());
    let rec = build_record(d.draft.as_ref().unwrap(), &Choice::default()).unwrap();
    assert_eq!(rec.result, "L");
    assert_eq!(rec.abandon, Some(true));
}

#[test]
fn journal_partie_quittee_en_classe_comptee_marquee_abandon() {
    let mut t = setup();
    t.play(&sc("abandon"));
    let d = t.last();
    assert_eq!(d.outcome, "counted");
    assert!(d.abandon);
    assert_eq!(d.result.as_deref(), Some("L"));
}

#[test]
fn journal_partie_quittee_avant_le_coup_d_envoi() {
    let mut t = setup();
    t.handle("MatchCreated", json!({ "MatchGuid": "EARLY1" }));
    t.handle("UpdateState", json!({ "MatchGuid": "EARLY1", "Players": [p("Zoxam", DEFAULT_ME_ID, 0, 1, 0)], "Game": { "TimeSeconds": 300, "bOvertime": false, "Teams": teams(0, 0) } }));
    t.handle("MatchDestroyed", json!({ "MatchGuid": "EARLY1" }));
    assert_eq!(t.out.results.len(), 0);
    assert_eq!(t.last().code, "not-started");
    assert!(t.last().draft.is_none(), "rien à compter");
}

#[test]
fn journal_l_entrainement_ne_remplit_pas_le_journal() {
    let mut t = rig(Setup { playlist: Some(9), ..Setup::default() });
    t.play(&sc_with("win", Opts { guid: Guid::None, ..Opts::default() }));
    assert_eq!(t.out.decisions.len(), 0);
}

#[test]
fn journal_mode_exclu_prioritaire_sur_l_identite_inconnue() {
    let mut t = rig(Setup { account: None, playlist: Some(6), settings: json!({ "identity": { "useCameraTarget": false } }) });
    t.play(&sc("win"));
    assert_eq!(t.last().code, "mode-off");
    assert_eq!(t.last().needs, vec!["player"]);
}

// ------------------------------------------------------------------ événements tardifs, connexion perdue

#[test]
fn evenements_tardifs_apres_une_partie_non_comptee_pas_de_defaite_fantome() {
    let mut t = rig(Setup { settings: json!({ "paused": true }), ..Setup::default() });
    let s = sc("win");
    t.play(&s);
    assert_eq!(t.out.results.len(), 0);
    t.store.patch_settings(&json!({ "paused": false }));
    // un état tardif de la partie déjà terminée, puis la partie suivante démarre
    t.handle("UpdateState", json!({ "MatchGuid": s.guid, "Players": [p("Zoxam", DEFAULT_ME_ID, 0, 1, 0)], "Game": { "TimeSeconds": 0, "bOvertime": false, "Teams": teams(3, 1) } }));
    t.handle("MatchCreated", json!({ "MatchGuid": "NEXT1" }));
    assert_eq!(t.out.results.len(), 0, "aucun abandon inventé");
}

#[test]
fn connexion_perdue_puis_app_fermee_partie_close_proprement() {
    let mut t = setup();
    t.play_until(&sc("abandon"), Some("MatchDestroyed"));
    t.on_disconnected();
    t.shutdown();
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].reason.as_deref(), Some("lost"));
    assert_eq!(t.out.results[0].abandon, Some(true));
    assert_eq!(t.last().outcome, "counted");
}

#[test]
fn app_fermee_alors_que_le_jeu_tourne_rien_n_est_invente() {
    let mut t = setup();
    t.play_until(&sc("loss"), Some("MatchEnded"));
    t.shutdown();
    assert_eq!(t.out.results.len(), 0);
}

// ------------------------------------------------------------------ minuteries (setTimeout de la v2)

#[test]
fn connexion_perdue_la_partie_est_close_apres_5_minutes() {
    let mut t = setup();
    t.play_until(&sc("abandon"), Some("MatchDestroyed"));
    t.on_disconnected();
    t.clock += LOST_WAIT_MS - 1;
    t.tick();
    assert_eq!(t.out.results.len(), 0, "on attend encore une reconnexion");
    t.clock += 1;
    t.tick();
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].reason.as_deref(), Some("lost"));
    assert!(!t.tracker.in_match());
}

#[test]
fn reconnexion_annule_la_cloture() {
    let mut t = setup();
    t.play_until(&sc("abandon"), Some("MatchDestroyed"));
    t.on_disconnected();
    t.handle("ClockUpdatedSeconds", json!({ "TimeSeconds": 160, "bOvertime": false }));
    t.clock += LOST_WAIT_MS + 1;
    t.tick();
    assert_eq!(t.out.results.len(), 0);
    assert!(t.tracker.in_match());
}

#[test]
fn drapeau_vainqueur_sans_match_ended_finalise_apres_2_s() {
    let mut t = setup();
    let players = json!([p("Zoxam", DEFAULT_ME_ID, 0, 1, 0), p("Rival", "Epic|aaaa|0", 1, 2, 0)]);
    t.handle("MatchCreated", json!({ "MatchGuid": "FLAG1" }));
    t.handle("RoundStarted", json!({ "MatchGuid": "FLAG1" }));
    t.handle("UpdateState", json!({ "MatchGuid": "FLAG1", "Players": players, "Game": { "TimeSeconds": 0, "bOvertime": false, "bHasWinner": true, "Winner": "Bleu", "Teams": teams(2, 1) } }));
    assert_eq!(t.tracker.next_deadline(), Some(t.clock + LIVE_DEBOUNCE_MS));
    t.clock += 1999;
    t.tick();
    assert_eq!(t.out.results.len(), 0);
    t.clock += 1;
    t.tick();
    assert_eq!(t.out.results.len(), 1);
    assert_eq!(t.out.results[0].reason.as_deref(), Some("winner-flag"));
    assert_eq!(t.out.results[0].result, "W");
}

#[test]
fn etat_live_regroupe_les_rafales() {
    let mut t = setup();
    t.handle("MatchCreated", json!({ "MatchGuid": "LIVE1" }));
    t.handle("RoundStarted", json!({ "MatchGuid": "LIVE1" }));
    let due = t.tracker.next_deadline().unwrap();
    t.clock = due;
    let mut cx = Ctx { store: &mut t.store, log: Some(&t.log), now: t.clock };
    t.tracker.tick(&mut cx);
    let evs = t.tracker.drain_events();
    assert_eq!(evs.iter().filter(|e| matches!(e, TrackerEvent::Live)).count(), 1);
    assert_eq!(t.tracker.next_deadline(), None);
}

// ------------------------------------------------------------------ aides

#[test]
fn aides_identifiants_et_noms() {
    assert!(is_real_id("Steam|123|0"));
    assert!(!is_real_id("Unknown|123|0"));
    assert!(!is_real_id("Steam|0|0"));
    assert!(!is_real_id("bot"));
    assert!(same_id("Epic|ABC|0", "epic|abc|0"));
    assert!(same_id("Epic|abc|0", "Epic|ABC|1"));
    assert!(!same_id("Epic|0|0", "Steam|0|0"));
    assert_eq!(norm("  Ｚｏｘａｍ\u{a0} The  Best "), "zoxam the best");
    assert_eq!(pretty_arena("TrainStation_Night_P"), "TrainStation Night");
    assert_eq!(pretty_arena("stadium_day_p"), "Stadium Day");
    assert_eq!(pretty_arena(""), "");
    let bot = json!({ "TeamNum": 1, "Shortcut": 4, "Name": "Armstrong", "PrimaryId": "Unknown|0|0" });
    assert_eq!(player_key(bot.as_object().unwrap()), "bot:1:4:Armstrong");
}
