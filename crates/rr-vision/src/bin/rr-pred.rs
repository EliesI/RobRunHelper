//! rr-pred IMAGES SORTIE : prédictions au format du banc (`bench/pred/<moteur>/<nom>.json`) pour
//! chaque image du dossier. Données du jeu : `RR_DATA` (défaut `../data`).
//!
//! Réglages d'essai (variables d'environnement) : `RR_R2=0` (découpage par les joints), `RR_R3=0`
//! (objets coupés jamais reconnus).

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use rr_vision::analyze::{analyze_with, PARAMS};
use rr_vision::{Bgr, Catalog, Matcher};
use serde_json::json;

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (src, dst) = match (args.next(), args.next()) {
        (Some(a), Some(b)) => (PathBuf::from(a), PathBuf::from(b)),
        _ => return Err("usage : rr-pred IMAGES SORTIE".into()),
    };
    let data = std::env::var_os("RR_DATA").map_or_else(|| PathBuf::from("../data"), PathBuf::from);
    let catalog = Catalog::load(&data).map_err(|e| format!("{} : {e}", data.display()))?;
    let t = Instant::now();
    let mut matcher = Matcher::new(&catalog).map_err(|e| e.to_string())?;
    eprintln!(
        "sprites préparés en {:.0} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    let mut p = PARAMS;
    let off = |k: &str| std::env::var(k).is_ok_and(|v| v == "0");
    p.r2 = !off("RR_R2");
    p.r3 = !off("RR_R3");
    p.repair = !off("RR_REPAIR");
    p.exact = !off("RR_EXACT");
    std::fs::create_dir_all(&dst).map_err(|e| format!("{} : {e}", dst.display()))?;
    let mut files: Vec<PathBuf> = std::fs::read_dir(&src)
        .map_err(|e| format!("{} : {e}", src.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| {
                ["png", "jpg", "jpeg", "webp"].contains(&x.to_string_lossy().as_ref())
            })
        })
        .collect();
    files.sort();
    for f in files {
        let img = Bgr::load(&f).map_err(|e| format!("{} : {e}", f.display()))?;
        matcher.clear_cache();
        let t = Instant::now();
        let o = analyze_with(&img, &catalog, &mut matcher, &p);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let grids: Vec<_> = o
            .grids
            .iter()
            .map(|g| {
                json!({"kind": g.kind.as_str(), "x": (g.x * 100.0).round() / 100.0, "top": g.visible_top,
                       "bottom": g.visible_bottom, "cell": (g.cell * 100.0).round() / 100.0, "cols": g.cols})
            })
            .collect();
        // emprises : partie visible dans la fenêtre de leur grille (convention de la vérité)
        let boxes: Vec<_> = o
            .boxes
            .iter()
            .filter_map(|(b, m)| {
                let g = o.grids.iter().find(|g| g.kind == b.kind)?;
                let [x, y, w, h] = b.rect;
                let (y0, y1) = (y.max(g.visible_top), (y + h).min(g.visible_bottom));
                if ((y1 - y0) as f64) < 0.1 * g.cell {
                    return None;
                }
                Some(json!({"rect": [x, y0, w, y1 - y0], "item": m.item_id, "score": (m.score * 1000.0).round() / 1000.0,
                            "second": m.second_id, "s2": (m.second_score * 1000.0).round() / 1000.0,
                            "fp": [b.w, b.h], "clipped": b.clipped}))
            })
            .collect();
        let frames: Vec<_> = o
            .frames
            .iter()
            .map(|f| json!({"rect": f.rect, "item": f.item_id}))
            .collect();
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let doc = json!({"image": name, "grids": grids, "boxes": boxes, "frames": frames});
        let out = dst.join(format!("{}.json", f.file_stem().unwrap().to_string_lossy()));
        std::fs::write(&out, serde_json::to_string_pretty(&doc).unwrap())
            .map_err(|e| format!("{} : {e}", out.display()))?;
        println!(
            "{name} : {} objet(s), {} cadre(s), {ms:.0} ms",
            o.boxes.len(),
            o.frames.len()
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("erreur : {e}");
            ExitCode::from(2)
        }
    }
}
