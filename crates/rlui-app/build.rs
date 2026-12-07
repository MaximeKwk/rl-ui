//! Au build :
//! - polices de l'interface native (Onest pour le texte, Unbounded pour les titres et les chiffres) : les WOFF2 du
//!   dépôt, décodés en TTF pour egui. Rien à télécharger, rien à installer ;
//! - pages web (overlays OBS, éditeur, tableau de bord web) : tout `web/` empaqueté et compressé, embarqué dans
//!   l'exécutable et extrait au premier lancement (src/web.rs, qui décrit le format) ;
//! - ressources Windows de l'exécutable : icône (Explorateur, raccourcis) et informations de version.

use sha2::Digest;
use std::io::Write;
use std::path::{Path, PathBuf};

const FONTS: [&str; 3] = ["onest-latin-wght-normal", "onest-latin-ext-wght-normal", "unbounded-latin-wght-normal"];

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let web = manifest.join("../../web");
    let src = web.join("assets/fonts");
    for name in FONTS {
        let path = src.join(format!("{name}.woff2"));
        println!("cargo:rerun-if-changed={}", path.display());
        let raw = std::fs::read(&path).unwrap_or_else(|e| panic!("{} : {e}", path.display()));
        let ttf = wuff::decompress_woff2(&raw).unwrap_or_else(|e| panic!("{} : {e:?}", path.display()));
        std::fs::write(out.join(format!("{name}.ttf")), ttf).expect("écriture de la police décodée");
    }
    pack_web(&web, &out);
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        exe_resources(&web.join("assets/icon.png"), &out);
    }
}

/// Icône (web/assets/icon.png, 256 px, dans un .ico à une image PNG) et informations de version de RL-UI.exe.
fn exe_resources(icon: &Path, out: &Path) {
    println!("cargo:rerun-if-changed={}", icon.display());
    let png = std::fs::read(icon).unwrap_or_else(|e| panic!("{} : {e}", icon.display()));
    let mut ico = vec![0, 0, 1, 0, 1, 0]; // en-tête : icône, une image
    ico.extend([0, 0, 0, 0]); // 256 × 256 (0 = 256), sans palette
    ico.extend(1u16.to_le_bytes());
    ico.extend(32u16.to_le_bytes());
    ico.extend((png.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes()); // données juste après l'en-tête (6 + 16 octets)
    ico.extend(png);
    let ico_path = out.join("rl-ui.ico");
    std::fs::write(&ico_path, ico).expect("écriture de l'icône");

    let v = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let mut n: Vec<u16> = v.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect();
    n.resize(3, 0);
    let num = format!("{},{},{},0", n[0], n[1], n[2]);
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {num}
PRODUCTVERSION {num}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Zoxam"
      VALUE "FileDescription", "RL-UI"
      VALUE "FileVersion", "{v}"
      VALUE "InternalName", "RL-UI"
      VALUE "LegalCopyright", "Copyright (C) 2026 Zoxam"
      VALUE "OriginalFilename", "RL-UI.exe"
      VALUE "ProductName", "RL-UI"
      VALUE "ProductVersion", "{v}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = ico_path.display().to_string().replace('\\', "\\\\"),
    );
    let rc_path = out.join("rl-ui.rc");
    std::fs::write(&rc_path, rc).expect("écriture des ressources");
    embed_resource::compile(&rc_path, embed_resource::NONE).manifest_optional().expect("ressources Windows (rc.exe)");
}

/// Chemins relatifs (séparateur `/`) des fichiers de `dir`, fichiers cachés exclus.
fn collect(root: &Path, dir: &Path, files: &mut Vec<String>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{} : {e}", dir.display()));
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect(root, &path, files);
        } else {
            let rel = path.strip_prefix(root).expect("chemin sous web/");
            files.push(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
        }
    }
}

fn pack_web(web: &Path, out: &Path) {
    println!("cargo:rerun-if-changed={}", web.display());
    let mut files = Vec::new();
    collect(web, web, &mut files);
    files.sort();
    assert!(files.iter().any(|f| f == "overlay/counter.html"), "web/ incomplet : {}", web.display());
    let mut raw = Vec::new();
    for rel in &files {
        let data = std::fs::read(web.join(rel)).unwrap_or_else(|e| panic!("{rel} : {e}"));
        raw.extend((rel.len() as u32).to_le_bytes());
        raw.extend(rel.as_bytes());
        raw.extend((data.len() as u64).to_le_bytes());
        raw.extend(data);
    }
    let hash: String = sha2::Sha256::digest(&raw)[..6].iter().map(|b| format!("{b:02x}")).collect();
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&raw).expect("compression des pages web");
    std::fs::write(out.join("web.pack"), z.finish().expect("compression des pages web")).expect("écriture du paquet web");
    std::fs::write(out.join("web.hash"), hash).expect("écriture de l'empreinte web");
}
