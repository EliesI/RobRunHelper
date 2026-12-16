//! Types partagés par le découpage et la reconnaissance.

use serde::{Deserialize, Serialize};

/// Panneau d'inventaire : coffre (à gauche) ou sac (à droite).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Container,
    Bag,
}

impl Kind {
    /// Nom employé par le Python et le banc : `container` ou `bag`.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Container => "container",
            Kind::Bag => "bag",
        }
    }
}

/// Un objet découpé dans une grille (portage de `segment.ItemBox`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemBox {
    pub kind: Kind,
    /// Case en haut à gauche de l'objet.
    pub col: u32,
    pub row: u32,
    /// Emprise en cases (largeur, hauteur).
    pub w: u8,
    pub h: u8,
    /// Zone de l'objet `[x, y, w, h]` en pixels de l'image ; peut déborder de l'image (objet coupé).
    pub rect: [i32; 4],
    /// Objet coupé par le bord visible de la grille.
    pub clipped: bool,
}
