//! Signalement (touche F8) : enregistre l'image de l'écran et ce que l'outil y a détecté, pour
//! retrouver ensuite pourquoi un objet a été raté (portage de `report.py`). Même JSON que le Python,
//! plus la clé `"trace"` (dernières transitions de la machine à états).

use std::io;
use std::path::{Path, PathBuf};

use rr_vision::{analyze, Bgr, Catalog, Matcher};
use serde::Serialize;

#[derive(Serialize)]
struct BoxJson<'a> {
    col: u32,
    row: u32,
    w: u8,
    h: u8,
    rect: [i32; 4],
    clipped: bool,
    item: Option<&'a str>,
    score: f64,
    second: Option<&'a str>,
    second_score: f64,
    hit: bool,
    sets: Vec<u32>,
}

#[derive(Serialize)]
struct GridJson<'a> {
    kind: &'static str,
    x: f64,
    y: f64,
    cell: f64,
    cols: u32,
    rows: u32,
    visible_top: i32,
    visible_bottom: i32,
    boxes: Vec<BoxJson<'a>>,
}

#[derive(Serialize)]
struct ReportJson<'a> {
    resolution: [u32; 2],
    grids: Vec<GridJson<'a>>,
    trace: &'a [String],
}

/// Arrondi à `n` décimales (`round(v, n)` du Python, à l'écart de représentation près).
fn round_to(v: f64, n: i32) -> f64 {
    let k = 10f64.powi(n);
    (v * k).round_ties_even() / k
}

/// Erreur d'image ramenée à une erreur d'entrée-sortie.
fn io_err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// Chemins libres `<stamp>.png` / `<stamp>.json`, sinon `<stamp>-1`, `<stamp>-2`… (d'après le PNG).
fn free_names(dir: &Path, stamp: &str) -> (PathBuf, PathBuf) {
    let mut n = 0u32;
    loop {
        let base = if n == 0 {
            stamp.to_string()
        } else {
            format!("{stamp}-{n}")
        };
        let png = dir.join(format!("{base}.png"));
        if !png.exists() {
            return (png, dir.join(format!("{base}.json")));
        }
        n += 1;
    }
}

/// Écrit l'image en PNG (sans perte, BGR remis en RVB).
fn write_png(path: &Path, img: &Bgr) -> io::Result<()> {
    let mut rgb = img.data.clone();
    for p in rgb.as_chunks_mut::<3>().0 {
        p.swap(0, 2);
    }
    image::save_buffer_with_format(
        path,
        &rgb,
        img.w,
        img.h,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Png,
    )
    .map_err(io_err)
}

/// Enregistre la capture `img` (`<stamp>.png`) et sa détection (`<stamp>.json`) dans `dir`, créé au
/// besoin ; suffixe `-1`, `-2`… si le PNG existe déjà. Rend les deux chemins.
///
/// JSON indenté d'une espace, non-ASCII brut : `{"resolution": [w, h], "grids": [{kind, x, y, cell,
/// cols, rows, visible_top, visible_bottom, boxes: [{col, row, w, h, rect, clipped, item, score,
/// second, second_score, hit, sets}]}], "trace": [...]}`, avec `hit` = boîte encadrée par l'overlay.
/// La détection est celle de l'appli (`rr_vision::analyze` sur l'image native, ramenée en interne à
/// la hauteur de travail), en pixels de la capture.
pub fn save_report(
    img: &Bgr,
    cat: &Catalog,
    m: &mut Matcher,
    dir: &Path,
    stamp: &str,
    trace: &[String],
) -> io::Result<(PathBuf, PathBuf)> {
    std::fs::create_dir_all(dir)?;
    let (png, js) = free_names(dir, stamp);
    let obs = analyze(img, cat, m);
    let mut grids: Vec<GridJson> = obs
        .grids
        .iter()
        .map(|g| GridJson {
            kind: g.kind.as_str(),
            x: round_to(g.x, 1),
            y: round_to(g.y, 1),
            cell: round_to(g.cell, 2),
            cols: g.cols,
            rows: g.rows,
            visible_top: g.visible_top,
            visible_bottom: g.visible_bottom,
            boxes: Vec::new(),
        })
        .collect();
    for (b, mt) in &obs.boxes {
        // une grille par type (coffre, sac) : la boîte va à la première grille de son type
        let Some(gi) = obs.grids.iter().position(|g| g.kind == b.kind) else {
            continue;
        };
        let item = mt.item_id.as_deref();
        grids[gi].boxes.push(BoxJson {
            col: b.col,
            row: b.row,
            w: b.w,
            h: b.h,
            rect: b.rect,
            clipped: b.clipped,
            item,
            score: round_to(mt.score as f64, 3),
            second: mt.second_id.as_deref(),
            second_score: round_to(mt.second_score as f64, 3),
            // encadré par l'overlay (objet coupé compris, R3) : même règle que `analyze`
            hit: obs.frames.iter().any(|f| f.rect == b.rect),
            sets: item.map_or_else(Vec::new, |id| cat.collections_of(id).to_vec()),
        });
    }
    write_png(&png, img)?;
    let doc = ReportJson {
        resolution: [img.w, img.h],
        grids,
        trace,
    };
    let mut out = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    doc.serialize(&mut ser).map_err(io_err)?;
    std::fs::write(&js, out)?;
    Ok((png, js))
}
