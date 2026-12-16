use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rr_app::msg::{UiMsg, UiTx};
use rr_app::startup::{
    install_panic_hook, now_stamp, preflight, report_startup_error, ALREADY_OPEN_MSG,
    PYTHON_OPEN_MSG,
};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rr-app-startup-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn preflight_python_refused() {
    let e = preflight(true, true).unwrap_err();
    assert_eq!(e, PYTHON_OPEN_MSG);
    assert_eq!(
        e,
        "La version Python de ROB RUN Helper (RobRunHelper.exe) est ouverte. Ferme-la avant de \
         lancer celle-ci : jamais deux overlays en même temps."
    );
    // Les deux à la fois : la version Python passe en premier.
    assert_eq!(preflight(true, false).unwrap_err(), PYTHON_OPEN_MSG);
}

#[test]
fn preflight_second_instance_refused() {
    assert_eq!(preflight(false, false).unwrap_err(), ALREADY_OPEN_MSG);
    assert_eq!(ALREADY_OPEN_MSG, "ROB RUN Helper est déjà ouvert.");
}

#[test]
fn preflight_ok() {
    assert_eq!(preflight(false, true), Ok(()));
}

#[test]
fn startup_error_writes_erreur_txt() {
    let d = tmp("ecrit");
    let calls = RefCell::new(Vec::<String>::new());
    let ok = report_startup_error(&d, "2026-12-15 10:00:00", "catalogue introuvable", &|t| {
        calls.borrow_mut().push(t.to_string())
    });
    assert!(ok);
    assert!(calls.borrow().is_empty(), "alert ne doit pas être appelé");
    let text = std::fs::read_to_string(d.join("erreur.txt")).unwrap();
    assert!(text.starts_with("2026-12-15 10:00:00  ROB RUN Helper n'a pas pu démarrer\n"));
    assert!(text.contains("catalogue introuvable"));
}

#[test]
fn startup_error_alerts_when_unwritable() {
    let d = tmp("absent").join("dossier-absent");
    let calls = RefCell::new(Vec::<String>::new());
    let ok = report_startup_error(&d, "2026-12-15 10:00:00", "catalogue introuvable", &|t| {
        calls.borrow_mut().push(t.to_string())
    });
    assert!(!ok);
    let calls = calls.borrow();
    assert_eq!(calls.len(), 1);
    let path = d.join("erreur.txt");
    assert_eq!(
        calls[0],
        format!(
            "ROB RUN Helper n'a pas pu démarrer :\ncatalogue introuvable\n\nEt le fichier {} n'a \
             pas pu être écrit : déplace le dossier RobRunHelper-rs ailleurs (Bureau, Documents) \
             puis relance.",
            path.display()
        )
    );
}

#[test]
fn now_stamp_format() {
    let s = now_stamp();
    // « AAAA-MM-JJ HH:MM:SS »
    assert_eq!(s.len(), 19, "{s}");
    let b = s.as_bytes();
    assert_eq!((b[4], b[7], b[10], b[13], b[16]), (b'-', b'-', b' ', b':', b':'), "{s}");
}

/// Le crochet de panique est global au processus : ses tests passent l'un après l'autre.
fn hook_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn panic_hook_writes_thread_name() {
    let _g = hook_lock();
    let d = tmp("panique");
    let (tx, rx) = crossbeam_channel::unbounded();
    let repaints = Arc::new(AtomicUsize::new(0));
    let r = repaints.clone();
    let ui = UiTx::new(
        tx,
        Arc::new(move || {
            r.fetch_add(1, Ordering::SeqCst);
        }),
    );
    install_panic_hook(d.clone(), Some(ui));

    let h = std::thread::Builder::new()
        .name("analyse".into())
        .spawn(|| panic!("boum dans l'analyse"))
        .unwrap();
    assert!(h.join().is_err());

    let text = std::fs::read_to_string(d.join("erreur.txt")).unwrap();
    assert!(text.contains("Erreur interne dans le fil analyse : boum dans l'analyse"), "{text}");
    // Lieu de la panique et trace.
    assert!(text.contains("startup.rs"), "{text}");

    match rx.recv_timeout(Duration::from_secs(1)).unwrap() {
        UiMsg::Log(t) => assert_eq!(
            t,
            "Erreur interne dans le fil analyse : boum dans l'analyse (détails dans erreur.txt)"
        ),
        #[allow(unreachable_patterns)]
        other => panic!("message inattendu : {other:?}"),
    }
    assert!(repaints.load(Ordering::SeqCst) >= 1, "l'interface doit être réveillée");
}

#[test]
fn panic_hook_logs_to_ui_given_later() {
    let _g = hook_lock();
    let d = tmp("panique-tard");
    install_panic_hook(d.clone(), None);
    let (tx, rx) = crossbeam_channel::unbounded();
    rr_app::startup::set_panic_ui(UiTx::new(tx, Arc::new(|| {})));
    let h = std::thread::Builder::new()
        .name("affichage".into())
        .spawn(|| panic!("boum dans l'affichage"))
        .unwrap();
    assert!(h.join().is_err());
    let logs: Vec<_> = rx.try_iter().collect();
    assert!(
        logs.iter().any(|m| matches!(m, rr_app::msg::UiMsg::Log(l)
            if l == "Erreur interne dans le fil affichage : boum dans l'affichage (détails dans erreur.txt)")),
        "{logs:?}"
    );
}
