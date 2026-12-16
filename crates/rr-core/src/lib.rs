//! Logique pure de ROB RUN Helper, sans image capturée, sans horloge et sans Windows : testée sous
//! Linux. Les fonctions qui touchent au système (fichiers, clavier) reçoivent tout en paramètre.

pub mod annotate;
pub mod consts;
pub mod driver;
pub mod follow;
pub mod keys;
pub mod machine;
pub mod model;
pub mod observe;
pub mod origins;
pub mod paths;
pub mod preview;
pub mod replay;
pub mod report;
pub mod scene;
pub mod sets;
pub mod settings;
pub mod synth;
pub mod timers;
pub mod watch;
