//! Catalogue des objets et des collections (données MetaForge dans `data/`) : portage de
//! `catalog.py`, plus le chargement des sprites `data/icons/*.webp` avec leur alpha.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::consts::ICON_CELL_PX;
use crate::image::{Bgr, Gray, Img};
use crate::Result;

/// Nombre de cases (largeur, hauteur) occupées par un objet, d'après la taille de son sprite
/// (arrondi au pair, comme `round` en Python).
pub fn footprint(icon_w: u32, icon_h: u32) -> (u8, u8) {
    let r = |v: u32| (v as f64 / ICON_CELL_PX as f64).round_ties_even().max(1.0) as u8;
    (r(icon_w), r(icon_h))
}

/// Emprises plausibles, triées : arrondi classique et arrondi supérieur (les sprites ont des marges
/// variables).
pub fn footprints(icon_w: u32, icon_h: u32) -> Vec<(u8, u8)> {
    let up = |v: u32| ((v as f64 - 4.0) / ICON_CELL_PX as f64).ceil().max(1.0) as u8;
    let mut out = vec![footprint(icon_w, icon_h), (up(icon_w), up(icon_h))];
    out.sort_unstable();
    out.dedup();
    out
}

/// Un objet du jeu.
#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub rarity: Option<String>,
    /// Chemin du sprite (`data/icons/….webp`).
    pub icon: PathBuf,
    /// Taille du sprite annoncée par `items.json` (identique au webp pour les 481 objets).
    pub icon_size: (u32, u32),
    /// Emprises plausibles (largeur, hauteur) en cases, triées.
    pub footprints: Vec<(u8, u8)>,
}

/// Un set de collection : les objets à réunir et la valeur de la caisse.
#[derive(Debug, Clone)]
pub struct CollectionSet {
    pub id: u32,
    pub items: Vec<String>,
    /// Quantité demandée, dans l'ordre de `items`.
    pub quantities: Vec<u32>,
    pub crate_value: u64,
    pub items_sell_for: u64,
}

/// Sprite décodé : couleur B, G, R et alpha (255 si le webp n'en a pas).
#[derive(Debug, Clone)]
pub struct Sprite {
    pub bgr: Bgr,
    pub alpha: Gray,
}

/// Sprite recadré, avec la position de la zone gardée dans l'original.
#[derive(Debug, Clone)]
pub struct Trimmed {
    pub x: u32,
    pub y: u32,
    pub sprite: Sprite,
}

impl Sprite {
    /// Charge un sprite (webp avec alpha, ou toute image lisible par le crate `image`).
    pub fn load(path: impl AsRef<Path>) -> Result<Sprite> {
        let rgba = ::image::open(path)?.into_rgba8();
        let (w, h) = rgba.dimensions();
        let mut bgr = Vec::with_capacity((w * h * 3) as usize);
        let mut alpha = Vec::with_capacity((w * h) as usize);
        for p in rgba.as_raw().as_chunks::<4>().0 {
            bgr.extend_from_slice(&[p[2], p[1], p[0]]);
            alpha.push(p[3]);
        }
        Ok(Sprite {
            bgr: Img::new(w, h, bgr),
            alpha: Img::new(w, h, alpha),
        })
    }

    /// Recadrage sur les pixels d'alpha > `min_alpha` (le matcher prend 40) ; sprite entier si
    /// aucun pixel ne passe.
    pub fn trim(&self, min_alpha: u8) -> Trimmed {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..self.alpha.h {
            for (x, &a) in self.alpha.row(y).iter().enumerate() {
                if a > min_alpha {
                    let x = x as u32;
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        if x0 == u32::MAX {
            return Trimmed {
                x: 0,
                y: 0,
                sprite: self.clone(),
            };
        }
        let (tw, th) = (x1 - x0 + 1, y1 - y0 + 1);
        Trimmed {
            x: x0,
            y: y0,
            sprite: Sprite {
                bgr: self.bgr.crop(x0, y0, tw, th),
                alpha: self.alpha.crop(x0, y0, tw, th),
            },
        }
    }
}

#[derive(Deserialize)]
struct RawItems {
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
struct RawItem {
    id: String,
    name: String,
    icon: String,
    #[serde(rename = "iconSize")]
    icon_size: (u32, u32),
    rarity: Option<String>,
}

#[derive(Deserialize)]
struct RawCollections {
    collections: Vec<RawCollection>,
}

#[derive(Deserialize)]
struct RawCollection {
    id: u32,
    items: Vec<RawEntry>,
    #[serde(rename = "crateValue")]
    crate_value: u64,
    #[serde(rename = "itemsSellFor")]
    items_sell_for: u64,
}

#[derive(Deserialize)]
struct RawEntry {
    id: String,
    qty: u32,
}

/// Objets (ordre de `items.json`) et sets de collection (ordre de `collections.json`).
#[derive(Debug, Clone)]
pub struct Catalog {
    items: Vec<Item>,
    index: HashMap<String, usize>,
    collections: Vec<CollectionSet>,
    by_item: HashMap<String, Vec<u32>>,
}

impl Catalog {
    /// Lit `items.json` et `collections.json` dans `data_dir` (les sprites sont chargés à la demande).
    pub fn load(data_dir: impl AsRef<Path>) -> Result<Catalog> {
        let dir = data_dir.as_ref();
        let raw: RawItems =
            serde_json::from_str(&std::fs::read_to_string(dir.join("items.json"))?)?;
        let items: Vec<Item> = raw
            .items
            .into_iter()
            .map(|r| Item {
                footprints: footprints(r.icon_size.0, r.icon_size.1),
                icon: dir.join(&r.icon),
                id: r.id,
                name: r.name,
                rarity: r.rarity,
                icon_size: r.icon_size,
            })
            .collect();
        let raw: RawCollections =
            serde_json::from_str(&std::fs::read_to_string(dir.join("collections.json"))?)?;
        let collections: Vec<CollectionSet> = raw
            .collections
            .into_iter()
            .map(|c| CollectionSet {
                id: c.id,
                quantities: c.items.iter().map(|e| e.qty).collect(),
                items: c.items.into_iter().map(|e| e.id).collect(),
                crate_value: c.crate_value,
                items_sell_for: c.items_sell_for,
            })
            .collect();
        let index = items
            .iter()
            .enumerate()
            .map(|(i, it)| (it.id.clone(), i))
            .collect();
        let mut by_item: HashMap<String, Vec<u32>> = HashMap::new();
        for c in &collections {
            for id in &c.items {
                by_item.entry(id.clone()).or_default().push(c.id);
            }
        }
        Ok(Catalog {
            items,
            index,
            collections,
            by_item,
        })
    }

    /// Tous les objets, dans l'ordre de `items.json`.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.index.get(id).map(|&i| &self.items[i])
    }

    /// Position de l'objet dans `items()`.
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    pub fn collections(&self) -> &[CollectionSet] {
        &self.collections
    }

    pub fn collection(&self, id: u32) -> Option<&CollectionSet> {
        self.collections.iter().find(|c| c.id == id)
    }

    /// Sets qui demandent cet objet (vide s'il n'en sert aucun).
    pub fn collections_of(&self, id: &str) -> &[u32] {
        self.by_item.get(id).map_or(&[], Vec::as_slice)
    }

    /// Sprite de l'objet, décodé depuis son webp.
    pub fn sprite(&self, item: &Item) -> Result<Sprite> {
        Sprite::load(&item.icon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footprint_rounds_half_to_even() {
        assert_eq!(footprint(186, 124), (2, 1));
        assert_eq!(footprint(62, 310), (1, 2));
        assert_eq!(footprints(2, 2), vec![(1, 1)]);
    }
}
