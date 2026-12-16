//! `rr-win` : tout ce qui touche à Windows. Chaque module garde ses décisions dans des fonctions
//! pures, testées sous Linux, et n'enveloppe les appels Win32 que sous `#[cfg(windows)]`.
//! Coordonnées en pixels physiques partout (processus « Per-Monitor V2 »).

pub mod capture;
#[cfg(windows)]
pub mod capture_win;
pub mod focus;
#[cfg(windows)]
pub mod overlay_win;
pub mod paint;
pub mod single;
pub mod surface;
pub mod sys;
