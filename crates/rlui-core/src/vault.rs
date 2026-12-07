//! Coffre des secrets (mots de passe OBS / Streamlabs, connexion Twitch).
//!
//! - `enc:v2:` (v3) : DPAPI de Windows, lisible seulement par ce compte Windows sur ce PC.
//! - `enc:v1:` (v2, Electron safeStorage) : relu pour reprendre les secrets de la v2. Electron chiffre en
//!   AES-256-GCM (`v10` + nonce de 12 octets + texte chiffré + étiquette) avec une clé gardée, protégée par
//!   DPAPI, dans le fichier `Local State` du dossier de données. Un secret relu est rescellé en `enc:v2:`.
//!
//! Sans chiffrement disponible (autre système, tests), les valeurs restent telles quelles ; un secret
//! illisible (autre PC, autre compte) donne une valeur vide, comme la v2.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use std::path::Path;

pub const PREFIX_V1: &str = "enc:v1:";
pub const PREFIX_V2: &str = "enc:v2:";

/// Données additionnelles de DPAPI : un blob de RL-UI ne s'ouvre qu'avec la même valeur.
const ENTROPY: &[u8] = b"RL-UI v3";

#[derive(Clone, Default)]
pub struct Vault {
    available: bool,
    /// Clé AES d'Electron (secrets de la v2), si `Local State` a pu être lu.
    legacy_key: Option<[u8; 32]>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault").field("available", &self.available).field("legacy_key", &self.legacy_key.is_some()).finish()
    }
}

impl Vault {
    /// Sans chiffrement : les valeurs restent en clair, les valeurs chiffrées sont illisibles.
    pub fn none() -> Vault {
        Vault::default()
    }

    /// Chiffrement du système (DPAPI) ; relit aussi la clé de la v2 dans `<data_dir>/Local State`.
    pub fn system(data_dir: &Path) -> Vault {
        Vault { available: dpapi::AVAILABLE, legacy_key: legacy_key(&data_dir.join("Local State")) }
    }

    pub fn available(&self) -> bool {
        self.available
    }

    pub fn is_sealed(v: &str) -> bool {
        v.starts_with(PREFIX_V1) || v.starts_with(PREFIX_V2)
    }

    /// Valeur d'une ancienne version, à resceller dans le format actuel.
    pub fn is_legacy(v: &str) -> bool {
        v.starts_with(PREFIX_V1)
    }

    pub fn seal(&self, v: &str) -> String {
        if !self.available || v.is_empty() || Self::is_sealed(v) {
            return v.to_owned();
        }
        match dpapi::protect(v.as_bytes(), ENTROPY) {
            Some(blob) => format!("{PREFIX_V2}{}", B64.encode(blob)),
            None => v.to_owned(),
        }
    }

    /// Valeur en clair ; chiffrée mais illisible ici → `None`.
    pub fn try_open(&self, v: &str) -> Option<String> {
        if !self.available && Self::is_sealed(v) {
            return None;
        }
        if let Some(b) = v.strip_prefix(PREFIX_V2) {
            let blob = B64.decode(b).ok()?;
            return String::from_utf8(dpapi::unprotect(&blob, ENTROPY)?).ok();
        }
        if let Some(b) = v.strip_prefix(PREFIX_V1) {
            let blob = B64.decode(b).ok()?;
            return String::from_utf8(open_v10(self.legacy_key.as_ref()?, &blob)?).ok();
        }
        Some(v.to_owned())
    }

    /// Comme la v2 : illisible → chaîne vide.
    pub fn open(&self, v: &str) -> String {
        self.try_open(v).unwrap_or_default()
    }
}

/// Blob safeStorage d'Electron sous Windows : `v10` + nonce (12) + texte chiffré + étiquette (16).
fn open_v10(key: &[u8; 32], blob: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::Aead;
    use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
    let rest = blob.strip_prefix(b"v10")?;
    if rest.len() < 12 + 16 {
        return None;
    }
    let (nonce, ct) = rest.split_at(12);
    Aes256Gcm::new_from_slice(key).ok()?.decrypt(Nonce::from_slice(nonce), ct).ok()
}

/// Clé AES de Chromium / Electron : `os_crypt.encrypted_key` = base64("DPAPI" + blob DPAPI de la clé).
fn legacy_key(local_state: &Path) -> Option<[u8; 32]> {
    let text = std::fs::read_to_string(local_state).ok()?;
    let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let enc = B64.decode(json.get("os_crypt")?.get("encrypted_key")?.as_str()?).ok()?;
    let key = dpapi::unprotect(enc.strip_prefix(b"DPAPI")?, &[])?;
    key.try_into().ok()
}

#[cfg(windows)]
mod dpapi {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

    pub const AVAILABLE: bool = true;

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
    }

    /// Copie le résultat puis libère la mémoire allouée par Windows.
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
        }
        v
    }

    pub fn protect(data: &[u8], entropy: &[u8]) -> Option<Vec<u8>> {
        let input = blob(data);
        let ent = blob(entropy);
        let mut out = CRYPT_INTEGER_BLOB::default();
        let ent_ptr = if entropy.is_empty() { None } else { Some(&ent as *const CRYPT_INTEGER_BLOB) };
        unsafe {
            CryptProtectData(&input, None, ent_ptr, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
            Some(take(out))
        }
    }

    pub fn unprotect(data: &[u8], entropy: &[u8]) -> Option<Vec<u8>> {
        let input = blob(data);
        let ent = blob(entropy);
        let mut out = CRYPT_INTEGER_BLOB::default();
        let ent_ptr = if entropy.is_empty() { None } else { Some(&ent as *const CRYPT_INTEGER_BLOB) };
        unsafe {
            CryptUnprotectData(&input, None, ent_ptr, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
            Some(take(out))
        }
    }
}

#[cfg(not(windows))]
mod dpapi {
    pub const AVAILABLE: bool = false;
    pub fn protect(_: &[u8], _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn unprotect(_: &[u8], _: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn dpapi_aller_retour() {
        let v = Vault { available: true, legacy_key: None };
        let sealed = v.seal("MotDePasseOBS");
        assert!(sealed.starts_with(PREFIX_V2) && !sealed.contains("MotDePasseOBS"));
        assert_eq!(v.seal(&sealed), sealed, "jamais chiffré deux fois");
        assert_eq!(v.open(&sealed), "MotDePasseOBS");
        assert_eq!(v.open("en clair"), "en clair");
        assert_eq!(v.seal(""), "");
        assert_eq!(Vault::none().open(&sealed), "", "sans coffre : illisible");
        assert_eq!(v.open("enc:v2:pas-du-base64"), "");
    }

    #[test]
    fn secrets_de_la_v2_relus() {
        use aes_gcm::aead::Aead;
        use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
        // Local State comme Electron l'écrit : clé AES protégée par DPAPI, préfixe "DPAPI"
        let dir = std::env::temp_dir().join(format!("rlui-vault-{}", crate::util::new_uuid()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = crate::util::random_bytes::<32>();
        let mut wrapped = b"DPAPI".to_vec();
        wrapped.extend(dpapi::protect(&key, &[]).unwrap());
        std::fs::write(dir.join("Local State"), format!(r#"{{"os_crypt":{{"encrypted_key":"{}"}}}}"#, B64.encode(&wrapped))).unwrap();
        // valeur safeStorage : v10 + nonce + AES-256-GCM
        let nonce = crate::util::random_bytes::<12>();
        let ct = Aes256Gcm::new_from_slice(&key).unwrap().encrypt(Nonce::from_slice(&nonce), b"ancien-secret".as_ref()).unwrap();
        let mut blob = b"v10".to_vec();
        blob.extend(nonce);
        blob.extend(ct);
        let v1 = format!("{PREFIX_V1}{}", B64.encode(&blob));

        let v = Vault::system(&dir);
        assert!(Vault::is_legacy(&v1));
        assert_eq!(v.try_open(&v1).as_deref(), Some("ancien-secret"));
        // sans Local State : illisible
        assert_eq!(Vault::system(&dir.join("absent")).try_open(&v1), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
