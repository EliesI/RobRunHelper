use std::ffi::OsStr;
use std::path::Path;

use rr_core::paths::{resolve_dirs, write_crash};

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rr-core-paths-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn dirs_exe_folder() {
    let d = resolve_dirs(Path::new("/x/RobRunHelper-rs/RobRunHelper-rs.exe"), None);
    assert_eq!(d.app, Path::new("/x/RobRunHelper-rs"));
    assert_eq!(d.data, Path::new("/x/RobRunHelper-rs/data"));
}

#[test]
fn dirs_env_overrides() {
    let d = resolve_dirs(Path::new("/x/RobRunHelper-rs/RobRunHelper-rs.exe"), Some(OsStr::new("/ailleurs")));
    assert_eq!(d.app, Path::new("/x/RobRunHelper-rs"));
    assert_eq!(d.data, Path::new("/ailleurs"));
}

#[test]
fn dirs_empty_env_ignored() {
    let d = resolve_dirs(Path::new("/x/RobRunHelper-rs/RobRunHelper-rs.exe"), Some(OsStr::new("")));
    assert_eq!(d.data, Path::new("/x/RobRunHelper-rs/data"));
}

#[test]
fn write_crash_appends_dated() {
    let p = tmp("append").join("erreur.txt");
    assert!(write_crash(&p, "2026-12-15 10:00:00", "catalogue introuvable"));
    assert!(write_crash(&p, "2026-12-15 10:00:01", "catalogue introuvable"));
    let text = std::fs::read_to_string(&p).unwrap();
    assert_eq!(text.matches("catalogue introuvable").count(), 2);
    let first = text.lines().next().unwrap();
    assert!(first.starts_with("2026-12-15 10:00:00"));
    assert_eq!(first, "2026-12-15 10:00:00  ROB RUN Helper n'a pas pu démarrer");
}

#[test]
fn write_crash_reports_failure() {
    let p = tmp("absent").join("absent").join("x").join("erreur.txt");
    assert!(!write_crash(&p, "2026-12-15 10:00:00", "x"));
}

// --- exe unique : données embarquées, fichiers de l'utilisateur dans %LOCALAPPDATA% ---------------

use rr_core::paths::locate;

#[test]
fn fresh_install_goes_to_local_appdata() {
    let exe_dir = tmp("loc-neuf");
    let local = tmp("loc-neuf-local");
    let l = locate(&exe_dir.join("RobRunHelper-rs.exe"), None, Some(&local), "abc123");
    assert_eq!(l.exe_dir, exe_dir);
    assert_eq!(l.dirs.app, local.join("RobRunHelper"));
    assert_eq!(l.dirs.data, local.join("RobRunHelper").join("data-abc123"));
    assert!(l.unpack);
}

#[test]
fn settings_beside_exe_keep_portable_install() {
    let exe_dir = tmp("loc-portable");
    std::fs::write(exe_dir.join("settings.json"), "{}").unwrap();
    let local = tmp("loc-portable-local");
    let l = locate(&exe_dir.join("RobRunHelper-rs.exe"), None, Some(&local), "abc123");
    assert_eq!(l.dirs.app, exe_dir);
    assert_eq!(l.dirs.data, exe_dir.join("data-abc123"));
    assert!(l.unpack);
}

#[test]
fn no_local_appdata_falls_back_to_exe_folder() {
    let exe_dir = tmp("loc-sans-local");
    let l = locate(&exe_dir.join("RobRunHelper-rs.exe"), None, None, "t");
    assert_eq!(l.dirs.app, exe_dir);
}

#[test]
fn data_env_wins_without_unpacking() {
    let exe_dir = tmp("loc-env");
    let local = tmp("loc-env-local");
    let l = locate(&exe_dir.join("RobRunHelper-rs.exe"), Some(OsStr::new("/ailleurs")), Some(&local), "t");
    assert_eq!(l.dirs.data, Path::new("/ailleurs"));
    assert!(!l.unpack);
    let l = locate(&exe_dir.join("RobRunHelper-rs.exe"), Some(OsStr::new("")), Some(&local), "t");
    assert!(l.unpack, "variable vide ignorée");
}
