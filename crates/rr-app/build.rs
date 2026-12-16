//! - Données du jeu (`data/` : catalogues JSON et icônes) emballées dans `OUT_DIR/data.pack`, avec
//!   leur empreinte, pour un exe unique (voir `src/embedded.rs`). Dossier : `RR_EMBED_DATA`, sinon
//!   `data/` à la racine du dépôt de l'appli (`../../data`), sinon celui du dépôt parent
//!   (`../../../data`, ou `/data` dans les conteneurs).
//! - Sous la cible Windows : icône et manifeste (Per-Monitor V2) intégrés à l'exe par `llvm-rc`.

use std::path::{Path, PathBuf};

/// Fichiers livrés : les catalogues et `icons/` (sans les `.tmp` d'un téléchargement interrompu).
const DATA_FILES: [&str; 4] = ["items.json", "collections.json", "grow-room.json", "origins.json"];

fn main() {
    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=res/app.manifest");
    println!("cargo:rerun-if-changed=res/icon.ico");
    println!("cargo:rerun-if-env-changed=RR_EMBED_DATA");
    pack_data();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("res/app.rc", embed_resource::NONE)
            .manifest_required()
            .expect("ressources Windows (res/app.rc)");
    }
}

fn pack_data() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let dir = std::env::var_os("RR_EMBED_DATA").map(PathBuf::from).unwrap_or_else(|| {
        let own = manifest.join("../../data");
        if own.join("items.json").is_file() {
            own
        } else {
            manifest.join("../../../data")
        }
    });
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    if dir.join("items.json").is_file() {
        println!("cargo:rerun-if-changed={}", dir.display());
        for f in DATA_FILES {
            println!("cargo:rerun-if-changed={}", dir.join(f).display());
            files.push((f.to_string(), dir.join(f)));
        }
        let icons = dir.join("icons");
        println!("cargo:rerun-if-changed={}", icons.display());
        let mut names: Vec<String> = std::fs::read_dir(&icons)
            .expect("data/icons")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(".tmp"))
            .collect();
        names.sort();
        for n in names {
            files.push((format!("icons/{n}"), icons.join(n)));
        }
    } else if windows {
        panic!("données du jeu introuvables dans {} (RR_EMBED_DATA)", dir.display());
    } else {
        println!("cargo:warning=données du jeu absentes ({}) : exe sans données embarquées", dir.display());
    }
    let (pack, hash) = build_pack(&files);
    std::fs::write(out.join("data.pack"), pack).unwrap();
    std::fs::write(out.join("data.hash"), hash).unwrap();
}

/// Paquet : pour chaque fichier, `u32` LE longueur du nom, nom UTF-8 (`/`), `u32` LE taille,
/// octets. Empreinte : FNV-1a 64 bits du paquet, 16 chiffres hexadécimaux.
fn build_pack(files: &[(String, PathBuf)]) -> (Vec<u8>, String) {
    let mut pack = Vec::new();
    for (name, path) in files {
        let bytes = read(path);
        pack.extend_from_slice(&(name.len() as u32).to_le_bytes());
        pack.extend_from_slice(name.as_bytes());
        pack.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        pack.extend_from_slice(&bytes);
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in &pack {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (pack, format!("{h:016x}"))
}

fn read(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap_or_else(|e| panic!("{} : {e}", p.display()))
}
