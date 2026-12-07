//! Petit accès au registre de l'utilisateur (HKCU) : lire, écrire et supprimer des valeurs texte.
//! Utilisé par le démarrage avec Windows et l'enregistrement des liens `rlui://`.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW,
    RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR};

fn check(e: WIN32_ERROR) -> std::io::Result<()> {
    if e.is_ok() { Ok(()) } else { Err(std::io::Error::from_raw_os_error(e.0 as i32)) }
}

/// Clé ouverte, refermée automatiquement.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open(subkey: &str) -> std::io::Result<Option<Key>> {
    let mut h = HKEY::default();
    let e = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(subkey), None, KEY_READ, &mut h) };
    if e == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(e)?;
    Ok(Some(Key(h)))
}

fn create(subkey: &str) -> std::io::Result<Key> {
    let mut h = HKEY::default();
    let e = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(subkey), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut h, None) };
    check(e)?;
    Ok(Key(h))
}

/// Valeur texte (REG_SZ ou REG_EXPAND_SZ, non développée) ; `None` si la clé ou la valeur n'existe pas.
/// `value` vide = la valeur par défaut de la clé.
pub fn get(subkey: &str, value: &str) -> std::io::Result<Option<String>> {
    let Some(k) = open(subkey)? else { return Ok(None) };
    let n = HSTRING::from(value);
    let mut ty = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    let e = unsafe { RegQueryValueExW(k.0, &n, None, Some(&mut ty), None, Some(&mut size)) };
    if e == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(e)?;
    let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
    let mut size = (buf.len() * 2) as u32;
    check(unsafe { RegQueryValueExW(k.0, &n, None, Some(&mut ty), Some(buf.as_mut_ptr().cast()), Some(&mut size)) })?;
    buf.truncate(size as usize / 2);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    Ok(Some(String::from_utf16_lossy(&buf)))
}

/// Écrit une valeur texte (REG_SZ), en créant la clé au besoin.
pub fn set(subkey: &str, value: &str, data: &str) -> std::io::Result<()> {
    let k = create(subkey)?;
    let bytes: Vec<u8> = data.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
    check(unsafe { RegSetValueExW(k.0, &HSTRING::from(value), None, REG_SZ, Some(&bytes)) })
}

/// Supprime une valeur ; rien à faire si elle n'existe pas.
pub fn delete(subkey: &str, value: &str) -> std::io::Result<()> {
    let mut h = HKEY::default();
    let e = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(subkey), None, KEY_WRITE, &mut h) };
    if e == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(e)?;
    let k = Key(h);
    let e = unsafe { RegDeleteValueW(k.0, &HSTRING::from(value)) };
    if e == ERROR_FILE_NOT_FOUND { Ok(()) } else { check(e) }
}

/// Supprime une clé et tout son contenu (réservé aux clés de test et à la désinstallation).
pub fn delete_tree(subkey: &str) -> std::io::Result<()> {
    let e = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(subkey)) };
    if e == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(e)?;
    // RegDeleteTreeW vide la clé sans la supprimer elle-même
    let e = unsafe { windows::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(subkey)) };
    if e == ERROR_FILE_NOT_FOUND { Ok(()) } else { check(e) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Racine de toutes les clés de test : jamais la vraie clé `Run` ni `Classes\rlui`.
    const ROOT: &str = "Software\\RL-UI-v3-test";

    /// Clé de test propre à un test, supprimée à la fin (même en cas d'échec).
    pub struct TestKey(pub String);

    impl TestKey {
        pub fn new(tag: &str) -> TestKey {
            let k = format!("{ROOT}\\{tag}-{}", std::process::id());
            let _ = delete_tree(&k);
            TestKey(k)
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            let _ = delete_tree(&self.0);
            // le parent commun n'est supprimé que s'il est vide (RegDeleteKeyW refuse une clé qui a des sous-clés)
            let _ = unsafe { windows::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(ROOT)) };
        }
    }

    #[test]
    fn lire_ecrire_supprimer() {
        let k = TestKey::new("reg");
        assert_eq!(get(&k.0, "x").unwrap(), None);
        set(&k.0, "x", "C:\\a b\\é.exe").unwrap();
        set(&k.0, "", "défaut").unwrap();
        assert_eq!(get(&k.0, "x").unwrap().as_deref(), Some("C:\\a b\\é.exe"));
        assert_eq!(get(&k.0, "").unwrap().as_deref(), Some("défaut"));
        delete(&k.0, "x").unwrap();
        delete(&k.0, "x").unwrap();
        assert_eq!(get(&k.0, "x").unwrap(), None);
        delete_tree(&k.0).unwrap();
        assert_eq!(get(&k.0, "").unwrap(), None);
        assert!(open(&k.0).unwrap().is_none(), "clé supprimée");
    }
}
