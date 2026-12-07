//! Conversions « façon JavaScript » sur des valeurs JSON, pour les modules portés tels quels de la v2
//! (compose, thèmes, galerie, Twitch) : `Number(v)`, `String(v)`, `||`, `===`, `slice` en unités UTF-16,
//! et `JSON.stringify(v, null, 2)`. Les règles de la v2 tiennent à ces détails (un `"12"` vaut 12, un `0` est faux…).

use crate::util::js_num_str;
use serde_json::{Map, Value};

/// `Number(v)` ; `None` = `undefined` (→ NaN).
pub fn to_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => str_to_number(s),
        // Number([5]) = 5, Number([]) = 0 : passe par String(v)
        Some(a @ Value::Array(_)) => str_to_number(&to_js_string(Some(a))),
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// Espaces retirés par `trim()` et par `Number("…")` (espaces Unicode, fins de ligne, BOM).
pub fn is_js_space(c: char) -> bool {
    matches!(c, '\u{9}'..='\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// `String.prototype.trim`
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `Number("…")` : décimal (avec exposant), `0x`/`0o`/`0b`, `Infinity` ; tout autre texte donne NaN.
pub fn str_to_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    let radix = |p: &str, r: u32| -> f64 {
        if p.is_empty() || !p.chars().all(|c| c.is_digit(r)) {
            return f64::NAN;
        }
        p.chars().fold(0.0, |acc, c| acc * f64::from(r) + f64::from(c.to_digit(r).unwrap_or(0)))
    };
    let lower = t.get(..2).map(str::to_ascii_lowercase);
    match lower.as_deref() {
        Some("0x") => return radix(&t[2..], 16),
        Some("0o") => return radix(&t[2..], 8),
        Some("0b") => return radix(&t[2..], 2),
        _ => {}
    }
    let (sign, body) = match t.as_bytes()[0] {
        b'+' => (1.0, &t[1..]),
        b'-' => (-1.0, &t[1..]),
        _ => (1.0, t),
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    // grammaire décimale stricte : chiffres[.chiffres] | .chiffres, puis exposant facultatif
    let b = body.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - s
    };
    let int = digits(&mut i);
    let mut frac = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        frac = digits(&mut i);
    }
    if int + frac == 0 {
        return f64::NAN;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return f64::NAN;
        }
    }
    if i != b.len() {
        return f64::NAN;
    }
    body.parse::<f64>().map(|x| sign * x).unwrap_or(f64::NAN)
}

/// `String(v)` ; `None` = `undefined`.
pub fn to_js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => js_num_str(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| if x.is_null() { String::new() } else { to_js_string(Some(x)) })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `String(v == null ? '' : v)`
pub fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        x => to_js_string(x),
    }
}

/// Vérité JS d'une valeur peut-être absente.
pub fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(crate::util::truthy)
}

/// `v || def` en valeur possédée.
pub fn or_val(v: Option<&Value>, def: Value) -> Value {
    match v {
        Some(x) if crate::util::truthy(x) => x.clone(),
        _ => def,
    }
}

/// `v || ''` en valeur (garde le type d'une valeur vraie, comme en JS).
pub fn or_empty(v: Option<&Value>) -> Value {
    or_val(v, Value::String(String::new()))
}

/// `v || 0` en valeur.
pub fn or_zero(v: Option<&Value>) -> Value {
    or_val(v, Value::from(0))
}

/// `a === b` (deux `undefined` sont égaux ; deux objets ne le sont jamais).
pub fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Null), Some(Value::Null)) => true,
        (Some(Value::Bool(x)), Some(Value::Bool(y))) => x == y,
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(Value::String(x)), Some(Value::String(y))) => x == y,
        _ => false,
    }
}

/// La valeur est-elle le nombre `n` (`v === n`) ?
pub fn is_num(v: Option<&Value>, n: f64) -> bool {
    v.and_then(Value::as_f64) == Some(n)
}

/// La valeur est-elle la chaîne `s` (`v === s`) ?
pub fn is_str(v: Option<&Value>, s: &str) -> bool {
    v.and_then(Value::as_str) == Some(s)
}

/// `Number.isFinite(v)` (sans conversion : seulement un nombre).
pub fn is_finite_num(v: Option<&Value>) -> bool {
    v.and_then(Value::as_f64).is_some_and(f64::is_finite)
}

/// `s.slice(0, max)` : `max` en unités UTF-16 (une paire de substitution coupée en deux est retirée entière).
pub fn slice16(s: &str, max: usize) -> String {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > max {
            return s[..i].to_owned();
        }
    }
    s.to_owned()
}

/// Longueur en unités UTF-16 (`s.length`).
pub fn len16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Remplace les caractères de contrôle (`[\u0000-\u001f\u007f]`) par des espaces.
pub fn no_ctrl(s: &str) -> String {
    s.chars().map(|c| if (c as u32) < 0x20 || c == '\u{7f}' { ' ' } else { c }).collect()
}

/// Nombre JSON écrit comme en JavaScript : les flottants entiers deviennent des entiers (récursif).
pub fn normalize(v: Value) -> Value {
    match v {
        Value::Number(n) if !n.is_i64() && !n.is_u64() => crate::util::num_value(n.as_f64().unwrap_or(f64::NAN)),
        Value::Array(a) => Value::Array(a.into_iter().map(normalize).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, normalize(v))).collect()),
        x => x,
    }
}

/// `JSON.stringify(v)`
pub fn stringify(v: &Value) -> String {
    serde_json::to_string(&normalize(v.clone())).unwrap_or_default()
}

/// `JSON.stringify(v, null, 2)`
pub fn stringify_pretty(v: &Value) -> String {
    serde_json::to_string_pretty(&normalize(v.clone())).unwrap_or_default()
}

/// `JSON.parse(texte.replace(/^﻿/, ''))`
pub fn parse(bytes: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(bytes);
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)).ok()
}

/// `{ ...a, ...b }` : les clés de `b` remplacent celles de `a` à leur place, les nouvelles vont à la fin.
pub fn spread(a: &Value, b: &Value) -> Value {
    let mut out = a.as_object().cloned().unwrap_or_default();
    if let Some(m) = b.as_object() {
        for (k, v) in m {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// Objet JSON vide.
pub fn obj() -> Map<String, Value> {
    Map::new()
}

/// Variables d'un texte traduit, écrites comme `String(v)` ; une valeur nulle ou absente est sautée
/// (le texte garde alors `{nom}`, comme `fill` dans `web/shared/i18n.js`).
pub fn vars<'a>(list: &[(&'a str, Option<&Value>)]) -> Vec<(&'a str, String)> {
    list.iter().filter(|(_, v)| !matches!(v, None | Some(Value::Null))).map(|(k, v)| (*k, to_js_string(*v))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn number_et_string_comme_en_js() {
        assert_eq!(to_number(Some(&json!(" 12 "))), 12.0);
        assert_eq!(to_number(Some(&json!(""))), 0.0);
        assert_eq!(to_number(Some(&json!("0x10"))), 16.0);
        assert!(to_number(Some(&json!("12px"))).is_nan());
        assert!(to_number(Some(&json!("inf"))).is_nan());
        assert_eq!(to_number(Some(&json!("-Infinity"))), f64::NEG_INFINITY);
        assert_eq!(to_number(Some(&json!(".5e1"))), 5.0);
        assert!(to_number(None).is_nan());
        assert_eq!(to_number(Some(&Value::Null)), 0.0);
        assert_eq!(to_number(Some(&json!([7]))), 7.0);
        assert_eq!(to_js_string(Some(&json!([1, null, "a"]))), "1,,a");
        assert_eq!(to_js_string(Some(&json!(1.5))), "1.5");
        assert_eq!(slice16("a😀b", 2), "a");
        assert_eq!(len16("a😀b"), 4);
        assert_eq!(stringify(&json!({"a": 1.0})), r#"{"a":1}"#);
    }
}
