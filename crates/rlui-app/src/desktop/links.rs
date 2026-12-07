//! Liens `rlui://theme/<id>` : le bouton « Installer dans RL-UI » du site de la galerie ouvre l'application sur
//! ce thème. Découpage du lien (mêmes règles que la v2) et enregistrement du protocole dans le registre de
//! l'utilisateur, sans écraser une inscription existante (la v2 installée a déjà enregistré `rlui`).

/// Clé réelle du protocole (sous HKCU) : `Software\Classes\rlui`.
pub const PROTOCOL_KEY: &str = "Software\\Classes\\rlui";

/// Identifiant du thème d'un lien `rlui://theme/<id>` (insensible à la casse, `/` final toléré), en minuscules.
/// Règle de la v2 : `^rlui:\/\/theme\/([a-z0-9-]{1,40})\/?$`, drapeau `i`.
pub fn theme_id(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let rest = lower.strip_prefix("rlui://theme/")?;
    let id = rest.strip_suffix('/').unwrap_or(rest);
    let ok = (1..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    ok.then(|| id.to_owned())
}

/// Premier argument qui est un lien de thème valide (ligne de commande d'une instance lancée par Windows).
pub fn link_in<S: AsRef<str>>(argv: &[S]) -> Option<String> {
    argv.iter().map(AsRef::as_ref).find(|a| theme_id(a).is_some()).map(str::to_owned)
}

/// Commande de la clé `shell\open\command`, au format écrit par Electron : `"<exe>" "%1"`.
pub fn open_command(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

/// Résultat de l'enregistrement du protocole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Registration {
    /// La clé n'existait pas : elle est écrite.
    Written,
    /// La clé pointe déjà vers cet exécutable : rien à faire.
    AlreadyOurs,
    /// La clé pointe vers une autre application (la v2 installée, par exemple) : elle est gardée telle quelle.
    KeptOther(String),
}

/// Enregistre le protocole `rlui` sous `key` (HKCU) pour `exe`. Une inscription existante vers un autre
/// programme n'est remplacée que si `replace` est vrai (choix explicite de l'utilisateur, ou désinstallation de la v2).
#[cfg(windows)]
pub fn register(key: &str, exe: &str, replace: bool) -> std::io::Result<Registration> {
    use super::reg;
    let cmd_key = format!("{key}\\shell\\open\\command");
    let want = open_command(exe);
    match reg::get(&cmd_key, "")? {
        Some(c) if c.eq_ignore_ascii_case(&want) => return Ok(Registration::AlreadyOurs),
        Some(c) if !c.trim().is_empty() && !replace => return Ok(Registration::KeptOther(c)),
        _ => {}
    }
    reg::set(key, "", "URL:rlui")?;
    reg::set(key, "URL Protocol", "")?;
    reg::set(&cmd_key, "", &want)?;
    Ok(Registration::Written)
}

/// Retire l'inscription du protocole sous `key`, seulement si elle pointe vers `exe` (désinstallation de la v3 :
/// celle de la v2 n'est jamais touchée). Rend vrai si elle a été retirée.
#[cfg(windows)]
pub fn unregister(key: &str, exe: &str) -> std::io::Result<bool> {
    match registered_command(key)? {
        Some(c) if c.eq_ignore_ascii_case(&open_command(exe)) => super::reg::delete_tree(key).map(|_| true),
        _ => Ok(false),
    }
}

/// Commande actuellement inscrite pour le protocole sous `key`, s'il y en a une.
#[cfg(windows)]
pub fn registered_command(key: &str) -> std::io::Result<Option<String>> {
    super::reg::get(&format!("{key}\\shell\\open\\command"), "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoupage_des_liens() {
        assert_eq!(theme_id("rlui://theme/neon-arena").as_deref(), Some("neon-arena"));
        assert_eq!(theme_id("RLUI://Theme/Neon-Arena/").as_deref(), Some("neon-arena"));
        assert_eq!(theme_id("rlui://theme/a").as_deref(), Some("a"));
        assert_eq!(theme_id(&format!("rlui://theme/{}", "a".repeat(40))).map(|s| s.len()), Some(40));
        for bad in [
            "rlui://theme/",
            "rlui://theme//",
            "rlui://theme/a_b",
            "rlui://theme/a/b",
            "rlui://theme/a//",
            "rlui://theme/é",
            "rlui://themes/a",
            "http://theme/a",
            " rlui://theme/a",
            "rlui://theme/a?x=1",
        ] {
            assert_eq!(theme_id(bad), None, "{bad}");
        }
        assert_eq!(theme_id(&format!("rlui://theme/{}", "a".repeat(41))), None);
    }

    #[test]
    fn lien_dans_les_arguments() {
        let argv = ["C:\\RL-UI.exe", "--hidden", "rlui://theme/x", "rlui://theme/y"];
        assert_eq!(link_in(&argv).as_deref(), Some("rlui://theme/x"));
        assert_eq!(link_in(&["a", "--hidden"]), None);
        assert_eq!(link_in::<String>(&[]), None);
        assert_eq!(open_command("C:\\Program Files\\RL-UI\\RL-UI.exe"), "\"C:\\Program Files\\RL-UI\\RL-UI.exe\" \"%1\"");
    }

    #[cfg(windows)]
    #[test]
    fn enregistrement_sans_ecraser() {
        use crate::desktop::reg::{self, tests::TestKey};
        let k = TestKey::new("links");
        let key = format!("{}\\rlui", k.0);
        assert_eq!(registered_command(&key).unwrap(), None);
        assert_eq!(register(&key, "C:\\v3\\RL-UI.exe", false).unwrap(), Registration::Written);
        assert_eq!(reg::get(&key, "").unwrap().as_deref(), Some("URL:rlui"));
        assert_eq!(reg::get(&key, "URL Protocol").unwrap().as_deref(), Some(""));
        assert_eq!(registered_command(&key).unwrap().as_deref(), Some("\"C:\\v3\\RL-UI.exe\" \"%1\""));
        assert_eq!(register(&key, "c:\\V3\\rl-ui.exe", false).unwrap(), Registration::AlreadyOurs);
        // une autre application (la v2) : gardée, sauf remplacement demandé
        let v2 = "\"C:\\v2\\RL-UI.exe\" \"%1\"";
        reg::set(&format!("{key}\\shell\\open\\command"), "", v2).unwrap();
        assert_eq!(register(&key, "C:\\v3\\RL-UI.exe", false).unwrap(), Registration::KeptOther(v2.into()));
        assert_eq!(registered_command(&key).unwrap().as_deref(), Some(v2));
        assert_eq!(register(&key, "C:\\v3\\RL-UI.exe", true).unwrap(), Registration::Written);
        assert_eq!(registered_command(&key).unwrap().as_deref(), Some("\"C:\\v3\\RL-UI.exe\" \"%1\""));
        // désinscription : seulement la nôtre
        assert!(!unregister(&key, "C:\\v2\\RL-UI.exe").unwrap());
        assert!(unregister(&key, "C:\\v3\\RL-UI.exe").unwrap());
        assert_eq!(reg::get(&key, "").unwrap(), None);
        assert!(!unregister(&key, "C:\\v3\\RL-UI.exe").unwrap());
    }
}
