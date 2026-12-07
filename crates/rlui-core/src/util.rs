//! Petits outils partagés : nombres « façon JavaScript », dates, identifiants, accès aux réglages JSON.
//!
//! La v2 était écrite en JavaScript : ses arrondis (`Math.round`), sa façon d'écrire les nombres
//! (`5` et non `5.0`) et sa notion de « vrai » (`!!x`) se retrouvent dans les textes et les fichiers.
//! Ces fonctions les reproduisent pour que la v3 écrive exactement la même chose.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::fmt;

/// `Math.round` : arrondi à l'entier le plus proche, les moitiés vers +∞ (−2,5 → −2).
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// `Math.round(x * 10) / 10`
pub fn round1(x: f64) -> f64 {
    js_round(x * 10.0) / 10.0
}

/// `String(x)` pour un nombre : `5`, `-3`, `1186.2`, `0` (jamais `-0` ni `5.0`).
pub fn js_num_str(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.fract() == 0.0 && x.abs() < 1e21 {
        return format!("{}", x as i128);
    }
    format!("{x}")
}

/// Nombre écrit comme en JavaScript dans le JSON : entier sans `.0`.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Num(pub f64);

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let x = self.0;
        if !x.is_finite() {
            return s.serialize_unit(); // JSON.stringify(NaN) = null
        }
        if x.fract() == 0.0 && x.abs() < 9.007_199_254_740_992e15 {
            s.serialize_i64(x as i64)
        } else {
            s.serialize_f64(x)
        }
    }
}

impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Num(f64::deserialize(d)?))
    }
}

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&js_num_str(self.0))
    }
}

impl From<f64> for Num {
    fn from(v: f64) -> Self {
        Num(v)
    }
}

impl From<i64> for Num {
    fn from(v: i64) -> Self {
        Num(v as f64)
    }
}

/// Valeur JSON d'un nombre calculé : entier quand il n'a pas de décimales.
pub fn num_value(x: f64) -> Value {
    if x.is_finite() && x.fract() == 0.0 && x.abs() < 9.007_199_254_740_992e15 {
        Value::from(x as i64)
    } else if x.is_finite() {
        Value::from(x)
    } else {
        Value::Null
    }
}

/// Vérité au sens JavaScript (`!!v`).
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

static NULL: Value = Value::Null;

/// Lecture tolérante d'un objet JSON par chemin pointé (`"overlay.labelWin"`) : jamais de panique,
/// une valeur absente ou d'un autre type donne la valeur « vide » du type demandé.
pub trait JsonExt {
    fn at(&self, path: &str) -> &Value;
    fn str_at(&self, path: &str) -> &str {
        self.at(path).as_str().unwrap_or("")
    }
    /// `true` seulement pour le booléen `true` (pas la vérité JS).
    fn bool_at(&self, path: &str) -> bool {
        self.at(path).as_bool().unwrap_or(false)
    }
    fn truthy_at(&self, path: &str) -> bool {
        truthy(self.at(path))
    }
    fn num_at(&self, path: &str) -> Option<f64> {
        self.at(path).as_f64()
    }
}

impl JsonExt for Value {
    fn at(&self, path: &str) -> &Value {
        let mut cur = self;
        for part in path.split('.') {
            cur = match cur {
                Value::Object(m) => m.get(part).unwrap_or(&NULL),
                Value::Array(a) => part.parse::<usize>().ok().and_then(|i| a.get(i)).unwrap_or(&NULL),
                _ => &NULL,
            };
        }
        cur
    }
}

impl JsonExt for Map<String, Value> {
    fn at(&self, path: &str) -> &Value {
        let (first, rest) = path.split_once('.').map_or((path, None), |(a, b)| (a, Some(b)));
        match (self.get(first), rest) {
            (Some(v), Some(r)) => v.at(r),
            (Some(v), None) => v,
            (None, _) => &NULL,
        }
    }
}

/// Lecture tolérante des champs d'un objet JSON (enregistrements de data.json).
pub mod field {
    use super::js_round;
    use serde_json::{Map, Value};

    pub fn str(o: &Map<String, Value>, k: &str) -> Option<String> {
        o.get(k).and_then(Value::as_str).map(str::to_owned)
    }
    pub fn f64(o: &Map<String, Value>, k: &str) -> Option<f64> {
        o.get(k).and_then(Value::as_f64).filter(|f| f.is_finite())
    }
    pub fn i64(o: &Map<String, Value>, k: &str) -> Option<i64> {
        match o.get(k)? {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| js_round(f) as i64)),
            _ => None,
        }
    }
    /// `!!o[k]`
    pub fn truthy(o: &Map<String, Value>, k: &str) -> bool {
        o.get(k).is_some_and(super::truthy)
    }
}

/// `Number(v)` de JavaScript pour une valeur JSON (NaN si non convertible).
pub fn js_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js_number_str(s),
        Value::Array(a) if a.is_empty() => 0.0,
        Value::Array(a) if a.len() == 1 => js_number_str(&js_string(&a[0])),
        _ => f64::NAN,
    }
}

/// `Number("…")` : blancs ignorés, vide = 0, `Infinity`, hexadécimal `0x…` ; « inf » ou « nan » = NaN.
fn js_number_str(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    for (p, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(digits) = t.strip_prefix(p) {
            return u64::from_str_radix(digits, radix).map_or(f64::NAN, |n| n as f64);
        }
    }
    // (Rust accepte aussi « inf », « nan »… que JavaScript refuse)
    if t.bytes().any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E') {
        return f64::NAN;
    }
    t.parse().unwrap_or(f64::NAN)
}

/// `String(v)` de JavaScript pour une valeur JSON.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_num_str(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(|x| if x.is_null() { String::new() } else { js_string(x) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// Heure locale (ms) de l'instant `utc_ms`, selon le fuseau du système.
pub fn local_ms(utc_ms: i64) -> i64 {
    utc_ms + crate::rl_log_watcher::local_time::LocalZone::current().offset_at(utc_ms)
}

/// « 14:07 » aujourd'hui, « 08/10 14:07 » sinon, en heure locale et au format de la langue
/// (`when` du diagnostic de la v2 : fr-FR, ou en-US « 02:07 PM » et « 10/08 »).
pub fn local_when(at: i64, now: i64) -> String {
    if at == 0 {
        return String::new();
    }
    let zone = crate::rl_log_watcher::local_time::LocalZone::current();
    let (l, ln) = (at + zone.offset_at(at), now + zone.offset_at(now));
    let fr = crate::i18n::lang() == crate::i18n::Lang::Fr;
    let (h, mi) = (l.rem_euclid(86_400_000) / 3_600_000, l.rem_euclid(3_600_000) / 60_000);
    let time = if fr {
        format!("{h:02}:{mi:02}")
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        format!("{h12:02}:{mi:02} {}", if h < 12 { "AM" } else { "PM" })
    };
    let (day, today) = (l.div_euclid(86_400_000), ln.div_euclid(86_400_000));
    if day == today {
        return time;
    }
    let (_, m, d) = civil_from_days(day);
    if fr { format!("{d:02}/{m:02} {time}") } else { format!("{m:02}/{d:02} {time}") }
}

/// Heure actuelle en millisecondes depuis 1970 (`Date.now()`).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Jours depuis 1970 → (année, mois, jour) — algorithme de H. Hinnant (calendrier grégorien proleptique).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// (année, mois, jour) → jours depuis 1970.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `new Date(ms).toISOString()` : `2026-09-01T18:08:00.000Z`
pub fn iso_string(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (y, mo, d) = civil_from_days(days);
    let (h, mi, s, milli) = (rem / 3_600_000, rem / 60_000 % 60, rem / 1000 % 60, rem % 1000);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{milli:03}Z")
}

/// Identifiant unique (`crypto.randomUUID()`).
pub fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Octets aléatoires du système.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("générateur aléatoire du système");
    b
}

/// Clé d'accès de l'API locale : 9 octets aléatoires en base64url (12 caractères), comme la v2.
pub fn random_api_key() -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes::<9>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn arrondi_js() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-2.6), -3.0);
        assert_eq!(js_round(0.499_999_999_999_999_94), 0.0);
        assert_eq!(round1(1186.25), 1186.3);
        assert_eq!(round1(-0.05), -0.0);
    }

    #[test]
    fn nombres_ecrits_comme_en_js() {
        assert_eq!(js_num_str(5.0), "5");
        assert_eq!(js_num_str(-0.0), "0");
        assert_eq!(js_num_str(1186.2), "1186.2");
        assert_eq!(serde_json::to_string(&Num(5.0)).unwrap(), "5");
        assert_eq!(serde_json::to_string(&Num(0.7)).unwrap(), "0.7");
        assert_eq!(num_value(3.0), json!(3));
    }

    #[test]
    fn verite_et_chemins() {
        let v = json!({ "a": { "b": [1, { "c": "x" }] }, "z": 0, "s": "" });
        assert_eq!(v.str_at("a.b.1.c"), "x");
        assert_eq!(v.at("a.nope.c"), &Value::Null);
        assert!(!v.truthy_at("z") && !v.truthy_at("s") && v.truthy_at("a"));
    }

    #[test]
    fn dates_iso() {
        // Date.UTC(2026, 8, 1, 18, 0, 0)
        let t = 1_788_285_600_000;
        assert_eq!(iso_string(t), "2026-09-01T18:00:00.000Z");
        assert_eq!(iso_string(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(days_from_civil(2026, 9, 1), t / 86_400_000);
        assert_eq!(random_api_key().len(), 12);
    }
}
