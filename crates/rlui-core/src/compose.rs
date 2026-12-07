//! Compositions RL-UI : un overlay décrit par des données (une toile, des éléments posés dessus), jamais par du code.
//!
//! Copie fidèle en Rust de la partie « données » de `web/shared/compose.js` (qui reste la référence des pages web) :
//! validation (`clean`), valeurs affichées (`data_from`, `caster_data`, `value_of`, `visible`) et jeux d'exemple.
//! Le rendu DOM du fichier JS n'a pas d'équivalent ici : les pages le gardent.
//!
//! Les compositions restent des `serde_json::Value` (clés dans le même ordre que la v2) : elles sont écrites telles
//! quelles dans `theme.json` et envoyées aux pages.

use crate::jsval::{self, is_num, is_str, or_empty, or_zero, str_or_empty, strict_eq, to_js_string, to_number, truthy};
use crate::util::{js_num_str, js_round, num_value};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const FORMAT: i64 = 2;
pub const TYPES: &[&str] = &["box", "text", "value", "image", "results", "bar", "arc", "players", "pips", "board"];
pub const CASTER_TYPES: &[&str] = &["box", "text", "value", "image", "arc", "players", "pips", "board"];
pub const SESSION_TYPES: &[&str] = &["box", "text", "value", "image", "results", "bar", "arc"];
pub const FONTS: &[&str] = &["Unbounded", "Onest", "Barlow Condensed", "Archivo"];
/// Overlays qu'un thème peut composer.
pub const KINDS: &[&str] = &["counter", "boost", "alerts", "history", "summary", "caster"];

/// Toile proposée pour chaque overlay.
pub fn size_of(kind: &str) -> Option<(i64, i64)> {
    Some(match kind {
        "counter" => (1000, 220),
        "boost" => (480, 320),
        "alerts" => (1920, 1080),
        "history" => (700, 90),
        "summary" | "caster" => (1920, 1080),
        _ => return None,
    })
}

pub fn types_for(kind: &str) -> &'static [&'static str] {
    if kind == "caster" { CASTER_TYPES } else { SESSION_TYPES }
}

/// Jauge de boost du jeu sur un écran 1920 × 1080 : distance de son centre aux bords droit et bas, rayon extérieur.
pub struct Gauge {
    pub right: i64,
    pub bottom: i64,
    pub radius: i64,
}
pub const GAUGE: Gauge = Gauge { right: 156, bottom: 150, radius: 118 };

pub const SESSION_BINDS: &[&str] = &["wins", "losses", "record", "winRate", "streak", "bestStreak", "otRecord", "mmr", "mmrDelta", "played", "mvps", "labelWin", "labelLoss"];
pub const LIVE_BINDS: &[&str] = &["mode", "clock", "score"];
pub const ALERT_BINDS: &[&str] = &["alertTitle", "alertDetail", "matchScore", "matchMmr", "matchOt"];
pub const RECAP_BINDS: &[&str] = &["timePlayed", "goals", "assists", "saves", "goalDiff", "player"];
/// Valeurs du caster, rangées par bloc (c'est aussi l'ordre du choix dans l'éditeur).
pub const CASTER_GROUPS: &[(&str, &[&str])] = &[
    ("match", &["teamName0", "teamName1", "teamScore0", "teamScore1", "matchClock", "clockNote"]),
    ("series", &["seriesLine", "seriesTitle", "seriesInfo", "seriesWins0", "seriesWins1"]),
    ("target", &["tgName", "tgTeam", "tgBoost", "tgScore", "tgGoals", "tgAssists", "tgSaves", "tgShots", "tgDemos"]),
    ("goal", &["goalScorer", "goalAssist", "goalSpeed"]),
    ("feed", &["feedLabel", "feedText"]),
    ("post", &["finalScore", "winnerLine"]),
];

pub fn caster_binds() -> Vec<&'static str> {
    CASTER_GROUPS.iter().flat_map(|(_, b)| b.iter().copied()).collect()
}

fn is_caster_bind(b: &str) -> bool {
    CASTER_GROUPS.iter().any(|(_, l)| l.contains(&b))
}

/// Toutes les valeurs qu'un élément « value » peut afficher.
pub fn binds() -> Vec<&'static str> {
    [SESSION_BINDS, LIVE_BINDS, ALERT_BINDS, RECAP_BINDS].concat().into_iter().chain(caster_binds()).collect()
}

fn is_bind(b: &str) -> bool {
    SESSION_BINDS.contains(&b) || LIVE_BINDS.contains(&b) || ALERT_BINDS.contains(&b) || RECAP_BINDS.contains(&b) || is_caster_bind(b)
}

pub fn binds_for(kind: &str) -> Vec<&'static str> {
    match kind {
        "counter" | "boost" => [SESSION_BINDS, LIVE_BINDS].concat(),
        "caster" => caster_binds(),
        "alerts" => [ALERT_BINDS, SESSION_BINDS].concat(),
        "history" => SESSION_BINDS.to_vec(),
        "summary" => [SESSION_BINDS, RECAP_BINDS].concat(),
        _ => vec![],
    }
}

pub const IMAGE_BINDS: &[&str] = &["teamLogo0", "teamLogo1", "tgPhoto"];
pub const ARC_BINDS: &[&str] = &["winRate", "tgBoost"];

pub fn arc_binds_for(kind: &str) -> &'static [&'static str] {
    match kind {
        "caster" => &["tgBoost"],
        k if KINDS.contains(&k) => &["winRate"],
        _ => &[],
    }
}

pub const ALERT_WHEN: &[&str] = &["alertWin", "alertLoss", "alertOt", "alertOtEnd", "alertStreak", "alertMvp", "matchScore", "matchMmr"];
pub const CASTER_WHEN: &[&str] = &["replay", "ended", "series", "boosts", "target", "goal", "feed", "post"];
const BASE_WHEN: &[&str] = &["always", "match", "idle", "overtime", "winStreak", "lossStreak", "mmr"];

pub fn when_list() -> Vec<&'static str> {
    [BASE_WHEN, ALERT_WHEN, CASTER_WHEN].concat()
}

pub fn is_when(w: &str) -> bool {
    BASE_WHEN.contains(&w) || ALERT_WHEN.contains(&w) || CASTER_WHEN.contains(&w)
}

/// Bloc du caster auquel appartient une condition (pour `?hide=bug,boosts,target,goals,feed,post`).
fn caster_part(when: &str) -> Option<&'static str> {
    Some(match when {
        "always" | "overtime" | "replay" | "ended" | "series" => "bug",
        "boosts" => "boosts",
        "target" => "target",
        "goal" => "goals",
        "feed" => "feed",
        "post" => "post",
        _ => return None,
    })
}

pub fn when_for(kind: &str) -> Vec<&'static str> {
    match kind {
        "counter" | "boost" => BASE_WHEN.to_vec(),
        "caster" => [&["always", "overtime"][..], CASTER_WHEN].concat(),
        "alerts" => [&["always"][..], ALERT_WHEN, &["winStreak"][..]].concat(),
        "history" | "summary" => vec!["always", "winStreak", "lossStreak", "mmr"],
        _ => vec![],
    }
}

pub const ENTER: &[&str] = &["slide", "rise", "pop", "fade", "none"];
pub const TOKENS: &[&str] = &["win", "loss", "ot", "white", "black", "auto", "event", "team", "team0", "team1"];

pub fn tokens_for(kind: &str) -> &'static [&'static str] {
    match kind {
        "boost" => &["team"],
        "alerts" => &["event"],
        "caster" => &["team0", "team1", "event"],
        _ => &[],
    }
}

pub struct Limits {
    pub min_w: f64,
    pub max_w: f64,
    pub min_h: f64,
    pub max_h: f64,
    pub elements: usize,
    pub text: usize,
    pub affix: usize,
    pub name: usize,
}
pub const LIMITS: Limits = Limits { min_w: 40.0, max_w: 1920.0, min_h: 20.0, max_h: 1080.0, elements: 120, text: 80, affix: 12, name: 40 };

/// Situations d'aperçu de chaque overlay : « a:… » une alerte de ce type, « c:… » un moment de la partie castée.
pub fn samples(kind: &str) -> &'static [&'static str] {
    match kind {
        "counter" => &["idle", "match", "overtime", "cold", "empty"],
        "boost" => &["match", "overtime", "idle", "cold", "empty"],
        "alerts" => &["a:win", "a:loss", "a:overtime", "a:ot_win", "a:ot_loss", "a:streak"],
        "history" | "summary" => &["idle", "cold", "empty"],
        "caster" => &["c:live", "c:goal", "c:overtime", "c:post"],
        _ => &[],
    }
}

/// Traduction : `(clé, variables) -> texte`.
pub type Tr<'a> = &'a dyn Fn(&str, &[(&str, String)]) -> String;

/// La traduction par défaut de compose.js : la clé elle-même.
pub fn tr_keys(k: &str, _: &[(&str, String)]) -> String {
    k.to_owned()
}

/// Les textes de l'app, dans sa langue.
pub fn tr_app(k: &str, v: &[(&str, String)]) -> String {
    crate::i18n::tv(k, v)
}

// ------------------------------------------------------------------ validation

/// `num(v, def, min, max, round)` de compose.js, sur un nombre déjà converti.
fn numf(n: f64, def: f64, min: f64, max: f64, round: bool) -> Value {
    let n = if n.is_finite() { n } else { def };
    let n = n.max(min).min(max);
    num_value(if round { js_round(n) } else { js_round(n * 100.0) / 100.0 })
}

fn num(v: Option<&Value>, def: f64, min: f64, max: f64) -> Value {
    numf(to_number(v), def, min, max, true)
}

/// `v == null ? d : v` puis `Number(…)`
fn nz(v: Option<&Value>, d: f64) -> f64 {
    match v {
        None | Some(Value::Null) => d,
        x => to_number(x),
    }
}

/// `Math.round(Number(e.weight) / 100) * 100`
fn weight_of(v: Option<&Value>) -> f64 {
    js_round(to_number(v) / 100.0) * 100.0
}

fn pick(v: Option<&Value>, list: &[&str], def: &str) -> Value {
    match v.and_then(Value::as_str) {
        Some(s) if list.contains(&s) => Value::from(s),
        _ => Value::from(def),
    }
}

/// `String(v || '')`
fn str_truthy(v: Option<&Value>) -> String {
    if truthy(v) { to_js_string(v) } else { String::new() }
}

fn text_of(v: Option<&Value>, max: usize) -> Value {
    Value::from(jsval::slice16(&jsval::no_ctrl(&str_or_empty(v)), max))
}

fn is_hex6(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn color(v: Option<&Value>, def: &str) -> Value {
    let s = jsval::js_trim(&str_truthy(v)).to_lowercase();
    if is_hex6(&s) || TOKENS.contains(&s.as_str()) { Value::from(s) } else { Value::from(def) }
}

/// `/\.(png|jpe?g|webp|gif)$/i`
pub fn has_image_ext(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif"].iter().any(|e| l.ends_with(e))
}

/// Chemin d'image : relatif au dossier du thème, sans remontée, une image et rien d'autre (`''` sinon).
pub fn image_path(v: Option<&Value>) -> String {
    let s = str_truthy(v).replace('\\', "/");
    let s = s.trim_start_matches('/');
    if s.is_empty() || jsval::len16(s) > 120 || !has_image_ext(s) {
        return String::new();
    }
    if s.split('/').any(|p| p == ".." || p.is_empty() || p.starts_with('.')) {
        return String::new();
    }
    if s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b' ')) { s.to_owned() } else { String::new() }
}

struct TypoDef {
    font: &'static str,
    size: f64,
    weight: f64,
    color: &'static str,
    align: &'static str,
}
const TYPO: TypoDef = TypoDef { font: "Unbounded", size: 32.0, weight: 700.0, color: "white", align: "left" };

fn typography(out: &mut Map<String, Value>, e: &Map<String, Value>, d: &TypoDef) {
    out.insert("font".into(), pick(e.get("font"), FONTS, d.font));
    out.insert("size".into(), num(e.get("size"), d.size, 6.0, 400.0));
    out.insert("weight".into(), numf(weight_of(e.get("weight")), d.weight, 100.0, 900.0, true));
    out.insert("italic".into(), Value::from(truthy(e.get("italic"))));
    out.insert("upper".into(), Value::from(truthy(e.get("upper"))));
    out.insert("spacing".into(), numf(to_number(e.get("spacing")), 0.0, -10.0, 60.0, false));
    out.insert("color".into(), color(e.get("color"), d.color));
    out.insert("align".into(), pick(e.get("align"), &["left", "center", "right"], d.align));
    out.insert("valign".into(), pick(e.get("valign"), &["top", "middle", "bottom"], "middle"));
    out.insert("shadow".into(), pick(e.get("shadow"), &["none", "soft", "outline"], "none"));
    out.insert("fit".into(), Value::from(truthy(e.get("fit"))));
}

fn valid_id(s: &str) -> bool {
    (1..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Ramène un élément à ce que le format permet. `None` si son type est inconnu.
pub fn clean_element(e: &Value, i: usize, seen: &mut HashSet<String>) -> Option<Value> {
    let e = e.as_object()?;
    let ty = e.get("type").and_then(Value::as_str).filter(|t| TYPES.contains(t))?;
    let raw_id = str_truthy(e.get("id"));
    let mut id = if valid_id(&raw_id) { raw_id } else { String::new() };
    // identifiant absent, invalide ou déjà pris : on en donne un libre
    let mut k = i + 1;
    while id.is_empty() || seen.contains(&id) {
        id = format!("e{k}");
        k += 1;
    }
    seen.insert(id.clone());
    let mut out = Map::new();
    let mut put = |k: &str, v: Value| {
        out.insert(k.into(), v);
    };
    put("id", Value::from(id));
    put("type", Value::from(ty));
    put("name", text_of(e.get("name"), LIMITS.name));
    put("x", num(e.get("x"), 0.0, -2000.0, 4000.0));
    put("y", num(e.get("y"), 0.0, -2000.0, 4000.0));
    put("w", num(e.get("w"), 100.0, 1.0, 4000.0));
    put("h", num(e.get("h"), 40.0, 1.0, 4000.0));
    put("rotate", num(e.get("rotate"), 0.0, -180.0, 180.0));
    put("opacity", numf(nz(e.get("opacity"), 1.0), 1.0, 0.0, 1.0, false));
    put("when", pick(e.get("when"), &when_list(), "always"));
    put("hidden", Value::from(truthy(e.get("hidden"))));
    let g = |k: &str| e.get(k);
    let team_of = || if to_number(g("team")) == 1.0 { 1 } else { 0 };
    match ty {
        "box" => {
            put("fill", color(g("fill"), "#0a0f11"));
            put("fillOpacity", numf(nz(g("fillOpacity"), 1.0), 1.0, 0.0, 1.0, false));
            put("radius", num(g("radius"), 0.0, 0.0, 400.0));
            put("cut", num(g("cut"), 0.0, 0.0, 400.0));
            put("cutCorner", pick(g("cutCorner"), &["tr", "tl", "br", "bl"], "tr"));
            put("borderWidth", num(g("borderWidth"), 0.0, 0.0, 40.0));
            put("borderColor", color(g("borderColor"), "white"));
            put("borderOpacity", numf(nz(g("borderOpacity"), 1.0), 1.0, 0.0, 1.0, false));
            put("shadow", pick(g("shadow"), &["none", "soft", "strong"], "none"));
        }
        "text" => {
            typography(&mut out, e, &TYPO);
            out.insert("text".into(), text_of(g("text"), LIMITS.text));
        }
        "value" => {
            typography(&mut out, e, &TYPO);
            let bind = match g("bind").and_then(Value::as_str) {
                Some(b) if is_bind(b) => b,
                _ => "wins",
            };
            out.insert("bind".into(), Value::from(bind));
            out.insert("prefix".into(), text_of(g("prefix"), LIMITS.affix));
            out.insert("suffix".into(), text_of(g("suffix"), LIMITS.affix));
        }
        "image" => {
            put("src", Value::from(image_path(g("src"))));
            put("fit", pick(g("fit"), &["contain", "cover", "fill"], "contain"));
            put("radius", num(g("radius"), 0.0, 0.0, 400.0));
            if let Some(b) = g("bind").and_then(Value::as_str).filter(|b| IMAGE_BINDS.contains(b)) {
                put("bind", Value::from(b));
            }
        }
        "results" => {
            put("count", num(g("count"), 8.0, 1.0, 20.0));
            put("gap", num(g("gap"), 4.0, 0.0, 40.0));
            put("radius", num(g("radius"), 6.0, 0.0, 100.0));
            put("letters", Value::from(g("letters") != Some(&Value::Bool(false))));
            put("dir", pick(g("dir"), &["row", "column"], "row"));
            put("font", pick(g("font"), FONTS, "Onest"));
            put("weight", numf(weight_of(g("weight")), 700.0, 100.0, 900.0, true));
        }
        "bar" => {
            put("radius", num(g("radius"), 4.0, 0.0, 100.0));
            put("gap", num(g("gap"), 2.0, 0.0, 20.0));
            put("dir", pick(g("dir"), &["row", "column"], "row"));
            put("colorWin", color(g("colorWin"), "win"));
            put("colorLoss", color(g("colorLoss"), "loss"));
        }
        "arc" => {
            // angles en degrés, 0 en haut, dans le sens des aiguilles d'une montre
            put("from", num(g("from"), 0.0, -360.0, 360.0));
            put("to", numf(nz(g("to"), 270.0), 270.0, -360.0, 720.0, true));
            put("thickness", num(g("thickness"), 8.0, 1.0, 200.0));
            put("color", color(g("color"), "white"));
            put("cap", pick(g("cap"), &["butt", "round"], "butt"));
            put("ticks", num(g("ticks"), 0.0, 0.0, 72.0));
            put("tickW", numf(to_number(g("tickW")), 2.0, 1.0, 20.0, false));
            put("bind", pick(g("bind"), ARC_BINDS, ""));
            put("track", numf(nz(g("track"), 0.0), 0.0, 0.0, 1.0, false));
        }
        "players" => {
            let team = team_of();
            put("team", Value::from(team));
            put("side", pick(g("side"), &["left", "right"], if team == 1 { "right" } else { "left" }));
            put("rowH", num(g("rowH"), 62.0, 20.0, 200.0));
            put("gap", numf(nz(g("gap"), 8.0), 8.0, 0.0, 60.0, true));
            put("fill", color(g("fill"), "#080b14"));
            put("fillOpacity", numf(nz(g("fillOpacity"), 0.9), 0.9, 0.0, 1.0, false));
            put("radius", numf(nz(g("radius"), 10.0), 10.0, 0.0, 100.0, true));
            put("stripe", numf(nz(g("stripe"), 5.0), 5.0, 0.0, 30.0, true));
            put("barH", numf(nz(g("barH"), 8.0), 8.0, 0.0, 40.0, true));
            put("font", pick(g("font"), FONTS, "Barlow Condensed"));
            put("weight", numf(weight_of(g("weight")), 800.0, 100.0, 900.0, true));
            put("size", num(g("size"), 22.0, 8.0, 80.0));
            put("color", color(g("color"), "white"));
        }
        "pips" => {
            let team = team_of();
            put("team", Value::from(team));
            put("gap", numf(nz(g("gap"), 6.0), 6.0, 0.0, 40.0, true));
            put("radius", numf(nz(g("radius"), 3.0), 3.0, 0.0, 60.0, true));
            put("skew", Value::from(g("skew") != Some(&Value::Bool(false))));
            put("color", color(g("color"), if team == 1 { "team1" } else { "team0" }));
        }
        "board" => {
            put("font", pick(g("font"), FONTS, "Barlow Condensed"));
            put("weight", numf(weight_of(g("weight")), 800.0, 100.0, 900.0, true));
            put("size", num(g("size"), 24.0, 8.0, 80.0));
            put("color", color(g("color"), "white"));
            put("rowH", num(g("rowH"), 48.0, 20.0, 160.0));
            put("fill", color(g("fill"), "white"));
            put("fillOpacity", numf(nz(g("fillOpacity"), 0.0), 0.0, 0.0, 1.0, false));
            put("stripe", numf(nz(g("stripe"), 6.0), 6.0, 0.0, 30.0, true));
            put("lines", numf(nz(g("lines"), 0.12), 0.12, 0.0, 1.0, false));
            put("header", Value::from(g("header") != Some(&Value::Bool(false))));
        }
        _ => {}
    }
    Some(Value::Object(out))
}

/// Ramène une composition à ce que le format permet. Erreur (`composition`, `too-many`) si ce n'en est pas une.
pub fn clean(comp: &Value) -> Result<Value, String> {
    let c = comp.as_object().ok_or("composition")?;
    let els = c.get("elements").and_then(Value::as_array).ok_or("composition")?;
    if els.len() > LIMITS.elements {
        return Err("too-many".into());
    }
    let mut seen = HashSet::new();
    let mut out = Map::new();
    out.insert("width".into(), num(c.get("width"), 1000.0, LIMITS.min_w, LIMITS.max_w));
    out.insert("height".into(), num(c.get("height"), 220.0, LIMITS.min_h, LIMITS.max_h));
    if let Some(en) = c.get("enter").and_then(Value::as_str).filter(|e| ENTER.contains(e)) {
        out.insert("enter".into(), Value::from(en));
    }
    // compteur « Boost » : tout ce qui est à moins de cet écart de la jauge du jeu est découpé
    let gg = c.get("gaugeGap");
    if !matches!(gg, None | Some(Value::Null)) && to_number(gg).is_finite() {
        out.insert("gaugeGap".into(), num(gg, 12.0, 0.0, 80.0));
    }
    let list: Vec<Value> = els.iter().enumerate().filter_map(|(i, e)| clean_element(e, i, &mut seen)).collect();
    out.insert("elements".into(), Value::Array(list));
    Ok(Value::Object(out))
}

/// Images utilisées par une composition (pour ne garder que celles-là dans le dossier du thème).
pub fn images(comp: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in comp.get("elements").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        if is_str(e.get("type"), "image") && truthy(e.get("src")) {
            let s = to_js_string(e.get("src"));
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

// ------------------------------------------------------------------ données affichées

fn pad2(n: i64) -> String {
    format!("{n:02}")
}

/// Horloge `m:ss` (`+m:ss` en prolongation) ; `''` si ce n'est pas un nombre.
pub fn fmt_clock(sec: Option<&Value>, ot: bool) -> String {
    match sec.and_then(Value::as_f64).filter(|s| s.is_finite()) {
        Some(s) => fmt_clock_f(s, ot),
        None => String::new(),
    }
}

fn fmt_clock_f(sec: f64, ot: bool) -> String {
    let v = js_round(sec).max(0.0) as i64;
    format!("{}{}:{}", if ot { "+" } else { "" }, v / 60, pad2(v % 60))
}

/// Temps de jeu : `42 min`, `2h05`.
pub fn fmt_played(sec: Option<&Value>) -> String {
    let n = to_number(sec);
    let m = js_round((if n.is_nan() || n == 0.0 { 0.0 } else { n }) / 60.0);
    if m >= 60.0 {
        let m = m as i64;
        format!("{}h{}", m / 60, pad2(m % 60))
    } else {
        format!("{} min", js_num_str(m))
    }
}

fn get<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a Value> {
    v.and_then(|x| x.get(k))
}

/// Ce qu'une alerte apporte en plus de la session. `a` : `{ type, title, data }` tel que l'app l'envoie aux overlays.
pub fn alert_fields(a: &Value, tr: Tr) -> Map<String, Value> {
    let a = Some(a).filter(|v| !v.is_null());
    let empty = json!({});
    let d = if truthy(get(a, "data")) { get(a, "data") } else { Some(&empty) };
    let ty = get(a, "type");
    let tys = ty.and_then(Value::as_str).unwrap_or("");
    let pl = if truthy(get(d, "manual")) { Value::from("") } else { or_empty(get(d, "playlist")) };
    let detail = match tys {
        "overtime" => {
            let tail = if truthy(Some(&pl)) { format!(" · {}", to_js_string(Some(&pl))) } else { String::new() };
            Value::from(format!("{}{tail}", tr("al.suddenDeath", &[])))
        }
        "ot_win" => Value::from(tr("al.golden", &[])),
        "streak" => Value::from(tr("al.inARow", &[])),
        _ => pl,
    };
    let has_score = jsval::is_finite_num(get(d, "scoreFor")) && jsval::is_finite_num(get(d, "scoreAgainst")) && !truthy(get(d, "manual"));
    let mmr = get(d, "mmr");
    let mmr_v = if truthy(mmr) && jsval::is_finite_num(get(mmr, "delta")) {
        json!({ "delta": num_value(js_round(to_number(get(mmr, "delta")))), "learned": truthy(get(mmr, "learned")) })
    } else {
        Value::Null
    };
    let mut out = Map::new();
    out.insert("alert".into(), or_empty(ty));
    out.insert("alertTitle".into(), Value::from(str_truthy(get(a, "title"))));
    out.insert("alertDetail".into(), detail);
    out.insert(
        "matchScore".into(),
        Value::from(if has_score { format!("{} - {}", to_js_string(get(d, "scoreFor")), to_js_string(get(d, "scoreAgainst"))) } else { String::new() }),
    );
    out.insert("matchMmr".into(), mmr_v);
    let ot = truthy(get(d, "overtime")) && to_number(get(d, "otSeconds")) > 0.0;
    out.insert("matchOt".into(), Value::from(if ot { fmt_clock(get(d, "otSeconds"), true) } else { String::new() }));
    out.insert("mvp".into(), Value::from(truthy(get(d, "mvp")) && (tys == "win" || tys == "ot_win")));
    // le bilan au moment de l'alerte (l'état de la session peut arriver un instant après elle)
    for k in ["wins", "losses"] {
        if jsval::is_finite_num(get(d, k)) {
            out.insert(k.into(), get(d, k).cloned().unwrap_or_default());
        }
    }
    if tys == "streak" && jsval::is_finite_num(get(d, "n")) {
        out.insert("streak".into(), get(d, "n").cloned().unwrap_or_default());
    } else if jsval::is_finite_num(get(d, "streak")) {
        out.insert("streak".into(), get(d, "streak").cloned().unwrap_or_default());
    }
    out
}

/// À partir de l'état public de l'app (le même que reçoivent les overlays) et des réglages de l'overlay.
/// `alert` : l'alerte affichée, pour l'overlay des alertes.
pub fn data_from(state: &Value, cfg: &Value, tr: Tr, alert: Option<&Value>) -> Map<String, Value> {
    let st = Some(state).filter(|v| truthy(Some(v)));
    let empty = json!({});
    let s = if truthy(get(st, "session")) { get(st, "session") } else { Some(&empty) };
    let live = if truthy(get(st, "live")) { get(st, "live") } else { Some(&empty) };
    let mm = get(get(s, "mmr"), "primary");
    let my = get(live, "myTeam");
    let mine = if is_num(my, 0.0) || is_num(my, 1.0) { to_number(my) } else { 0.0 };
    let teams: &[Value] = get(live, "teams").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let sc = |n: f64| teams.iter().find(|t| is_num(t.get("num"), n)).and_then(|t| t.get("score"));
    let in_match = truthy(get(live, "inMatch"));
    let played = get(s, "played");
    let mm_current = get(mm, "current").filter(|v| !v.is_null());
    let mut d = Map::new();
    let mut put = |k: &str, v: Value| {
        d.insert(k.into(), v);
    };
    put("wins", or_zero(get(s, "wins")));
    put("losses", or_zero(get(s, "losses")));
    put("played", or_zero(played));
    put("winRate", if truthy(played) { get(s, "winRate").cloned().unwrap_or(Value::Null) } else { Value::Null });
    put("streak", or_zero(get(s, "streak")));
    put("bestStreak", or_zero(get(s, "bestWinStreak")));
    put("otWins", or_zero(get(s, "otWins")));
    put("otLosses", or_zero(get(s, "otLosses")));
    put("mvps", or_zero(get(s, "mvps")));
    put("mmr", if truthy(mm) { mm_current.cloned().unwrap_or(Value::Null) } else { Value::Null });
    let has_delta = truthy(mm) && (mm_current.is_some() || to_number(get(mm, "games")) > 0.0);
    put("mmrDelta", if has_delta { num_value(js_round(to_number(Some(&or_zero(get(mm, "delta")))))) } else { Value::Null });
    put("labelWin", jsval::or_val(get(Some(cfg), "labelWin"), Value::from(tr("lbl.w", &[]))));
    put("labelLoss", jsval::or_val(get(Some(cfg), "labelLoss"), Value::from(tr("lbl.l", &[]))));
    let pl = get(live, "playlist");
    put("mode", if in_match && truthy(pl) { or_empty(get(pl, "name")) } else { Value::from("") });
    put("clock", Value::from(if in_match { fmt_clock(get(live, "time"), truthy(get(live, "overtime"))) } else { String::new() }));
    let score = match sc(mine) {
        Some(v) if in_match && !v.is_null() => format!("{} - {}", to_js_string(Some(v)), to_js_string(sc(1.0 - mine))),
        _ => String::new(),
    };
    put("score", Value::from(score));
    put("inMatch", Value::from(in_match));
    put("overtime", Value::from(in_match && truthy(get(live, "overtime"))));
    let last: Vec<Value> = get(s, "last")
        .and_then(Value::as_array)
        .map(|l| l.iter().map(|r| json!({ "r": r.get("result").cloned().unwrap_or(Value::Null), "ot": truthy(r.get("ot")) })).collect())
        .unwrap_or_default();
    put("last", Value::Array(last));
    // récap de session
    put("timePlayed", Value::from(fmt_played(get(s, "timePlayedSec"))));
    put("goals", or_zero(get(s, "myGoals")));
    put("assists", or_zero(get(s, "myAssists")));
    put("saves", or_zero(get(s, "mySaves")));
    put("goalDiff", num_value(to_number(Some(&or_zero(get(s, "goalsFor")))) - to_number(Some(&or_zero(get(s, "goalsAgainst"))))));
    put("player", or_empty(get(get(st, "status"), "account")));
    // alerte affichée (overlay des alertes seulement)
    put("alert", Value::from(""));
    put("alertTitle", Value::from(""));
    put("alertDetail", Value::from(""));
    put("matchScore", Value::from(""));
    put("matchMmr", Value::Null);
    put("matchOt", Value::from(""));
    put("mvp", Value::from(false));
    if let Some(a) = alert.filter(|a| truthy(Some(a))) {
        for (k, v) in alert_fields(a, tr) {
            d.insert(k, v);
        }
    }
    d
}

/// Les couleurs d'équipe du jeu sont sombres : un peu éclaircies pour l'écran (`''` si ce n'est pas une couleur).
pub fn brighten(hex: &str, k: f64) -> String {
    let h = hex.strip_prefix('#').unwrap_or(hex);
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return String::new();
    }
    let mut out = String::from("#");
    for i in [0, 2, 4] {
        let v = f64::from(u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0));
        out.push_str(&format!("{:02x}", js_round(v + (255.0 - v) * k).min(255.0) as u8));
    }
    out
}

/// `String(Number(v) || 0)`
fn n_str(v: Option<&Value>) -> Value {
    let x = to_number(v);
    Value::from(js_num_str(if x.is_nan() { 0.0 } else { x }))
}

fn boost_of(v: Option<&Value>) -> Value {
    let x = to_number(v);
    num_value(js_round(if x.is_nan() { 0.0 } else { x }).clamp(0.0, 100.0))
}

/// `teams[i]` avec un index venu des données (0 / 1, ou leur texte).
fn team_at<'a>(teams: &'a [Value], idx: Option<&Value>) -> Option<&'a Value> {
    let i = match idx? {
        Value::Number(n) => n.as_f64().filter(|f| *f == 0.0 || *f == 1.0)? as usize,
        Value::String(s) if s == "0" || s == "1" => s.parse().ok()?,
        _ => return None,
    };
    teams.get(i)
}

/// Overlay caster. `st` : l'état du mode caster tel que l'app l'envoie (`{ match, series, options }`).
/// `now` : ce qui est à l'écran et que l'état ne dit pas : `{ goal, feed, post, hide }`.
pub fn caster_data(st: &Value, tr: Tr, now: &Value) -> Map<String, Value> {
    let st = Some(st).filter(|v| truthy(Some(v)));
    let empty = json!({});
    let pick_obj = |k: &str| if truthy(get(st, k)) { get(st, k) } else { Some(&empty) };
    let m = pick_obj("match");
    let ser = pick_obj("series");
    let o = pick_obj("options");
    let now = Some(now);
    let m_teams: &[Value] = get(m, "teams").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let teams: Vec<Value> =
        [0.0, 1.0].iter().map(|n| m_teams.iter().find(|t| is_num(t.get("num"), *n)).cloned().unwrap_or_else(|| json!({ "num": *n as i64, "name": "", "score": 0 }))).collect();
    let players: &[Value] = get(m, "players").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let target = get(m, "target");
    let tp = if truthy(target) { players.iter().find(|p| strict_eq(p.get("key"), target)) } else { None };
    let not_false = |v: Option<&Value>| v != Some(&Value::Bool(false));
    let best_of = to_number(get(ser, "bestOf"));
    let series = not_false(get(o, "showSeries")) && best_of > 1.0;
    let goal = if not_false(get(o, "showGoals")) && truthy(get(now, "goal")) { get(now, "goal") } else { None };
    let feed = if not_false(get(o, "showFeed")) && truthy(get(now, "feed")) { get(now, "feed") } else { None };
    let winner = get(m, "winner");
    let decided = is_num(winner, 0.0) || is_num(winner, 1.0);
    let ended = truthy(get(m, "ended"));
    let post = truthy(get(now, "post")) && ended && decided && not_false(get(o, "showPostgame"));
    let default_wins = json!([0, 0]);
    let wins: &Value = get(ser, "wins").filter(|w| w.is_array()).unwrap_or(&default_wins);
    let w_idx = if decided { to_number(winner) as usize } else { 0 };
    let done = decided && best_of > 1.0 && to_number(wins.get(w_idx)) >= to_number(get(ser, "need"));
    let mph = is_str(get(o, "speedUnit"), "mph");
    let mut sorted: Vec<&Value> = players.iter().collect();
    let score_of = |p: &Value| to_number(Some(&or_zero(p.get("score"))));
    sorted.sort_by(|a, b| {
        let t = to_number(a.get("team")) - to_number(b.get("team"));
        let c = if t.is_nan() || t == 0.0 { score_of(b) - score_of(a) } else { t };
        c.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
    });
    let best = sorted.iter().map(|p| score_of(p)).fold(0.0, |acc: f64, x| if acc.is_nan() || x.is_nan() { f64::NAN } else { acc.max(x) });
    let defc = ["#1873ff", "#ff7a1a"];
    let team_color = |i: usize| {
        let c = teams[i].get("color");
        let b = if truthy(c) && !is_str(c, "#") { brighten(&to_js_string(c), 0.12) } else { String::new() };
        Value::from(if b.is_empty() { defc[i].to_owned() } else { b })
    };
    let game_info = || format!("{} · {}", tr("c.game", &jsval::vars(&[("n", get(ser, "game"))])), tr("c.bestOf", &jsval::vars(&[("n", get(ser, "bestOf"))])));
    let title = or_empty(get(ser, "title"));
    let replay = truthy(get(m, "replay"));
    let overtime = truthy(get(m, "overtime"));
    let mut d = data_from(&Value::Null, &json!({}), tr, None);
    let mut put = |k: &str, v: Value| {
        d.insert(k.into(), v);
    };
    put("caster", Value::Bool(true));
    put("hide", get(now, "hide").filter(|h| h.is_array()).cloned().unwrap_or_else(|| json!([])));
    put("inMatch", Value::from(truthy(get(m, "active"))));
    put("overtime", Value::from(overtime));
    put("replay", Value::from(replay));
    put("ended", Value::from(ended));
    put("teamName0", or_empty(teams[0].get("name")));
    put("teamName1", or_empty(teams[1].get("name")));
    put("teamScore0", n_str(teams[0].get("score")));
    put("teamScore1", n_str(teams[1].get("score")));
    put("teamLogo0", or_empty(teams[0].get("logo")));
    put("teamLogo1", or_empty(teams[1].get("logo")));
    put("teamColor0", team_color(0));
    put("teamColor1", team_color(1));
    let time = to_number(get(m, "time"));
    put("matchClock", Value::from(fmt_clock_f(if time.is_nan() { 0.0 } else { time }, overtime)));
    let note = if replay {
        tr("c.replay", &[])
    } else if ended {
        tr("c.final", &[])
    } else if overtime {
        tr("c.ot", &[])
    } else {
        String::new()
    };
    put("clockNote", Value::from(note));
    put("series", Value::from(series));
    put("seriesTitle", title.clone());
    put("seriesInfo", Value::from(if series { game_info() } else { String::new() }));
    // titre et série sur une ligne, comme sous le tableau des scores
    let line: Vec<String> = [to_js_string(Some(&title)), if series { game_info() } else { String::new() }].into_iter().filter(|s| !s.is_empty()).collect();
    put("seriesLine", Value::from(line.join(" · ")));
    let need = to_number(get(ser, "need"));
    put("seriesNeed", if series { num_value((if need.is_nan() || need == 0.0 { 1.0 } else { need }).clamp(1.0, 4.0)) } else { Value::from(0) });
    put("seriesWins0", n_str(wins.get(0)));
    put("seriesWins1", n_str(wins.get(1)));
    // boost des joueurs, équipe par équipe
    put("boosts", Value::from(not_false(get(o, "showBoosts"))));
    let roster: Vec<Value> = [0.0, 1.0]
        .iter()
        .map(|t| {
            Value::Array(
                players
                    .iter()
                    .filter(|p| is_num(p.get("team"), *t))
                    .map(|p| {
                        json!({
                            "key": p.get("key").cloned().unwrap_or(Value::Null),
                            "name": or_empty(p.get("name")),
                            "boost": boost_of(p.get("boost")),
                            "dead": truthy(p.get("demolished")),
                            "fast": truthy(p.get("supersonic")),
                            "target": strict_eq(p.get("key"), target),
                        })
                    })
                    .collect(),
            )
        })
        .collect();
    put("roster", Value::Array(roster));
    put("demolished", Value::from(tr("c.demolished", &[])));
    // joueur suivi par la caméra
    put("target", Value::from(tp.is_some() && not_false(get(o, "showTarget")) && !replay && !ended));
    put("targetTeam", tp.map(|p| p.get("team").cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null));
    put("tgName", if tp.is_some() { or_empty(get(tp, "name")) } else { Value::from("") });
    let tg_team = tp.and_then(|p| team_at(&teams, p.get("team")));
    put("tgTeam", tg_team.map(|t| or_empty(t.get("name"))).unwrap_or_else(|| Value::from("")));
    put("tgBoost", if tp.is_some() { boost_of(get(tp, "boost")) } else { Value::from(0) });
    put("tgPhoto", if tp.is_some() { or_empty(get(tp, "photo")) } else { Value::from("") });
    for (k, f) in [("tgScore", "score"), ("tgGoals", "goals"), ("tgAssists", "assists"), ("tgSaves", "saves"), ("tgShots", "shots"), ("tgDemos", "demos")] {
        put(k, if tp.is_some() { n_str(get(tp, f)) } else { Value::from("") });
    }
    // bannière de but
    let team01 = |v: Option<&Value>| Value::from(if to_number(get(v, "team")) == 1.0 { 1 } else { 0 });
    put("goal", Value::from(goal.is_some()));
    put("goalTeam", if goal.is_some() { team01(goal) } else { Value::Null });
    put("goalScorer", if goal.is_some() { or_empty(get(goal, "scorer")) } else { Value::from("") });
    let assister = get(goal, "assister");
    put("goalAssist", Value::from(if goal.is_some() && truthy(assister) { tr("c.assist", &jsval::vars(&[("n", assister)])) } else { String::new() }));
    let speed = to_number(get(goal, "speed"));
    let speed_txt = if goal.is_some() && speed > 0.0 {
        format!("{} {}", js_num_str(js_round(if mph { speed * 0.621371 } else { speed })), tr(if mph { "c.mph" } else { "c.kmh" }, &[]))
    } else {
        String::new()
    };
    put("goalSpeed", Value::from(speed_txt));
    // action du statfeed
    put("feed", Value::from(feed.is_some()));
    put("feedTeam", if feed.is_some() { team01(feed) } else { Value::Null });
    put("feedLabel", if feed.is_some() { or_empty(get(feed, "label")) } else { Value::from("") });
    let feed_txt = if feed.is_some() {
        let sec = get(feed, "secondary");
        let tail = if truthy(sec) { format!(" → {}", to_js_string(sec)) } else { String::new() };
        format!("{}{tail}", to_js_string(Some(&or_empty(get(feed, "main")))))
    } else {
        String::new()
    };
    put("feedText", Value::from(feed_txt));
    // tableau final
    put("post", Value::from(post));
    put("winner", if decided { winner.cloned().unwrap_or(Value::Null) } else { Value::Null });
    put("finalScore", Value::from(format!("{} - {}", to_js_string(Some(&n_str(teams[0].get("score")))), to_js_string(Some(&n_str(teams[1].get("score")))))));
    let winner_line = if decided && ended {
        let name = or_empty(teams.get(w_idx).and_then(|t| t.get("name")));
        tr(if done { "c.seriesWin" } else { "c.wins" }, &jsval::vars(&[("n", Some(&name))]))
    } else {
        String::new()
    };
    put("winnerLine", Value::from(winner_line));
    let mvp = get(m, "mvp");
    let board: Vec<Value> = sorted
        .iter()
        .map(|p| {
            let sc = or_zero(p.get("score"));
            let cells: Vec<Value> = ["score", "goals", "assists", "saves", "shots", "demos"].iter().map(|k| n_str(p.get(*k))).collect();
            json!({
                "name": or_empty(p.get("name")),
                "team": if is_num(p.get("team"), 1.0) { 1 } else { 0 },
                "photo": or_empty(p.get("photo")),
                "mvp": truthy(mvp) && strict_eq(p.get("key"), mvp),
                "best": best > 0.0 && sc.as_f64() == Some(best),
                "cells": cells,
            })
        })
        .collect();
    put("board", Value::Array(board));
    put("boardCols", Value::Array(["c.score", "c.goals", "c.assists", "c.saves", "c.shots", "c.demos"].iter().map(|k| Value::from(tr(k, &[]))).collect()));
    d
}

/// Une partie d'exemple vue par l'overlay caster : `live` (en jeu), `goal` (but, ralenti), `overtime`, `post` (tableau final).
pub fn sample_caster(kind: &str, tr: Tr) -> Map<String, Value> {
    let names = [["Nova", "Flick", "Kuro"], ["Blaze", "Echo", "Rift"]];
    let mk = |team: i64, name: &str, i: usize| {
        let (boost, goals, shots) = ([72, 100, 34, 58, 12, 86][i], [2, 1, 0, 1, 0, 0][i], [4, 3, 1, 3, 2, 1][i]);
        let (assists, saves) = ([0, 1, 1, 0, 1, 0][i], [1, 0, 3, 2, 1, 2][i]);
        json!({
            "key": format!("{team}:{name}"), "name": name, "team": team,
            "boost": boost, "supersonic": i == 1, "demolished": i == 4,
            "score": 520 - (i as i64) * 70, "goals": goals, "shots": shots,
            "assists": assists, "saves": saves, "demos": i % 2,
        })
    };
    let post = kind == "post";
    let ot = kind == "overtime";
    let mut players: Vec<Value> = names[0].iter().enumerate().map(|(i, p)| mk(0, p, i)).collect();
    players.extend(names[1].iter().enumerate().map(|(i, p)| mk(1, p, i + 3)));
    let st = json!({
        "match": {
            "active": true,
            "time": if ot { 37 } else if post { 0 } else { 187 },
            "overtime": ot,
            "replay": kind == "goal",
            "ended": post,
            "winner": if post { json!(0) } else { Value::Null },
            "mvp": "0:Nova",
            "target": "0:Flick",
            "teams": [
                { "num": 0, "name": "Nova Esports", "score": if ot { 2 } else { 3 }, "color": "#1873ff" },
                { "num": 1, "name": "Apex Rising", "score": if ot { 2 } else { 1 }, "color": "#c26418" },
            ],
            "players": players,
        },
        "series": { "title": "RL-UI Cup", "bestOf": 5, "need": 3, "wins": [if post { 3 } else { 2 }, 1], "game": 4 },
        "options": {},
    });
    let goal = if kind == "goal" { json!({ "team": 0, "scorer": "Nova", "assister": "Kuro", "speed": 118 }) } else { Value::Null };
    let feed = if kind == "live" || ot {
        json!({ "label": tr("c.epicSave", &[]), "team": 0, "main": "Kuro" })
    } else if kind == "goal" {
        json!({ "label": tr("c.demoFeed", &[]), "team": 1, "main": "Blaze", "secondary": "Flick" })
    } else {
        Value::Null
    };
    caster_data(&st, tr, &json!({ "goal": goal, "feed": feed, "post": post }))
}

/// Données d'aperçu d'un overlay pour une situation de [`samples`].
pub fn sample_for(kind: &str, key: &str, tr: Tr) -> Map<String, Value> {
    if let Some(t) = key.strip_prefix("a:") {
        let mut d = sample("idle", tr);
        for (k, v) in alert_fields(&Value::Object(sample_alert(t, tr)), tr) {
            d.insert(k, v);
        }
        return d;
    }
    if let Some(c) = key.strip_prefix("c:") {
        return sample_caster(c, tr);
    }
    let mut d = sample(key, tr);
    // compteur « Boost » : la couleur de ton équipe (dans l'overlay, elle est neutre entre deux parties)
    if kind == "boost" {
        d.insert("teamColor".into(), Value::from("#ff7f22"));
    }
    d
}

fn merge(mut d: Map<String, Value>, patch: Value) -> Map<String, Value> {
    if let Value::Object(p) = patch {
        for (k, v) in p {
            d.insert(k, v);
        }
    }
    d
}

/// Jeux de données d'exemple, pour l'éditeur et les aperçus : `idle`, `match`, `overtime`, `cold`, `empty`.
pub fn sample(kind: &str, tr: Tr) -> Map<String, Value> {
    let last: Vec<Value> = "WWLWLWWWLLWWLWWW".chars().enumerate().map(|(i, r)| json!({ "r": r.to_string(), "ot": i % 5 == 3 })).collect();
    let base = merge(
        data_from(&Value::Null, &json!({}), tr, None),
        json!({
            "wins": 12, "losses": 5, "played": 17, "winRate": 71, "streak": 3, "bestStreak": 5, "otWins": 2, "otLosses": 1,
            "mvps": 4, "mmr": 1175, "mmrDelta": 45, "last": last, "timePlayed": "2h14", "goals": 31, "assists": 14,
            "saves": 22, "goalDiff": 12, "player": "Zoxam",
        }),
    );
    let mode = tr("cmp.sampleMode", &[]);
    match kind {
        "match" => merge(base, json!({ "inMatch": true, "mode": mode, "clock": "2:41", "score": "2 - 1" })),
        "overtime" => merge(base, json!({ "inMatch": true, "overtime": true, "mode": mode, "clock": "+0:37", "score": "2 - 2" })),
        "cold" => {
            let last: Vec<Value> = "LWLLWLLLWLLLL".chars().map(|r| json!({ "r": r.to_string(), "ot": false })).collect();
            merge(
                base,
                json!({ "wins": 4, "losses": 9, "played": 13, "winRate": 31, "streak": -4, "bestStreak": 2, "mmrDelta": -38, "mmr": 1092, "goals": 17, "goalDiff": -9, "last": last }),
            )
        }
        "empty" => merge(
            base,
            json!({
                "wins": 0, "losses": 0, "played": 0, "winRate": null, "streak": 0, "bestStreak": 0, "otWins": 0, "otLosses": 0,
                "mvps": 0, "mmr": null, "mmrDelta": null, "last": [], "timePlayed": "0 min", "goals": 0, "assists": 0, "saves": 0, "goalDiff": 0,
            }),
        ),
        _ => base,
    }
}

/// Une alerte d'exemple (`win`, `loss`, `overtime`, `ot_win`, `ot_loss`, `streak`), telle que l'app l'enverrait.
pub fn sample_alert(ty: &str, tr: Tr) -> Map<String, Value> {
    let ot = ty == "ot_win" || ty == "ot_loss";
    let lost = ty == "loss" || ty == "ot_loss";
    let mut data = json!({
        "scoreFor": if lost { 1 } else { 3 }, "scoreAgainst": 2, "overtime": ot, "otSeconds": if ot { 42 } else { 0 },
        "mvp": !lost, "playlist": tr("cmp.sampleMode", &[]), "streak": if lost { -1 } else { 4 },
        "wins": if lost { 12 } else { 13 }, "losses": if lost { 6 } else { 5 }, "n": 5,
        "mmr": { "delta": if lost { -11 } else { 12 }, "learned": true },
    });
    if ty == "overtime" {
        data = jsval::spread(&data, &json!({ "scoreFor": 2, "scoreAgainst": 2, "mmr": null, "mvp": false }));
    }
    if ty == "streak" {
        // (scoreFor: NaN en v2 : pas un nombre fini, donc pas de score)
        data = jsval::spread(&data, &json!({ "mmr": null, "mvp": false, "scoreFor": null }));
    }
    let title = tr(&format!("alert.{ty}"), &[]).replacen("{n}", "5", 1);
    let mut out = Map::new();
    out.insert("type".into(), Value::from(ty));
    out.insert("title".into(), Value::from(title));
    out.insert("data".into(), data);
    out
}

/// Texte d'une valeur et sa « teinte » (`win`, `loss`, `ot`, `hot`, `cold`, `event` ou rien).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueText {
    pub text: String,
    pub tone: &'static str,
}

fn vt(text: impl Into<String>, tone: &'static str) -> ValueText {
    ValueText { text: text.into(), tone }
}

/// `n > 0 ? '+' + n : String(n)`
fn sign(v: Option<&Value>) -> String {
    if to_number(v) > 0.0 { format!("+{}", to_js_string(v)) } else { to_js_string(v) }
}

fn tone_of(v: Option<&Value>, pos: &'static str, neg: &'static str) -> &'static str {
    let n = to_number(v);
    if n > 0.0 {
        pos
    } else if n < 0.0 {
        neg
    } else {
        ""
    }
}

/// Texte d'une valeur liée (`bind`) dans les données `d`.
pub fn value_of(bind: &str, d: &Map<String, Value>) -> ValueText {
    let g = |k: &str| d.get(k);
    let s = |k: &str| to_js_string(d.get(k));
    let null = |k: &str| matches!(d.get(k), None | Some(Value::Null));
    match bind {
        "wins" => vt(s("wins"), "win"),
        "losses" => vt(s("losses"), "loss"),
        "record" => vt(format!("{} - {}", s("wins"), s("losses")), ""),
        "winRate" => vt(if null("winRate") { "—".into() } else { format!("{}%", s("winRate")) }, ""),
        "streak" => {
            let text = if truthy(g("streak")) { js_num_str(to_number(g("streak")).abs()) } else { "—".into() };
            vt(text, tone_of(g("streak"), "hot", "cold"))
        }
        "bestStreak" => vt(s("bestStreak"), ""),
        "otRecord" => vt(format!("{}-{}", s("otWins"), s("otLosses")), "ot"),
        "mmr" => vt(if null("mmr") { "—".into() } else { s("mmr") }, ""),
        "mmrDelta" => vt(if null("mmrDelta") { "—".into() } else { sign(g("mmrDelta")) }, tone_of(g("mmrDelta"), "win", "loss")),
        "played" => vt(s("played"), ""),
        "mvps" => vt(s("mvps"), ""),
        "labelWin" => vt(str_or_empty(g("labelWin")), "win"),
        "labelLoss" => vt(str_or_empty(g("labelLoss")), "loss"),
        "mode" => vt(str_or_empty(g("mode")), ""),
        "clock" => vt(str_or_empty(g("clock")), if truthy(g("overtime")) { "ot" } else { "" }),
        "score" => vt(str_or_empty(g("score")), ""),
        // ---- alerte
        "alertTitle" => vt(str_or_empty(g("alertTitle")), "event"),
        "alertDetail" => vt(str_or_empty(g("alertDetail")), ""),
        "matchScore" => vt(str_or_empty(g("matchScore")), ""),
        "matchMmr" => {
            // « ≈ » : variation estimée, pas encore calée sur les vraies valeurs du joueur
            let m = g("matchMmr");
            if truthy(m) {
                let delta = get(m, "delta");
                let text = format!("{}{}", if truthy(get(m, "learned")) { "" } else { "≈ " }, sign(delta));
                vt(text, if to_number(delta) >= 0.0 { "win" } else { "loss" })
            } else {
                vt("", "")
            }
        }
        "matchOt" => vt(str_or_empty(g("matchOt")), "ot"),
        // ---- récap
        "timePlayed" => vt(str_or_empty(g("timePlayed")), ""),
        "goals" => vt(s("goals"), ""),
        "assists" => vt(s("assists"), ""),
        "saves" => vt(s("saves"), ""),
        "goalDiff" => vt(sign(g("goalDiff")), tone_of(g("goalDiff"), "win", "loss")),
        "player" => vt(str_or_empty(g("player")), ""),
        // ---- caster
        "matchClock" => vt(if truthy(g("matchClock")) { s("matchClock") } else { String::new() }, if truthy(g("overtime")) { "ot" } else { "" }),
        "clockNote" => vt(
            if truthy(g("clockNote")) { s("clockNote") } else { String::new() },
            if truthy(g("replay")) {
                "loss"
            } else if truthy(g("overtime")) {
                "ot"
            } else {
                ""
            },
        ),
        "tgBoost" => vt(if truthy(g("caster")) { s("tgBoost") } else { String::new() }, ""),
        b if is_caster_bind(b) => vt(str_or_empty(g(b)), ""),
        _ => vt("", ""),
    }
}

/// L'élément de condition `when` est-il visible avec les données `d` ?
pub fn visible(when: &str, d: &Map<String, Value>) -> bool {
    let g = |k: &str| d.get(k);
    // caster : un bloc masqué par l'adresse de l'overlay emporte tous ses éléments
    if truthy(g("caster"))
        && let (Some(hide), Some(part)) = (g("hide").and_then(Value::as_array), caster_part(when))
            && !hide.is_empty() && hide.iter().any(|h| h.as_str() == Some(part)) {
                return false;
            }
    let alert = g("alert").and_then(Value::as_str).unwrap_or("");
    match when {
        "replay" => truthy(g("replay")),
        "ended" => truthy(g("ended")),
        // (la série, ou seulement un titre : la ligne sous le tableau des scores a quelque chose à dire)
        "series" => truthy(g("series")) || truthy(g("seriesLine")),
        "boosts" => truthy(g("boosts")),
        "target" => truthy(g("target")),
        "goal" => g("goal") == Some(&Value::Bool(true)),
        "feed" => truthy(g("feed")),
        "post" => truthy(g("post")),
        "match" => truthy(g("inMatch")),
        "idle" => !truthy(g("inMatch")),
        "overtime" => truthy(g("overtime")),
        "winStreak" => to_number(g("streak")) >= 2.0,
        "lossStreak" => to_number(g("streak")) <= -2.0,
        "mmr" => !matches!(g("mmrDelta"), None | Some(Value::Null)),
        "alertWin" => alert == "win" || alert == "ot_win",
        "alertLoss" => alert == "loss" || alert == "ot_loss",
        "alertOt" => alert == "overtime",
        "alertOtEnd" => alert == "ot_win" || alert == "ot_loss",
        "alertStreak" => alert == "streak",
        "alertMvp" => truthy(g("mvp")),
        "matchScore" => truthy(g("matchScore")),
        "matchMmr" => truthy(g("matchMmr")),
        _ => true,
    }
}

/// Couleur de l'alerte affichée : celle du jeton « event ».
pub fn event_tone(alert: &str) -> &'static str {
    match alert {
        "loss" | "ot_loss" => "loss",
        "overtime" | "streak" => "ot",
        _ => "win",
    }
}

/// Caster : équipe (0, 1 ou `null`) qui donne sa couleur « event » à un élément, d'après sa condition.
pub fn event_team(when: &str, d: &Map<String, Value>) -> Value {
    let k = match when {
        "target" => "targetTeam",
        "goal" => "goalTeam",
        "feed" => "feedTeam",
        "post" | "ended" => "winner",
        _ => return Value::Null,
    };
    d.get(k).cloned().unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, tl};

    fn c(v: Value) -> Value {
        clean(&v).unwrap()
    }
    fn els(v: &Value) -> &Vec<Value> {
        v["elements"].as_array().unwrap()
    }
    fn en(k: &str, v: &[(&str, String)]) -> String {
        tl(Lang::En, k, v)
    }
    fn txt(b: &str, d: &Map<String, Value>) -> String {
        value_of(b, d).text
    }

    #[test]
    fn hors_format_ramene_dans_les_clous_ou_retire() {
        let out = c(json!({
            "width": 99999, "height": -5,
            "elements": [
                { "type": "box", "x": 10, "y": 10, "w": 300, "h": 80, "fill": "url(javascript:alert(1))", "radius": 9999, "onclick": "x()", "style": "position:fixed" },
                { "type": "value", "bind": "__proto__", "font": "Comic Sans MS", "size": "énorme", "weight": 650, "color": "expression(1)" },
                { "type": "script", "src": "http://evil/x.js" },
                { "type": "text", "text": format!("<img src=x onerror=1>{}", "a".repeat(500)), "id": "Mon Titre" },
                { "type": "image", "src": "../../secret.png" },
                { "type": "image", "src": "https://evil.example/x.png" },
                { "type": "image", "src": "images/logo.png", "fit": "tile" },
                null, "nope",
            ]
        }));
        assert_eq!((out["width"].clone(), out["height"].clone()), (json!(1920), json!(20)));
        let e = els(&out);
        assert_eq!(e.len(), 6, "le type inconnu et les non-objets sont retirés");
        let (bx, val, text) = (&e[0], &e[1], &e[2]);
        assert_eq!(bx["fill"], "#0a0f11");
        assert_eq!(bx["radius"], 400);
        assert!(bx.get("onclick").is_none() && bx.get("style").is_none(), "aucune propriété inconnue ne passe");
        assert_eq!([&val["bind"], &val["font"], &val["size"], &val["weight"], &val["color"]], [&json!("wins"), &json!("Unbounded"), &json!(32), &json!(700), &json!("white")]);
        assert_eq!(text["text"].as_str().unwrap().len(), 80);
        assert!(valid_id(text["id"].as_str().unwrap()));
        assert_eq!([&e[3]["src"], &e[4]["src"], &e[5]["src"], &e[5]["fit"]], [&json!(""), &json!(""), &json!("images/logo.png"), &json!("contain")]);
        let ids: HashSet<&str> = e.iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), 6, "identifiants uniques");
        assert_eq!(clean(&out).unwrap(), out, "nettoyer deux fois ne change plus rien");
        assert!(clean(&json!({ "elements": "x" })).is_err());
        let many: Vec<Value> = (0..=LIMITS.elements).map(|_| json!({ "type": "box" })).collect();
        assert_eq!(clean(&json!({ "elements": many })).unwrap_err(), "too-many");
    }

    #[test]
    fn valeurs_en_direct_texte_teinte_et_visibilite() {
        let d = sample("idle", &tr_keys);
        assert_eq!(value_of("record", &d), vt("12 - 5", ""));
        assert_eq!(value_of("winRate", &d), vt("71%", ""));
        assert_eq!(value_of("streak", &d), vt("3", "hot"));
        assert_eq!(value_of("mmrDelta", &d), vt("+45", "win"));
        let cold = sample("cold", &tr_keys);
        assert_eq!(value_of("streak", &cold), vt("4", "cold"));
        assert_eq!(value_of("mmrDelta", &cold), vt("-38", "loss"));
        let empty = sample("empty", &tr_keys);
        assert_eq!(txt("winRate", &empty), "—");
        assert_eq!(txt("mmr", &empty), "—");
        assert_eq!(txt("mode", &d), "", "hors partie : pas de mode");
        let ot = sample("overtime", &tr_keys);
        assert_eq!(value_of("clock", &ot).tone, "ot");
        let vis: Vec<bool> = ["always", "match", "idle", "overtime", "winStreak", "lossStreak", "mmr"].iter().map(|w| visible(w, &ot)).collect();
        assert_eq!(vis, [true, true, false, true, true, false, true]);
        assert!(!visible("mmr", &empty));
        assert!(visible("lossStreak", &cold));
    }

    #[test]
    fn donnees_tirees_de_l_etat_public() {
        let state = json!({
            "session": { "wins": 3, "losses": 1, "played": 4, "winRate": 75, "streak": 2, "bestWinStreak": 2, "otWins": 1, "otLosses": 0, "mvps": 1, "last": [{ "result": "W", "ot": true }, { "result": "L" }], "mmr": { "primary": { "current": 1104, "delta": 4.4, "games": 4 } } },
            "live": { "inMatch": true, "overtime": true, "time": 37, "myTeam": 1, "playlist": { "name": "2v2 Ranked" }, "teams": [{ "num": 0, "score": 1 }, { "num": 1, "score": 2 }] },
        });
        let tr = |k: &str, _: &[(&str, String)]| if k == "lbl.l" { "L".to_string() } else { k.to_string() };
        let d = data_from(&state, &json!({ "labelWin": "V" }), &tr, None);
        assert_eq!([&d["wins"], &d["losses"], &d["winRate"], &d["mmr"], &d["mmrDelta"]], [&json!(3), &json!(1), &json!(75), &json!(1104), &json!(4)]);
        assert_eq!([&d["labelWin"], &d["labelLoss"], &d["mode"], &d["clock"], &d["score"]], [&json!("V"), &json!("L"), &json!("2v2 Ranked"), &json!("+0:37"), &json!("2 - 1")]);
        assert_eq!(d["last"], json!([{ "r": "W", "ot": true }, { "r": "L", "ot": false }]));
        let none = data_from(&Value::Null, &json!({}), &tr_keys, None);
        assert_eq!([&none["wins"], &none["winRate"], &none["mmr"], &none["inMatch"]], [&json!(0), &Value::Null, &Value::Null, &json!(false)]);
    }

    #[test]
    fn alertes_ce_que_l_alerte_apporte() {
        let tr = &en;
        let a = json!({ "type": "ot_win", "title": "OVERTIME VICTORY", "data": { "scoreFor": 3, "scoreAgainst": 2, "overtime": true, "otSeconds": 42, "mvp": true, "playlist": "2v2 Ranked", "streak": 4, "wins": 13, "losses": 5, "mmr": { "delta": 11.6, "learned": false } } });
        let win = data_from(&Value::Null, &json!({}), tr, Some(&a));
        assert_eq!(
            [&win["alert"], &win["alertTitle"], &win["alertDetail"], &win["matchScore"], &win["matchOt"], &win["mvp"]],
            [&json!("ot_win"), &json!("OVERTIME VICTORY"), &json!("Golden goal"), &json!("3 - 2"), &json!("+0:42"), &json!(true)]
        );
        assert_eq!([&win["wins"], &win["losses"], &win["streak"]], [&json!(13), &json!(5), &json!(4)]);
        assert_eq!(value_of("matchMmr", &win), vt("≈ +12", "win"));
        assert_eq!(value_of("alertTitle", &win), vt("OVERTIME VICTORY", "event"));
        for (w, want) in [("alertWin", true), ("alertLoss", false), ("alertOt", false), ("alertOtEnd", true), ("alertStreak", false), ("alertMvp", true), ("matchScore", true), ("matchMmr", true)] {
            assert_eq!(visible(w, &win), want, "{w}");
        }
        // défaite : pas de MVP même si le jeu le dit ; partie comptée à la main : pas de score ni de mode
        let l = json!({ "type": "loss", "title": "DEFEAT", "data": { "manual": true, "scoreFor": 0, "scoreAgainst": 0, "mvp": true, "playlist": "x", "mmr": { "delta": -9, "learned": true } } });
        let loss = data_from(&Value::Null, &json!({}), tr, Some(&l));
        assert_eq!(loss["mvp"], false);
        assert_eq!(loss["matchScore"], "");
        assert_eq!(loss["alertDetail"], "");
        assert_eq!(txt("matchMmr", &loss), "-9");
        assert!(visible("alertLoss", &loss) && !visible("matchScore", &loss));
        let o = json!({ "type": "overtime", "title": "OVERTIME", "data": { "scoreFor": 2, "scoreAgainst": 2, "playlist": "2v2 Ranked" } });
        let ot = data_from(&Value::Null, &json!({}), tr, Some(&o));
        assert_eq!(ot["alertDetail"], "Sudden death · 2v2 Ranked");
        assert_eq!(ot["matchMmr"], Value::Null);
        assert!(visible("alertOt", &ot) && !visible("matchMmr", &ot));
        let streak = data_from(&Value::Null, &json!({}), tr, Some(&Value::Object(sample_alert("streak", tr))));
        assert_eq!([&streak["alertTitle"], &streak["streak"], &streak["matchScore"]], [&json!("5 WIN STREAK"), &json!(5), &json!("")]);
        assert!(visible("alertStreak", &streak));
        let tones: Vec<&str> = ["win", "ot_win", "loss", "ot_loss", "overtime", "streak"].iter().map(|a| event_tone(a)).collect();
        assert_eq!(tones, ["win", "win", "loss", "loss", "ot", "ot"]);
        // hors alerte, rien de tout cela n'apparaît
        let idle = data_from(&json!({ "session": { "wins": 1 } }), &json!({}), tr, None);
        for w in ALERT_WHEN {
            assert!(!visible(w, &idle), "{w}");
        }
        for ty in ["win", "loss", "overtime", "ot_win", "ot_loss", "streak"] {
            let t = sample_alert(ty, tr)["title"].as_str().unwrap().to_owned();
            assert!(!t.is_empty() && !t.starts_with("alert."), "{ty}");
        }
    }

    #[test]
    fn recap_et_listes_par_overlay() {
        let state = json!({ "session": { "wins": 3, "losses": 1, "played": 4, "winRate": 75, "timePlayedSec": 4980, "myGoals": 7, "myAssists": 2, "mySaves": 5, "goalsFor": 11, "goalsAgainst": 6 }, "status": { "account": "Zoxam" } });
        let d = data_from(&state, &json!({}), &tr_keys, None);
        let t: Vec<String> = ["timePlayed", "goals", "assists", "saves", "goalDiff", "player"].iter().map(|b| txt(b, &d)).collect();
        assert_eq!(t, ["1h23", "7", "2", "5", "+5", "Zoxam"]);
        assert_eq!(value_of("goalDiff", &d).tone, "win");
        assert_eq!(txt("timePlayed", &data_from(&Value::Null, &json!({}), &tr_keys, None)), "0 min");
        let all_binds = binds();
        for k in KINDS {
            assert!(binds_for(k).iter().all(|b| all_binds.contains(b)) && when_for(k).iter().all(|w| is_when(w)), "{k}");
            assert!(size_of(k).is_some());
        }
        assert!(!binds_for("counter").contains(&"alertTitle") && binds_for("alerts").contains(&"alertTitle") && binds_for("summary").contains(&"timePlayed"));
    }

    #[test]
    fn boost_et_caster_arc_joueurs_manches_tableau() {
        let out = c(json!({
            "width": 480, "height": 320, "gaugeGap": 500,
            "elements": [
                { "type": "arc", "x": 0, "y": 0, "w": 100, "h": 100, "from": -900, "to": 9000, "thickness": 0, "color": "team", "cap": "pointu", "ticks": 500, "tickW": 0, "bind": "wins", "track": 7 },
                { "type": "arc", "x": 0, "y": 0, "w": 100, "h": 100, "bind": "tgBoost", "track": 0.2 },
                { "type": "players", "team": "1", "rowH": 5, "gap": -3, "stripe": 99, "font": "Comic Sans", "onclick": "x()" },
                { "type": "players", "team": 0, "side": "right" },
                { "type": "pips", "team": 7, "skew": false, "color": "javascript:1" },
                { "type": "board", "rowH": 999, "lines": 4, "header": false },
                { "type": "image", "bind": "teamLogo1", "src": "https://exemple.test/logo.png" },
                { "type": "image", "bind": "document.cookie", "src": "images/a.png" },
            ]
        }));
        assert_eq!(out["gaugeGap"], 80);
        let e = els(&out);
        let a = &e[0];
        assert_eq!(
            [&a["from"], &a["to"], &a["thickness"], &a["color"], &a["cap"], &a["ticks"], &a["tickW"], &a["bind"], &a["track"]],
            [&json!(-360), &json!(720), &json!(1), &json!("team"), &json!("butt"), &json!(72), &json!(1), &json!(""), &json!(1)]
        );
        assert_eq!([&e[1]["bind"], &e[1]["track"], &e[1]["from"], &e[1]["to"]], [&json!("tgBoost"), &json!(0.2), &json!(0), &json!(270)]);
        let p1 = &e[2];
        assert_eq!([&p1["team"], &p1["side"], &p1["rowH"], &p1["gap"], &p1["stripe"], &p1["font"]], [&json!(1), &json!("right"), &json!(20), &json!(0), &json!(30), &json!("Barlow Condensed")]);
        assert!(p1.get("onclick").is_none());
        assert_eq!([&e[3]["team"], &e[3]["side"]], [&json!(0), &json!("right")], "le côté peut être choisi à part de l'équipe");
        assert_eq!([&e[4]["team"], &e[4]["skew"], &e[4]["color"]], [&json!(0), &json!(false), &json!("team0")]);
        assert_eq!([&e[5]["rowH"], &e[5]["lines"], &e[5]["header"]], [&json!(160), &json!(1), &json!(false)]);
        // une image liée vient de l'app : jamais d'une adresse choisie par le thème
        assert_eq!([&e[6]["bind"], &e[6]["src"]], [&json!("teamLogo1"), &json!("")]);
        assert!(e[7].get("bind").is_none());
        assert_eq!(e[7]["src"], "images/a.png");
        assert_eq!(clean(&out).unwrap(), out, "nettoyer deux fois ne change plus rien");
        assert!(c(json!({ "elements": [] })).get("gaugeGap").is_none());
        for ty in TYPES {
            assert!(KINDS.iter().any(|k| types_for(k).contains(ty)), "{ty}");
        }
        assert!(!types_for("caster").contains(&"results") && !types_for("counter").contains(&"players"));
        for k in KINDS {
            assert!(size_of(k).is_some() && !binds_for(k).is_empty() && !when_for(k).is_empty() && !samples(k).is_empty() && !arc_binds_for(k).is_empty(), "{k}");
        }
    }

    #[test]
    fn caster_ce_que_l_overlay_affiche() {
        let tr = |k: &str, v: &[(&str, String)]| if v.is_empty() { k.to_string() } else { format!("{k}({})", v.iter().map(|x| x.1.clone()).collect::<Vec<_>>().join(",")) };
        let tr: Tr = &tr;
        let players = json!([
            { "key": "0:Nova", "name": "Nova", "team": 0, "boost": 72.4, "score": 300, "goals": 2, "shots": 4, "assists": 0, "saves": 1, "demos": 0 },
            { "key": "0:Kuro", "name": "Kuro", "team": 0, "boost": 140, "demolished": true, "score": 520, "goals": 0, "shots": 1, "assists": 2, "saves": 3, "demos": 1 },
            { "key": "1:Blaze", "name": "Blaze", "team": 1, "boost": -5, "supersonic": true, "score": 100, "goals": 1, "shots": 2, "assists": 0, "saves": 0, "demos": 0, "photo": "/caster/photo/blaze.png" },
        ]);
        let st = json!({
            "match": { "active": true, "time": 187, "overtime": false, "replay": false, "ended": false, "winner": null, "mvp": "0:Kuro", "target": "0:Nova", "teams": [{ "num": 0, "name": "Nova Esports", "score": 2, "color": "#1873ff", "logo": "/caster/logo/0.png" }, { "num": 1, "name": "Apex", "score": 1, "color": "" }], "players": players },
            "series": { "title": "Cup", "bestOf": 5, "need": 3, "wins": [2, 1], "game": 4 },
            "options": { "showSeries": true, "showBoosts": true, "showTarget": true, "showGoals": true, "showFeed": true, "showPostgame": true, "speedUnit": "mph" },
        });
        let d = caster_data(&st, tr, &json!({}));
        let vals: Vec<String> = ["teamName0", "teamScore1", "matchClock", "clockNote", "seriesLine", "seriesWins0", "tgName", "tgTeam", "tgBoost", "tgGoals"].iter().map(|b| txt(b, &d)).collect();
        assert_eq!(vals, ["Nova Esports", "1", "3:07", "", "Cup · c.game(4) · c.bestOf(5)", "2", "Nova", "Nova Esports", "72", "2"]);
        assert_eq!([&d["teamLogo0"], &d["teamLogo1"], &d["teamColor1"], &d["seriesNeed"]], [&json!("/caster/logo/0.png"), &json!(""), &json!("#ff7a1a"), &json!(3)]);
        assert_ne!(d["teamColor0"], "#1873ff", "la couleur du jeu est éclaircie");
        let roster: Vec<Vec<Value>> =
            d["roster"].as_array().unwrap().iter().map(|l| l.as_array().unwrap().iter().map(|p| json!([p["name"], p["boost"], p["dead"], p["fast"], p["target"]])).collect()).collect();
        assert_eq!(roster, vec![vec![json!(["Nova", 72, false, false, true]), json!(["Kuro", 100, true, false, false])], vec![json!(["Blaze", 0, false, true, false])]]);
        let vis = |x: &Map<String, Value>| -> Vec<&str> { ["always", "series", "boosts", "target", "goal", "feed", "post", "replay", "ended", "overtime"].into_iter().filter(|w| visible(w, x)).collect() };
        assert_eq!(vis(&d), ["always", "series", "boosts", "target"]);
        // but : la bannière, pendant le ralenti (plus de joueur suivi)
        let mut st_r = st.clone();
        st_r["match"]["replay"] = json!(true);
        let g = caster_data(&st_r, tr, &json!({ "goal": { "team": 1, "scorer": "Blaze", "assister": "Echo", "speed": 100 }, "feed": { "label": "Save", "team": 0, "main": "Kuro", "secondary": "Blaze" } }));
        assert_eq!(vis(&g), ["always", "series", "boosts", "goal", "feed", "replay"]);
        let gv: Vec<String> = ["goalScorer", "goalAssist", "goalSpeed", "feedLabel", "feedText", "clockNote"].iter().map(|b| txt(b, &g)).collect();
        assert_eq!(gv, ["Blaze", "c.assist(Echo)", "62 c.mph", "Save", "Kuro → Blaze", "c.replay"]);
        assert_eq!([event_team("goal", &g), event_team("feed", &g), event_team("target", &d), event_team("always", &d)], [json!(1), json!(0), json!(0), Value::Null]);
        // fin de partie : tableau trié par équipe puis score, MVP, meilleur score ; le vainqueur donne sa couleur
        let mut end = st.clone();
        end["match"]["ended"] = json!(true);
        end["match"]["winner"] = json!(0);
        end["match"]["overtime"] = json!(true);
        end["series"]["wins"] = json!([3, 1]);
        assert_eq!(vis(&caster_data(&end, tr, &json!({}))), ["always", "series", "boosts", "ended", "overtime"], "le tableau final attend que l'overlay le demande");
        let p = caster_data(&end, tr, &json!({ "post": true }));
        assert!(visible("post", &p));
        assert_eq!([txt("finalScore", &p), txt("winnerLine", &p), txt("matchClock", &p)], ["2 - 1", "c.seriesWin(Nova Esports)", "+3:07"]);
        assert_eq!(value_of("matchClock", &p).tone, "ot");
        assert_eq!(event_team("post", &p), json!(0));
        let board: Vec<Value> =
            p["board"].as_array().unwrap().iter().map(|r| json!([r["name"], r["team"], r["mvp"], r["best"], r["cells"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect::<Vec<_>>().join(" ")])).collect();
        assert_eq!(board, vec![json!(["Kuro", 0, true, true, "520 0 2 3 1 1"]), json!(["Nova", 0, false, false, "300 2 0 1 4 0"]), json!(["Blaze", 1, false, false, "100 1 0 0 2 0"])]);
        assert_eq!(p["board"][2]["photo"], "/caster/photo/blaze.png");
        let mut end2 = end.clone();
        end2["series"]["wins"] = json!([2, 1]);
        assert_eq!(txt("winnerLine", &caster_data(&end2, tr, &json!({ "post": true }))), "c.wins(Nova Esports)");
        // réglages de l'onglet Caster : un bloc décoché n'apparaît pas ; ?hide= masque aussi le tableau des scores
        let mut off = end.clone();
        off["options"] = json!({ "showSeries": false, "showBoosts": false, "showTarget": false, "showGoals": false, "showFeed": false, "showPostgame": false });
        let off = caster_data(&off, tr, &json!({ "post": true, "goal": { "team": 0, "scorer": "x" }, "feed": { "label": "y", "team": 0, "main": "z" } }));
        assert_eq!(vis(&off), ["always", "series", "ended", "overtime"], "(le titre seul garde la ligne de la série)");
        assert_eq!(off["seriesNeed"], 0);
        assert_eq!([txt("seriesLine", &off), txt("seriesInfo", &off)], ["Cup", ""]);
        assert_eq!(vis(&caster_data(&st, tr, &json!({ "hide": ["bug", "target"] }))), ["boosts"]);
        // un état vide ou abîmé ne fait rien planter
        for bad in [Value::Null, json!({}), json!({ "match": { "players": "x", "teams": null } })] {
            assert_eq!(caster_data(&bad, tr, &json!({}))["teamScore0"], "0");
        }
        // les situations d'aperçu de l'éditeur
        let s: Vec<String> = samples("caster").iter().map(|k| vis(&sample_for("caster", k, &tr_keys)).join(" ")).collect();
        assert_eq!(s, ["always series boosts target feed", "always series boosts goal feed replay", "always series boosts target feed overtime", "always series boosts post ended"]);
        assert_eq!(sample_for("boost", "match", &tr_keys)["teamColor"], "#ff7f22");
        assert_eq!(sample_for("alerts", "a:win", &tr_keys)["alert"], "win");
    }

    #[test]
    fn chemins_d_images_et_couleurs() {
        assert_eq!(image_path(Some(&json!("\\images\\a b.PNG"))), "images/a b.PNG");
        assert_eq!(image_path(Some(&json!("images/.cache/a.png"))), "");
        assert_eq!(image_path(Some(&json!("images//a.png"))), "");
        assert_eq!(image_path(Some(&json!("images/é.png"))), "");
        assert_eq!(color(Some(&json!(" #ABCDEF ")), "white"), json!("#abcdef"));
        assert_eq!(color(Some(&json!(0)), "white"), json!("white"));
        assert_eq!(brighten("#000000", 0.12), "#1f1f1f");
        assert_eq!(brighten("nope", 0.12), "");
        assert_eq!(fmt_played(Some(&json!(-300))), "-5 min");
    }
}
