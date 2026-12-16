//! Instance unique : jamais deux overlays ni deux lectures de F9. La version Rust prend un mutex
//! nommé et refuse de démarrer si l'appli Python (`RobRunHelper.exe`) tourne déjà. Les processus
//! sont énumérés par leurs seuls noms : aucun n'est ouvert.

/// Nom du mutex de la version Rust (session courante).
pub const MUTEX_NAME: &str = r"Local\RobRunHelper-rs";

/// Nom d'exe de l'appli Python.
pub const PYTHON_EXE: &str = "RobRunHelper.exe";

/// `name` (nom de fichier d'un exe, sans chemin) est-il l'appli Python ? Casse ignorée.
pub fn is_python_exe(name: &str) -> bool {
    name.eq_ignore_ascii_case(PYTHON_EXE)
}

/// Une instance tient déjà le mutex (ou il n'a pas pu être créé : on préfère ne pas démarrer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlreadyRunning;

impl std::fmt::Display for AlreadyRunning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ROB RUN Helper est déjà lancé")
    }
}

impl std::error::Error for AlreadyRunning {}

/// Mutex nommé tenu tant que la valeur vit ; libéré au `Drop`.
#[cfg(windows)]
#[derive(Debug)]
pub struct SingleInstance {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl SingleInstance {
    /// Prend le mutex `name` (en pratique [`MUTEX_NAME`]). `AlreadyRunning` s'il existe déjà, y
    /// compris dans ce processus, ou si sa création échoue.
    pub fn acquire(name: &str) -> Result<SingleInstance, AlreadyRunning> {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows::Win32::System::Threading::CreateMutexW;

        // SAFETY : nom valide le temps de l'appel ; la poignée est fermée ici ou au `Drop`.
        unsafe {
            let handle =
                CreateMutexW(None, false, &HSTRING::from(name)).map_err(|_| AlreadyRunning)?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return Err(AlreadyRunning);
            }
            Ok(SingleInstance { handle })
        }
    }
}

#[cfg(windows)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY : poignée obtenue par `CreateMutexW`, fermée une seule fois.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.handle) };
    }
}

/// Processus en cours : (pid, nom d'exe), par un instantané Toolhelp (noms seulement, aucun
/// processus ouvert). Vide si l'instantané échoue.
#[cfg(windows)]
pub fn process_names() -> Vec<(u32, String)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut out = Vec::new();
    // SAFETY : instantané fermé avant de sortir ; `e` est une structure locale de taille annoncée.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let n = e
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(e.szExeFile.len());
            out.push((e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// L'appli Python tourne-t-elle ?
#[cfg(windows)]
pub fn python_running() -> bool {
    process_names().iter().any(|(_, n)| is_python_exe(n))
}
