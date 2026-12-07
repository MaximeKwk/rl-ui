//! Cœur : journal des parties, « compter quand même », retour dans une partie quittée, mode caster
//! (portés de `test/reliability.test.js` et `test/caster.test.js` de la v2).

use super::*;
use crate::json_framer::Envelope;
use crate::rl_log_watcher::{Account, PlaylistInfo, PlaylistSource};
use crate::scenarios::{self, DEFAULT_ME_ID, Guid, Opts, Scenario};
use crate::store::tests::TmpDir;
use crate::vault::Vault;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicI64, Ordering};

struct Rig {
    core: Core,
    clock: Arc<AtomicI64>,
    alerts: Arc<StdMutex<Vec<String>>>,
    dir: TmpDir,
}

fn me() -> Account {
    Account { name: "Zoxam".into(), id: DEFAULT_ME_ID.into(), platform: "Steam".into(), at: None }
}

fn core_in(dir: &Path, clock: &Arc<AtomicI64>, alerts: &Arc<StdMutex<Vec<String>>>) -> Core {
    let c = clock.clone();
    let a = alerts.clone();
    let hooks = Hooks {
        on_alert: Some(Arc::new(move |v: &Value| a.lock().unwrap().push(v.str_at("type").to_owned()))),
        ..Hooks::default()
    };
    let cfg = CoreConfig {
        data_dir: dir.to_path_buf(),
        documents_dir: dir.to_path_buf(),
        web_dir: PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web")),
        log_path: dir.join("Launch.log"),
        version: "test".into(),
        store: Store::open(dir, Vault::none()),
        hooks,
        clock: Arc::new(move || c.load(Ordering::SeqCst)),
    };
    let mut core = Core::new(cfg, Arc::new(Hub::new()), Arc::new(Notify::new()));
    core.log.account = Some(me());
    // mode classé 2v2 (11), vu « maintenant » pour toutes les parties du test
    core.log.playlist = Some(PlaylistInfo { id: 11, source: PlaylistSource::Presence, at: Some(i64::MAX / 4) });
    core
}

fn rig(settings: Value) -> Rig {
    let dir = TmpDir::new();
    let clock = Arc::new(AtomicI64::new(crate::util::now_ms() - 3_600_000));
    let alerts = Arc::new(StdMutex::new(Vec::new()));
    let mut core = core_in(&dir.0, &clock, &alerts);
    core.store.patch_settings(&settings);
    let now = clock.load(Ordering::SeqCst);
    core.store.session_mut().started_at = now - 1000; // la session suit l'horloge du test
    Rig { core, clock, alerts, dir }
}

impl Rig {
    fn now(&self) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }

    fn advance(&self, ms: i64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
    }

    fn play(&mut self, sc: &Scenario) {
        let base = self.now();
        for e in &sc.events {
            self.clock.store(base + (e.t * 1000.0) as i64, Ordering::SeqCst);
            self.core.on_stats_event(StatsApiEvent::Message(Envelope { event: e.event.to_owned(), data: e.data.clone() }));
        }
        self.advance(1000);
    }

    fn last_entry(&self) -> Value {
        self.core.store.data.journal.last().cloned().expect("une décision dans le journal")
    }

    fn done(&mut self) {
        self.core.shutdown();
        self.core.store.flush();
    }
}

fn scenario(kind: &str) -> Scenario {
    scenarios::build(kind, &Opts::default()).expect("scénario connu")
}

fn scenario_with(kind: &str, guid: &str) -> Scenario {
    scenarios::build(kind, &Opts { guid: Guid::Fixed(guid.into()), ..Opts::default() }).expect("scénario connu")
}

#[test]
fn partie_en_pause_expliquee_puis_comptee_avec_ses_vraies_donnees() {
    let mut t = rig(json!({ "paused": true }));
    t.play(&scenario("otwin"));
    assert_eq!(t.core.session_stats().wins, 0);
    assert_eq!(t.core.store.data.journal.len(), 1);
    let e = t.last_entry();
    assert_eq!(e.str_at("outcome"), "skipped");
    assert_eq!(e.str_at("code"), "paused");
    let id = e.str_at("id").to_owned();

    let r = t.core.count_skipped(&id, None, None);
    assert_eq!(r["ok"], true);
    assert_eq!(r["result"], "W");
    let st = t.core.session_stats();
    assert_eq!(st.wins, 1);
    assert_eq!(st.ot_wins, 1);
    let rec = t.core.store.get_match(&id).expect("partie comptée");
    assert_eq!(rec.score_for, Some(3));
    assert_eq!(rec.extra.get("fixed"), Some(&Value::Bool(true)));
    assert!(rec.mmr.is_some(), "estimation de MMR posée");
    assert_eq!(crate::journal::get(&t.core.store, &id).unwrap().at("fixed.result"), "W");
    assert_eq!(t.core.count_skipped(&id, None, None)["ok"], false, "pas deux fois");
    t.done();
}

#[test]
fn identite_inconnue_c_etait_moi_compte_et_memorise_le_compte() {
    let mut t = rig(json!({ "identity": { "useCameraTarget": false } }));
    t.core.log.account = None;
    t.play(&scenario("loss"));
    let e = t.last_entry();
    assert_eq!(e.str_at("code"), "identity");
    let id = e.str_at("id").to_owned();
    assert_eq!(t.core.count_skipped(&id, None, None)["ok"], false, "il faut choisir le joueur");
    let players = e.at("draft.players").as_array().expect("joueurs de la partie");
    let i = players.iter().position(|p| p.str_at("name") == "Zoxam").expect("Zoxam dans la partie");
    let r = t.core.count_skipped(&id, Some(i as i64), None);
    assert_eq!(r["ok"], true);
    assert_eq!(r["result"], "L");
    let known = t.core.store.settings().at("identity.knownIds").as_array().cloned().unwrap_or_default();
    assert!(known.contains(&json!(DEFAULT_ME_ID)));
    t.done();
}

#[test]
fn partie_comptee_apres_coup_rangee_a_sa_place_et_dans_sa_session() {
    let mut t = rig(json!({}));
    t.core.store.patch_settings(&json!({ "paused": true }));
    t.play(&scenario("win"));
    let skipped = t.last_entry().str_at("id").to_owned();
    t.core.store.patch_settings(&json!({ "paused": false }));
    t.play(&scenario("loss"));
    let first = t.core.store.data.current_session_id.clone();
    t.core.action("new-session", &Map::new());
    let now = t.now();
    t.core.store.session_mut().started_at = now;
    t.advance(60_000);
    t.play(&scenario("win"));
    let r = t.core.count_skipped(&skipped, None, None);
    assert_eq!(r["ok"], true);
    assert_eq!(r["inSession"], false, "elle appartient à la session précédente");
    let ms = &t.core.store.data.matches;
    assert_eq!(ms.iter().map(|m| m.result.as_str()).collect::<Vec<_>>(), ["W", "L", "W"]);
    assert_eq!(ms[0].id, skipped);
    assert_eq!(ms[0].session_id, first);
    assert_eq!(t.core.session_stats().wins, 1, "la session en cours ne bouge pas");
    t.done();
}

#[test]
fn retour_dans_une_partie_quittee_compteurs_et_mmr_suivent_le_vrai_resultat() {
    let mut t = rig(json!({}));
    let guid = "COREJOIN1";
    t.play(&scenario_with("abandon", guid));
    assert_eq!(t.core.session_stats().losses, 1);
    assert!(t.core.store.get_match(guid).unwrap().mmr.as_ref().unwrap().delta.0 < 0.0);
    t.play(&scenario_with("win", guid));
    let st = t.core.session_stats();
    assert_eq!(st.wins, 1);
    assert_eq!(st.losses, 0);
    let rec = t.core.store.get_match(guid).unwrap();
    let m = rec.mmr.as_ref().unwrap();
    assert!(m.delta.0 > 0.0, "estimation refaite pour une victoire");
    let pending = t.core.store.data.mmr.pending.get(&m.key).cloned().unwrap_or_default();
    assert_eq!(pending, vec![guid.to_owned()], "une seule fois en attente");
    assert_eq!(*t.alerts.lock().unwrap(), ["win"], "l'abandon n'alerte pas (réglage par défaut), la victoire oui");
    assert_eq!(t.core.store.data.journal.len(), 1);
    assert_eq!(t.last_entry().at("result"), "W");
    t.done();
}

#[test]
fn partie_retiree_de_l_historique_notee_dans_le_journal() {
    let mut t = rig(json!({}));
    let sc = scenario("win");
    t.play(&sc);
    let guid = sc.guid.clone().expect("partie en ligne");
    assert!(t.core.delete_match(&guid));
    assert!(crate::journal::get(&t.core.store, &guid).unwrap().at("removedAt").is_number());
    assert_eq!(t.core.count_skipped(&guid, None, None)["ok"], false);
    t.done();
}

#[test]
fn le_journal_survit_a_un_redemarrage_et_reste_corrigeable() {
    let mut t = rig(json!({ "paused": true }));
    t.play(&scenario("loss"));
    t.done();
    let mut again = core_in(&t.dir.0, &t.clock, &t.alerts);
    let e = again.store.data.journal.last().cloned().unwrap();
    assert_eq!(e.str_at("code"), "paused");
    assert_eq!(again.count_skipped(e.str_at("id"), None, None)["ok"], true);
    assert_eq!(again.store.data.matches.len(), 1);
    again.store.flush();
}

#[test]
fn caster_serie_comptee_automatiquement_et_inversion_des_cotes() {
    let mut t = rig(json!({ "caster": { "names": ["Nova", ""], "bestOf": 3 } }));
    t.core.caster_ended(1);
    let st = t.core.caster_state();
    assert_eq!(st.at("series.wins"), &json!([0, 1]));
    assert_eq!(st.at("match.teams.0.name"), "Nova");
    t.core.caster_action("swap");
    let st = t.core.caster_state();
    assert_eq!(st.at("series.wins"), &json!([1, 0]));
    assert_eq!(st.at("match.teams.1.name"), "Nova");
    t.core.caster_ended(0);
    t.core.caster_ended(0); // série déjà gagnée (BO3) : plus rien ne bouge
    let st = t.core.caster_state();
    assert_eq!(st.at("series.wins"), &json!([2, 0]));
    assert_eq!(st.at("series.done"), true);
    t.core.caster_action("reset");
    assert_eq!(t.core.caster_state().at("series.wins"), &json!([0, 0]));
    t.done();
}

#[test]
fn action_inconnue_et_victoire_manuelle_annulable() {
    let mut t = rig(json!({}));
    let r = t.core.action("nope", &Map::new());
    assert_eq!(r["ok"], false);
    t.core.action("win", &Map::new());
    assert_eq!(t.core.session_stats().wins, 1);
    assert!(t.alerts.lock().unwrap().is_empty(), "sans ?alert=1 : pas d'alerte (comme la v2)");
    t.core.action("win", &Map::from_iter([("alert".to_owned(), json!("1"))]));
    assert_eq!(*t.alerts.lock().unwrap(), ["win"]);
    t.core.action("undo", &Map::new());
    t.core.action("undo", &Map::new());
    assert_eq!(t.core.session_stats().wins, 0);
    t.done();
}

#[test]
fn etat_public_sans_cle_ni_identifiant_de_compte() {
    let mut t = rig(json!({}));
    t.play(&scenario("win"));
    let s = t.core.public_state().to_string();
    let key = t.core.store.settings().str_at("apiKey").to_owned();
    assert!(!key.is_empty());
    assert!(!s.contains(&key), "la clé d'accès n'est jamais dans l'état public");
    assert!(!s.contains(DEFAULT_ME_ID), "aucun identifiant de compte dans l'état public");
    let p = t.core.public_state();
    assert_eq!(p.at("session.wins"), 1);
    assert_eq!(p.at("status.account"), "Zoxam");
    t.done();
}
