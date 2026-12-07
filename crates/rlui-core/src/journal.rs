//! Journal de diagnostic : une entrée par partie vue (comptée ou non, et pourquoi).
//! Gardé dans data.json pour pouvoir expliquer — et corriger — une partie après un redémarrage.

use crate::store::Store;
use serde_json::{Map, Value};

/// Entrées gardées.
pub const MAX: usize = 40;
/// Les plus récentes gardent leur trace technique.
pub const WITH_TRACE: usize = 15;

fn id_of(e: &Value) -> Option<&str> {
    e.get("id").and_then(Value::as_str)
}

pub fn get<'a>(store: &'a Store, id: &str) -> Option<&'a Value> {
    store.data.journal.iter().find(|e| id_of(e) == Some(id))
}

/// Une partie = une entrée : une nouvelle décision pour la même partie remplace la précédente
/// (identité trouvée après coup, retour dans une partie quittée…).
pub fn add(store: &mut Store, decision: Map<String, Value>) {
    let list = &mut store.data.journal;
    let id = decision.get("id").and_then(Value::as_str).map(str::to_owned);
    if let Some(i) = list.iter().position(|e| id_of(e).is_some() && id_of(e) == id.as_deref()) {
        list.remove(i);
    }
    let mut e = decision;
    e.insert("fixed".into(), Value::Null);
    e.insert("removedAt".into(), Value::Null);
    list.push(Value::Object(e));
    if list.len() > MAX {
        let n = list.len() - MAX;
        list.drain(0..n);
    }
    let keep_from = list.len().saturating_sub(WITH_TRACE);
    for e in &mut list[..keep_from] {
        if let Some(Value::Array(t)) = e.get_mut("trace")
            && !t.is_empty()
        {
            t.clear();
        }
    }
    store.save();
}

/// Complète une entrée (`fixed`, `removedAt`…).
pub fn mark(store: &mut Store, id: &str, patch: Map<String, Value>) -> Option<Value> {
    let e = store.data.journal.iter_mut().find(|e| id_of(e) == Some(id))?;
    if let Value::Object(o) = e {
        for (k, v) in patch {
            o.insert(k, v);
        }
    }
    let out = e.clone();
    store.save();
    Some(out)
}

/// Dernière partie non comptée qui peut encore l'être.
pub fn last_skipped(store: &Store) -> Option<&Value> {
    for e in store.data.journal.iter().rev() {
        let outcome = e.get("outcome").and_then(Value::as_str);
        if outcome == Some("skipped") && !e.get("fixed").is_some_and(crate::util::truthy) {
            return Some(e);
        }
        if outcome == Some("counted") {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TmpDir;
    use crate::vault::Vault;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn une_entree_par_partie_et_traces_limitees() {
        let d = TmpDir::new();
        let mut st = Store::open(&d.0, Vault::none());
        for i in 0..45 {
            add(&mut st, obj(json!({ "id": format!("g{i}"), "outcome": "counted", "trace": [[0, "x"]] })));
        }
        assert_eq!(st.data.journal.len(), MAX);
        assert_eq!(st.data.journal[0]["id"], "g5");
        let with_trace = st.data.journal.iter().filter(|e| !e["trace"].as_array().unwrap().is_empty()).count();
        assert_eq!(with_trace, WITH_TRACE);
        // même partie : l'entrée est remplacée et passe en dernier
        add(&mut st, obj(json!({ "id": "g10", "outcome": "skipped", "fixed": "W" })));
        assert_eq!(st.data.journal.len(), MAX);
        assert_eq!(st.data.journal.last().unwrap()["outcome"], "skipped");
        assert!(st.data.journal.last().unwrap()["fixed"].is_null());
        assert_eq!(last_skipped(&st).unwrap()["id"], "g10");
        mark(&mut st, "g10", obj(json!({ "fixed": "W" })));
        assert!(last_skipped(&st).is_none());
        assert_eq!(get(&st, "g10").unwrap()["fixed"], "W");
    }
}
