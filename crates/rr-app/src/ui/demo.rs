//! Données de démonstration pour les captures de l'interface (`--captures-ui`, option de
//! développement) : jamais utilisées en jeu.

use std::collections::BTreeMap;

use rr_core::annotate::{PanelEntry, Shown};
use rr_core::settings::Settings;
use rr_core::timers::Station;
use rr_vision::Catalog;

/// Réglages de démonstration à l'heure murale `now` : une table weed en cours (40 min restantes),
/// un établi fini avec deux Label Printer, une table arrêtée avec un ventilateur.
pub fn settings(now: f64) -> Settings {
    let st = |id: &str, name: &str, kind: &str, ups: &[(&str, u32)], ends_at: Option<f64>| Station {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
        upgrades: ups.iter().map(|&(k, n)| (k.to_string(), n)).collect::<BTreeMap<_, _>>(),
        ends_at,
        notified: ends_at.is_some_and(|e| e <= now),
    };
    Settings {
        stations: vec![
            st("de000001", "Table weed 1", "weed", &[], Some(now + 2400.0)),
            st("de000002", "Établi contrebande 1", "contraband", &[("labelPrinter", 2)], Some(now - 60.0)),
            st("de000003", "Table weed 2", "weed", &[("fan", 1)], None),
        ],
        ..Settings::default()
    }
}

/// Panneau de démonstration : les trois premiers sets du catalogue, la moitié de leurs objets vus
/// (le dernier set entier).
pub fn shown(cat: &Catalog) -> Shown {
    let sets = cat.collections();
    let n = sets.len().min(3);
    let panel = sets[..n]
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let keep = if i + 1 == n { c.items.len() } else { c.items.len() / 2 };
            PanelEntry {
                set_id: c.id,
                crate_value: u32::try_from(c.crate_value).unwrap_or(u32::MAX),
                item_ids: c.items.clone(),
                found_ids: c.items[..keep].to_vec(),
            }
        })
        .collect();
    Shown { panel, ..Shown::empty() }
}
