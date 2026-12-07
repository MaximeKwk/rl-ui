//! Polices de l'interface native (Onest pour le texte, Unbounded pour les titres et les chiffres) :
//! les WOFF2 du dépôt, décodés en TTF au build pour egui. Rien à télécharger, rien à installer.

use std::path::PathBuf;

const FONTS: [&str; 3] = ["onest-latin-wght-normal", "onest-latin-ext-wght-normal", "unbounded-latin-wght-normal"];

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let src = manifest.join("../../web/assets/fonts");
    for name in FONTS {
        let path = src.join(format!("{name}.woff2"));
        println!("cargo:rerun-if-changed={}", path.display());
        let raw = std::fs::read(&path).unwrap_or_else(|e| panic!("{} : {e}", path.display()));
        let ttf = wuff::decompress_woff2(&raw).unwrap_or_else(|e| panic!("{} : {e:?}", path.display()));
        std::fs::write(out.join(format!("{name}.ttf")), ttf).expect("écriture de la police décodée");
    }
}
