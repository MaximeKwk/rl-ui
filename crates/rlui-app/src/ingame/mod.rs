//! Overlay en surcouche du jeu : une fenêtre transparente, toujours au-dessus, qui laisse passer les clics
//! et ne prend jamais le focus, calée exactement sur la zone de jeu de Rocket League.

pub mod watch;

/// Titre (unique) de la fenêtre de l'overlay : sert à la retrouver pour la placer au pixel près.
pub const OVERLAY_TITLE: &str = "RL-UI - overlay en jeu";

/// Place la fenêtre de l'overlay sur la zone de jeu (pixels écran) et lui donne les styles Windows qui
/// garantissent qu'elle ne vole pas le focus et laisse passer les clics. `visible` la montre ou la cache
/// sans la détruire (passage rapide du jeu au bureau).
#[cfg(windows)]
pub fn place_overlay(rect: (i32, i32, i32, i32), visible: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_SHOWWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };
    let Some(hwnd) = own_window(OVERLAY_TITLE) else { return false };
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0) as isize;
        if want != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
        }
        let (x, y, w, h) = rect;
        let flags = SWP_NOACTIVATE | if visible { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE };
        SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w.max(1), h.max(1), flags).is_ok()
    }
}

#[cfg(not(windows))]
pub fn place_overlay(_rect: (i32, i32, i32, i32), _visible: bool) -> bool {
    false
}

/// Fenêtre de premier niveau de ce processus portant ce titre.
#[cfg(windows)]
fn own_window(title: &str) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId};
    struct Search {
        pid: u32,
        title: Vec<u16>,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> windows::core::BOOL {
        let s = unsafe { &mut *(lp.0 as *mut Search) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != s.pid {
            return true.into();
        }
        let mut buf = [0u16; 128];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
        if buf[..n] == s.title[..] {
            s.found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    let mut s = Search { pid: unsafe { GetCurrentProcessId() }, title: title.encode_utf16().collect(), found: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut Search as isize));
    }
    s.found
}
