//! Découpe un flux TCP en objets JSON complets (port de `core/jsonFramer.js`).
//!
//! La Stats API de Rocket League envoie des objets JSON concaténés sans séparateur,
//! et le champ `Data` est lui-même souvent une chaîne JSON (double encodage).
//!
//! Le découpage travaille sur les octets : `{ } [ ] " \` sont des caractères ASCII et les octets de
//! continuation UTF-8 ne leur ressemblent jamais, donc un caractère multi-octets coupé entre deux
//! paquets est géré sans décodeur (la v2 passait par un `StringDecoder`).

use serde_json::{Map, Value};

/// Au-delà, l'objet en cours est abandonné (flux corrompu ou sans fin).
const MAX_BUFFER: usize = 8 * 1024 * 1024;

/// Découpeur d'objets JSON concaténés (un par connexion).
#[derive(Debug, Default)]
pub struct JsonFramer {
    buf: Vec<u8>,
    /// Prochain octet à analyser.
    pos: usize,
    /// Début de l'objet courant.
    start: Option<usize>,
    depth: i64,
    in_str: bool,
    esc: bool,
}

impl JsonFramer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Renvoie les objets JSON (texte brut) terminés dans ce paquet.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        for i in self.pos..self.buf.len() {
            let c = self.buf[i];
            let Some(start) = self.start else {
                if c == b'{' {
                    self.start = Some(i);
                    self.depth = 1;
                    self.in_str = false;
                    self.esc = false;
                }
                continue; // ignore espaces, \0, retours ligne, bruit entre objets
            };
            if self.in_str {
                if self.esc {
                    self.esc = false;
                } else if c == b'\\' {
                    self.esc = true;
                } else if c == b'"' {
                    self.in_str = false;
                }
                continue;
            }
            match c {
                b'"' => self.in_str = true,
                b'{' | b'[' => self.depth += 1,
                b'}' | b']' => {
                    self.depth -= 1;
                    if self.depth == 0 {
                        out.push(String::from_utf8_lossy(&self.buf[start..=i]).into_owned());
                        self.start = None;
                    }
                }
                _ => {}
            }
        }
        // On garde seulement l'objet en cours (ou rien).
        match self.start {
            Some(start) => {
                self.buf.drain(..start);
                self.pos = self.buf.len();
                self.start = Some(0);
                if self.buf.len() > MAX_BUFFER {
                    self.reset();
                }
            }
            None => {
                self.buf.clear();
                self.pos = 0;
            }
        }
        out
    }

    /// Comme [`push`](Self::push), pour un texte déjà décodé.
    pub fn push_str(&mut self, chunk: &str) -> Vec<String> {
        self.push(chunk.as_bytes())
    }
}

/// Message de la Stats API normalisé : `{ Event, Data }`.
#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    pub event: String,
    /// Toujours un objet JSON (`{}` si `Data` est absent, vide, invalide ou d'un autre type).
    pub data: Value,
}

/// `a ?? b` : la seconde clé seulement si la première est absente ou `null`.
fn coalesce<'a>(obj: &'a Map<String, Value>, a: &str, b: &str) -> Option<&'a Value> {
    match obj.get(a) {
        Some(v) if !v.is_null() => Some(v),
        _ => obj.get(b).filter(|v| !v.is_null()),
    }
}

/// Normalise une enveloppe `{ Event, Data }` (`Data` peut être une chaîne JSON ou un objet).
/// `None` si le texte n'est pas un objet JSON ou si `Event` / `event` n'est pas un texte non vide.
pub fn decode_envelope(raw: &str) -> Option<Envelope> {
    let obj: Value = serde_json::from_str(raw).ok()?;
    let obj = obj.as_object()?;
    let event = coalesce(obj, "Event", "event")?.as_str().filter(|s| !s.is_empty())?;
    let data = match coalesce(obj, "Data", "data") {
        None => Value::Object(Map::new()),
        Some(Value::String(s)) if s.trim().is_empty() => Value::Object(Map::new()),
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| Value::Object(Map::new())),
        Some(v) => v.clone(),
    };
    let data = if data.is_object() { data } else { Value::Object(Map::new()) };
    Some(Envelope { event: event.to_owned(), data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::JsonExt;
    use serde_json::json;

    fn decode(raw: &str) -> Envelope {
        decode_envelope(raw).expect("enveloppe valide")
    }

    #[test]
    fn objets_concatenes_decoupes_n_importe_ou() {
        let msgs = [
            json!({ "Event": "UpdateState", "Data": json!({ "Game": { "Arena": "Stadium_P", "Teams": [{ "Name": "Bleu {1}" }] } }).to_string() }),
            json!({ "Event": "GoalScored", "Data": json!({ "Scorer": { "Name": "Zo\"x}am\\" } }).to_string() }),
            json!({ "Event": "MatchEnded", "Data": { "WinnerTeamNum": 1 } }),
        ];
        let stream = format!("{}\n", msgs.iter().map(Value::to_string).collect::<String>()).into_bytes();
        for size in [1, 3, 7, 50, stream.len()] {
            let mut f = JsonFramer::new();
            let mut got = Vec::new();
            for part in stream.chunks(size) {
                got.extend(f.push(part));
            }
            assert_eq!(got.len(), 3, "taille {size}");
            let env: Vec<Envelope> = got.iter().map(String::as_str).map(decode).collect();
            assert_eq!(env[0].data.str_at("Game.Teams.0.Name"), "Bleu {1}");
            assert_eq!(env[1].data.str_at("Scorer.Name"), "Zo\"x}am\\");
            assert_eq!(env[2].data.at("WinnerTeamNum"), &json!(1));
        }
    }

    #[test]
    fn caracteres_utf8_coupes_entre_deux_paquets() {
        let s = json!({ "Event": "X", "Data": { "Name": "Kaydöp ⚡🔥" } }).to_string().into_bytes();
        let mut f = JsonFramer::new();
        let mut out = Vec::new();
        for b in s.chunks(1) {
            out.extend(f.push(b));
        }
        assert_eq!(decode(&out[0]).data.str_at("Name"), "Kaydöp ⚡🔥");
    }

    #[test]
    fn ignore_le_bruit_entre_les_objets() {
        let mut f = JsonFramer::new();
        let out = f.push_str("\0\r\n {\"Event\":\"A\",\"Data\":\"{}\"}\0{\"Event\":\"B\",\"Data\":\"\"}  ");
        assert_eq!(out.iter().map(|o| decode(o).event).collect::<Vec<_>>(), ["A", "B"]);
        assert_eq!(f.push(b"").len(), 0);
    }

    #[test]
    fn enveloppe_invalide() {
        assert_eq!(decode_envelope("{\"nope\":1}"), None);
        assert_eq!(decode_envelope("pas du json"), None);
        assert_eq!(decode_envelope("{\"Event\":\"A\",\"Data\":\"pas du json\"}").unwrap().data, json!({}));
    }

    #[test]
    fn regles_de_l_enveloppe() {
        // `event` en minuscules, `data` objet
        let e = decode_envelope(r#"{"event":"B","data":{"x":1}}"#).unwrap();
        assert_eq!((e.event.as_str(), e.data), ("B", json!({ "x": 1 })));
        // Event présent mais pas un texte : pas de repli sur `event` (`??` ne saute que null / absent)
        assert_eq!(decode_envelope(r#"{"Event":5,"event":"B"}"#), None);
        assert_eq!(decode_envelope(r#"{"Event":null,"event":"B"}"#).unwrap().event, "B");
        assert_eq!(decode_envelope(r#"{"Event":""}"#), None);
        assert_eq!(decode_envelope(r#"[{"Event":"A"}]"#), None);
        // Data : absent, null, blanc, nombre, chaîne d'un nombre -> {}
        for raw in [
            r#"{"Event":"A"}"#,
            r#"{"Event":"A","Data":null}"#,
            r#"{"Event":"A","Data":"  \r\n"}"#,
            r#"{"Event":"A","Data":12}"#,
            r#"{"Event":"A","Data":"12"}"#,
            r#"{"Event":"A","Data":false}"#,
        ] {
            assert_eq!(decode_envelope(raw).unwrap().data, json!({}), "{raw}");
        }
        // Data null : repli sur data
        assert_eq!(decode_envelope(r#"{"Event":"A","Data":null,"data":"{\"y\":2}"}"#).unwrap().data, json!({ "y": 2 }));
    }

    #[test]
    fn objets_imbriques_et_tampon_trop_grand() {
        let mut f = JsonFramer::new();
        assert!(f.push_str(r#"{"a":[{"b":"]}"},"#).is_empty());
        assert_eq!(f.push_str(r#"[1,{"c":2}]]}xx{"d":1}"#), [r#"{"a":[{"b":"]}"},[1,{"c":2}]]}"#, r#"{"d":1}"#]);
        // objet sans fin : abandonné au-delà de 8 Mio, le flux repart proprement ensuite
        let mut f = JsonFramer::new();
        assert!(f.push_str("{\"x\":\"").is_empty());
        assert!(f.push(&vec![b'a'; MAX_BUFFER]).is_empty());
        assert!(f.buf.is_empty() && f.start.is_none());
        assert_eq!(f.push_str("{\"ok\":1}"), ["{\"ok\":1}"]);
    }
}
