//! Dossier Documents de l'utilisateur, là où Rocket League range ses réglages et son journal.
//!
//! Windows permet de le déplacer (OneDrive le fait d'office sur beaucoup de PC) : `%USERPROFILE%\Documents`
//! n'est donc qu'un dernier recours, l'emplacement vient d'abord du système.

use std::path::{Path, PathBuf};

/// Dossier Documents à utiliser. `home` : le dossier personnel.
pub fn documents_dir(home: &Path) -> PathBuf {
    pick(system_documents(), home.join("Documents"))
}

/// Celui du système, sauf si Rocket League n'a écrit que dans l'autre (Documents déplacé après coup).
fn pick(system: Option<PathBuf>, default: PathBuf) -> PathBuf {
    let has_game = |d: &Path| d.join("My Games").join("Rocket League").is_dir();
    match system {
        Some(s) if has_game(&s) || !has_game(&default) => s,
        _ => default,
    }
}

#[cfg(windows)]
fn system_documents() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY : la chaîne rendue se termine par un zéro ; elle est copiée puis libérée une seule fois.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok()?;
        let dir = PathBuf::from(std::ffi::OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.as_ptr() as *const _));
        (!dir.as_os_str().is_empty()).then_some(dir)
    }
}

#[cfg(not(windows))]
fn system_documents() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TmpDir;

    #[test]
    fn documents_deplace_par_onedrive() {
        let d = TmpDir::new();
        let (one, def) = (d.0.join("OneDrive").join("Documents"), d.0.join("Documents"));
        let game = |p: &Path| std::fs::create_dir_all(p.join("My Games").join("Rocket League")).unwrap();
        // sans réponse du système : le dossier habituel ; jeu jamais lancé : celui du système
        assert_eq!(pick(None, def.clone()), def);
        assert_eq!(pick(Some(one.clone()), def.clone()), one);
        // le jeu n'a écrit que dans l'ancien dossier, puis dans les deux
        game(&def);
        assert_eq!(pick(Some(one.clone()), def.clone()), def);
        game(&one);
        assert_eq!(pick(Some(one.clone()), def), one);
    }

    #[cfg(windows)]
    #[test]
    fn dossier_donne_par_windows() {
        assert!(system_documents().is_some_and(|d| d.is_absolute()));
    }
}
