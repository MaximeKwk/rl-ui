//! Reprise des données de la toute première version (nom de code « Overtime Tracker ») au premier
//! lancement : data.json et les sons perso sont copiés, une seule fois, sans jamais écraser RL-UI.

use std::path::Path;

fn copy_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dest.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &to)?;
        } else {
            std::fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

pub fn migrate_legacy_data(legacy_dir: &Path, dest_dir: &Path) -> bool {
    if dest_dir.join("data.json").exists() || !legacy_dir.join("data.json").exists() {
        return false;
    }
    let res = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(dest_dir)?;
        std::fs::copy(legacy_dir.join("data.json"), dest_dir.join("data.json"))?;
        if legacy_dir.join("sounds").exists() {
            copy_dir(&legacy_dir.join("sounds"), &dest_dir.join("sounds"))?;
        }
        Ok(())
    })();
    match res {
        Ok(()) => true,
        Err(e) => {
            eprintln!("Migration impossible : {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TmpDir;

    #[test]
    fn reprise_des_donnees_de_l_ancienne_version() {
        let root = TmpDir::new();
        let legacy = root.0.join("Overtime Tracker");
        let dest = root.0.join("RL-UI");
        // rien à reprendre
        assert!(!migrate_legacy_data(&legacy, &dest));
        std::fs::create_dir_all(legacy.join("sounds")).unwrap();
        std::fs::write(legacy.join("data.json"), r#"{"matches":[{"id":"a"}]}"#).unwrap();
        std::fs::write(legacy.join("sounds").join("win.mp3"), "x").unwrap();
        assert!(migrate_legacy_data(&legacy, &dest));
        assert_eq!(std::fs::read_to_string(dest.join("data.json")).unwrap(), r#"{"matches":[{"id":"a"}]}"#);
        assert!(dest.join("sounds").join("win.mp3").exists());
        // une seule fois : les données de RL-UI ne sont jamais écrasées
        std::fs::write(legacy.join("data.json"), r#"{"matches":[]}"#).unwrap();
        assert!(!migrate_legacy_data(&legacy, &dest));
        assert!(std::fs::read_to_string(dest.join("data.json")).unwrap().contains("\"a\""));
    }
}
