//! Instance unique : un mutex nommé propre à la v3 (`Local\RL-UI-v3`, distinct de celui de la v2 installée,
//! qui peut tourner en même temps) et un pipe nommé pour réveiller l'instance déjà ouverte en lui transmettant
//! les arguments de la seconde (lien `rlui://…`, `--hidden`). Équivalent de `requestSingleInstanceLock` et de
//! l'événement `second-instance` d'Electron.

use std::sync::mpsc::{Receiver, channel};

/// Identifiant de la v3 (mutex `Local\RL-UI-v3`).
pub const APP_ID: &str = "RL-UI-v3";
/// Taille maximale d'un message (arguments de la seconde instance).
const MAX_MESSAGE: u64 = 64 * 1024;

/// Résultat de [`acquire`].
pub enum Acquired {
    /// Première instance : elle garde le verrou tant que [`Primary`] vit, et reçoit les arguments des suivantes.
    First(Primary),
    /// Une instance tourne déjà ; `delivered` : elle a bien reçu nos arguments (elle va se montrer).
    Other { delivered: bool },
}

/// Verrou de la première instance et arguments reçus des suivantes (un message par instance lancée).
pub struct Primary {
    pub rx: Receiver<Vec<String>>,
    #[cfg(windows)]
    _server: imp::Server,
}

/// Prend le verrou `id` ; si une instance le tient déjà, lui transmet `args` (en général `std::env::args()`).
pub fn acquire(id: &str, args: &[String]) -> Acquired {
    acquire_notify(id, args, || {})
}

/// Comme [`acquire`], avec un rappel appelé à chaque message reçu (depuis un autre fil : réveiller l'interface
/// avec `egui::Context::request_repaint`, par exemple).
pub fn acquire_notify(id: &str, args: &[String], notify: impl Fn() + Send + 'static) -> Acquired {
    #[cfg(windows)]
    {
        imp::acquire(id, args, Box::new(notify))
    }
    #[cfg(not(windows))]
    {
        let _ = (id, args, notify);
        let (_tx, rx) = channel();
        Acquired::First(Primary { rx })
    }
}

/// Message envoyé par la seconde instance : ses arguments, en JSON.
fn encode(args: &[String]) -> Vec<u8> {
    serde_json::to_vec(args).unwrap_or_else(|_| b"[]".to_vec())
}

fn decode(bytes: &[u8]) -> Option<Vec<String>> {
    serde_json::from_slice(bytes).ok()
}

#[cfg(windows)]
mod imp {
    use super::{Acquired, MAX_MESSAGE, Primary, channel, decode, encode};
    use std::io::{Read, Write};
    use std::os::windows::io::FromRawHandle;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
    use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
    use windows::core::HSTRING;

    /// Le mutex `Local\…` est propre à la session Windows ; le nom du pipe y ajoute le numéro de session
    /// (les pipes, eux, sont communs à toute la machine).
    fn pipe_name(id: &str) -> String {
        let mut session = 0u32;
        unsafe {
            let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut session);
        }
        format!("\\\\.\\pipe\\{id}-s{session}")
    }

    pub struct Server {
        mutex: HANDLE,
        stop: Arc<AtomicBool>,
        pipe: String,
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // réveille le fil bloqué dans ConnectNamedPipe
            let _ = std::fs::OpenOptions::new().write(true).open(&self.pipe);
            unsafe {
                let _ = CloseHandle(self.mutex);
            }
        }
    }

    pub fn acquire(id: &str, args: &[String], notify: Box<dyn Fn() + Send>) -> Acquired {
        let mutex = unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\{id}"))) };
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let pipe = pipe_name(id);
        match mutex {
            Ok(h) if !already => {
                let (tx, rx) = channel();
                let stop = Arc::new(AtomicBool::new(false));
                let st = stop.clone();
                let name = pipe.clone();
                let _ = std::thread::Builder::new().name("rlui-single-instance".into()).spawn(move || {
                    while !st.load(Ordering::SeqCst) {
                        let Some(f) = accept(&name) else { break };
                        if st.load(Ordering::SeqCst) {
                            break;
                        }
                        let mut buf = Vec::new();
                        if f.take(MAX_MESSAGE).read_to_end(&mut buf).is_ok()
                            && let Some(args) = decode(&buf)
                        {
                            if tx.send(args).is_err() {
                                break;
                            }
                            notify();
                        }
                    }
                });
                Acquired::First(Primary { rx, _server: Server { mutex: h, stop, pipe } })
            }
            other => {
                if let Ok(h) = other {
                    unsafe {
                        let _ = CloseHandle(h);
                    }
                }
                Acquired::Other { delivered: send(&pipe, args) }
            }
        }
    }

    /// Crée une instance du pipe et attend un client ; `None` si le pipe ne peut pas être créé (nom déjà pris
    /// par un autre programme : `FILE_FLAG_FIRST_PIPE_INSTANCE` l'empêche de se faire passer pour nous).
    fn accept(name: &str) -> Option<std::fs::File> {
        let h = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(name),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                MAX_MESSAGE as u32,
                0,
                None,
            )
        };
        if h.is_invalid() {
            return None;
        }
        // le fichier prend possession du handle (refermé à sa destruction). Erreur de connexion : le client est
        // déjà connecté (ERROR_PIPE_CONNECTED) ou parti ; la lecture le dira.
        let f = unsafe { std::fs::File::from_raw_handle(h.0) };
        let _ = unsafe { ConnectNamedPipe(h, None) };
        Some(f)
    }

    /// Envoie les arguments à la première instance ; réessaie pendant 3 s (elle peut être en train de démarrer).
    fn send(pipe: &str, args: &[String]) -> bool {
        let msg = encode(args);
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(pipe) {
                return f.write_all(&msg).and_then(|_| f.flush()).is_ok();
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn message_json() {
        let a = vec!["C:\\RL-UI.exe".to_owned(), "rlui://theme/x".to_owned(), "é \"q\"".to_owned()];
        assert_eq!(decode(&encode(&a)), Some(a));
        assert_eq!(decode(b"pas du json"), None);
        assert_eq!(decode(b"[1]"), None);
    }

    #[cfg(windows)]
    #[test]
    fn seconde_instance_reveille_la_premiere() {
        let id = format!("RL-UI-v3-test-{}", std::process::id());
        let (wtx, wrx) = channel();
        let first = match acquire_notify(&id, &["a".into()], move || {
            let _ = wtx.send(());
        }) {
            Acquired::First(p) => p,
            Acquired::Other { .. } => panic!("le verrou de test devait être libre"),
        };
        let args = vec!["C:\\RL-UI.exe".to_owned(), "--hidden".to_owned(), "rlui://theme/neon".to_owned()];
        assert!(matches!(acquire(&id, &args), Acquired::Other { delivered: true }));
        assert_eq!(first.rx.recv_timeout(Duration::from_secs(3)).unwrap(), args);
        wrx.recv_timeout(Duration::from_secs(3)).expect("rappel appelé");
        // plusieurs instances à la suite
        assert!(matches!(acquire(&id, &[]), Acquired::Other { delivered: true }));
        assert_eq!(first.rx.recv_timeout(Duration::from_secs(3)).unwrap(), Vec::<String>::new());
        // verrou rendu : l'instance suivante devient la première
        drop(first);
        match acquire(&id, &[]) {
            Acquired::First(p) => drop(p),
            Acquired::Other { .. } => panic!("verrou non rendu"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn verrous_independants() {
        // la v2 (Electron) tient son propre verrou : la v3 n'en dépend pas, et deux identifiants ne se gênent pas
        assert_eq!(APP_ID, "RL-UI-v3");
        let a = acquire(&format!("RL-UI-v3-test-b-{}", std::process::id()), &[]);
        assert!(matches!(a, Acquired::First(_)));
        assert!(matches!(acquire(&format!("RL-UI-v3-test-c-{}", std::process::id()), &[]), Acquired::First(_)));
    }
}
