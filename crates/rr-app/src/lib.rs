//! `rr-app` : bibliothèque testable sous Linux (démarrage, messages, fils et interface) autour d'un
//! exécutable Windows mince (`src/main.rs`).

pub mod analysis;
pub mod capture;
pub mod display;
pub mod embedded;
pub mod keys;
pub mod msg;
pub mod perf;
pub mod runtime;
pub mod selftest;
pub mod startup;
pub mod ui;
