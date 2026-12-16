//! Démarrage : contrôles préalables (version Python ouverte, deuxième lancement), `erreur.txt`
//! quand le démarrage échoue, et crochet de panique qui y consigne toute panique d'un fil.

use std::backtrace::Backtrace;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rr_core::paths::write_crash;

use crate::msg::UiTx;

/// Refus : l'appli Python tourne déjà.
pub const PYTHON_OPEN_MSG: &str = "La version Python de ROB RUN Helper (RobRunHelper.exe) est \
     ouverte. Ferme-la avant de lancer celle-ci : jamais deux overlays en même temps.";

/// Refus : une autre instance de la version Rust tient le mutex.
pub const ALREADY_OPEN_MSG: &str = "ROB RUN Helper est déjà ouvert.";

/// Peut-on démarrer ? La version Python ouverte passe avant le deuxième lancement.
pub fn preflight(python_running: bool, instance_free: bool) -> Result<(), String> {
    if python_running {
        Err(PYTHON_OPEN_MSG.to_string())
    } else if !instance_free {
        Err(ALREADY_OPEN_MSG.to_string())
    } else {
        Ok(())
    }
}

/// Heure locale au format de `erreur.txt` : « AAAA-MM-JJ HH:MM:SS ».
pub fn now_stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Consigne l'échec du démarrage dans `app_dir/erreur.txt`. Si le fichier ne peut pas être écrit
/// (dossier en lecture seule…), le dit par `alert`. Vrai si c'est écrit.
pub fn report_startup_error(app_dir: &Path, stamp: &str, err: &str, alert: &dyn Fn(&str)) -> bool {
    let path = app_dir.join("erreur.txt");
    if write_crash(&path, stamp, err) {
        return true;
    }
    alert(&format!(
        "ROB RUN Helper n'a pas pu démarrer :\n{err}\n\nEt le fichier {} n'a pas pu être écrit : \
         déplace le dossier RobRunHelper-rs ailleurs (Bureau, Documents) puis relance.",
        path.display()
    ));
    false
}

/// Message d'une panique (`panic!("…")` ou `panic!("{x}")`).
pub(crate) fn payload_text(p: &(dyn std::any::Any + Send)) -> &str {
    if let Some(s) = p.downcast_ref::<&str>() {
        s
    } else if let Some(s) = p.downcast_ref::<String>() {
        s
    } else {
        "panique"
    }
}

/// Journal de l'interface pour les paniques, donné une fois l'interface créée (le crochet est posé
/// avant, sans).
static PANIC_UI: OnceLock<UiTx> = OnceLock::new();

/// Donne au crochet de panique (posé sans interface) le journal de l'interface ; une seule fois.
pub fn set_panic_ui(ui: UiTx) {
    let _ = PANIC_UI.set(ui);
}

/// Toute panique d'un fil ajoute à `app_dir/erreur.txt` le nom du fil, le message, le lieu et la
/// trace, et une ligne au journal (`ui`, sinon celui de [`set_panic_ui`] s'il a été donné). Le crochet précédent est appelé ensuite. Ne panique
/// jamais lui-même : une écriture impossible est ignorée.
pub fn install_panic_hook(app_dir: PathBuf, ui: Option<UiTx>) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("sans nom");
        let msg = payload_text(info.payload());
        let place = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_default();
        let head = format!("Erreur interne dans le fil {name} : {msg}");
        let text = format!(
            "{}  {head}\n{place}\n{}\n",
            now_stamp(),
            Backtrace::force_capture()
        );
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(app_dir.join("erreur.txt"))
            .and_then(|mut f| f.write_all(text.as_bytes()));
        if let Some(ui) = ui.as_ref().or_else(|| PANIC_UI.get()) {
            ui.log(format!("{head} (détails dans erreur.txt)"));
        }
        previous(info);
    }));
}
