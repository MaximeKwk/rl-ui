//! Suivi de la fenêtre de Rocket League, sans sondage lourd : les événements Windows (premier plan,
//! réduction, déplacement) réveillent un thread dédié ; une recherche légère toutes les 2 s retrouve le jeu
//! quand il démarre. Le résultat (zone de jeu en pixels écran, premier plan, réduit) est publié dans un
//! état partagé et un rappel prévient l'interface.

use std::sync::{Arc, Mutex, OnceLock};

/// Ce que l'on sait de la fenêtre du jeu.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GameWindow {
    /// Le jeu tourne et sa fenêtre principale est trouvée
    pub found: bool,
    /// La fenêtre du jeu est au premier plan
    pub foreground: bool,
    /// La fenêtre du jeu est réduite
    pub minimized: bool,
    /// Zone de jeu (zone client) en pixels écran : x, y, largeur, hauteur
    pub rect: (i32, i32, i32, i32),
    /// Échelle de l'écran du jeu (DPI / 96)
    pub scale: f32,
    /// Identifiant de la fenêtre (HWND), 0 si aucune
    pub hwnd: isize,
}

type Notify = Box<dyn Fn() + Send + Sync>;

struct Shared {
    exe: String,
    state: Mutex<GameWindow>,
    notify: Notify,
}

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

/// Démarre le suivi (une seule fois par processus). `exe` : nom de l'exécutable du jeu (RocketLeague.exe,
/// ou une autre fenêtre pour les tests via RLUI_GAME_EXE). `notify` est appelé à chaque changement.
pub fn start(exe: &str, notify: impl Fn() + Send + Sync + 'static) -> Option<Watch> {
    let shared = Arc::new(Shared { exe: exe.to_ascii_lowercase(), state: Mutex::new(GameWindow::default()), notify: Box::new(notify) });
    if SHARED.set(shared.clone()).is_err() {
        return None;
    }
    #[cfg(windows)]
    std::thread::Builder::new().name("rlui-game-window".into()).spawn(imp::run).ok()?;
    Some(Watch { shared })
}

/// Accès en lecture à l'état suivi.
#[derive(Clone)]
pub struct Watch {
    shared: Arc<Shared>,
}

impl Watch {
    pub fn get(&self) -> GameWindow {
        *self.shared.state.lock().unwrap()
    }
}

fn publish(next: GameWindow) {
    let Some(sh) = SHARED.get() else { return };
    let changed = {
        let mut cur = sh.state.lock().unwrap();
        let changed = *cur != next;
        *cur = next;
        changed
    };
    if changed {
        (sh.notify)();
    }
}

#[cfg(windows)]
mod imp {
    use super::{GameWindow, SHARED, publish};
    use std::cell::Cell;
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, EVENT_OBJECT_DESTROY, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EnumWindows, GW_OWNER, GWL_EXSTYLE,
        GetClientRect, GetForegroundWindow, GetMessageW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MSG, OBJID_WINDOW, SetTimer, TranslateMessage,
        WINEVENT_OUTOFCONTEXT, WM_TIMER, WS_EX_TOOLWINDOW,
    };
    use windows::core::PWSTR;

    thread_local! {
        static GAME: Cell<isize> = const { Cell::new(0) };
        static GAME_PID: Cell<u32> = const { Cell::new(0) };
        static LOC_HOOK: Cell<isize> = const { Cell::new(0) };
    }

    pub fn run() {
        unsafe {
            // Premier plan et réduction : pour toutes les fenêtres (événements rares)
            let _fg = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT);
            let _min = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT);
            // Recherche du jeu toutes les 2 s tant qu'il n'est pas trouvé (et vérification qu'il existe toujours)
            SetTimer(None, 0, 2000, None);
            refresh();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_TIMER {
                    refresh();
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    unsafe extern "system" fn on_event(_h: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, _child: i32, _thread: u32, _time: u32) {
        // Déplacements : seulement ceux de la fenêtre du jeu elle-même (pas du curseur ni des contrôles)
        if event == EVENT_OBJECT_LOCATIONCHANGE && (id_object != OBJID_WINDOW.0 || hwnd.0 as isize != GAME.get()) {
            return;
        }
        if event == EVENT_OBJECT_DESTROY && hwnd.0 as isize != GAME.get() {
            return;
        }
        refresh();
    }

    /// Nom de l'exécutable (en minuscules) du processus `pid`.
    fn exe_name(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(h);
            if !ok {
                return None;
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            Some(path.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase())
        }
    }

    /// Fenêtre principale visible du jeu : la plus grande fenêtre de premier niveau sans propriétaire.
    fn find_game() -> Option<(HWND, u32)> {
        let exe = SHARED.get()?.exe.clone();
        struct Search {
            exe: String,
            best: Option<(HWND, u32, i64)>,
        }
        unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> windows::core::BOOL {
            let s = unsafe { &mut *(lp.0 as *mut Search) };
            unsafe {
                if !IsWindowVisible(hwnd).as_bool() || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                    return true.into();
                }
                // fenêtres « outil » (hors barre des tâches) : jamais la fenêtre principale du jeu ; c'est le cas de
                // l'overlay lui-même, quand la cible est notre propre exécutable (exemple ingame_demo)
                if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize != 0 {
                    return true.into();
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid == 0 || exe_name(pid).as_deref() != Some(s.exe.as_str()) {
                    return true.into();
                }
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let area = i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
                if s.best.is_none_or(|(_, _, a)| area > a) {
                    s.best = Some((hwnd, pid, area));
                }
            }
            true.into()
        }
        let mut s = Search { exe, best: None };
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut Search as isize));
        }
        s.best.map(|(h, p, _)| (h, p))
    }

    /// Recalcule l'état de la fenêtre du jeu et le publie s'il a changé.
    fn refresh() {
        unsafe {
            let mut hwnd = HWND(GAME.get() as *mut _);
            if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
                match find_game() {
                    Some((h, pid)) => {
                        hwnd = h;
                        GAME.set(h.0 as isize);
                        if GAME_PID.get() != pid {
                            GAME_PID.set(pid);
                            // Déplacements et fermeture : seulement les fenêtres du processus du jeu
                            let old = LOC_HOOK.get();
                            if old != 0 {
                                let _ = UnhookWinEvent(HWINEVENTHOOK(old as *mut _));
                            }
                            let hk = SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT);
                            LOC_HOOK.set(hk.0 as isize);
                        }
                    }
                    None => {
                        GAME.set(0);
                        publish(GameWindow::default());
                        return;
                    }
                }
            }
            let mut r = RECT::default();
            let _ = GetClientRect(hwnd, &mut r);
            let mut p = POINT { x: 0, y: 0 };
            let _ = ClientToScreen(hwnd, &mut p);
            let dpi = GetDpiForWindow(hwnd);
            publish(GameWindow {
                found: true,
                foreground: GetForegroundWindow() == hwnd,
                minimized: IsIconic(hwnd).as_bool(),
                rect: (p.x, p.y, r.right - r.left, r.bottom - r.top),
                scale: if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 },
                hwnd: hwnd.0 as isize,
            });
        }
    }
}
