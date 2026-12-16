//! Ce qui circule entre les fils : image capturée ([`Shot`]), instantané de défilement
//! ([`ScrollSnap`]) et modèle d'affichage numéroté ([`DisplayModel`]). Tout est en pixels de l'écran.
//!
//! Un seul écrivain (le fil d'analyse) publie des modèles de génération strictement croissante ; le
//! fil de capture les reçoit, suit le défilement et décale les cadres (`follow::Follower`). Chaque
//! instantané est relatif au dernier modèle reçu (`model_gen`) : pas d'époque par piste.

use std::sync::Arc;

use rr_vision::{Bgr, Gray};

use crate::annotate::Shown;

/// Fenêtre visible d'une grille à l'écran (portage de `window_of`) : fixe pendant le défilement,
/// seul son contenu glisse. Bornes `l..r`, `t..b` en px de l'écran, `cell` taille d'une case.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pane {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
    pub cell: f32,
}

/// Défilement de chaque fenêtre (px de l'écran, négatif : le contenu monte) depuis l'image analysée
/// du modèle `model_gen`, `None` si inconnu (piste perdue ou absente).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScrollSnap {
    pub model_gen: u64,
    pub moves: Vec<(Pane, Option<f32>)>,
}

impl ScrollSnap {
    /// Défilement mesuré pour la fenêtre `p`, s'il est connu.
    pub fn move_of(&self, p: &Pane) -> Option<f32> {
        self.moves
            .iter()
            .find(|(q, _)| q == p)
            .and_then(|(_, d)| *d)
    }
}

/// Ce que l'overlay doit montrer, publié d'un bloc par le fil d'analyse.
#[derive(Debug, Clone)]
pub struct DisplayModel {
    /// Génération, strictement croissante d'une publication à l'autre ; un message d'une génération
    /// plus ancienne que la dernière reçue est jeté.
    pub gen: u64,
    /// Cadres, panneau et objets à jeter, à la position de l'image analysée.
    pub shown: Arc<Shown>,
    /// Fenêtres des grilles affichées, dans l'ordre des grilles.
    pub panes: Vec<Pane>,
    /// Instantané de défilement de l'image analysée (relatif au modèle `at.model_gen`).
    pub at: ScrollSnap,
    /// Image analysée en gris (écran entier), d'où repartent les pistes nouvelles ou perdues.
    pub base: Option<Arc<Gray>>,
}

impl DisplayModel {
    /// Rien à afficher, plus aucune fenêtre suivie.
    pub fn empty(gen: u64) -> DisplayModel {
        DisplayModel {
            gen,
            shown: Arc::new(Shown::empty()),
            panes: Vec::new(),
            at: ScrollSnap::default(),
            base: None,
        }
    }
}

/// Image entière de l'écran capturée par le fil de capture.
#[derive(Debug, Clone)]
pub struct Shot {
    /// Numéro de capture, croissant.
    pub id: u64,
    /// Heure de capture (s, horloge monotone).
    pub t: f64,
    pub img: Arc<Bgr>,
    /// La même image en gris.
    pub gray: Arc<Gray>,
    /// Instantané de défilement de cette image (`Follower::snapshot` juste après l'avoir observée).
    pub scroll: ScrollSnap,
}

impl Shot {
    /// Capture sans suivi (`scroll` vide, relatif au modèle 0) : tests, rejeu.
    pub fn new(id: u64, t: f64, img: Bgr) -> Shot {
        let gray = Arc::new(img.to_gray());
        Shot {
            id,
            t,
            img: Arc::new(img),
            gray,
            scroll: ScrollSnap::default(),
        }
    }
}
