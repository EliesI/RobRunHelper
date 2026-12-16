//! Le jeu est-il au premier plan ? Lecture seule (`GetForegroundWindow`), sans hook ni injection,
//! sans ouvrir aucun processus (portage de `focus.py`).
//!
//! L'overlay, fenêtre toujours devant, ne doit exister que par-dessus le jeu : visible sur le bureau
//! ou une autre appli, il gêne l'Alt+Tab et Windows le prend pour une appli plein écran. Le jeu
//! tourne en fenêtré sans bordure : sa fenêtre couvre tout l'écran. Une fenêtre agrandie s'arrête à
//! la barre des tâches, donc ne compte pas.

/// Classes du bureau et de la barre des tâches : jamais le jeu, même si elles couvrent l'écran.
pub const SHELL_CLASSES: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

/// Fenêtre au premier plan. Rectangles (gauche, haut, droite, bas) en pixels physiques.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FgInfo {
    pub pid: u32,
    pub class: String,
    /// Titre, pour les journaux seulement : aucune décision n'en dépend.
    pub title: String,
    pub rect: [i32; 4],
    /// Écran le plus proche de la fenêtre (`rcMonitor`).
    pub monitor: [i32; 4],
}

/// La fenêtre `win` couvre-t-elle tout l'écran `mon` ?
pub fn covers(win: [i32; 4], mon: [i32; 4]) -> bool {
    win[0] <= mon[0] && win[1] <= mon[1] && win[2] >= mon[2] && win[3] >= mon[3]
}

/// Vrai si `fg` est une fenêtre plein écran d'un autre processus que le nôtre, hors bureau et
/// barre des tâches.
pub fn is_game(fg: Option<&FgInfo>, own_pid: u32) -> bool {
    match fg {
        None => false,
        Some(f) if f.pid == own_pid => false,
        Some(f) if SHELL_CLASSES.contains(&f.class.as_str()) => false,
        Some(f) => covers(f.rect, f.monitor),
    }
}

/// Fenêtre au premier plan, `None` s'il n'y en a pas ou si sa lecture échoue.
#[cfg(windows)]
pub fn foreground() -> Option<FgInfo> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
    };

    // SAFETY : appels en lecture sur une fenêtre quelconque ; tampons et structures locaux, de
    // taille annoncée. Une fenêtre détruite entre deux appels fait seulement échouer la lecture.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut buf = [0u16; 256];
        let n = GetClassNameW(hwnd, &mut buf).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..n]);
        let title = window_title(hwnd);
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        let m = mi.rcMonitor;
        Some(FgInfo {
            pid,
            class,
            title,
            rect: [r.left, r.top, r.right, r.bottom],
            monitor: [m.left, m.top, m.right, m.bottom],
        })
    }
}

/// Titre de la fenêtre `hwnd`, sans lui envoyer de message : `GetWindowTextW` sur une fenêtre de
/// notre processus envoie `WM_GETTEXT` et attend son fil (bloqué à la fermeture de l'appli, quand
/// le fil de l'interface arrête les autres fils).
#[cfg(windows)]
fn window_title(hwnd: windows::Win32::Foundation::HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::InternalGetWindowText;
    let mut buf = [0u16; 256];
    // SAFETY : lecture dans un tampon local de taille annoncée.
    let n = unsafe { InternalGetWindowText(hwnd, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Le jeu (plein écran d'un autre processus) est-il au premier plan ?
#[cfg(windows)]
pub fn game_in_front() -> bool {
    is_game(foreground().as_ref(), std::process::id())
}

/// Une fenêtre de notre processus (réglages, aperçu) est-elle au premier plan ?
#[cfg(windows)]
pub fn own_window_in_front() -> bool {
    foreground().is_some_and(|f| f.pid == std::process::id())
}

/// Hors Windows : toujours vrai (comme `focus.py`), pour les essais de l'appli.
#[cfg(not(windows))]
pub fn game_in_front() -> bool {
    true
}

#[cfg(not(windows))]
pub fn own_window_in_front() -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP};

    /// Fenêtre de notre processus dont le fil ne traite plus ses messages (fil de l'interface
    /// dans `on_exit` à la fermeture) : lire son titre ne doit pas attendre ce fil.
    #[test]
    fn title_of_busy_own_window_does_not_block() {
        let (tx, rx) = std::sync::mpsc::channel();
        let owner = std::thread::spawn(move || {
            // SAFETY : fenêtre invisible de la classe système STATIC, détruite par ce fil.
            let hwnd = unsafe {
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("essai"), WS_POPUP, 0, 0, 10, 10, None, None, None, None)
            }
            .expect("fenêtre");
            tx.send(hwnd.0 as isize).unwrap();
            // occupé, sans traiter de message
            std::thread::sleep(Duration::from_secs(2));
            // SAFETY : fenêtre créée par ce fil.
            unsafe { DestroyWindow(hwnd) }.ok();
        });
        let hwnd = HWND(rx.recv().unwrap() as *mut _);
        let t0 = Instant::now();
        let title = window_title(hwnd);
        let ms = t0.elapsed().as_millis();
        owner.join().unwrap();
        assert!(ms < 500, "titre lu en {ms} ms");
        assert_eq!(title, "essai");
    }
}
