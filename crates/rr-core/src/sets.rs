//! Onglet Sets de la fenêtre principale : sets du dernier coffre non vide, du plus complet au moins
//! complet, avec le lieu des objets manquants. Portage de `ui.sets_html` et `MainWindow.show_sets`
//! (le texte mis en forme est laissé à l'interface).

use std::collections::HashMap;

use rr_vision::Catalog;

use crate::annotate::{tint_for, PanelEntry, Shown, Tint};
use crate::origins::Origin;

/// Nombre de lieux cités dans le résumé d'un objet manquant.
const MAX_PLACES: usize = 4;

/// Un objet d'un set.
#[derive(Debug, Clone, PartialEq)]
pub struct SetLine {
    /// Nom de l'objet (son identifiant s'il manque au catalogue).
    pub name: String,
    /// Exemplaires demandés (affiché « ×n » si n > 1).
    pub qty: u32,
    /// Vu dans ce coffre.
    pub found: bool,
    /// Où le trouver (`Origin::summary`), seulement s'il manque et que son origine est connue.
    pub origin: Option<String>,
}

/// Un set du coffre.
#[derive(Debug, Clone, PartialEq)]
pub struct SetCard {
    pub set_id: u32,
    pub crate_value: u32,
    pub tint: Tint,
    /// Objets différents vus dans ce coffre.
    pub found: usize,
    /// Objets du set.
    pub total: usize,
    pub lines: Vec<SetLine>,
    /// Tous les objets du set sont dans ce coffre.
    pub complete: bool,
}

/// Cartes des sets du panneau, triées par part trouvée décroissante puis valeur décroissante (tri
/// stable, comme `sorted` du Python).
pub fn sets_view(
    panel: &[PanelEntry],
    cat: &Catalog,
    origins: &HashMap<String, Origin>,
) -> Vec<SetCard> {
    let mut cards: Vec<SetCard> = panel
        .iter()
        .map(|e| {
            let col = cat.collection(e.set_id);
            let qty_of = |id: &str| {
                col.and_then(|c| {
                    c.items
                        .iter()
                        .position(|i| i == id)
                        .and_then(|k| c.quantities.get(k).copied())
                })
                .unwrap_or(1)
            };
            let lines: Vec<SetLine> = e
                .item_ids
                .iter()
                .map(|id| {
                    let found = e.found_ids.contains(id);
                    SetLine {
                        name: cat.item(id).map_or_else(|| id.clone(), |i| i.name.clone()),
                        qty: qty_of(id),
                        found,
                        origin: if found {
                            None
                        } else {
                            origins.get(id).map(|o| o.summary(MAX_PLACES))
                        },
                    }
                })
                .collect();
            let mut seen: Vec<&String> = e.found_ids.iter().collect();
            seen.sort();
            seen.dedup();
            SetCard {
                set_id: e.set_id,
                crate_value: e.crate_value,
                tint: tint_for(e.crate_value),
                found: seen.len(),
                total: e.item_ids.len(),
                complete: lines.iter().all(|l| l.found),
                lines,
            }
        })
        .collect();
    let ratio = |c: &SetCard| c.found as f64 / c.total.max(1) as f64;
    cards.sort_by(|a, b| {
        ratio(b)
            .total_cmp(&ratio(a))
            .then(b.crate_value.cmp(&a.crate_value))
    });
    cards
}

/// Dernier panneau non vide (l'onglet Sets reste lisible après la fermeture du coffre).
#[derive(Debug, Clone, Default)]
pub struct SetsMemory {
    panel: Vec<PanelEntry>,
}

impl SetsMemory {
    /// Propose un résultat : vrai si son panneau, non vide, diffère du dernier gardé (sets et objets
    /// trouvés) ; il devient alors le panneau gardé. Un panneau vide est ignoré.
    pub fn offer(&mut self, s: &Shown) -> bool {
        if s.panel.is_empty() {
            return false;
        }
        let key = |p: &[PanelEntry]| -> Vec<(u32, Vec<String>)> {
            p.iter().map(|e| (e.set_id, e.found_ids.clone())).collect()
        };
        if key(&s.panel) == key(&self.panel) {
            return false;
        }
        self.panel = s.panel.clone();
        true
    }

    /// Panneau gardé (vide tant qu'aucun coffre n'a montré de set).
    pub fn panel(&self) -> &[PanelEntry] {
        &self.panel
    }
}
