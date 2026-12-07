//! Suivi du MMR : valeurs réelles lues dans Launch.log, estimation en fin de partie (port de `core/mmr.js`).
//!
//! - Valeur réelle : lue dans Launch.log quand une recherche de partie est lancée depuis ce PC
//!   (seul ou chef de groupe). Elle arrive donc à la file suivante, pas à la fin du match.
//! - En fin de match on affiche tout de suite une estimation (moyenne de tes vraies variations
//!   récentes dans ce mode), remplacée par la vraie valeur dès qu'elle est connue.
//! - Si le jeu n'a pas encore reçu la mise à jour quand tu relances la file, la variation arrive
//!   cumulée à la file suivante : elle est alors répartie entre les parties concernées.
//!
//! Les données (`mmr` de data.json, et le champ `mmr` de chaque partie) appartiennent au [`Store`] :
//! le suivi n'en garde aucune copie, seulement le cache des variations apprises. Les événements de la v2
//! (`update`, `log`) deviennent des valeurs de retour ([`MmrUpdate`]).

use crate::insights::{MmrSource, SampleFn};
use crate::playlists;
use crate::record::{MatchMmr, MatchRecord};
use crate::rl_log_watcher::MmrSample;
use crate::store::Store;
use crate::tr;
use crate::util::{JsonExt, Num, field, js_num_str, js_round, now_ms};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

pub use crate::util::round1;

/// Une partie finie depuis plus longtemps que ça avant la recherche est forcément comptée dans la valeur lue.
/// En dessous, le serveur n'a peut-être pas encore mis le MMR à jour (la variation arrive à la recherche suivante).
pub const LAG_MS: i64 = 3 * 60 * 1000;
/// Version de l'attribution (recalcul de l'historique quand elle change ; 3 = estimation par défaut ±10).
pub const ALGO: i64 = 3;
/// Vraies valeurs gardées (les plus récentes).
pub const MAX_SAMPLES: usize = 3000;
/// Parties en attente d'une vraie valeur, par mode.
pub const MAX_PENDING: usize = 40;
/// Tolérance entre l'heure de fin d'une partie et celle d'une recherche (horloges du log et de la Stats API).
const SLACK_MS: i64 = 2000;

/// Compte d'une clé `compte|playlist` : `String(key).slice(0, key.lastIndexOf('|'))`
/// (sans `|`, la v2 retire le dernier caractère : même comportement ici).
pub fn account_of(key: &str) -> &str {
    match key.rfind('|') {
        Some(i) => &key[..i],
        None => key.char_indices().next_back().map_or("", |(i, _)| &key[..i]),
    }
}

/// `Number(v)` pour un réglage : nombre, texte numérique, booléen ; `null` → 0 ; le reste → NaN.
fn js_number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                return 0.0;
            }
            for (p, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
                if let Some(d) = t.strip_prefix(p) {
                    return u64::from_str_radix(d, radix).map_or(f64::NAN, |v| v as f64);
                }
            }
            match t {
                "Infinity" | "+Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                // (Rust lit aussi « inf » et « nan », pas JavaScript)
                _ if t.bytes().any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E') => f64::NAN,
                _ => t.parse().unwrap_or(f64::NAN),
            }
        }
        Value::Array(_) | Value::Object(_) => f64::NAN,
    }
}

// ---------------------------------------------------------------- données (data.json → mmr)

/// Champ facultatif tel que la v2 l'écrit : `None` = absent du fichier, `Some(None)` = `null`.
/// (Les deux cas sont réécrits à l'identique.)
pub type Nullable<T> = Option<Option<T>>;

/// Petit dictionnaire qui garde l'ordre d'insertion, comme un objet JavaScript. Il n'y a que quelques
/// clés `compte|playlist` : une recherche linéaire suffit (et va plus vite qu'un hachage).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyMap<T>(Vec<(String, T)>);

impl<T> Default for KeyMap<T> {
    fn default() -> Self {
        KeyMap(Vec::new())
    }
}

impl<T> KeyMap<T> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn get(&self, k: &str) -> Option<&T> {
        self.0.iter().find(|(x, _)| x == k).map(|(_, v)| v)
    }
    pub fn get_mut(&mut self, k: &str) -> Option<&mut T> {
        self.0.iter_mut().find(|(x, _)| x == k).map(|(_, v)| v)
    }
    pub fn contains_key(&self, k: &str) -> bool {
        self.0.iter().any(|(x, _)| x == k)
    }
    /// Remplace la valeur à sa place, ou ajoute la clé à la fin (`obj[k] = v`).
    pub fn insert(&mut self, k: String, v: T) {
        match self.0.iter_mut().find(|(x, _)| *x == k) {
            Some(e) => e.1 = v,
            None => self.0.push((k, v)),
        }
    }
    /// `obj[k] || (obj[k] = f())`
    pub fn get_or_insert_with(&mut self, k: &str, f: impl FnOnce() -> T) -> &mut T {
        let i = match self.0.iter().position(|(x, _)| x == k) {
            Some(i) => i,
            None => {
                self.0.push((k.to_owned(), f()));
                self.0.len() - 1
            }
        };
        &mut self.0[i].1
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&str, &mut T)> {
        self.0.iter_mut().map(|(k, v)| (k.as_str(), v))
    }
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(k, _)| k.as_str())
    }
    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.0.iter().map(|(_, v)| v)
    }
}

impl<T> FromIterator<(String, T)> for KeyMap<T> {
    fn from_iter<I: IntoIterator<Item = (String, T)>>(iter: I) -> Self {
        let mut m = KeyMap::new();
        for (k, v) in iter {
            m.insert(k, v);
        }
        m
    }
}

impl<T: Serialize> Serialize for KeyMap<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

/// Lecture d'un champ qui peut manquer ou valoir `null` (un type inattendu compte comme `null`).
fn nullable<T>(o: &Map<String, Value>, k: &str, read: fn(&Map<String, Value>, &str) -> Option<T>) -> Nullable<T> {
    o.get(k).map(|_| read(o, k))
}

fn num_field(o: &Map<String, Value>, k: &str) -> Option<Num> {
    field::f64(o, k).map(Num)
}

/// Clés inconnues d'un objet : gardées et réécrites telles quelles.
fn unknown_keys(o: &Map<String, Value>, known: &[&str]) -> Option<Box<Map<String, Value>>> {
    let m: Map<String, Value> = o.iter().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    (!m.is_empty()).then(|| Box::new(m))
}

/// Une vraie valeur lue dans le journal du jeu (`mmr.samples`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub key: String,
    pub account_id: String,
    pub playlist: i64,
    pub mmr: Num,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mu: Nullable<Num>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Nullable<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub party_size: Nullable<i64>,
    pub at: i64,
    #[serde(flatten)]
    pub extra: Option<Box<Map<String, Value>>>,
}

const SAMPLE_KEYS: &[&str] = &["key", "accountId", "playlist", "mmr", "mu", "tier", "partySize", "at"];

impl Sample {
    /// `None` pour une entrée illisible (pas un objet, ou sans clé / playlist / valeur / date).
    pub fn from_value(v: &Value) -> Option<Sample> {
        let o = v.as_object()?;
        Some(Sample {
            key: field::str(o, "key")?,
            account_id: field::str(o, "accountId")?,
            playlist: field::i64(o, "playlist")?,
            mmr: num_field(o, "mmr")?,
            mu: nullable(o, "mu", num_field),
            tier: nullable(o, "tier", field::i64),
            party_size: nullable(o, "partySize", field::i64),
            at: field::i64(o, "at")?,
            extra: unknown_keys(o, SAMPLE_KEYS),
        })
    }
}

/// Dernière vraie valeur connue d'un mode (`mmr.last[clé]`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Last {
    pub mmr: Num,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mu: Nullable<Num>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Nullable<i64>,
    pub at: i64,
    pub playlist: i64,
    pub account_id: String,
    #[serde(flatten)]
    pub extra: Option<Box<Map<String, Value>>>,
}

const LAST_KEYS: &[&str] = &["mmr", "mu", "tier", "at", "playlist", "accountId"];

impl Last {
    /// `None` pour une entrée illisible (pas un objet, ou sans valeur / date / playlist / compte).
    pub fn from_value(v: &Value) -> Option<Last> {
        let o = v.as_object()?;
        Some(Last {
            mmr: num_field(o, "mmr")?,
            mu: nullable(o, "mu", num_field),
            tier: nullable(o, "tier", field::i64),
            at: field::i64(o, "at")?,
            playlist: field::i64(o, "playlist")?,
            account_id: field::str(o, "accountId")?,
            extra: unknown_keys(o, LAST_KEYS),
        })
    }
}

/// Identifiants de parties en attente (un nombre est lu comme texte, comme les identifiants des parties).
fn ids_of(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Bloc `mmr` de data.json.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MmrData {
    /// Vraies valeurs lues, dans l'ordre d'arrivée (les 3000 dernières).
    pub samples: Vec<Sample>,
    /// Dernière vraie valeur par clé `compte|playlist`.
    pub last: KeyMap<Last>,
    /// Parties dont la variation n'apparaît pas encore dans une vraie valeur, par clé.
    pub pending: KeyMap<Vec<String>>,
    /// Version de l'attribution qui a calculé l'historique.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub algo: Option<i64>,
    /// Clés inconnues : gardées et réécrites telles quelles.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

const DATA_KEYS: &[&str] = &["samples", "last", "pending", "algo"];

impl MmrData {
    /// Lecture tolérante, comme le constructeur de la v2 : un bloc d'un type inattendu repart à vide.
    pub fn from_value(v: &Value) -> MmrData {
        let Some(o) = v.as_object() else { return MmrData::default() };
        MmrData {
            samples: o.get("samples").and_then(Value::as_array).map(|a| a.iter().filter_map(Sample::from_value).collect()).unwrap_or_default(),
            last: o
                .get("last")
                .and_then(Value::as_object)
                .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), Last::from_value(v)?))).collect())
                .unwrap_or_default(),
            pending: o.get("pending").and_then(Value::as_object).map(|m| m.iter().map(|(k, v)| (k.clone(), ids_of(v))).collect()).unwrap_or_default(),
            algo: o.get("algo").and_then(Value::as_f64).filter(|f| f.fract() == 0.0 && f.abs() < 9.007_199_254_740_992e15).map(|f| f as i64),
            extra: o.iter().filter(|(k, _)| !DATA_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
        }
    }
}

impl<'de> Deserialize<'de> for MmrData {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(MmrData::from_value(&Value::deserialize(d)?))
    }
}

// ---------------------------------------------------------------- résultats

/// Nouvelle vraie valeur prise en compte (événement `update` de la v2 : `{key, playlist, mmr, delta, assigned}`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MmrUpdate {
    pub key: String,
    pub playlist: i64,
    pub mmr: Num,
    /// Variation depuis la valeur précédente de ce mode (`null` pour la première).
    pub delta: Option<Num>,
    /// Parties qui ont reçu leur vraie variation.
    pub assigned: Vec<String>,
    /// Message pour le journal (événement `log` de la v2, émis juste avant `update`).
    #[serde(skip)]
    pub log: Option<String>,
}

/// MMR actuel d'un mode : dernière vraie valeur + variations estimées des parties en attente.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Current {
    pub value: f64,
    pub real: f64,
    pub at: i64,
    /// Parties en attente comptées dans `value`.
    pub pending: usize,
}

/// Une ligne du bilan MMR de la session.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryEntry {
    pub key: String,
    pub playlist: Option<i64>,
    pub delta: Num,
    pub games: i64,
    pub approx: bool,
    pub last_at: i64,
    pub name: String,
    pub short: String,
    pub current: Option<i64>,
    pub current_approx: bool,
    pub real_at: Option<i64>,
}

/// Bilan MMR pour l'affichage : le mode principal et tous les modes de la session.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Summary {
    pub primary: Option<SummaryEntry>,
    pub list: Vec<SummaryEntry>,
}

impl Summary {
    /// MMR du mode principal pour les fichiers texte (`{mmr}`, `{mmrd}`), comme `templateVars` de la v2.
    pub fn text(&self) -> Option<crate::text_export::MmrText> {
        self.primary.as_ref().map(|p| crate::text_export::MmrText { current: p.current.map(|c| c as f64), delta: p.delta.0 })
    }
}

/// Dernière vraie valeur connue d'un mode (réglages, diagnostic).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Known {
    pub key: String,
    pub playlist: i64,
    pub name: String,
    pub mmr: i64,
    pub at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Nullable<i64>,
}

// ---------------------------------------------------------------- suivi

#[derive(Debug, Default)]
struct WinLoss {
    w: Vec<f64>,
    l: Vec<f64>,
}

/// Vraies variations (exactes, cohérentes avec le résultat) par clé et par compte (quelques entrées).
#[derive(Debug, Default)]
struct Learned {
    by_key: KeyMap<WinLoss>,
    by_acc: KeyMap<WinLoss>,
}

/// Recherche d'une partie par identifiant, comme `store.getMatch` (la dernière de ce nom). Pendant un
/// recalcul complet, un index évite de parcourir tout l'historique à chaque recherche.
struct Finder(Option<HashMap<String, usize>>);

impl Finder {
    fn scan() -> Finder {
        Finder(None)
    }
    fn indexed(matches: &[MatchRecord]) -> Finder {
        let mut m = HashMap::with_capacity(matches.len());
        for (i, r) in matches.iter().enumerate() {
            m.insert(r.id.clone(), i);
        }
        Finder(Some(m))
    }
    fn find(&self, matches: &[MatchRecord], id: &str) -> Option<usize> {
        match &self.0 {
            Some(m) => m.get(id).copied(),
            None => matches.iter().rposition(|r| r.id == id),
        }
    }
}

/// Suivi du MMR. Les données vivent dans `store.data.mmr` et dans les parties (un seul propriétaire :
/// le [`Store`]) ; le suivi ne garde que le cache des variations apprises, vidé quand elles changent.
#[derive(Debug, Default)]
pub struct MmrTracker {
    learn: OnceLock<Learned>,
}

impl MmrTracker {
    /// Prend en charge les données du store ; recalcule tout l'historique si l'attribution a changé
    /// depuis la dernière fois (`algo` ≠ 3).
    pub fn new(store: &mut Store) -> MmrTracker {
        let mut t = MmrTracker::default();
        if store.data.mmr.algo != Some(ALGO) {
            t.rebuild(store);
            store.data.mmr.algo = Some(ALGO);
            store.save();
        }
        t
    }

    /// Oublie les variations apprises (à appeler quand les réglages du MMR changent).
    pub fn invalidate(&mut self) {
        self.learn.take();
    }

    /// Recalcule toutes les variations à partir des valeurs réelles enregistrées (dans l'ordre chronologique).
    pub fn rebuild(&mut self, store: &mut Store) {
        let finder = Finder::indexed(&store.data.matches);
        let tracked: Vec<usize> = (0..store.data.matches.len()).filter(|&i| store.data.matches[i].mmr.as_ref().is_some_and(|x| !x.key.is_empty())).collect();
        for &i in &tracked {
            if let Some(m) = store.data.matches[i].mmr.as_mut() {
                *m = MatchMmr {
                    key: std::mem::take(&mut m.key),
                    playlist: m.playlist,
                    before: None,
                    after: None,
                    delta: m.delta,
                    status: "estimated".into(),
                    learned: None,
                };
            }
        }
        self.invalidate();
        let key_is = |r: &MatchRecord, k: &str| r.mmr.as_ref().is_some_and(|x| x.key == k);
        let mut keys: Vec<String> = Vec::new();
        {
            let match_keys = tracked.iter().filter_map(|&i| store.data.matches[i].mmr.as_ref().map(|x| x.key.as_str()));
            for k in match_keys.chain(store.data.mmr.samples.iter().map(|s| s.key.as_str())) {
                if !keys.iter().any(|x| x == k) {
                    keys.push(k.to_owned());
                }
            }
        }
        store.data.mmr.pending.clear();
        /// Événement d'un mode : une partie (index dans l'historique) ou une vraie valeur (index dans `samples`).
        #[derive(Clone, Copy)]
        enum Ev {
            Match(usize),
            Sample(usize),
        }
        for k in &keys {
            // (date, position, événement) : les parties d'abord, puis les vraies valeurs, dans l'ordre des données
            let mut ev: Vec<(i64, usize, Ev)> = Vec::new();
            for &i in &tracked {
                if key_is(&store.data.matches[i], k) {
                    ev.push((store.data.matches[i].ended_at, ev.len(), Ev::Match(i)));
                }
            }
            for (j, s) in store.data.mmr.samples.iter().enumerate() {
                if s.key == *k {
                    ev.push((s.at, ev.len(), Ev::Sample(j)));
                }
            }
            // La v2 trie avec `a.t - b.t || (a.m ? -1 : 1)` : à date égale la partie passe avant la vraie valeur ;
            // entre deux parties à la même date, le tri de V8 les inverse ; deux vraies valeurs gardent leur ordre.
            ev.sort_by(|a, b| {
                a.0.cmp(&b.0).then_with(|| match (a.2, b.2) {
                    (Ev::Match(_), Ev::Sample(_)) => std::cmp::Ordering::Less,
                    (Ev::Sample(_), Ev::Match(_)) => std::cmp::Ordering::Greater,
                    (Ev::Match(_), Ev::Match(_)) => b.1.cmp(&a.1),
                    (Ev::Sample(_), Ev::Sample(_)) => a.1.cmp(&b.1),
                })
            });
            store.data.mmr.pending.insert(k.clone(), Vec::new());
            let mut last: Option<f64> = None;
            for (_, _, e) in ev {
                match e {
                    Ev::Match(i) => {
                        let est = self.estimate(store, &store.data.matches[i], Some(k));
                        let r = &mut store.data.matches[i];
                        if let Some(mm) = r.mmr.as_mut() {
                            mm.delta = Num(est);
                        }
                        let id = r.id.clone();
                        store.data.mmr.pending.get_or_insert_with(k, Vec::new).push(id);
                    }
                    Ev::Sample(j) => {
                        let (value, at) = (store.data.mmr.samples[j].mmr.0, store.data.mmr.samples[j].at);
                        match last {
                            None => self.drop_older_pending(store, &finder, k, at),
                            Some(prev) if (value - prev).abs() >= 0.05 => {
                                self.assign(store, &finder, k, value - prev, prev, at);
                            }
                            Some(_) => {}
                        }
                        last = Some(value);
                    }
                }
            }
        }
        self.invalidate();
    }

    /// Clé d'un mode pour un compte : `compte|playlist`.
    pub fn key(account_id: &str, playlist: i64) -> String {
        format!("{account_id}|{playlist}")
    }

    /// Mode suivi : classé, ou occasionnel si le réglage l'inclut.
    pub fn tracks(&self, store: &Store, playlist: Option<i64>) -> bool {
        // (même catégorie que `playlists::describe`, sans fabriquer les noms : appelé pour chaque point des courbes)
        let cat = playlist.and_then(playlists::find).map_or("", |p| p.cat);
        cat == "ranked" || (store.settings().truthy_at("mmr.includeCasual") && cat == "casual")
    }

    /// Date de la vraie valeur la plus récente, tous modes confondus (0 sans valeur).
    pub fn last_sample_at(&self, store: &Store) -> i64 {
        store.data.mmr.last.values().fold(0, |m, s| m.max(s.at))
    }

    // ---------------------------------------------------------------- valeurs réelles (Launch.log)

    /// Vraie valeur lue au lancement d'une recherche. `None` si elle est refusée (incomplète, ou déjà traitée).
    pub fn on_sample(&mut self, store: &mut Store, s: &MmrSample) -> Option<MmrUpdate> {
        let at = s.at?;
        if s.account_id.is_empty() || !s.mmr.is_finite() {
            return None;
        }
        let k = Self::key(&s.account_id, s.playlist);
        let last = store.data.mmr.last.get(&k).map(|l| (l.mmr.0, l.at));
        if last.is_some_and(|(_, lat)| at <= lat) {
            return None; // déjà traité
        }
        let d = &mut store.data.mmr;
        d.samples.push(Sample {
            key: k.clone(),
            account_id: s.account_id.clone(),
            playlist: s.playlist,
            mmr: Num(s.mmr),
            mu: Some(Some(Num(s.mu))),
            tier: Some(s.tier),
            party_size: Some(s.party_size),
            at,
            extra: None,
        });
        if d.samples.len() > MAX_SAMPLES {
            let n = d.samples.len() - MAX_SAMPLES;
            d.samples.drain(..n);
        }
        d.last.insert(
            k.clone(),
            Last { mmr: Num(s.mmr), mu: Some(Some(Num(s.mu))), tier: Some(s.tier), at, playlist: s.playlist, account_id: s.account_id.clone(), extra: None },
        );
        let finder = Finder::scan();
        let (assigned, log) = match last {
            None => {
                self.drop_older_pending(store, &finder, &k, at);
                (Vec::new(), None)
            }
            Some((prev, _)) if (s.mmr - prev).abs() >= 0.05 => self.assign(store, &finder, &k, s.mmr - prev, prev, at),
            Some(_) => (Vec::new(), None),
        };
        store.save();
        Some(MmrUpdate { key: k, playlist: s.playlist, mmr: Num(s.mmr), delta: last.map(|(prev, _)| Num(round1(s.mmr - prev))), assigned, log })
    }

    /// Premier échantillon d'un mode : les parties plus anciennes ne pourront jamais être rattachées.
    fn drop_older_pending(&self, store: &mut Store, finder: &Finder, k: &str, at: i64) {
        let ms = &store.data.matches;
        let keep: Vec<String> = store
            .data
            .mmr
            .pending
            .get(k)
            .map(|ids| ids.iter().filter(|id| finder.find(ms, id).is_some_and(|i| ms[i].ended_at > at + SLACK_MS)).cloned().collect())
            .unwrap_or_default();
        store.data.mmr.pending.insert(k.to_owned(), keep);
    }

    /// Répartit une variation réelle entre les parties en attente. Rend les parties attribuées et,
    /// s'il y a lieu, le message pour le journal.
    fn assign(&mut self, store: &mut Store, finder: &Finder, k: &str, delta: f64, before: f64, at: i64) -> (Vec<String>, Option<String>) {
        let ms = &store.data.matches;
        let pend: Vec<usize> = store
            .data
            .mmr
            .pending
            .get(k)
            .map(|ids| ids.iter().filter_map(|id| finder.find(ms, id)).filter(|&i| ms[i].mmr.is_some()).collect())
            .unwrap_or_default();
        let mut covered: Vec<usize> = pend.iter().copied().filter(|&i| ms[i].ended_at <= at + SLACK_MS).collect();
        covered.sort_by_key(|&i| ms[i].ended_at);
        let later: Vec<usize> = pend.iter().copied().filter(|&i| ms[i].ended_at > at + SLACK_MS).collect();
        if covered.is_empty() {
            return (Vec::new(), Some(tr!("s.mmrNoMatch")));
        }
        // parties finies bien avant la recherche : forcément dans cette valeur ; les dernières peuvent manquer (retard du serveur)
        let required = covered.iter().filter(|&&i| ms[i].ended_at < at - LAG_MS).count();
        let est: Vec<f64> = covered.iter().map(|&i| self.estimate(store, &ms[i], Some(k))).collect();
        let mut best = required;
        let mut sum = est[..required].iter().fold(0.0, |a, b| a + b);
        let mut best_err = (delta - sum).abs();
        for (i, e) in est.iter().enumerate().skip(required) {
            sum += e;
            let err = (delta - sum).abs();
            if err < best_err - 0.5 {
                best_err = err;
                best = i + 1;
            }
        }
        if best == 0 {
            // variation sans partie suivie (joué hors de l'app ?) ; les parties récentes seront expliquées à la recherche suivante
            return (Vec::new(), Some(tr!("s.mmrNoMatch")));
        }
        let group: Vec<usize> = covered[..best].to_vec();
        let g_est = &est[..best];
        let residual = delta - g_est.iter().fold(0.0, |a, b| a + b);
        let single = group.len() == 1;
        let sign_ok = !single || delta.abs() < 3.0 || ms[group[0]].is_win() == (delta > 0.0);
        let rest: Vec<String> = covered[best..].iter().chain(&later).map(|&i| ms[i].id.clone()).collect();
        store.data.mmr.pending.insert(k.to_owned(), rest);
        self.invalidate();
        // trop d'écart avec les parties suivies : des parties ont été jouées sans RL-UI, on garde les estimations
        if residual.abs() > 15.0 + 6.0 * group.len() as f64 || !sign_ok {
            for &i in &group {
                if let Some(mm) = store.data.matches[i].mmr.as_mut() {
                    mm.status = "unknown".into();
                }
            }
            let d = format!("{}{}", if delta > 0.0 { "+" } else { "" }, js_num_str(round1(delta)));
            return (Vec::new(), Some(tr!("s.mmrGap", d = d)));
        }
        let adj = residual / group.len() as f64;
        let mut cur = before;
        for (n, &i) in group.iter().enumerate() {
            let dv = if single { delta } else { g_est[n] + adj };
            let m = &mut store.data.matches[i];
            let playlist = m.mmr.as_ref().and_then(|x| x.playlist);
            m.mmr = Some(MatchMmr {
                key: k.to_owned(),
                playlist,
                before: Some(Num(round1(cur))),
                after: Some(Num(round1(cur + dv))),
                delta: Num(round1(dv)),
                status: if single { "exact" } else { "grouped" }.into(),
                learned: None,
            });
            cur += dv;
        }
        (group.iter().map(|&i| store.data.matches[i].id.clone()).collect(), None)
    }

    // ---------------------------------------------------------------- fin de match

    /// Estimation de la variation d'une partie de l'historique (identifiant `id`), posée tout de suite et
    /// remplacée par la vraie valeur à la prochaine recherche. `late` : partie comptée après coup (diagnostic) ;
    /// si une vraie valeur a été lue depuis, sa variation y est déjà : la partie garde une estimation, sans
    /// attendre une valeur qui ne viendra plus. `None` : MMR désactivé, partie non suivie ou introuvable.
    pub fn on_match(&mut self, store: &mut Store, id: &str, late: bool) -> Option<MatchMmr> {
        if !store.settings().truthy_at("mmr.enabled") {
            return None;
        }
        let i = store.data.matches.iter().rposition(|m| m.id == id)?;
        let r = &store.data.matches[i];
        let me_id = r.me.as_ref().and_then(|m| m.id.as_deref()).filter(|x| !x.is_empty())?;
        let pl = r.playlist_id?;
        if r.manual || !self.tracks(store, Some(pl)) {
            return None;
        }
        let k = Self::key(me_id, pl);
        let est = self.estimate(store, r, Some(&k));
        let covered = late && store.data.mmr.last.get(&k).is_some_and(|l| l.at > r.ended_at + SLACK_MS);
        let cur = if covered { None } else { self.current(store, &k) };
        let mm = MatchMmr {
            key: k.clone(),
            playlist: Some(pl),
            before: cur.map(|c| Num(round1(c.value))),
            after: cur.map(|c| Num(round1(c.value + est))),
            delta: Num(round1(est)),
            status: "estimated".into(),
            learned: Some(self.has_learned(store, &k)),
        };
        let rid = r.id.clone();
        store.data.matches[i].mmr = Some(mm.clone());
        if !covered {
            let list = store.data.mmr.pending.get_or_insert_with(&k, Vec::new);
            list.push(rid);
            if list.len() > MAX_PENDING {
                let n = list.len() - MAX_PENDING;
                list.drain(..n);
            }
        }
        store.save();
        Some(mm)
    }

    /// Partie supprimée de l'historique (ou dont le résultat a changé) : retirée de l'attente.
    pub fn forget(&mut self, store: &mut Store, id: &str) {
        for (_, ids) in store.data.mmr.pending.iter_mut() {
            ids.retain(|x| x != id);
        }
        self.invalidate();
        store.save();
    }

    /// MMR actuel d'un mode = dernière valeur réelle + variations estimées des parties en attente
    /// (une partie reste « en attente » tant que sa variation n'apparaît pas dans une valeur réelle).
    pub fn current(&self, store: &Store, k: &str) -> Option<Current> {
        let last = store.data.mmr.last.get(k)?;
        let mut extra = 0.0;
        let mut pending = 0;
        for id in store.data.mmr.pending.get(k).into_iter().flatten() {
            if let Some(mm) = store.get_match(id).and_then(|m| m.mmr.as_ref()) {
                // (`m.mmr.delta || 0`)
                extra += if mm.delta.0.is_nan() { 0.0 } else { mm.delta.0 };
                pending += 1;
            }
        }
        Some(Current { value: last.mmr.0 + extra, real: last.mmr.0, at: last.at, pending })
    }

    // ---------------------------------------------------------------- estimation

    fn learned(&self, store: &Store) -> &Learned {
        self.learn.get_or_init(|| {
            let mut l = Learned::default();
            for m in &store.data.matches {
                let Some(mm) = &m.mmr else { continue };
                let d = mm.delta.0;
                if mm.status != "exact" || !d.is_finite() || d.abs() > 60.0 {
                    continue;
                }
                let win = m.is_win();
                if win != (d > 0.0) {
                    continue; // incohérent : on n'apprend pas dessus
                }
                for (map, id) in [(&mut l.by_key, mm.key.as_str()), (&mut l.by_acc, account_of(&mm.key))] {
                    let e = map.get_or_insert_with(id, WinLoss::default);
                    if win { e.w.push(d) } else { e.l.push(d) }
                }
            }
            l
        })
    }

    /// Des vraies variations sont-elles connues pour ce mode (ou, à défaut, pour ce compte) ?
    pub fn has_learned(&self, store: &Store, k: &str) -> bool {
        let l = self.learned(store);
        l.by_key.get(k).is_some_and(|e| !e.w.is_empty() || !e.l.is_empty()) || l.by_acc.contains_key(account_of(k))
    }

    /// Variation estimée d'une partie : moyenne des 10 dernières vraies variations du même résultat dans ce
    /// mode, sinon pour ce compte, sinon l'estimation par défaut (±10). `k` : clé du mode (par défaut celle de la partie).
    pub fn estimate(&self, store: &Store, record: &MatchRecord, k: Option<&str>) -> f64 {
        let k = k.or_else(|| record.mmr.as_ref().map(|m| m.key.as_str()));
        let win = record.is_win();
        let l = self.learned(store);
        let avg = |a: &[f64]| (!a.is_empty()).then(|| a[a.len().saturating_sub(10)..].iter().fold(0.0, |s, x| s + x) / a.len().min(10) as f64);
        let pick = |e: Option<&WinLoss>| e.and_then(|e| avg(if win { &e.w } else { &e.l }));
        let v = k.and_then(|k| pick(l.by_key.get(k)).or_else(|| pick(l.by_acc.get(account_of(k))))).unwrap_or_else(|| {
            // `Math.abs(Number(defaultDelta)) || 10`
            let def = js_number(store.settings().at("mmr.defaultDelta")).abs();
            let def = if def == 0.0 || def.is_nan() { 10.0 } else { def };
            if win { def } else { -def }
        });
        round1(v)
    }

    // ---------------------------------------------------------------- bilan pour l'affichage

    /// Bilan MMR des parties de la session. `live_key` : mode de la partie en cours ; `account_id` : compte
    /// connecté (pour afficher un MMR même sans partie).
    pub fn summary(&self, store: &Store, session_matches: &[&MatchRecord], live_key: Option<&str>, account_id: Option<&str>) -> Summary {
        struct Acc {
            key: String,
            playlist: Option<i64>,
            delta: f64,
            games: i64,
            approx: bool,
            last_at: i64,
        }
        fn entry<'a>(keys: &'a mut Vec<Acc>, k: &str, playlist: Option<i64>) -> &'a mut Acc {
            let i = match keys.iter().position(|e| e.key == k) {
                Some(i) => i,
                None => {
                    keys.push(Acc { key: k.to_owned(), playlist, delta: 0.0, games: 0, approx: false, last_at: 0 });
                    keys.len() - 1
                }
            };
            &mut keys[i]
        }
        let live_key = live_key.filter(|k| !k.is_empty());
        let account_id = account_id.filter(|a| !a.is_empty());
        let last = &store.data.mmr.last;
        let mut keys: Vec<Acc> = Vec::new();
        for m in session_matches {
            let Some(mm) = m.mmr.as_ref().filter(|x| !x.key.is_empty()) else { continue };
            let e = entry(&mut keys, &mm.key, mm.playlist);
            e.delta += if mm.delta.0.is_nan() { 0.0 } else { mm.delta.0 };
            e.games += 1;
            if !mm.is_sure() {
                e.approx = true;
            }
            e.last_at = e.last_at.max(m.ended_at);
        }
        if let Some(lk) = live_key
            && let Some(l) = last.get(lk)
        {
            entry(&mut keys, lk, Some(l.playlist)).last_at = now_ms();
        }
        if keys.is_empty()
            && let Some(acc) = account_id
        {
            // pas encore de partie dans la session : dernier mode joué avec ce compte
            let mut mine: Vec<(&str, &Last)> = last.iter().filter(|(k, l)| account_of(k) == acc && self.tracks(store, Some(l.playlist))).collect();
            mine.sort_by_key(|(_, l)| std::cmp::Reverse(l.at));
            if let Some((k, l)) = mine.first() {
                entry(&mut keys, k, Some(l.playlist)).last_at = l.at;
            }
        }
        let mut list: Vec<SummaryEntry> = keys
            .into_iter()
            .map(|e| {
                let cur = self.current(store, &e.key);
                let pl = playlists::describe(e.playlist, true);
                SummaryEntry {
                    key: e.key,
                    playlist: e.playlist,
                    delta: Num(round1(e.delta)),
                    games: e.games,
                    approx: e.approx,
                    last_at: e.last_at,
                    name: pl.name,
                    short: pl.short,
                    current: cur.map(|c| js_round(c.value) as i64),
                    current_approx: cur.is_some_and(|c| c.pending > 0),
                    real_at: cur.map(|c| c.at),
                }
            })
            .collect();
        list.sort_by_key(|e| std::cmp::Reverse(e.last_at));
        let primary = live_key.and_then(|lk| list.iter().find(|e| e.key == lk)).or(list.first()).cloned();
        Summary { primary, list }
    }

    /// Dernières vraies valeurs connues (toutes, ou celles d'un compte), de la plus récente à la plus ancienne.
    pub fn known(&self, store: &Store, account_id: Option<&str>) -> Vec<Known> {
        let account_id = account_id.filter(|a| !a.is_empty());
        let mut out: Vec<Known> = store
            .data
            .mmr
            .last
            .iter()
            .filter(|(k, _)| account_id.is_none_or(|a| account_of(k) == a))
            .map(|(k, s)| Known {
                key: k.to_owned(),
                playlist: s.playlist,
                name: playlists::describe(Some(s.playlist), true).name,
                mmr: js_round(s.mmr.0) as i64,
                at: s.at,
                tier: s.tier,
            })
            .collect();
        out.sort_by_key(|k| std::cmp::Reverse(k.at));
        out
    }

    /// Vue du suivi pour les courbes d'évolution ([`crate::insights::mmr_series`]).
    pub fn view<'a>(&'a self, store: &'a Store) -> MmrView<'a> {
        MmrView { tracker: self, store }
    }
}

/// Le suivi et ses données, ensemble : ce dont les courbes d'évolution ont besoin.
pub struct MmrView<'a> {
    pub tracker: &'a MmrTracker,
    pub store: &'a Store,
}

impl MmrSource for MmrView<'_> {
    fn tracks(&self, playlist: Option<i64>) -> bool {
        self.tracker.tracks(self.store, playlist)
    }
    fn current(&self, key: &str) -> Option<(f64, bool)> {
        self.tracker.current(self.store, key).map(|c| (c.value, c.pending > 0))
    }
    fn for_each_sample(&self, f: &mut SampleFn<'_>) {
        for s in &self.store.data.mmr.samples {
            f(&s.key, Some(s.playlist), s.mmr.0, s.at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_thread_lang};
    use crate::record::MeStats;
    use crate::store::tests::TmpDir;
    use crate::vault::Vault;
    use serde_json::json;

    const ACC: &str = "Steam|76561190000000002|0";
    const K11: &str = "Steam|76561190000000002|0|11";
    const MIN: i64 = 60_000;

    /// Store neuf + suivi, comme `setup()` des tests de la v2.
    struct T {
        _dir: TmpDir,
        store: Store,
        mmr: MmrTracker,
        n: usize,
    }

    impl T {
        fn new() -> T {
            T::with(json!({}))
        }
        fn with(settings: Value) -> T {
            set_thread_lang(Some(Lang::En));
            let dir = TmpDir::new();
            let mut store = Store::open(&dir.0, Vault::none());
            store.patch_settings(&settings);
            let mmr = MmrTracker::new(&mut store);
            T { _dir: dir, store, mmr, n: 0 }
        }
        fn record(&mut self, result: &str, ended_at: i64, playlist: i64) -> MatchRecord {
            self.n += 1;
            MatchRecord {
                id: format!("m{}", self.n),
                started_at: Some(ended_at - 300_000),
                ended_at,
                result: result.into(),
                playlist_id: Some(playlist),
                me: Some(MeStats { id: Some(ACC.into()), name: "Nitro_42".into(), ..Default::default() }),
                ..Default::default()
            }
        }
        /// `match()` de la v2 : partie ajoutée puis estimée ; rend la partie juste après l'estimation.
        fn play(&mut self, result: &str, ended_at: i64) -> MatchRecord {
            self.play_in(result, ended_at, 11)
        }
        fn play_in(&mut self, result: &str, ended_at: i64, playlist: i64) -> MatchRecord {
            let r = self.record(result, ended_at, playlist);
            let id = r.id.clone();
            self.store.add_match(r);
            self.mmr.on_match(&mut self.store, &id, false);
            self.store.get_match(&id).unwrap().clone()
        }
        fn sample(&mut self, value: f64, at: i64) -> Option<MmrUpdate> {
            self.sample_in(value, at, 11)
        }
        fn sample_in(&mut self, value: f64, at: i64, playlist: i64) -> Option<MmrUpdate> {
            let s = MmrSample {
                account_id: ACC.into(),
                account_name: "Nitro_42".into(),
                playlist,
                mu: (value - 100.0) / 20.0,
                mmr: value,
                tier: None,
                party_size: None,
                at: Some(at),
                secs: None,
            };
            self.mmr.on_sample(&mut self.store, &s)
        }
        fn mm(&self, id: &str) -> MatchMmr {
            self.store.get_match(id).unwrap().mmr.clone().unwrap()
        }
        fn pending(&self, k: &str) -> Option<Vec<String>> {
            self.store.data.mmr.pending.get(k).cloned()
        }
    }

    fn n(x: f64) -> Option<Num> {
        Some(Num(x))
    }

    // ---------------------------------------------------------------- tests de la v2 (test/mmr.test.js)

    #[test]
    fn une_partie_entre_deux_files_variation_exacte() {
        let mut t = T::new();
        t.sample(687.4, 1000);
        let r = t.play("W", 2000);
        let mm = r.mmr.unwrap();
        assert_eq!(mm.status, "estimated");
        assert_eq!(mm.delta, Num(10.0), "estimation par défaut");
        assert_eq!(mm.before, n(687.4));
        t.sample(702.6, 3000);
        let m = t.mm(&r.id);
        assert_eq!(m.status, "exact");
        assert_eq!(m.delta, Num(15.2));
        assert_eq!(m.after, n(702.6));
        assert_eq!(t.pending(K11), Some(vec![]));
    }

    #[test]
    fn mise_a_jour_en_retard_cumul_reparti_sur_les_deux_parties() {
        let mut t = T::new();
        // durées réalistes : une partie dure plusieurs minutes
        t.sample(1000.0, 0);
        let a = t.play("W", 6 * MIN);
        t.sample(1000.0, 6 * MIN + MIN / 2); // relance trop rapide : pas encore mis à jour
        assert_eq!(t.mm(&a.id).status, "estimated");
        let b = t.play("L", 13 * MIN);
        t.sample(1001.0, 13 * MIN + MIN / 2); // +15 puis -14
        let (ma, mb) = (t.mm(&a.id), t.mm(&b.id));
        assert_eq!(ma.status, "grouped");
        assert!(ma.delta.0 > 0.0 && mb.delta.0 < 0.0, "{} / {}", ma.delta, mb.delta);
        assert_eq!(round1(ma.delta.0 + mb.delta.0), 1.0);
        assert_eq!(mb.after, n(1001.0));
    }

    #[test]
    fn variation_d_une_seule_partie_quand_deux_sont_en_attente() {
        let mut t = T::new();
        t.sample(1000.0, 1000);
        let a = t.play("W", 2000);
        let b = t.play("W", 3000);
        t.sample(1015.0, 2500); // file lancée entre les deux (log en retard) : ne concerne que A
        assert_eq!(t.mm(&a.id).status, "exact");
        assert_eq!(t.mm(&b.id).status, "estimated");
    }

    #[test]
    fn estimation_apprise_sur_tes_vraies_variations() {
        let mut t = T::new();
        t.sample(1000.0, 1000);
        t.play("W", 2000);
        t.sample(1016.0, 3000);
        t.play("L", 4000);
        t.sample(1002.0, 5000);
        let w = t.play("W", 6000).mmr.unwrap();
        let l = t.play("L", 7000).mmr.unwrap();
        assert_eq!(w.delta, Num(16.0));
        assert_eq!(w.learned, Some(true));
        assert_eq!(l.delta, Num(-14.0));
    }

    #[test]
    fn sans_valeur_reelle_estimation_seulement() {
        let mut t = T::with(json!({ "mmr": { "defaultDelta": 10 } }));
        let r = t.play("L", 2000);
        let mm = r.mmr.clone().unwrap();
        assert_eq!(mm.delta, Num(-10.0));
        assert_eq!(mm.before, None);
        let sum = t.mmr.summary(&t.store, &[&r], None, Some(ACC));
        let p = sum.primary.unwrap();
        assert_eq!(p.delta, Num(-10.0));
        assert!(p.approx);
        assert_eq!(p.current, None);
    }

    #[test]
    fn premier_mmr_connu_apres_des_parties_elles_restent_estimees() {
        let mut t = T::new();
        let a = t.play("W", 2000);
        t.sample(1200.0, 3000);
        assert_eq!(t.pending(K11), Some(vec![]));
        t.sample(1212.0, 4000);
        assert_eq!(t.mm(&a.id).status, "estimated");
    }

    #[test]
    fn bilan_de_session_et_mmr_actuel() {
        let mut t = T::new();
        t.sample(1100.0, 1000);
        t.play("W", 2000);
        t.sample(1112.0, 3000);
        t.play("W", 4000); // pas encore de valeur réelle après celle-ci
        let s = t.mmr.summary(&t.store, &t.store.session_matches(None), None, Some(ACC));
        let p = s.primary.clone().unwrap();
        assert_eq!(p.name, "2v2 Ranked");
        assert_eq!(p.delta, Num(24.0), "12 exact + 12 estimé");
        assert!(p.approx);
        assert_eq!(p.current, Some(1124));
        assert!(p.current_approx);
        // fichiers texte : {mmr} et {mmrd}
        let txt = s.text().unwrap();
        assert_eq!((txt.current, txt.delta), (Some(1124.0), 24.0));
        let vars = crate::text_export::template_vars(&crate::stats::Stats::default(), t.store.settings(), Some(txt));
        assert_eq!(&vars[..2], &[("mmr", "1124".to_owned()), ("mmrd", "+24".to_owned())]);
    }

    #[test]
    fn occasionnel_ignore_par_defaut_pris_en_compte_si_active() {
        let mut t = T::new();
        assert!(t.play_in("W", 2000, 2).mmr.is_none());
        let mut b = T::with(json!({ "mmr": { "includeCasual": true } }));
        assert!(b.play_in("W", 2000, 2).mmr.is_some());
    }

    #[test]
    fn partie_supprimee_retiree_de_l_attente() {
        let mut t = T::new();
        t.sample(1000.0, 1000);
        let a = t.play("W", 2000);
        assert_eq!(t.pending(K11), Some(vec![a.id.clone()]));
        t.mmr.forget(&mut t.store, &a.id);
        assert_eq!(t.pending(K11), Some(vec![]));
    }

    #[test]
    fn cas_reel_grosse_variation_sans_rapport_puis_defaite_bien_attribuee() {
        let mut t = T::new();
        let tt: i64 = 1_790_812_800_000; // Date.UTC(2026, 9, 1, 0, 0, 0)
        t.sample(1201.7, tt - 30 * 3_600_000); // la veille
        let w = t.play("W", tt - 3_600_000); // victoire
        let l1 = t.play("L", tt - 3_000_000); // défaite
        t.sample(1257.2, tt); // +55.5 : des parties ont été jouées sans RL-UI entre-temps
        let l2 = t.play("L", tt + 390_000); // défaite, et nouvelle file 20 s après
        t.sample(1248.0, tt + 410_000);
        assert_eq!(t.mm(&l2.id).delta, Num(-9.2));
        assert_eq!(t.mm(&l2.id).status, "exact");
        assert_eq!(t.mm(&w.id).status, "unknown", "les +55.5 ne sont pas mis sur une seule victoire");
        assert!(t.mm(&l1.id).delta.0 < 0.0, "une défaite reste négative");
    }

    #[test]
    fn file_relancee_tout_de_suite_la_variation_va_a_la_bonne_partie() {
        let mut t = T::new();
        let tt: i64 = 1_790_708_400_000; // Date.UTC(2026, 8, 29, 19, 0, 0)
        t.sample(1209.8, tt);
        let a = t.play("L", tt + 330_000); // défaite, file relancée 30 s après : le serveur n'a pas encore compté
        t.sample(1209.8, tt + 360_000); // inchangé
        let b = t.play("L", tt + 800_000); // 2e défaite
        t.sample(1190.8, tt + 840_000); // -19 : les deux défaites d'un coup
        let (da, db) = (t.mm(&a.id), t.mm(&b.id));
        assert!(da.delta.0 < 0.0 && db.delta.0 < 0.0, "{} / {}", da.delta, db.delta);
        assert_eq!(round1(da.delta.0 + db.delta.0), -19.0);
    }

    #[test]
    fn partie_finie_depuis_longtemps_toujours_comptee_dans_la_valeur_suivante() {
        let mut t = T::new();
        let tt: i64 = 1_790_704_800_000; // Date.UTC(2026, 8, 29, 18, 0, 0)
        t.sample(1184.5, tt);
        let a = t.play("L", tt + 400_000);
        let b = t.play("L", tt + 900_000);
        t.sample(1162.7, tt + 3_600_000); // une heure plus tard : -21.8 pour les deux défaites
        assert_eq!(t.mm(&a.id).status, "grouped");
        assert_eq!(t.mm(&b.id).status, "grouped");
    }

    #[test]
    fn estimation_par_defaut_10_et_l_ancien_reglage_12_passe_a_10() {
        let mut t = T::new();
        assert_eq!(t.play("W", 2000).mmr.unwrap().delta, Num(10.0));
        assert_eq!(t.play("L", 3000).mmr.unwrap().delta, Num(-10.0));
        let dir = TmpDir::new();
        std::fs::write(dir.0.join("data.json"), r#"{"settings":{"mmr":{"defaultDelta":12}}}"#).unwrap();
        let old = Store::open(&dir.0, Vault::none());
        assert_eq!(old.settings()["mmr"]["defaultDelta"], 10);
    }

    // ---------------------------------------------------------------- cas MMR de test/reliability.test.js

    #[test]
    fn partie_comptee_apres_coup_estimation_posee() {
        let mut t = T::new();
        // aucune vraie valeur depuis la partie : elle attend la prochaine, comme une partie normale
        t.sample(1000.0, 1000);
        let r = t.record("W", 5000, 11);
        let id = r.id.clone();
        t.store.insert_match(r);
        let mm = t.mmr.on_match(&mut t.store, &id, true).expect("estimation de MMR posée");
        assert_eq!((mm.status.as_str(), mm.delta, mm.before, mm.after), ("estimated", Num(10.0), n(1000.0), n(1010.0)));
        assert_eq!(t.pending(K11), Some(vec![id.clone()]));
        // une vraie valeur a été lue depuis : la variation y est déjà, la partie garde son estimation sans attendre
        t.sample(1020.0, 20_000);
        let late = t.record("L", 10_000, 11);
        let lid = late.id.clone();
        t.store.insert_match(late);
        let mm = t.mmr.on_match(&mut t.store, &lid, true).unwrap();
        assert_eq!((mm.status.as_str(), mm.delta, mm.before, mm.after), ("estimated", Num(-10.0), None, None));
        assert!(!t.pending(K11).unwrap().contains(&lid));
        assert_eq!(t.store.get_match(&lid).unwrap().mmr.as_ref(), Some(&mm));
        // la même partie, pas en retard : elle attendrait (et partirait de la valeur actuelle)
        let mm = t.mmr.on_match(&mut t.store, &lid, false).unwrap();
        assert_eq!(mm.before, n(1020.0));
        assert!(t.pending(K11).unwrap().contains(&lid));
    }

    #[test]
    fn retour_dans_une_partie_quittee_le_mmr_suit_le_vrai_resultat() {
        let mut t = T::new();
        let mut r = t.record("L", 2000, 11);
        r.abandon = Some(true);
        let guid = r.id.clone();
        t.store.add_match(r);
        t.mmr.on_match(&mut t.store, &guid, false);
        assert!(t.mm(&guid).delta.0 < 0.0);
        // le vrai résultat remplace l'abandon (même partie) : l'estimation part avec et elle est refaite
        let rec = t.store.get_match_mut(&guid).unwrap();
        rec.result = "W".into();
        rec.abandon = None;
        rec.mmr = None;
        t.mmr.forget(&mut t.store, &guid);
        t.mmr.on_match(&mut t.store, &guid, false);
        let mm = t.mm(&guid);
        assert!(mm.delta.0 > 0.0, "estimation refaite pour une victoire");
        assert_eq!(t.pending(&mm.key), Some(vec![guid.clone()]), "une seule fois en attente");
    }

    // ---------------------------------------------------------------- compléments

    #[test]
    fn valeurs_reelles_refusees_et_evenement_update() {
        let mut t = T::new();
        let first = t.sample(1000.0, 1000).unwrap();
        assert_eq!(serde_json::to_value(&first).unwrap(), json!({ "key": K11, "playlist": 11, "mmr": 1000, "delta": null, "assigned": [] }));
        assert_eq!(first.log, None);
        assert!(t.sample(1010.0, 1000).is_none(), "déjà traité (même date)");
        assert!(t.sample(1010.0, 900).is_none(), "déjà traité (plus ancienne)");
        let mut s = MmrSample {
            account_id: ACC.into(),
            account_name: String::new(),
            playlist: 11,
            mu: 1.0,
            mmr: 1.0,
            tier: None,
            party_size: None,
            at: None,
            secs: None,
        };
        assert!(t.mmr.on_sample(&mut t.store, &s).is_none(), "sans date");
        s.at = Some(5000);
        s.mmr = f64::NAN;
        assert!(t.mmr.on_sample(&mut t.store, &s).is_none(), "valeur illisible");
        s.mmr = 1000.0;
        s.account_id.clear();
        assert!(t.mmr.on_sample(&mut t.store, &s).is_none(), "sans compte");
        assert_eq!(t.store.data.mmr.samples.len(), 1);
        let a = t.play("W", 2000);
        let u = t.sample(1012.5, 3000).unwrap();
        assert_eq!(u.delta, n(12.5));
        assert_eq!(u.assigned, vec![a.id.clone()]);
        // variation sans partie en attente : message pour le journal
        let u = t.sample(1020.0, 4000).unwrap();
        assert!(u.assigned.is_empty());
        assert_eq!(u.log.as_deref(), Some("MMR changed without a tracked match (match played outside the app?)"));
        // variation inexpliquée par une seule victoire
        let w = t.play("W", 5000);
        let u = t.sample(1080.0, 6000).unwrap();
        assert!(u.log.unwrap().starts_with("MMR changed by +60:"));
        assert_eq!(t.mm(&w.id).status, "unknown");
        // dans le fichier : les champs de la v2, dans le même ordre
        let j = serde_json::to_string(&t.store.data.mmr.samples[0]).unwrap();
        assert_eq!(j, format!(r#"{{"key":"{K11}","accountId":"{ACC}","playlist":11,"mmr":1000,"mu":45,"tier":null,"partySize":null,"at":1000}}"#));
        let j = serde_json::to_string(t.store.data.mmr.last.get(K11).unwrap()).unwrap();
        assert_eq!(j, format!(r#"{{"mmr":1080,"mu":49,"tier":null,"at":6000,"playlist":11,"accountId":"{ACC}"}}"#));
        assert_eq!(t.mmr.last_sample_at(&t.store), 6000);
    }

    #[test]
    fn vraies_valeurs_limitees_aux_3000_dernieres_et_attente_aux_40_dernieres() {
        let mut t = T::new();
        for i in 0..3005 {
            t.sample(1000.0, 1000 + i);
        }
        assert_eq!(t.store.data.mmr.samples.len(), MAX_SAMPLES);
        assert_eq!(t.store.data.mmr.samples[0].at, 1005);
        for i in 0..45 {
            t.play("W", 10_000 + i);
        }
        let p = t.pending(K11).unwrap();
        assert_eq!(p.len(), MAX_PENDING);
        assert_eq!(p[0], "m6");
    }

    #[test]
    fn bilan_partie_en_cours_et_compte_sans_partie() {
        let mut t = T::new();
        t.sample(1100.0, 1000);
        t.sample_in(800.0, 2000, 13);
        t.sample_in(500.0, 3000, 2); // occasionnel : pas suivi par défaut
        // sans partie dans la session : dernier mode suivi joué avec ce compte
        let s = t.mmr.summary(&t.store, &[], None, Some(ACC));
        assert_eq!(s.list.len(), 1);
        let p = s.primary.unwrap();
        assert_eq!((p.key.as_str(), p.current, p.last_at, p.games, p.real_at), (&*format!("{ACC}|13"), Some(800), 2000, 0, Some(2000)));
        assert!(t.mmr.summary(&t.store, &[], None, Some("Epic|x|0")).primary.is_none());
        assert!(t.mmr.summary(&t.store, &[], None, None).primary.is_none());
        // une partie en 2v2, la partie en cours en 3v3 : le 3v3 passe en premier
        t.play("W", 4000);
        let k13 = format!("{ACC}|13");
        let s = t.mmr.summary(&t.store, &t.store.session_matches(None), Some(&k13), Some(ACC));
        assert_eq!(s.list.len(), 2);
        assert_eq!(s.primary.as_ref().unwrap().key, k13);
        assert_eq!(s.list[0].key, k13);
        assert_eq!(s.list[1].key, K11);
        let j = serde_json::to_value(&s.list[1]).unwrap();
        assert_eq!(
            j,
            json!({ "key": K11, "playlist": 11, "delta": 10, "games": 1, "approx": true, "lastAt": 4000, "name": "2v2 Ranked",
                    "short": "2v2", "current": 1110, "currentApprox": true, "realAt": 1000 })
        );
        // known : les plus récentes d'abord, filtrées par compte
        let k = t.mmr.known(&t.store, Some(ACC));
        assert_eq!(k.iter().map(|x| x.playlist).collect::<Vec<_>>(), vec![2, 13, 11]);
        assert_eq!(serde_json::to_value(&k[2]).unwrap(), json!({ "key": K11, "playlist": 11, "name": "2v2 Ranked", "mmr": 1100, "at": 1000, "tier": null }));
        assert!(t.mmr.known(&t.store, Some("Epic|x|0")).is_empty());
        assert_eq!(t.mmr.known(&t.store, None).len(), 3);
    }

    #[test]
    fn mmr_desactive_ou_partie_non_suivie() {
        let mut t = T::with(json!({ "mmr": { "enabled": false } }));
        assert!(t.play("W", 2000).mmr.is_none());
        let mut t = T::new();
        let mut r = t.record("W", 2000, 11);
        r.manual = true;
        let id = r.id.clone();
        t.store.add_match(r);
        assert!(t.mmr.on_match(&mut t.store, &id, false).is_none(), "partie saisie à la main");
        let mut r = t.record("W", 2000, 11);
        r.me = None;
        let id = r.id.clone();
        t.store.add_match(r);
        assert!(t.mmr.on_match(&mut t.store, &id, false).is_none(), "sans joueur");
        assert!(t.mmr.on_match(&mut t.store, "absente", false).is_none());
        assert!(t.store.data.mmr.pending.is_empty());
    }

    #[test]
    fn recalcul_complet_quand_l_attribution_change() {
        let mut t = T::new();
        assert_eq!(t.store.data.mmr.algo, Some(ALGO));
        t.sample(1000.0, 0);
        let a = t.play("W", 6 * MIN);
        t.sample(1000.0, 6 * MIN + MIN / 2);
        let b = t.play("L", 13 * MIN);
        t.sample(1001.0, 13 * MIN + MIN / 2);
        let c = t.play("W", 20 * MIN);
        t.sample(1016.0, 21 * MIN);
        let d = t.play("W", 30 * MIN); // encore en attente
        let before: Vec<MatchMmr> = [&a, &b, &c].iter().map(|r| t.mm(&r.id)).collect();
        // ancienne version de l'attribution : tout est recalculé à l'ouverture, avec le même résultat
        t.store.data.mmr.algo = Some(2);
        t.store.data.mmr.pending = KeyMap::new();
        let t2 = MmrTracker::new(&mut t.store);
        assert_eq!(t.store.data.mmr.algo, Some(ALGO));
        assert!(t.store.is_dirty());
        let after: Vec<MatchMmr> = [&a, &b, &c].iter().map(|r| t.mm(&r.id)).collect();
        assert_eq!(after, before);
        assert_eq!(t.pending(K11), Some(vec![d.id.clone()]));
        let md = t.mm(&d.id);
        assert_eq!((md.status.as_str(), md.before, md.after, md.learned), ("estimated", None, None, None));
        assert_eq!(md.delta, Num(t2.estimate(&t.store, t.store.get_match(&d.id).unwrap(), None)));
        // attribution à jour : rien n'est recalculé
        t.store.flush();
        t.store.data.mmr.pending = KeyMap::new();
        let _t3 = MmrTracker::new(&mut t.store);
        assert!(t.store.data.mmr.pending.is_empty() && !t.store.is_dirty());
    }

    #[test]
    fn recalcul_partie_et_vraie_valeur_a_la_meme_date() {
        // à date égale, la partie passe avant la vraie valeur (elle y est comptée)
        let mut t = T::new();
        t.sample(1000.0, 1000);
        let a = t.play("W", 5000);
        t.sample(1011.0, 5000);
        assert_eq!(t.mm(&a.id).status, "exact");
        t.store.data.mmr.algo = None;
        let _t = MmrTracker::new(&mut t.store);
        assert_eq!(t.mm(&a.id).status, "exact");
        assert_eq!(t.mm(&a.id).delta, Num(11.0));
    }

    #[test]
    fn recalcul_parties_a_la_meme_date_dans_l_ordre_du_tri_de_v8() {
        // résultat de la v2 (node) : les parties a, b, c finies au même moment sont vues dans l'ordre c, b, a
        let mut t = T::new();
        let k = "Steam|1|0|11";
        for (id, at, res) in [("a", 5000, "W"), ("b", 5000, "L"), ("c", 5000, "W"), ("d", 9000, "L")] {
            let mm = MatchMmr { key: k.into(), playlist: Some(11), delta: Num(0.0), status: "estimated".into(), ..Default::default() };
            t.store.data.matches.push(MatchRecord {
                id: id.into(),
                ended_at: at,
                result: res.into(),
                playlist_id: Some(11),
                mmr: Some(mm),
                ..Default::default()
            });
        }
        let s = |mmr: f64, at: i64| Sample { key: k.into(), account_id: "Steam|1|0".into(), playlist: 11, mmr: Num(mmr), at, ..Default::default() };
        t.store.data.mmr.samples = vec![s(1000.0, 1000), s(1010.0, 5000)];
        t.store.data.mmr.algo = Some(2);
        let _t = MmrTracker::new(&mut t.store);
        assert_eq!(t.pending(k), Some(vec!["b".to_owned(), "a".to_owned(), "d".to_owned()]));
        let st: Vec<(&str, &str, f64)> =
            t.store.data.matches.iter().map(|m| (m.id.as_str(), m.mmr.as_ref().unwrap().status.as_str(), m.mmr.as_ref().unwrap().delta.0)).collect();
        assert_eq!(st, vec![("a", "estimated", 10.0), ("b", "estimated", -10.0), ("c", "exact", 10.0), ("d", "estimated", -10.0)]);
    }

    #[test]
    fn estimation_reglage_par_defaut_lu_comme_number() {
        assert_eq!(js_number(&json!(12)), 12.0);
        assert_eq!(js_number(&json!(" 8 ")), 8.0);
        assert_eq!(js_number(&json!("0x10")), 16.0);
        assert_eq!(js_number(&json!("")), 0.0);
        assert!(js_number(&json!("inf")).is_nan());
        assert_eq!(js_number(&json!("-Infinity")), f64::NEG_INFINITY);
        assert_eq!(js_number(&json!(true)), 1.0);
        assert_eq!(js_number(&Value::Null), 0.0);
        assert!(js_number(&json!({})).is_nan());
        let mut t = T::new();
        t.store.settings_mut()["mmr"]["defaultDelta"] = json!("-7");
        assert_eq!(t.play("L", 1000).mmr.unwrap().delta, Num(-7.0));
        t.store.settings_mut()["mmr"]["defaultDelta"] = json!("abc");
        assert_eq!(t.play("W", 2000).mmr.unwrap().delta, Num(10.0));
    }

    #[test]
    fn compte_d_une_cle() {
        assert_eq!(account_of(K11), ACC);
        assert_eq!(account_of("abc"), "ab", "comme slice(0, -1)");
        assert_eq!(account_of(""), "");
        assert_eq!(MmrTracker::key(ACC, 11), K11);
    }

    // ---------------------------------------------------------------- données

    #[test]
    fn donnees_relues_et_reecrites_a_l_identique() {
        let src = json!({
            "samples": [
                { "key": "a|11", "accountId": "a", "playlist": 11, "mmr": 1100, "mu": 50, "tier": 12, "partySize": 2, "at": 5 },
                { "key": "a|11", "accountId": "a", "playlist": 11, "mmr": 1101.4, "mu": 50.07, "tier": null, "at": 6, "futur": [1] },
                { "key": "a|13", "accountId": "a", "playlist": 13, "mmr": 900, "at": 7 }
            ],
            "last": {
                "a|11": { "mmr": 1101.4, "mu": 50.07, "tier": null, "at": 6, "playlist": 11, "accountId": "a" },
                "a|13": { "mmr": 900, "at": 7, "playlist": 13, "accountId": "a", "x": true }
            },
            "pending": { "a|11": ["m1", "m2"], "a|13": [] },
            "algo": 3,
            "autre": { "y": 1 }
        });
        let d = MmrData::from_value(&src);
        assert_eq!(d.samples.len(), 3);
        assert_eq!(d.samples[1].tier, Some(None));
        assert_eq!(d.samples[1].party_size, None);
        assert_eq!(d.last.get("a|13").unwrap().mu, None);
        assert_eq!(d.pending.get("a|11").unwrap(), &vec!["m1".to_owned(), "m2".to_owned()]);
        let out = serde_json::to_value(&d).unwrap();
        assert_eq!(out, src);
        // nombres entiers écrits sans décimale, clés dans l'ordre de la v2
        let text = serde_json::to_string(&d).unwrap();
        assert!(text.starts_with(r#"{"samples":[{"key":"a|11","accountId":"a","playlist":11,"mmr":1100,"mu":50,"tier":12,"partySize":2,"at":5}"#), "{text}");
        assert!(text.ends_with(r#""pending":{"a|11":["m1","m2"],"a|13":[]},"algo":3,"autre":{"y":1}}"#), "{text}");
    }

    #[test]
    fn donnees_d_un_type_inattendu_lues_sans_erreur() {
        assert_eq!(MmrData::from_value(&json!("pas un objet")), MmrData::default());
        assert_eq!(MmrData::from_value(&json!([1, 2])), MmrData::default());
        let d = MmrData::from_value(&json!({
            "samples": { "x": 1 },
            "last": [1],
            "pending": { "k": "pas une liste", "j": [1, "m2", null, {}] },
            "algo": "3"
        }));
        assert!(d.samples.is_empty() && d.last.is_empty());
        assert_eq!(d.pending.get("k").unwrap(), &Vec::<String>::new());
        assert_eq!(d.pending.get("j").unwrap(), &vec!["1".to_owned(), "m2".to_owned()]);
        assert_eq!(d.algo, None, "algo illisible : l'historique sera recalculé");
        let d = MmrData::from_value(&json!({
            "samples": [7, { "key": "a|11" }, { "key": "a|11", "accountId": "a", "playlist": 11, "mmr": "x", "at": 1 },
                        { "key": "a|11", "accountId": "a", "playlist": 11, "mmr": 1, "at": 1, "tier": "haut" }],
            "last": { "a|11": null, "a|13": { "mmr": 1, "at": 1, "playlist": 13, "accountId": "a" } },
            "algo": 3.0
        }));
        assert_eq!(d.samples.len(), 1, "entrées illisibles ignorées");
        assert_eq!(d.samples[0].tier, Some(None), "type inattendu : null");
        assert_eq!(d.last.keys().collect::<Vec<_>>(), vec!["a|13"]);
        assert_eq!(d.algo, Some(3));
    }

    #[test]
    fn dictionnaire_ordonne_comme_un_objet_js() {
        let mut m: KeyMap<i64> = [("b".to_owned(), 1), ("a".to_owned(), 2), ("b".to_owned(), 3)].into_iter().collect();
        assert_eq!(m.keys().collect::<Vec<_>>(), vec!["b", "a"]);
        assert_eq!(m.get("b"), Some(&3));
        m.insert("c".into(), 4);
        m.insert("a".into(), 5);
        *m.get_or_insert_with("d", || 6) += 1;
        *m.get_or_insert_with("b", || 0) += 10;
        assert_eq!(serde_json::to_string(&m).unwrap(), r#"{"b":13,"a":5,"c":4,"d":7}"#);
        assert!(m.contains_key("d") && !m.contains_key("z") && m.len() == 4);
    }
}
