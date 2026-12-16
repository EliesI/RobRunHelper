//! `--selftest` (portage de `app.selftest`) : charge tout ce que l'appli utilise (données, icônes,
//! reconnaissance, réglages, dessin de l'overlay, fenêtre exclue des captures) sans rien afficher
//! ni écrire à côté de l'exe, et le résume en une ligne.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use rr_core::annotate::build_shown;
use rr_core::origins::load_origins;
use rr_core::paths::Dirs;
use rr_core::scene::{scene, ViewOpts, ICON_PX};
use rr_core::settings::{load_settings, save_settings, Settings};
use rr_core::timers::{default_kinds, Board};
use rr_vision::{analyze, Bgr, Catalog, Matcher};
use rr_win::paint::{Fonts, IconCache, Painter};

/// Capture embarquée : un coffre ouvert en 1440x1080 (fx-7 du banc, pseudos et chat floutés).
const SHOT: &[u8] = include_bytes!("../res/selftest.png");

/// Fichiers de données indispensables.
const DATA_FILES: [&str; 4] = [
    "items.json",
    "collections.json",
    "grow-room.json",
    "origins.json",
];

fn decode_shot() -> Result<Bgr, String> {
    let rgb = image::load_from_memory_with_format(SHOT, image::ImageFormat::Png)
        .map_err(|e| format!("capture embarquée illisible : {e}"))?
        .into_rgb8();
    let (w, h) = rgb.dimensions();
    let mut data = rgb.into_raw();
    for p in data.as_chunks_mut::<3>().0 {
        p.swap(0, 2);
    }
    Ok(Bgr::new(w, h, data))
}

fn check(dirs: &Dirs, overlay_probe: &dyn Fn() -> Result<bool, String>) -> Result<String, String> {
    let data: &Path = &dirs.data;
    for f in DATA_FILES {
        let p = data.join(f);
        if !p.is_file() {
            return Err(format!("fichier manquant : {}", p.display()));
        }
    }
    if !data.join("icons").is_dir() {
        return Err(format!("dossier manquant : {}", data.join("icons").display()));
    }
    let cat = Catalog::load(data).map_err(|e| format!("catalogue illisible : {e}"))?;
    let mut matcher = Matcher::new(&cat).map_err(|e| format!("icônes illisibles : {e}"))?;
    let origins = load_origins(data);
    let kinds = default_kinds(data).map_err(|e| format!("grow-room.json illisible : {e}"))?;

    // icônes de l'overlay, toutes décodées
    let mut icons = IconCache::new(ICON_PX as u32);
    let decoded = cat
        .items()
        .iter()
        .filter(|it| icons.get(&cat, &it.id).is_some())
        .count();
    if let Some(w) = icons.take_warnings().first() {
        return Err(w.clone());
    }

    // un poste de contrebande dans des réglages temporaires, relus
    // un dossier par appel : deux autotests simultanés (tests en parallèle) ne se marchent pas dessus
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("rr-selftest-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{} : {e}", tmp.display()))?;
    let path = tmp.join("settings.json");
    let mut board = Board::new(kinds, Vec::new());
    let sid = board.add("contraband").id.clone();
    let settings = Settings {
        stations: board.stations.clone(),
        ..Settings::default()
    };
    let saved = save_settings(&path, &settings);
    let back = load_settings(&path);
    let _ = std::fs::remove_dir_all(&tmp);
    saved.map_err(|e| format!("réglages non enregistrés : {e}"))?;
    if !back.stations.iter().any(|s| s.id == sid) {
        return Err("réglages relus sans le poste ajouté".into());
    }

    // analyse de la capture embarquée et dessin de sa scène
    let img = decode_shot()?;
    let shown = build_shown(&analyze(&img, &cat, &mut matcher), &cat, 1.0);
    let frames = shown.annotations.len();
    if frames == 0 {
        return Err("aucun cadre sur la capture embarquée".into());
    }
    let screen = (img.w as i32, img.h as i32);
    let opts = ViewOpts {
        enabled: true,
        show_panel: true,
        inverse: false,
        style: rr_core::scene::FrameStyle::default(),
    };
    let prims = scene(&shown, &opts, screen, 1.0, &cat);
    let mut painter = Painter::new(img.w, img.h);
    if painter
        .update(&prims, &Fonts::load(None), &mut icons, &cat)
        .is_none()
    {
        return Err("scène de l'overlay vide".into());
    }

    match overlay_probe() {
        Ok(true) => {}
        Ok(false) => {
            return Err(
                "exclusion des captures refusée par Windows : l'overlay ne serait jamais affiché"
                    .into(),
            )
        }
        Err(e) => return Err(format!("overlay : {e}")),
    }
    Ok(format!(
        "ok items={} sets={} icônes={decoded} origines={} cadres={frames} exclusion=ok données={}",
        cat.items().len(),
        cat.collections().len(),
        origins.len(),
        data.display()
    ))
}

/// Une ligne : `ok items=… sets=… icônes=… origines=… cadres=… exclusion=ok données=…`, ou
/// `erreur : …` (toute panique est rattrapée). `overlay_probe` crée la fenêtre de l'overlay sans
/// l'afficher et dit si elle est exclue des captures (refus = erreur).
pub fn selftest(dirs: &Dirs, overlay_probe: &dyn Fn() -> Result<bool, String>) -> String {
    match catch_unwind(AssertUnwindSafe(|| check(dirs, overlay_probe))) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => format!("erreur : {e}"),
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panique".into());
            format!("erreur interne : {msg}")
        }
    }
}
