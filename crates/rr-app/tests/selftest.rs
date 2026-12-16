//! `--selftest` : tout ce que l'appli charge, sans rien afficher.

mod fakes;

use fakes::{data_dir, tmp};
use rr_app::selftest::selftest;
use rr_core::paths::Dirs;

fn field<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    s.split(' ')
        .find_map(|w| w.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
}

#[test]
fn selftest_ok_on_linux() {
    let dirs = Dirs {
        app: tmp("selftest-ok"),
        data: data_dir(),
    };
    let s = selftest(&dirs, &|| Ok(true));
    assert!(s.starts_with("ok "), "{s}");
    assert_eq!(field(&s, "items"), Some("481"), "{s}");
    assert_eq!(field(&s, "sets"), Some("34"), "{s}");
    assert_eq!(field(&s, "icônes"), Some("481"), "{s}");
    assert!(field(&s, "origines").unwrap().parse::<u32>().unwrap() > 0, "{s}");
    assert!(field(&s, "cadres").unwrap().parse::<u32>().unwrap() > 0, "{s}");
    assert_eq!(field(&s, "exclusion"), Some("ok"), "{s}");
    assert!(s.contains(&format!("données={}", data_dir().display())), "{s}");
    // rien n'est écrit dans le dossier de l'appli
    assert_eq!(std::fs::read_dir(&dirs.app).unwrap().count(), 0);
}

#[test]
fn selftest_reports_missing_data() {
    let dirs = Dirs {
        app: tmp("selftest-vide"),
        data: tmp("selftest-donnees-vides"),
    };
    let s = selftest(&dirs, &|| Ok(true));
    assert!(!s.starts_with("ok"), "{s}");
    assert!(s.contains("items.json"), "{s}");
}

#[test]
fn selftest_exclusion_refused_is_failure() {
    let dirs = Dirs {
        app: tmp("selftest-exclusion"),
        data: data_dir(),
    };
    let s = selftest(&dirs, &|| Ok(false));
    assert!(!s.starts_with("ok"), "{s}");
    assert!(s.contains("exclusion"), "{s}");
    let s = selftest(&dirs, &|| Err("CreateWindowExW : refus".into()));
    assert!(!s.starts_with("ok"), "{s}");
    assert!(s.contains("CreateWindowExW : refus"), "{s}");
}
