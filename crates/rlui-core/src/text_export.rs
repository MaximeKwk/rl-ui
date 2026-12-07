//! Fichiers texte pour les sources « Texte (GDI+) » d'OBS / Streamlabs (option « Lire depuis un fichier »).

use crate::record::MatchRecord;
use crate::stats::Stats;
use crate::tr;
use crate::util::{JsonExt, js_num_str, js_round};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// MMR du mode principal, pour `{mmr}` et `{mmrd}`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MmrText {
    pub current: Option<f64>,
    pub delta: f64,
}

fn signed(n: f64) -> String {
    if n > 0.0 { format!("+{}", js_num_str(n)) } else { js_num_str(n) }
}

/// Variables des modèles de texte (`{w}`, `{l}`, `{wr}`…), dans un ordre fixe.
pub fn template_vars(stats: &Stats, settings: &Value, mmr: Option<MmrText>) -> Vec<(&'static str, String)> {
    let label = |k: &str, def: &str| {
        let v = settings.str_at(k);
        if v.is_empty() { tr!(def) } else { v.to_owned() }
    };
    vec![
        ("mmr", mmr.and_then(|p| p.current).map(js_num_str).unwrap_or_default()),
        ("mmrd", mmr.map(|p| signed(js_round(p.delta))).unwrap_or_default()),
        ("w", stats.wins.to_string()),
        ("l", stats.losses.to_string()),
        ("wr", stats.win_rate.to_string()),
        ("played", stats.played.to_string()),
        ("streak", if stats.streak > 0 { format!("+{}", stats.streak) } else { stats.streak.to_string() }),
        ("streakabs", stats.streak.abs().to_string()),
        ("best", stats.best_win_streak.to_string()),
        ("otw", stats.ot_wins.to_string()),
        ("otl", stats.ot_losses.to_string()),
        ("mvp", stats.mvps.to_string()),
        ("goals", stats.my_goals.to_string()),
        ("lw", label("overlay.labelWin", "lbl.w")),
        ("ll", label("overlay.labelLoss", "lbl.l")),
    ]
}

/// `{nom}` → variable (nom insensible à la casse) ; inconnue : laissée telle quelle.
pub fn render_template(tpl: &str, vars: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut rest = tpl;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let n = after.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
        if n > 0 && after.as_bytes().get(n) == Some(&b'}') {
            let name = after[..n].to_ascii_lowercase();
            match vars.iter().find(|(k, _)| *k == name) {
                Some((_, v)) => out.push_str(v),
                None => out.push_str(&rest[open..open + n + 2]),
            }
            rest = &after[n + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Modèle du fichier `custom.txt` (vide = format par défaut selon la langue).
pub fn custom_template(settings: &Value) -> String {
    let t = settings.str_at("text.template");
    if t.is_empty() { tr!("text.template") } else { t.to_owned() }
}

fn var<'a>(vars: &'a [(&str, String)], k: &str) -> &'a str {
    vars.iter().find(|(n, _)| *n == k).map_or("", |(_, v)| v.as_str())
}

pub struct TextExporter {
    pub default_dir: PathBuf,
    cache: HashMap<PathBuf, String>,
}

impl TextExporter {
    pub fn new(default_dir: PathBuf) -> TextExporter {
        TextExporter { default_dir, cache: HashMap::new() }
    }

    pub fn dir(&self, settings: &Value) -> PathBuf {
        let d = settings.str_at("text.dir");
        if d.is_empty() { self.default_dir.clone() } else { PathBuf::from(d) }
    }

    /// Le texte sera réécrit en entier au prochain `write` (changement de langue, de modèle…).
    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    /// Contenu des fichiers, dans l'ordre.
    pub fn files(stats: &Stats, settings: &Value, last: Option<&MatchRecord>, mmr: Option<MmrText>) -> Vec<(&'static str, String)> {
        let v = template_vars(stats, settings, mmr);
        let last_txt = match last {
            Some(r) => {
                let mut s = String::from(if r.is_win() { var(&v, "lw") } else { var(&v, "ll") });
                if let (Some(f), false) = (r.score_for, r.manual) {
                    s.push_str(&format!(" {f}-{}", r.score_against.map_or("undefined".into(), |a| a.to_string())));
                }
                if r.overtime {
                    s.push_str(" (OT)");
                }
                if r.abandon() {
                    s.push_str(&format!(" ({})", tr!("abandon")));
                }
                s
            }
            None => String::new(),
        };
        vec![
            ("wins.txt", var(&v, "w").to_owned()),
            ("losses.txt", var(&v, "l").to_owned()),
            ("record.txt", format!("{} - {}", var(&v, "w"), var(&v, "l"))),
            ("winrate.txt", format!("{}%", var(&v, "wr"))),
            ("streak.txt", var(&v, "streak").to_owned()),
            ("ot.txt", format!("{} - {}", var(&v, "otw"), var(&v, "otl"))),
            ("last.txt", last_txt),
            ("mmr.txt", var(&v, "mmr").to_owned()),
            ("mmr-session.txt", var(&v, "mmrd").to_owned()),
            ("custom.txt", render_template(&custom_template(settings), &v)),
        ]
    }

    pub fn write(&mut self, stats: &Stats, settings: &Value, last: Option<&MatchRecord>, mmr: Option<MmrText>) {
        if !settings.truthy_at("text.enabled") {
            return;
        }
        let dir = self.dir(settings);
        if let Err(e) = self.write_files(&dir, Self::files(stats, settings, last, mmr)) {
            eprintln!("[text] écriture impossible : {e}");
        }
    }

    fn write_files(&mut self, dir: &Path, files: Vec<(&'static str, String)>) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        for (name, content) in files {
            let p = dir.join(name);
            if self.cache.get(&p) == Some(&content) {
                continue;
            }
            std::fs::write(&p, &content)?;
            self.cache.insert(p, content);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_thread_lang};
    use crate::settings::default_settings;
    use crate::store::tests::TmpDir;
    use serde_json::json;

    #[test]
    fn modeles_et_fichiers() {
        set_thread_lang(Some(Lang::En));
        let stats = Stats { wins: 3, losses: 1, played: 4, win_rate: 75, streak: 2, ..Default::default() };
        let mut s = default_settings();
        s["overlay"]["labelLoss"] = json!("LOSS");
        let v = template_vars(&stats, &s, Some(MmrText { current: Some(1186.2), delta: 31.6 }));
        assert_eq!(render_template("{W}-{l} {wr}% {streak} {mmr} {mmrd} {lw}{ll} {nope}", &v), "3-1 75% +2 1186.2 +32 WLOSS {nope}");
        let last = MatchRecord { result: "L".into(), score_for: Some(1), score_against: Some(2), overtime: true, ..Default::default() };
        let files = TextExporter::files(&stats, &s, Some(&last), None);
        assert_eq!(files.iter().find(|f| f.0 == "last.txt").unwrap().1, "LOSS 1-2 (OT)");
        assert_eq!(files.iter().find(|f| f.0 == "record.txt").unwrap().1, "3 - 1");
        assert_eq!(files.iter().find(|f| f.0 == "mmr.txt").unwrap().1, "");

        let d = TmpDir::new();
        s["text"]["dir"] = json!(d.0.to_string_lossy());
        let mut ex = TextExporter::new(PathBuf::from("inutilisé"));
        ex.write(&stats, &s, None, None);
        assert_eq!(std::fs::read_to_string(d.0.join("winrate.txt")).unwrap(), "75%");
        s["text"]["enabled"] = json!(false);
        std::fs::remove_file(d.0.join("wins.txt")).unwrap();
        ex.write(&stats, &s, None, None);
        assert!(!d.0.join("wins.txt").exists());
    }
}
