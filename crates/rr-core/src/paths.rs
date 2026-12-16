//! Chemins de l'application et des données, et `erreur.txt` en cas de plantage au démarrage
//! (portage de `config.app_dir`, `config.data_dir` et `crash.write_crash`).

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Dossiers de l'appli.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// Dossier modifiable : celui de l'exe. On y écrit `settings.json`, `captures/` et `erreur.txt`.
    pub app: PathBuf,
    /// Données du jeu (items, collections, icônes…).
    pub data: PathBuf,
}

/// `app` = dossier de l'exe ; `data` = `RR_DATA_DIR` s'il est fourni et non vide, sinon `<app>/data`.
pub fn resolve_dirs(exe: &Path, env_data: Option<&OsStr>) -> Dirs {
    let app = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let data = match env_data {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => app.join("data"),
    };
    Dirs { app, data }
}

/// Emplacement des fichiers de l'exe unique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    /// Dossier de l'exe.
    pub exe_dir: PathBuf,
    pub dirs: Dirs,
    /// Vrai si les données embarquées doivent être déballées dans `dirs.data`.
    pub unpack: bool,
}

/// Où vivent les fichiers de l'exe unique :
/// - `settings.json` à côté de l'exe (installation portable existante) : tout reste à côté de l'exe ;
/// - sinon `%LOCALAPPDATA%\RobRunHelper` (ou le dossier de l'exe à défaut) ;
/// - données dans `<app>/data-<hash>` (déballées), sauf `RR_DATA_DIR` fourni et non vide.
pub fn locate(exe: &Path, env_data: Option<&OsStr>, local_appdata: Option<&Path>, hash: &str) -> Located {
    let exe_dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let app = match local_appdata {
        Some(l) if !exe_dir.join("settings.json").is_file() => l.join("RobRunHelper"),
        _ => exe_dir.clone(),
    };
    let (data, unpack) = match env_data {
        Some(v) if !v.is_empty() => (PathBuf::from(v), false),
        _ => (app.join(format!("data-{hash}")), true),
    };
    Located { exe_dir, dirs: Dirs { app, data }, unpack }
}

/// Ajoute l'erreur datée à `path` : `"{stamp}  ROB RUN Helper n'a pas pu démarrer\n{text}\n"`.
/// Vrai si c'est écrit ; ne panique jamais.
pub fn write_crash(path: &Path, stamp: &str, text: &str) -> bool {
    let line = format!("{stamp}  ROB RUN Helper n'a pas pu démarrer\n{text}\n");
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .is_ok()
}
