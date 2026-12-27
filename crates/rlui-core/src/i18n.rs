//! Textes FR / EN du cœur (journal, alertes, noms des modes…), tirés de `web/shared/i18n.js` au build :
//! le même dictionnaire que les pages web, avec les mêmes règles (`t`, `tn`, `{variables}`).

use crate::util::js_num_str;
use std::borrow::Cow;
use std::sync::atomic::{AtomicU8, Ordering};

mod dict {
    include!(concat!(env!("OUT_DIR"), "/i18n_dict.rs"));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Fr,
}

impl Lang {
    /// `norm` : toute autre valeur que `fr` donne l'anglais.
    pub fn norm(code: &str) -> Lang {
        if code == "fr" { Lang::Fr } else { Lang::En }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
        }
    }
    fn dict(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Lang::En => dict::EN,
            Lang::Fr => dict::FR,
        }
    }
}

pub const LANGS: [&str; 2] = ["en", "fr"];

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(code: &str) {
    LANG.store(if Lang::norm(code) == Lang::Fr { 1 } else { 0 }, Ordering::Relaxed);
}

thread_local! {
    static THREAD_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

/// Langue imposée au fil d'exécution courant (tests en parallèle) ; `None` = la langue de l'application.
pub fn set_thread_lang(l: Option<Lang>) {
    THREAD_LANG.with(|c| c.set(l));
}

pub fn lang() -> Lang {
    if let Some(l) = THREAD_LANG.with(|c| c.get()) {
        return l;
    }
    if LANG.load(Ordering::Relaxed) == 1 { Lang::Fr } else { Lang::En }
}

fn lookup(d: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    d.binary_search_by(|(k, _)| (*k).cmp(key)).ok().map(|i| d[i].1)
}

/// Texte brut d'une clé : la langue demandée, sinon l'anglais, sinon la clé elle-même.
pub fn raw<'a>(lang: Lang, key: &'a str) -> Cow<'a, str> {
    match lookup(lang.dict(), key).or_else(|| lookup(dict::EN, key)) {
        Some(s) => Cow::Borrowed(s),
        None => Cow::Borrowed(key),
    }
}

/// La clé existe-t-elle (dans une langue au moins) ?
pub fn has(key: &str) -> bool {
    lookup(dict::EN, key).is_some() || lookup(dict::FR, key).is_some()
}

/// Valeur d'une variable de texte, écrite comme `String(v)` en JavaScript.
pub trait ToVar {
    fn to_var(&self) -> String;
}

macro_rules! to_var_display {
    ($($t:ty),*) => { $(impl ToVar for $t { fn to_var(&self) -> String { self.to_string() } })* };
}
to_var_display!(str, String, i64, i32, u64, u32, u16, u8, usize, bool, char);

impl ToVar for f64 {
    fn to_var(&self) -> String {
        js_num_str(*self)
    }
}
impl ToVar for f32 {
    fn to_var(&self) -> String {
        js_num_str(*self as f64)
    }
}
impl ToVar for crate::util::Num {
    fn to_var(&self) -> String {
        js_num_str(self.0)
    }
}
impl<T: ToVar + ?Sized> ToVar for &T {
    fn to_var(&self) -> String {
        (**self).to_var()
    }
}

/// `fill` : remplace `{nom}` par la variable du même nom ; une variable absente laisse `{nom}`.
pub fn fill(s: &str, vars: &[(&str, String)]) -> String {
    if vars.is_empty() || !s.contains('{') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len() + 16);
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let name_len = after.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
        if name_len > 0 && after.as_bytes().get(name_len) == Some(&b'}') {
            let name = &after[..name_len];
            match vars.iter().find(|(k, _)| *k == name) {
                Some((_, v)) => out.push_str(v),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
            rest = &after[name_len + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Texte dans une langue donnée.
pub fn tl(lang: Lang, key: &str, vars: &[(&str, String)]) -> String {
    fill(&raw(lang, key), vars)
}

/// Texte dans la langue actuelle.
pub fn t(key: &str) -> String {
    raw(lang(), key).into_owned()
}

/// Texte avec variables dans la langue actuelle.
pub fn tv(key: &str, vars: &[(&str, String)]) -> String {
    tl(lang(), key, vars)
}

/// Pluriel : `clé` (singulier) / `clé.n` (pluriel). En français 0 et 1 sont au singulier.
pub fn tnl(lang: Lang, key: &str, n: f64, vars: &[(&str, String)]) -> String {
    let one = if lang == Lang::Fr { n.abs() < 2.0 } else { n.abs() == 1.0 };
    let k = if one { Cow::Borrowed(key) } else { Cow::Owned(format!("{key}.n")) };
    // { n, ...vars } : une variable `n` explicite l'emporte
    let mut all: Vec<(&str, String)> = vars.to_vec();
    if !vars.iter().any(|(k, _)| *k == "n") {
        all.push(("n", js_num_str(n)));
    }
    tl(lang, &k, &all)
}

pub fn tn(key: &str, n: f64, vars: &[(&str, String)]) -> String {
    tnl(lang(), key, n, vars)
}

/// `tr!("clé")` ou `tr!("clé", n = 3, e = message)` : texte dans la langue actuelle.
#[macro_export]
macro_rules! tr {
    ($key:expr) => { $crate::i18n::t($key) };
    ($key:expr, $($name:ident = $val:expr),+ $(,)?) => {
        $crate::i18n::tv($key, &[$((stringify!($name), $crate::i18n::ToVar::to_var(&$val))),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Les textes de l'interface (`h.*`) existent en anglais aussi : ils viennent de la page web.
    #[test]
    fn interface_en_anglais() {
        assert_eq!(raw(Lang::En, "h.nav.home"), "Home");
        assert_eq!(raw(Lang::En, "h.addWin"), "Add a win");
        assert_eq!(raw(Lang::En, "h.search.ph"), "Search settings");
        for key in ["h.sess.title", "h.newSession", "h.ov.title", "h.st.title", "h.dg.title", "h.set.sub", "h.tip.stMmr"] {
            assert_ne!(raw(Lang::En, key), key);
        }
    }

    #[test]
    fn dictionnaires_tires_de_i18n_js() {
        assert_eq!(raw(Lang::En, "lbl.w"), "W");
        assert_eq!(raw(Lang::Fr, "lbl.w"), "V");
        assert_eq!(raw(Lang::Fr, "type.loss"), "Défaite");
        // clé absente en français : l'anglais ; absente partout : la clé
        assert_eq!(raw(Lang::Fr, "zz.nope"), "zz.nope");
        // échappements et retours à la ligne
        assert_eq!(raw(Lang::En, "e.serverFail"), "Unable to start the local overlay server:\n{e}");
        assert!(dict::EN.windows(2).all(|w| w[0].0 < w[1].0), "table triée");
    }

    #[test]
    fn variables_et_pluriels() {
        assert_eq!(tl(Lang::En, "alert.streak", &[("n", "4".into())]), "4 WIN STREAK");
        assert_eq!(fill("{a} {b} {c d} {", &[("a", "1".into())]), "1 {b} {c d} {");
        assert_eq!(fill("x{a}y", &[]), "x{a}y");
        // fr : 0 et 1 au singulier ; en : seulement 1
        assert_eq!(tnl(Lang::Fr, "d.nWins", 0.0, &[]), "0 victoire");
        assert_eq!(tnl(Lang::Fr, "d.nWins", 2.0, &[]), "2 victoires");
        assert_eq!(tnl(Lang::En, "d.nWins", 0.0, &[]), "0 wins");
        assert_eq!(tnl(Lang::En, "d.nWins", 1.0, &[]), "1 win");
    }
}
