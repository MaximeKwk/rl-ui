//! Textes de l'interface : le dictionnaire du tableau de bord web (clés `h.*`, `d.*`, mêmes traductions),
//! débarrassé de ses balises HTML, plus les quelques textes propres à l'application native.

use rlui_core::i18n::{self, Lang};

/// Retire les balises (`<b>`, `<code>`…) et les entités courantes d'un texte du dictionnaire.
pub fn plain(s: &str) -> String {
    if !s.contains('<') && !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' && chars.peek().is_some_and(|n| n.is_ascii_alphabetic() || *n == '/') {
            for n in chars.by_ref() {
                if n == '>' {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out.replace("&nbsp;", "\u{a0}").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

pub fn t(key: &str) -> String {
    plain(&i18n::t(key))
}

pub fn tv(key: &str, vars: &[(&str, String)]) -> String {
    plain(&i18n::tv(key, vars))
}

/// Pluriel (`clé` / `clé.n`).
pub fn tn(key: &str, n: f64) -> String {
    plain(&i18n::tn(key, n, &[]))
}

/// Pluriel avec d'autres variables.
pub fn tnv(key: &str, n: f64, vars: &[(&str, String)]) -> String {
    plain(&i18n::tn(key, n, vars))
}

pub fn fr() -> bool {
    i18n::lang() == Lang::Fr
}

/// Textes de l'application native seulement (page En jeu, captures…) : anglais / français.
pub fn n(key: &str) -> &str {
    let (en, fr_) = match key {
        "home.welcome" => ("Welcome back,", "Bon retour,"),
        "home.form" => ("Last matches", "Dernières parties"),
        "home.moreActions" => ("More", "Plus d'actions"),
        "home.byTime" => ("Activity by time", "Activité par heure"),
        "home.less" => ("Less", "Moins"),
        "home.more" => ("More", "Plus"),
        "home.month" => ("30 days", "30 jours"),
        "home.key" => ("This session", "Cette session"),
        "nav.ingame" => ("In game", "En jeu"),
        "disc.ingame" => ("Your counter right over Rocket League, without OBS.", "Ton compteur directement par-dessus Rocket League, sans OBS."),
        "ig.title" => ("In-game overlay", "Overlay en jeu"),
        "ig.lead" => (
            "Your counter (and the caster HUD when you spectate) drawn right over Rocket League. Clicks go through, the game keeps the focus, nothing is changed in the game.",
            "Ton compteur (et le HUD caster quand tu es spectateur) dessiné directement par-dessus Rocket League. Les clics passent au travers, le jeu garde la main, rien n'est modifié dans le jeu.",
        ),
        "ig.enabled" => ("Show the overlay over the game", "Afficher l'overlay par-dessus le jeu"),
        "ig.counter" => ("Counter", "Compteur"),
        "ig.counterHelp" => ("Wins, losses and the stats chosen in Overlays → Counter.", "Victoires, défaites et les infos choisies dans Overlays → Compteur."),
        "ig.caster" => ("Caster HUD when spectating", "HUD caster en spectateur"),
        "ig.casterHelp" => ("Scorebug, series, boosts and the followed player, as in the caster overlay.", "Scorebug, série, boosts et joueur suivi, comme l'overlay caster."),
        "ig.layout" => ("Counter layout", "Disposition du compteur"),
        "ig.boost" => ("Next to the boost gauge", "Collé à la jauge de boost"),
        "ig.horizontal" => ("Horizontal", "Horizontal"),
        "ig.vertical" => ("Vertical", "Vertical"),
        "ig.position" => ("Corner", "Coin"),
        "ig.tl" => ("Top left", "Haut gauche"),
        "ig.tr" => ("Top right", "Haut droite"),
        "ig.bl" => ("Bottom left", "Bas gauche"),
        "ig.br" => ("Bottom right", "Bas droite"),
        "ig.scale" => ("Size", "Taille"),
        "ig.focused" => ("Only when the game is in front", "Seulement quand le jeu est au premier plan"),
        "ig.focusedHelp" => ("Hidden as soon as you switch to another window.", "Masqué dès que tu passes sur une autre fenêtre."),
        "ig.hotkey" => ("Show / hide shortcut", "Raccourci afficher / masquer"),
        "ig.deckUrl" => ("Show / hide the in-game overlay", "Afficher / masquer l'overlay en jeu"),
        "ig.status" => ("Status", "État"),
        "ig.stOff" => ("Off", "Désactivé"),
        "ig.stNoGame" => ("Waiting for Rocket League", "En attente de Rocket League"),
        "ig.stShown" => ("Shown over the game", "Affiché par-dessus le jeu"),
        "ig.stHidden" => ("Hidden (game in the background or minimized)", "Masqué (jeu en arrière-plan ou réduit)"),
        "ig.stNothing" => ("On, nothing to show right now (the boost counter appears during a match)", "Activé, rien à afficher pour l'instant (le compteur « boost » apparaît pendant une partie)"),
        "ig.fullscreen" => ("Rocket League is in exclusive fullscreen", "Rocket League est en plein écran exclusif"),
        "ig.logFullscreen" => (
            "In-game overlay: Rocket League is in exclusive fullscreen, nothing can be drawn over it. Switch to Borderless (Settings → Video → Display mode).",
            "Overlay en jeu : Rocket League est en plein écran exclusif, rien ne peut s'afficher par-dessus. Passe en « Sans bordure » (Réglages → Vidéo → Mode d'affichage).",
        ),
        "ig.fullscreenHelp" => (
            "Nothing can be drawn over an exclusive fullscreen game. In Rocket League: Settings → Video → Display mode → Borderless (same look, same performance).",
            "Rien ne peut s'afficher par-dessus un jeu en plein écran exclusif. Dans Rocket League : Réglages → Vidéo → Mode d'affichage → Sans bordure (même rendu, mêmes performances).",
        ),
        "ig.mode" => ("Display mode read in the game settings", "Mode d'affichage lu dans les réglages du jeu"),
        "ig.modeBorderless" => ("Borderless", "Sans bordure"),
        "ig.modeWindowed" => ("Windowed", "Fenêtré"),
        "ig.modeFullscreen" => ("Exclusive fullscreen", "Plein écran exclusif"),
        "ig.modeUnknown" => ("Unknown (game settings not found)", "Inconnu (réglages du jeu introuvables)"),
        "ig.themesNote" => (
            "OBS themes don't apply here: the in-game overlay uses its own light rendering, with the colors of Overlays → Counter.",
            "Les thèmes OBS ne s'appliquent pas ici : l'overlay en jeu a son propre rendu léger, aux couleurs d'Overlays → Compteur.",
        ),
        "browser" => ("Open in the browser", "Ouvrir dans le navigateur"),
        "preview" => ("Preview", "Aperçu"),
        "copied" => ("Copied", "Copié"),
        "saved" => ("Saved", "Enregistré"),
        "error" => ("Error", "Erreur"),
        "confirm" => ("Confirm", "Confirmer"),
        "cancel" => ("Cancel", "Annuler"),
        "loading" => ("Loading…", "Chargement…"),
        "editor" => ("Theme editor", "Éditeur de thèmes"),
        "webDash" => ("Web dashboard", "Tableau de bord web"),
        "shareWeb" => {
            ("The image to share is made in the web dashboard: Statistics → Sessions → Share.", "L'image à partager se fait dans le tableau de bord web : Statistiques → Sessions → Partager.")
        }
        "more" => ("Show more", "Afficher plus"),
        _ => (key, key),
    };
    if fr() { fr_ } else { en }
}

// ---------------------------------------------------------------- dates (heure locale, comme le tableau de bord web)

pub fn now() -> i64 {
    rlui_core::util::now_ms()
}

/// `14:07`
pub fn hour(ts: i64) -> String {
    let l = rlui_core::util::local_ms(ts);
    format!("{:02}:{:02}", l.rem_euclid(86_400_000) / 3_600_000, l.rem_euclid(3_600_000) / 60_000)
}

/// « Aujourd'hui 14:07 », sinon `08/10 14:07`.
pub fn date(ts: i64) -> String {
    let (l, ln) = (rlui_core::util::local_ms(ts), rlui_core::util::local_ms(now()));
    let day = l.div_euclid(86_400_000);
    if day == ln.div_euclid(86_400_000) {
        return tv("d.today", &[("h", hour(ts))]);
    }
    let (_, m, d) = rlui_core::util::civil_from_days(day);
    format!("{d:02}/{m:02} {}", hour(ts))
}

/// `45 min`, `1 h 05`, `—`.
pub fn dur(sec: f64) -> String {
    if sec.is_nan() || sec <= 0.0 {
        return "—".into();
    }
    let m = (sec / 60.0).round() as i64;
    if m >= 60 { format!("{} h {:02}", m / 60, m % 60) } else { format!("{m} min") }
}

/// « à l'instant », « il y a 5 min », « il y a 2 h », puis la date au-delà d'un jour.
pub fn ago(ts: i64) -> String {
    let s = ((now() - ts) as f64 / 1000.0).round() as i64;
    if s < 60 {
        t("d.now")
    } else if s < 3600 {
        tv("d.minAgo", &[("n", ((s as f64) / 60.0).round().to_string())])
    } else if s >= 86_400 {
        date(ts)
    } else {
        tv("d.hAgo", &[("n", ((s as f64) / 3600.0).round().to_string())])
    }
}

/// Jours de la semaine abrégés, à partir de dimanche.
pub const WEEKDAYS_FR: [&str; 7] = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];
pub const WEEKDAYS_EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// Jour de la semaine (0 : dimanche) et heure locale d'une date.
pub fn weekday_hour(ts: i64) -> (usize, usize) {
    let l = rlui_core::util::local_ms(ts);
    // 1er janvier 1970 : un jeudi
    ((l.div_euclid(86_400_000) + 4).rem_euclid(7) as usize, (l.rem_euclid(86_400_000) / 3_600_000) as usize)
}

/// Jour court, comme `toLocaleDateString` du tableau de bord web : « lun. 7 déc. » / « Mon, Dec 7 »
/// (l'année est ajoutée si ce n'est pas l'année en cours).
pub fn day(ts: i64, weekday: bool) -> String {
    const MO_FR: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
    const MO_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days = rlui_core::util::local_ms(ts).div_euclid(86_400_000);
    let (y, m, d) = rlui_core::util::civil_from_days(days);
    let (ny, _, _) = rlui_core::util::civil_from_days(rlui_core::util::local_ms(now()).div_euclid(86_400_000));
    let (wd, _) = weekday_hour(ts);
    let mi = (m as usize).saturating_sub(1).min(11);
    if fr() {
        let mut s = format!("{d} {}", MO_FR[mi]);
        if weekday {
            s = format!("{} {s}", WEEKDAYS_FR[wd]);
        }
        if y != ny {
            s.push_str(&format!(" {y}"));
        }
        s
    } else {
        let mut s = format!("{} {d}", MO_EN[mi]);
        if weekday {
            s = format!("{}, {s}", WEEKDAYS_EN[wd]);
        }
        if y != ny {
            s.push_str(&format!(", {y}"));
        }
        s
    }
}

/// Nombre à la française ou à l'anglaise (`1 234,5` / `1,234.5`).
pub fn num(v: f64, digits: usize) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let s = format!("{:.*}", digits, v.abs());
    let (int, dec) = s.split_once('.').map_or((s.as_str(), ""), |(a, b)| (a, b));
    let (sep, point) = if fr() { ('\u{202f}', ',') } else { (',', '.') };
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    if !dec.is_empty() {
        out.push(point);
        out.push_str(dec);
    }
    let zero = out.chars().all(|c| !c.is_ascii_digit() || c == '0');
    if v < 0.0 && !zero { format!("-{out}") } else { out }
}

/// Variation signée (`+12`, `−8`, `0`).
pub fn signed(v: f64, digits: usize) -> String {
    let r = num(v.abs(), digits);
    let zero = r.chars().all(|c| !c.is_ascii_digit() || c == '0');
    if zero {
        r
    } else if v > 0.0 {
        format!("+{r}")
    } else {
        format!("−{r}")
    }
}

/// Pourcentage (`54 %` / `54%`).
pub fn pct(v: Option<f64>) -> String {
    match v {
        Some(v) if v.is_finite() => {
            if fr() {
                format!("{} %", num(v, 0))
            } else {
                format!("{}%", num(v, 0))
            }
        }
        _ => "—".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn balises_et_entites_retirees() {
        assert_eq!(plain("Clique sur <b>Activer</b> &amp; c'est <code>OK</code>"), "Clique sur Activer & c'est OK");
        assert_eq!(plain("a < b"), "a < b");
        assert_eq!(plain("rien"), "rien");
    }
}
