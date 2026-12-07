//! Pages connectées en WebSocket (overlays, tableau de bord) : envoi des messages du moteur.
//!
//! Chaque page a sa file (non bornée, comme `ws.send` en v2) vidée par sa propre tâche réseau ;
//! un envoi ne bloque donc jamais le moteur. Le message est sérialisé une seule fois par diffusion.

use serde::Serialize;
use serde_json::{Map, Value};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc::UnboundedSender;

/// À qui s'adresse une diffusion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Seulement le tableau de bord (page ouverte avec la clé d'accès).
    pub dashboard_only: bool,
    /// Seulement les pages abonnées aux données du mode caster.
    pub caster: bool,
}

impl Filter {
    pub const ALL: Filter = Filter { dashboard_only: false, caster: false };
    pub const DASHBOARD: Filter = Filter { dashboard_only: true, caster: false };
    pub const CASTER: Filter = Filter { dashboard_only: false, caster: true };
}

struct Client {
    id: u64,
    tx: UnboundedSender<Arc<str>>,
    dashboard: bool,
    caster: bool,
    /// Overlay annoncé par la page (`hello`), pour la liste des sources ouvertes dans OBS.
    overlay: Option<String>,
}

#[derive(Default)]
struct Inner {
    clients: Vec<Client>,
    next_id: u64,
}

#[derive(Default)]
pub struct Hub {
    inner: Mutex<Inner>,
}

impl Hub {
    pub fn new() -> Hub {
        Hub::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Nouvelle page : les messages déjà prêts (`initial`) partent avant toute diffusion suivante.
    pub fn add(&self, tx: UnboundedSender<Arc<str>>, dashboard: bool, initial: Vec<Arc<str>>) -> u64 {
        let mut g = self.lock();
        g.next_id += 1;
        let id = g.next_id;
        for m in initial {
            let _ = tx.send(m);
        }
        g.clients.push(Client { id, tx, dashboard, caster: false, overlay: None });
        id
    }

    /// Page fermée ; `true` si c'était un overlay annoncé (la liste des sources ouvertes change).
    pub fn remove(&self, id: u64) -> bool {
        let mut g = self.lock();
        match g.clients.iter().position(|c| c.id == id) {
            Some(i) => g.clients.remove(i).overlay.is_some(),
            None => false,
        }
    }

    /// `hello` : la page dit quel overlay elle affiche (`slice(0, 20)` en v2 : 20 unités UTF-16).
    pub fn set_overlay(&self, id: u64, overlay: &str) {
        let units: Vec<u16> = overlay.encode_utf16().take(20).collect();
        let name = String::from_utf16_lossy(&units);
        if let Some(c) = self.lock().clients.iter_mut().find(|c| c.id == id) {
            c.overlay = Some(name);
        }
    }

    /// `sub` caster : la page reçoit désormais les données du mode caster ; `message` (l'état actuel)
    /// lui est envoyé tout de suite.
    pub fn subscribe_caster(&self, id: u64, message: Arc<str>) {
        if let Some(c) = self.lock().clients.iter_mut().find(|c| c.id == id) {
            c.caster = true;
            let _ = c.tx.send(message);
        }
    }

    pub fn broadcast<T: Serialize + ?Sized>(&self, msg: &T, filter: Filter) {
        let g = self.lock();
        if !g.clients.iter().any(|c| wanted(c, filter)) {
            return;
        }
        let Ok(text) = serde_json::to_string(msg) else { return };
        let text: Arc<str> = Arc::from(text);
        for c in g.clients.iter().filter(|c| wanted(c, filter)) {
            let _ = c.tx.send(text.clone());
        }
    }

    /// Au moins une page recevrait une diffusion avec ce filtre (évite de calculer un état pour personne).
    pub fn has(&self, filter: Filter) -> bool {
        self.lock().clients.iter().any(|c| wanted(c, filter))
    }

    pub fn len(&self) -> usize {
        self.lock().clients.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Overlays ouverts : `{ counter: 1, alerts: 2 }` (ordre d'arrivée des pages).
    pub fn overlay_clients(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for c in self.lock().clients.iter() {
            if let Some(o) = &c.overlay {
                let n = out.get(o).and_then(Value::as_u64).unwrap_or(0);
                out.insert(o.clone(), Value::from(n + 1));
            }
        }
        out
    }

    /// Ferme toutes les pages (arrêt ou redémarrage du serveur) : leurs files se ferment.
    pub fn clear(&self) {
        self.lock().clients.clear();
    }
}

fn wanted(c: &Client, f: Filter) -> bool {
    (!f.dashboard_only || c.dashboard) && (!f.caster || c.caster)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::sync::mpsc::unbounded_channel;

    #[test]
    fn diffusion_filtree_et_messages_initiaux_en_premier() {
        let hub = Hub::new();
        let (t1, mut r1) = unbounded_channel();
        let (t2, mut r2) = unbounded_channel();
        let a = hub.add(t1, false, vec![Arc::from("init")]);
        let b = hub.add(t2, true, vec![]);
        hub.broadcast(&json!({ "type": "state" }), Filter::ALL);
        hub.broadcast(&json!({ "type": "dashboard" }), Filter::DASHBOARD);
        hub.broadcast(&json!({ "type": "caster" }), Filter::CASTER);
        assert_eq!(&*r1.try_recv().unwrap(), "init");
        assert_eq!(&*r1.try_recv().unwrap(), r#"{"type":"state"}"#);
        assert!(r1.try_recv().is_err());
        assert_eq!(&*r2.try_recv().unwrap(), r#"{"type":"state"}"#);
        assert_eq!(&*r2.try_recv().unwrap(), r#"{"type":"dashboard"}"#);
        assert!(r2.try_recv().is_err());
        hub.subscribe_caster(a, Arc::from("now"));
        hub.broadcast(&json!({ "type": "caster" }), Filter::CASTER);
        assert_eq!(&*r1.try_recv().unwrap(), "now");
        assert_eq!(&*r1.try_recv().unwrap(), r#"{"type":"caster"}"#);
        assert!(hub.has(Filter::DASHBOARD) && hub.has(Filter::CASTER));
        assert!(!hub.remove(b), "pas un overlay annoncé");
        assert!(!hub.has(Filter::DASHBOARD));
    }

    #[test]
    fn overlays_ouverts_comptes_par_nom() {
        let hub = Hub::new();
        let ids: Vec<u64> = (0..3).map(|_| hub.add(unbounded_channel().0, false, vec![])).collect();
        hub.set_overlay(ids[0], "counter");
        hub.set_overlay(ids[1], "alerts");
        hub.set_overlay(ids[2], "counter-avec-un-nom-bien-trop-long");
        hub.set_overlay(ids[2], "counter");
        assert_eq!(Value::Object(hub.overlay_clients()), json!({ "counter": 2, "alerts": 1 }));
        assert!(hub.remove(ids[1]));
        assert_eq!(Value::Object(hub.overlay_clients()), json!({ "counter": 2 }));
    }
}
