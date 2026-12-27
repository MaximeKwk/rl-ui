// Textes FR / EN : la source unique reste web/shared/i18n.js (servi tel quel aux pages web).
// Ce script lit ses deux dictionnaires (`const en = {…}` et `const fr = {…}`) et en fait des tables Rust
// triées, cherchées par dichotomie à l'exécution. L'anglais des clés `h.*` n'est pas dans ce fichier : c'est le texte
// déjà écrit dans web/dashboard/index.html (`data-i18n`), lu ici aussi pour l'application native. Une syntaxe inattendue arrête le build : rien n'est perdu en silence.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let src = manifest.join("../../web/shared/i18n.js");
    println!("cargo:rerun-if-changed={}", src.display());
    let text = fs::read_to_string(&src).expect("lecture de web/shared/i18n.js");
    let mut en = parse_dict(&text, "const en = {");
    let fr = parse_dict(&text, "const fr = {");
    assert!(en.len() > 100 && fr.len() > 100, "dictionnaires i18n trop courts");
    let page = manifest.join("../../web/dashboard/index.html");
    println!("cargo:rerun-if-changed={}", page.display());
    for (k, v) in parse_html(&fs::read_to_string(&page).expect("lecture de web/dashboard/index.html")) {
        en.entry(k).or_insert(v);
    }
    let mut out = String::new();
    emit(&mut out, "EN", &en);
    emit(&mut out, "FR", &fr);
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("i18n_dict.rs"), out).unwrap();
}

fn emit(out: &mut String, name: &str, dict: &BTreeMap<String, String>) {
    out.push_str(&format!("pub static {name}: &[(&str, &str)] = &[\n"));
    for (k, v) in dict {
        out.push_str(&format!("    ({k:?}, {v:?}),\n"));
    }
    out.push_str("];\n");
}

// Textes anglais d'une page : le contenu des éléments `data-i18n` et les attributs traduits (`data-i18n-title`…).
fn parse_html(html: &str) -> Vec<(String, String)> {
    const ATTRS: [(&str, &str); 4] = [("data-i18n-title", "title"), ("data-i18n-ph", "placeholder"), ("data-i18n-aria", "aria-label"), ("data-i18n-tip", "data-tip")];
    let mut out = Vec::new();
    for (at, _) in html.match_indices("data-i18n") {
        // la balise ouvrante qui porte l'attribut
        let (Some(open), Some(end)) = (html[..at].rfind('<'), html[at..].find('>').map(|e| at + e)) else { continue };
        let tag = &html[open + 1..end];
        let name = tag.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
        let attr = |a: &str| tag.split_once(&format!(" {a}=\"")).and_then(|(_, r)| r.split_once('"')).map(|(v, _)| v.to_owned());
        if html[at..].starts_with("data-i18n=") {
            let Some(key) = attr("data-i18n") else { continue };
            // jusqu'à la balise fermante du même niveau
            let (mut pos, mut depth) = (end + 1, 1);
            while depth > 0 {
                let close = html[pos..].find(&format!("</{name}>")).map(|p| pos + p).unwrap_or_else(|| panic!("<{name}> non fermé pour {key}"));
                let nested = html[pos..close].matches(&format!("<{name}")).count();
                depth = depth + nested - 1;
                if depth == 0 {
                    out.push((key.clone(), html[end + 1..close].split_whitespace().collect::<Vec<_>>().join(" ")));
                }
                pos = close + 1;
            }
        } else if let Some((data, target)) = ATTRS.iter().find(|(d, _)| html[at..].starts_with(&format!("{d}=")))
            && let (Some(key), Some(text)) = (attr(data), attr(target))
        {
            out.push((key, text));
        }
    }
    out
}

// Objet littéral JS : clés entre guillemets ou identifiants, valeurs = chaînes simples, commentaires // et /* */.
// Comme en JS, une clé répétée garde la dernière valeur.
fn parse_dict(text: &str, marker: &str) -> BTreeMap<String, String> {
    let start = text.find(marker).unwrap_or_else(|| panic!("{marker} introuvable dans i18n.js")) + marker.len();
    let b: Vec<char> = text[start..].chars().collect();
    let mut i = 0usize;
    let mut map = BTreeMap::new();
    loop {
        skip(&b, &mut i);
        if b[i] == '}' {
            break;
        }
        let key = if b[i] == '\'' || b[i] == '"' { read_str(&b, &mut i) } else { read_ident(&b, &mut i) };
        skip(&b, &mut i);
        assert!(b[i] == ':', "':' attendu après la clé {key:?}");
        i += 1;
        skip(&b, &mut i);
        assert!(b[i] == '\'' || b[i] == '"', "valeur non textuelle pour la clé {key:?}");
        let val = read_str(&b, &mut i);
        skip(&b, &mut i);
        map.insert(key.clone(), val);
        match b[i] {
            ',' => i += 1,
            '}' => break,
            c => panic!("caractère inattendu {c:?} après la clé {key:?} (concaténation ?)"),
        }
    }
    map
}

fn skip(b: &[char], i: &mut usize) {
    loop {
        while *i < b.len() && b[*i].is_whitespace() {
            *i += 1;
        }
        if *i + 1 < b.len() && b[*i] == '/' && b[*i + 1] == '/' {
            while *i < b.len() && b[*i] != '\n' {
                *i += 1;
            }
        } else if *i + 1 < b.len() && b[*i] == '/' && b[*i + 1] == '*' {
            *i += 2;
            while *i + 1 < b.len() && !(b[*i] == '*' && b[*i + 1] == '/') {
                *i += 1;
            }
            *i += 2;
        } else {
            return;
        }
    }
}

fn read_ident(b: &[char], i: &mut usize) -> String {
    let s = *i;
    while *i < b.len() && (b[*i].is_alphanumeric() || b[*i] == '_' || b[*i] == '$') {
        *i += 1;
    }
    assert!(*i > s, "clé attendue, trouvé {:?}", b[s]);
    b[s..*i].iter().collect()
}

fn hex(b: &[char], i: &mut usize, n: usize) -> u32 {
    let s: String = b[*i..*i + n].iter().collect();
    *i += n;
    u32::from_str_radix(&s, 16).unwrap_or_else(|_| panic!("échappement hexadécimal invalide {s:?}"))
}

fn read_str(b: &[char], i: &mut usize) -> String {
    let q = b[*i];
    *i += 1;
    let mut units: Vec<u16> = Vec::new();
    let push = |units: &mut Vec<u16>, c: char| {
        let mut buf = [0u16; 2];
        units.extend_from_slice(c.encode_utf16(&mut buf));
    };
    loop {
        let c = b[*i];
        *i += 1;
        if c == q {
            break;
        }
        match c {
            '\n' | '\r' => panic!("retour à la ligne dans une chaîne"),
            '\\' => {
                let e = b[*i];
                *i += 1;
                match e {
                    'n' => units.push(b'\n' as u16),
                    't' => units.push(b'\t' as u16),
                    'r' => units.push(b'\r' as u16),
                    'b' => units.push(8),
                    'f' => units.push(12),
                    'v' => units.push(11),
                    '0' => units.push(0),
                    'x' => units.push(hex(b, i, 2) as u16),
                    'u' => {
                        if b[*i] == '{' {
                            *i += 1;
                            let s = *i;
                            while b[*i] != '}' {
                                *i += 1;
                            }
                            let n = *i - s;
                            *i = s;
                            let cp = hex(b, i, n);
                            *i += 1;
                            push(&mut units, char::from_u32(cp).expect("point de code invalide"));
                        } else {
                            units.push(hex(b, i, 4) as u16);
                        }
                    }
                    '\r' => {
                        if b[*i] == '\n' {
                            *i += 1;
                        }
                    }
                    '\n' => {}
                    other => push(&mut units, other),
                }
            }
            other => push(&mut units, other),
        }
    }
    String::from_utf16(&units).expect("chaîne UTF-16 invalide")
}
