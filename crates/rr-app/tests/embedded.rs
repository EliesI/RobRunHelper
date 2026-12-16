//! Données du jeu embarquées dans l'exe et déballées au premier lancement.

mod fakes;

use std::path::Path;

use fakes::{data_dir, tmp};
use rr_app::embedded::{unpack, HASH};

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = walk(dir).iter().map(|p| p.strip_prefix(dir).unwrap().display().to_string()).collect();
    v.sort();
    v
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[test]
fn unpacked_data_matches_source() {
    let app = tmp("emb-copie");
    let data = app.join(format!("data-{HASH}"));
    assert!(unpack(&data).unwrap(), "premier déballage");
    for f in ["items.json", "collections.json", "grow-room.json", "origins.json"] {
        assert_eq!(std::fs::read(data.join(f)).unwrap(), std::fs::read(data_dir().join(f)).unwrap(), "{f}");
    }
    let icons = std::fs::read_dir(data.join("icons")).unwrap().count();
    assert_eq!(icons, 481);
    // le catalogue se charge depuis les données déballées
    rr_vision::Catalog::load(&data).expect("catalogue");
}

#[test]
fn second_unpack_does_nothing() {
    let app = tmp("emb-deux");
    let data = app.join(format!("data-{HASH}"));
    assert!(unpack(&data).unwrap());
    let before = files(&data);
    assert!(!unpack(&data).unwrap(), "déjà déballé");
    assert_eq!(files(&data), before);
}

#[test]
fn interrupted_unpack_is_redone() {
    let app = tmp("emb-coupe");
    let data = app.join(format!("data-{HASH}"));
    std::fs::create_dir_all(data.join("icons")).unwrap();
    std::fs::write(data.join("items.json"), "{").unwrap();
    assert!(unpack(&data).unwrap(), "dossier incomplet refait");
    assert_eq!(std::fs::read(data.join("items.json")).unwrap(), std::fs::read(data_dir().join("items.json")).unwrap());
}

#[test]
fn old_data_versions_removed_user_files_kept() {
    let app = tmp("emb-vieux");
    std::fs::create_dir_all(app.join("data-ancienne").join("icons")).unwrap();
    std::fs::create_dir_all(app.join("captures")).unwrap();
    std::fs::create_dir_all(app.join("data")).unwrap();
    std::fs::write(app.join("settings.json"), "{}").unwrap();
    unpack(&app.join(format!("data-{HASH}"))).unwrap();
    assert!(!app.join("data-ancienne").exists());
    assert!(app.join("captures").is_dir());
    assert!(app.join("data").is_dir(), "ancien dossier data de l'utilisateur laissé tel quel");
    assert!(app.join("settings.json").is_file());
}
