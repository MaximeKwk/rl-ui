//! Démarrage avec Windows : une valeur dans `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, avec la
//! commande `"<exe>" --hidden` (l'application démarre dans la zone de notification).
//!
//! La v2 (Electron, `app.setLoginItemSettings`) écrit la valeur `com.zoxam.rlui` (l'AppUserModelId de
//! l'application) avec le même format de commande. La v3 garde ce nom : activer le démarrage remplace
//! l'entrée de la v2 au lieu d'en ajouter une seconde, et la v3 peut reconnaître une entrée de la v2.

/// Clé réelle (sous HKCU). Les tests utilisent une autre clé, passée en paramètre.
pub const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// Nom de la valeur, identique à celui écrit par la v2.
pub const RUN_NAME: &str = "com.zoxam.rlui";
/// Argument ajouté à la commande : démarrage caché dans la zone de notification.
pub const HIDDEN_ARG: &str = "--hidden";

/// Commande au format d'Electron : chemin entre guillemets, puis les arguments séparés par des espaces.
pub fn command(exe: &str, args: &[&str]) -> String {
    let mut s = format!("\"{exe}\"");
    for a in args {
        s.push(' ');
        s.push_str(a);
    }
    s
}

/// Exécutable d'une commande `"<exe>" args` (ou `exe args` sans guillemets).
pub fn command_exe(cmd: &str) -> &str {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        return rest.split('"').next().unwrap_or("");
    }
    cmd.split(' ').next().unwrap_or("")
}

/// Une valeur `Run` sous une clé donnée (la vraie : [`Autostart::windows`]).
#[derive(Clone, Debug)]
pub struct Autostart {
    pub key: String,
    pub name: String,
}

/// État de l'entrée de démarrage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Absent,
    /// L'entrée lance cet exécutable.
    Ours,
    /// L'entrée lance un autre exécutable (la v2 installée, ou une ancienne copie de la v3).
    Other(String),
}

impl Autostart {
    pub fn new(key: impl Into<String>, name: impl Into<String>) -> Autostart {
        Autostart { key: key.into(), name: name.into() }
    }

    /// La vraie entrée de démarrage, partagée avec la v2.
    pub fn windows() -> Autostart {
        Autostart::new(RUN_KEY, RUN_NAME)
    }

    /// Commande inscrite, s'il y en a une.
    #[cfg(windows)]
    pub fn get(&self) -> std::io::Result<Option<String>> {
        super::reg::get(&self.key, &self.name)
    }

    /// État de l'entrée par rapport à `exe`.
    #[cfg(windows)]
    pub fn entry(&self, exe: &str) -> std::io::Result<Entry> {
        Ok(match self.get()? {
            None => Entry::Absent,
            Some(c) if command_exe(&c).eq_ignore_ascii_case(exe) => Entry::Ours,
            Some(c) => Entry::Other(command_exe(&c).to_owned()),
        })
    }

    /// Active (`"<exe>" --hidden`) ou retire l'entrée (réglage `app.startWithWindows`). Activer remplace une
    /// entrée existante du même nom (celle de la v2).
    #[cfg(windows)]
    pub fn set(&self, enabled: bool, exe: &str) -> std::io::Result<()> {
        if enabled {
            let want = command(exe, &[HIDDEN_ARG]);
            if self.get()?.as_deref() == Some(want.as_str()) {
                return Ok(());
            }
            super::reg::set(&self.key, &self.name, &want)
        } else {
            super::reg::delete(&self.key, &self.name)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_de_la_commande() {
        assert_eq!(command("C:\\Users\\x\\AppData\\Local\\Programs\\RL-UI\\RL-UI.exe", &["--hidden"]), "\"C:\\Users\\x\\AppData\\Local\\Programs\\RL-UI\\RL-UI.exe\" --hidden");
        assert_eq!(command("C:\\a.exe", &[]), "\"C:\\a.exe\"");
        assert_eq!(command_exe("\"C:\\Program Files\\RL-UI\\RL-UI.exe\" --hidden"), "C:\\Program Files\\RL-UI\\RL-UI.exe");
        assert_eq!(command_exe("C:\\a.exe --hidden"), "C:\\a.exe");
        assert_eq!(command_exe("  "), "");
    }

    #[cfg(windows)]
    #[test]
    fn activer_desactiver_sous_une_cle_de_test() {
        use crate::desktop::reg::{self, tests::TestKey};
        let k = TestKey::new("autostart");
        let run = Autostart::new(format!("{}\\Run", k.0), RUN_NAME);
        assert_eq!(run.entry("C:\\v3\\RL-UI.exe").unwrap(), Entry::Absent);
        // entrée de la v2 : reconnue comme une autre application, puis remplacée
        reg::set(&run.key, RUN_NAME, "\"C:\\v2\\RL-UI.exe\" --hidden").unwrap();
        assert_eq!(run.entry("C:\\v3\\RL-UI.exe").unwrap(), Entry::Other("C:\\v2\\RL-UI.exe".into()));
        run.set(true, "C:\\v3\\RL-UI.exe").unwrap();
        assert_eq!(run.get().unwrap().as_deref(), Some("\"C:\\v3\\RL-UI.exe\" --hidden"));
        assert_eq!(run.entry("c:\\v3\\rl-ui.exe").unwrap(), Entry::Ours);
        run.set(true, "C:\\v3\\RL-UI.exe").unwrap();
        // une autre valeur de la même clé n'est pas touchée
        reg::set(&run.key, "autre", "x").unwrap();
        run.set(false, "C:\\v3\\RL-UI.exe").unwrap();
        run.set(false, "C:\\v3\\RL-UI.exe").unwrap();
        assert_eq!(run.get().unwrap(), None);
        assert_eq!(reg::get(&run.key, "autre").unwrap().as_deref(), Some("x"));
        assert_eq!(Autostart::windows().key, RUN_KEY);
    }
}
