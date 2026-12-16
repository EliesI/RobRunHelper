//! Où trouver un objet : rubrique « Where to find it » de MetaForge (`data/origins.json`), mise en
//! forme courte. Portage de `origins.py`.

use std::collections::HashMap;
use std::path::Path;

/// Lignes qui terminent la rubrique (pied de page du site).
const STOP: [&str; 2] = ["Privacy Policy", "More "];
/// Titres de section reconnus.
const SECTIONS: [&str; 5] = [
    "May appear in",
    "Found in",
    "Buy from",
    "Loot spots",
    "All loot spots and odds",
];

/// Origine d'un objet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Origin {
    /// Type de cache à fouiller (« Alcohol & cigars »).
    pub loot: Option<String>,
    /// Lieux (« Gas Station (Downtown) »).
    pub places: Vec<String>,
    /// Vendeurs.
    pub buy: Vec<String>,
}

impl Origin {
    /// Résumé d'une ligne : « Achat : … · Fouille : … · Lieux : a, b, c, d (+n) », au plus
    /// `max_places` lieux (4 dans l'appli), ou « Lieu non renseigné ».
    pub fn summary(&self, max_places: usize) -> String {
        let mut parts = Vec::new();
        if !self.buy.is_empty() {
            parts.push(format!("Achat : {}", self.buy.join(", ")));
        }
        if let Some(l) = &self.loot {
            if !l.is_empty() {
                parts.push(format!("Fouille : {l}"));
            }
        }
        if !self.places.is_empty() {
            let shown: Vec<&str> = self
                .places
                .iter()
                .take(max_places)
                .map(String::as_str)
                .collect();
            let more = self.places.len().saturating_sub(max_places);
            let tail = if more > 0 {
                format!(" (+{more})")
            } else {
                String::new()
            };
            parts.push(format!("Lieux : {}{tail}", shown.join(", ")));
        }
        if parts.is_empty() {
            "Lieu non renseigné".to_string()
        } else {
            parts.join(" · ")
        }
    }
}

/// Type de cache dans « … loot spots marked <type>, <n> in … » (expression
/// `loot spots marked (.+?), \d+ in ` du Python : première correspondance, groupe le plus court).
fn loot_of(line: &str) -> Option<String> {
    const MARK: &str = "loot spots marked ";
    let mut from = 0;
    while let Some(i) = line[from..].find(MARK) {
        let start = from + i + MARK.len();
        let rest = &line[start..];
        // au moins un caractère avant « , <chiffres> in »
        for (p, _) in rest.char_indices().skip(1) {
            let tail = &rest[p..];
            if let Some(t) = tail.strip_prefix(", ") {
                let n = t.bytes().take_while(u8::is_ascii_digit).count();
                if n > 0 && t[n..].starts_with(" in ") {
                    return Some(rest[..p].to_string());
                }
            }
        }
        from = start;
    }
    None
}

/// Lit la rubrique d'un objet (`origins.parse`).
pub fn parse(lines: &[String]) -> Origin {
    let mut o = Origin::default();
    let mut section: Option<&str> = None;
    let mut pending: Option<&str> = None;
    for line in lines {
        let line = line.as_str();
        if STOP.iter().any(|s| line.starts_with(s)) {
            break;
        }
        if let Some(s) = SECTIONS.iter().find(|&&s| s == line) {
            section = Some(s);
            pending = None;
            continue;
        }
        match section {
            None => {
                if let Some(l) = loot_of(line) {
                    o.loot = Some(l);
                }
            }
            Some("May appear in") | Some("Found in") => match pending {
                None => pending = Some(line),
                Some(p) => {
                    // deuxième ligne : quartier (« Downtown · ×5 ») ; le nom porte souvent déjà le quartier
                    let area = line.split(" · ").next().unwrap_or("");
                    let name = if p.contains(area) {
                        p.to_string()
                    } else {
                        format!("{p} ({area})")
                    };
                    if !o.places.contains(&name) {
                        o.places.push(name);
                    }
                    pending = None;
                }
            },
            Some("Buy from") => match pending {
                None => {
                    pending = Some(line);
                    o.buy.push(line.to_string());
                }
                // « price ×3 · Citizens only » : détail du vendeur, ignoré
                Some(_) => pending = None,
            },
            Some(_) => {}
        }
    }
    o
}

/// Origines par objet (`origins.load_origins`) ; fichier absent ou abîmé → aucune (l'appli marche
/// sans). Une entrée qui n'est pas une liste est ignorée, comme ses éléments qui ne sont pas du texte.
pub fn load_origins(data: &Path) -> HashMap<String, Origin> {
    let Ok(text) = std::fs::read_to_string(data.join("origins.json")) else {
        return HashMap::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return HashMap::new();
    };
    let Some(items) = v.get("items").and_then(|i| i.as_object()) else {
        return HashMap::new();
    };
    items
        .iter()
        .filter_map(|(k, v)| {
            let lines: Vec<String> = v
                .as_array()?
                .iter()
                .filter_map(|l| l.as_str().map(str::to_string))
                .collect();
            Some((k.clone(), parse(&lines)))
        })
        .collect()
}
