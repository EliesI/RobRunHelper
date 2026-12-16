//! Données du jeu embarquées dans l'exe (emballées par `build.rs`) et déballées au premier
//! lancement dans `<app>/data-<empreinte>` : l'appli tient en un seul fichier.

use std::path::Path;

/// Paquet des données (format dans `build.rs`) ; vide si l'exe a été construit sans données.
static PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/data.pack"));

/// Empreinte du paquet : une nouvelle version des données a un nouveau dossier.
pub const HASH: &str = include_str!(concat!(env!("OUT_DIR"), "/data.hash"));

/// Fichier écrit en dernier : sans lui, le dossier est incomplet et refait.
const MARKER: &str = ".complet";

/// Vrai si l'exe contient des données.
pub fn available() -> bool {
    !PACK.is_empty()
}

/// Déballe les données dans `dir` s'il n'est pas déjà complet (vrai si écrit), puis supprime les
/// autres `data-*` voisins (versions précédentes). Rien d'autre du dossier parent n'est touché.
pub fn unpack(dir: &Path) -> Result<bool, String> {
    let written = if dir.join(MARKER).is_file() {
        false
    } else {
        write_all(dir).map_err(|e| format!("données non déballées dans {} : {e}", dir.display()))?;
        true
    };
    if let (Some(parent), Some(own)) = (dir.parent(), dir.file_name()) {
        if let Ok(entries) = std::fs::read_dir(parent) {
            for e in entries.flatten() {
                let name = e.file_name();
                if name != own && name.to_string_lossy().starts_with("data-") && e.path().is_dir() {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
    }
    Ok(written)
}

fn write_all(dir: &Path) -> std::io::Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir)?;
    for (name, bytes) in entries(PACK)? {
        let path = dir.join(name);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(path, bytes)?;
    }
    std::fs::write(dir.join(MARKER), HASH)
}

fn entries(pack: &'static [u8]) -> std::io::Result<Vec<(&'static str, &'static [u8])>> {
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "paquet de données abîmé");
    let mut out = Vec::new();
    let take = |pack: &mut &'static [u8], n: usize| -> std::io::Result<&'static [u8]> {
        if pack.len() < n {
            return Err(bad());
        }
        let (a, b) = pack.split_at(n);
        *pack = b;
        Ok(a)
    };
    let mut p = pack;
    while !p.is_empty() {
        let n = u32::from_le_bytes(take(&mut p, 4)?.try_into().unwrap()) as usize;
        let name = std::str::from_utf8(take(&mut p, n)?).map_err(|_| bad())?;
        if name.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
            return Err(bad());
        }
        let len = u32::from_le_bytes(take(&mut p, 4)?.try_into().unwrap()) as usize;
        out.push((name, take(&mut p, len)?));
    }
    Ok(out)
}
