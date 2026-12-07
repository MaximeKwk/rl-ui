//! Pages web (overlays OBS, éditeur de thèmes, tableau de bord web) embarquées dans l'exécutable : `build.rs` les
//! empaquette et les compresse, elles sont extraites au premier lancement dans `<dossier local>\web\<empreinte>` puis
//! réutilisées. RL-UI tient ainsi en un seul fichier ; une nouvelle version extrait ses pages à côté et efface les
//! anciennes.
//!
//! Format du paquet (avant compression zlib), pour chaque fichier : longueur du chemin (u32 LE), chemin relatif
//! (UTF-8, séparateur `/`), taille (u64 LE), contenu.

use std::io::Read;
use std::path::{Path, PathBuf};

static PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web.pack"));
const HASH: &str = include_str!(concat!(env!("OUT_DIR"), "/web.hash"));

/// Dossier des pages extraites sous `base` (extraites d'abord si besoin).
pub fn extract(base: &Path) -> Result<PathBuf, String> {
    let root = base.join("web");
    let dir = root.join(HASH);
    let complete = |d: &Path| d.join(".ok").is_file() && d.join("overlay").join("counter.html").is_file();
    if complete(&dir) {
        return Ok(dir);
    }
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(PACK).read_to_end(&mut raw).map_err(|e| format!("paquet illisible : {e}"))?;
    // extraction dans un dossier temporaire puis renommage : jamais de dossier à moitié écrit pris pour bon
    let tmp = root.join(format!("{HASH}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let res = unpack(&raw, &tmp).and_then(|_| std::fs::write(tmp.join(".ok"), HASH).map_err(|e| e.to_string()));
    if let Err(e) = res {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!("{} : {e}", tmp.display()));
    }
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = std::fs::rename(&tmp, &dir) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!("{} : {e}", dir.display()));
    }
    // pages des versions précédentes
    for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let path = entry.path();
        if path != dir && path.is_dir() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
    Ok(dir)
}

fn take<'a>(raw: &'a [u8], at: &mut usize, n: usize) -> Result<&'a [u8], String> {
    let end = at.checked_add(n).filter(|&e| e <= raw.len()).ok_or("paquet tronqué")?;
    let s = &raw[*at..end];
    *at = end;
    Ok(s)
}

/// Écrit les fichiers du paquet décompressé sous `dest` ; renvoie leur nombre.
fn unpack(raw: &[u8], dest: &Path) -> Result<usize, String> {
    let (mut at, mut count) = (0usize, 0usize);
    while at < raw.len() {
        let n = u32::from_le_bytes(take(raw, &mut at, 4)?.try_into().map_err(|_| "paquet tronqué")?) as usize;
        let name = std::str::from_utf8(take(raw, &mut at, n)?).map_err(|_| "chemin invalide")?;
        let len = u64::from_le_bytes(take(raw, &mut at, 8)?.try_into().map_err(|_| "paquet tronqué")?);
        let data = take(raw, &mut at, usize::try_from(len).map_err(|_| "paquet tronqué")?)?;
        if name.split('/').any(|p| p.is_empty() || p == "." || p == ".." || p.contains(['\\', ':'])) {
            return Err(format!("chemin refusé : {name}"));
        }
        let path = name.split('/').fold(dest.to_path_buf(), |p, part| p.join(part));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, data).map_err(|e| format!("{name} : {e}"))?;
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rlui-web-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn extrait_les_pages_et_reutilise_l_extraction() {
        let base = scratch("extract");
        let dir = extract(&base).expect("extraction");
        assert!(dir.join("overlay").join("counter.html").is_file());
        assert!(dir.join("shared").join("i18n.js").is_file());
        let repo = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web"));
        assert_eq!(std::fs::read(dir.join("overlay/counter.html")).unwrap(), std::fs::read(repo.join("overlay/counter.html")).unwrap());
        // une ancienne version est effacée, l'extraction complète est réutilisée telle quelle
        std::fs::create_dir_all(base.join("web").join("ancienne")).unwrap();
        std::fs::remove_file(dir.join(".ok")).unwrap();
        assert_eq!(extract(&base).unwrap(), dir);
        assert!(!base.join("web").join("ancienne").exists());
        std::fs::write(dir.join("marque"), "x").unwrap();
        assert_eq!(extract(&base).unwrap(), dir);
        assert!(dir.join("marque").exists(), "extraction complète réutilisée");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn refuse_les_chemins_qui_sortent_du_dossier() {
        let base = scratch("evil");
        let mut raw = Vec::new();
        let name = b"../evil.txt";
        raw.extend((name.len() as u32).to_le_bytes());
        raw.extend(name);
        raw.extend(1u64.to_le_bytes());
        raw.push(b'x');
        assert!(unpack(&raw, &base).is_err());
        assert!(unpack(&raw[..6], &base).is_err(), "paquet tronqué");
        let _ = std::fs::remove_dir_all(&base);
    }
}
