//! Petits appels système : DPI, taille d'écran, numéro de build, touches, bip, message d'erreur,
//! temps CPU. Hors Windows : sans effet.

/// Rend le processus « Per-Monitor V2 » : toutes les coordonnées deviennent physiques.
/// Erreur ignorée (réglage déjà fait par un manifeste ou un appel précédent).
#[cfg(windows)]
pub fn make_dpi_aware() {
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    // SAFETY : appel sans pointeur, sans effet si le contexte est déjà fixé.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

#[cfg(not(windows))]
pub fn make_dpi_aware() {}

/// Taille de l'écran principal (physique si le processus est « DPI aware »).
#[cfg(windows)]
pub fn screen_size() -> (i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    // SAFETY : lecture de métriques système, sans pointeur.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

#[cfg(not(windows))]
pub fn screen_size() -> (i32, i32) {
    (0, 0)
}

/// Numéro de build de Windows (ex. 19045, 22631), lu par `RtlGetVersion`, qui ne ment pas selon
/// le manifeste comme `GetVersionEx`. 0 si l'appel échoue.
#[cfg(windows)]
pub fn windows_build() -> u32 {
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    let mut v = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY : `v` est une structure valide, de taille annoncée.
    let st = unsafe { RtlGetVersion(&mut v) };
    if st.is_ok() {
        v.dwBuildNumber
    } else {
        0
    }
}

#[cfg(not(windows))]
pub fn windows_build() -> u32 {
    0
}

/// Touche `vk` (code virtuel) enfoncée en ce moment ? `GetAsyncKeyState` : lecture seule, sans
/// hook. Faux hors Windows.
#[cfg(windows)]
pub fn read_key(vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY : lecture d'état, sans pointeur.
    let state = unsafe { GetAsyncKeyState(i32::from(vk)) };
    state as u16 & 0x8000 != 0
}

#[cfg(not(windows))]
pub fn read_key(_vk: u16) -> bool {
    false
}

/// Bip système (`MessageBeep(MB_OK)`), comme `winsound.MessageBeep` du Python. Non bloquant.
#[cfg(windows)]
pub fn beep() {
    use windows::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows::Win32::UI::WindowsAndMessaging::MB_OK;
    // SAFETY : appel sans pointeur ; un échec (pas de son) est sans conséquence.
    let _ = unsafe { MessageBeep(MB_OK) };
}

#[cfg(not(windows))]
pub fn beep() {}

/// Boîte de message d'erreur bloquante, titre « ROB RUN Helper ». Hors Windows : sur stderr.
#[cfg(windows)]
pub fn alert(text: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    // SAFETY : chaînes valides le temps de l'appel ; pas de fenêtre propriétaire.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from("ROB RUN Helper"),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
pub fn alert(text: &str) {
    eprintln!("ROB RUN Helper : {text}");
}

/// Temps CPU consommé par le processus depuis son lancement (noyau + utilisateur), en secondes.
/// 0 si l'appel échoue, et hors Windows.
#[cfg(windows)]
pub fn process_cpu_seconds() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) = Default::default();
    // SAFETY : pseudo-poignée du processus courant ; quatre structures locales.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    if ok.is_ok() {
        (ticks(k) + ticks(u)) as f64 / 1e7 // unités de 100 ns
    } else {
        0.0
    }
}

#[cfg(not(windows))]
pub fn process_cpu_seconds() -> f64 {
    0.0
}

/// Temps CPU consommé par le fil courant depuis son lancement (noyau + utilisateur), en secondes.
/// 0 si l'appel échoue, et hors Windows.
#[cfg(windows)]
pub fn thread_cpu_seconds() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let (mut c, mut e, mut k, mut u) = Default::default();
    // SAFETY : pseudo-poignée du fil courant ; quatre structures locales.
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    if ok.is_ok() {
        (ticks(k) + ticks(u)) as f64 / 1e7 // unités de 100 ns
    } else {
        0.0
    }
}

#[cfg(not(windows))]
pub fn thread_cpu_seconds() -> f64 {
    0.0
}

/// Processus en priorité « inférieure à la normale » : le jeu passe toujours avant. Faux si refusé.
#[cfg(windows)]
pub fn lower_priority() -> bool {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS,
    };
    // SAFETY : pseudo-poignée du processus courant.
    unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) }.is_ok()
}

#[cfg(not(windows))]
pub fn lower_priority() -> bool {
    false
}

/// Identifiant du fil courant (0 hors Windows).
#[cfg(windows)]
pub fn current_thread_id() -> u32 {
    // SAFETY : aucun argument.
    unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }
}

#[cfg(not(windows))]
pub fn current_thread_id() -> u32 {
    0
}

/// Temps CPU (s) consommé par le fil `tid` de notre processus ; 0 si illisible, et hors Windows.
#[cfg(windows)]
pub fn thread_cpu_seconds_of(tid: u32) -> f64 {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY : poignée ouverte en lecture seule et refermée ; quatre structures locales.
    unsafe {
        let Ok(h) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, tid) else {
            return 0.0;
        };
        let (mut c, mut e, mut k, mut u) = Default::default();
        let ok = GetThreadTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok();
        let _ = CloseHandle(h);
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        if ok {
            (ticks(k) + ticks(u)) as f64 / 1e7
        } else {
            0.0
        }
    }
}

#[cfg(not(windows))]
pub fn thread_cpu_seconds_of(_tid: u32) -> f64 {
    0.0
}
