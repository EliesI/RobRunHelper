//! Dessin de l'overlay dans un tampon, sans Windows : cadres, pastilles, panneau des sets (les
//! `Prim` de `rr_core::scene`). Rendu de référence : `overlay.paintEvent` (Qt) du Python.
//!
//! Le tampon est en **BGRA prémultiplié** (ligne = `4·w` octets) : c'est directement celui d'un DIB
//! Windows 32 bits pour `UpdateLayeredWindow`. `tiny-skia` travaille en RGBA, donc toutes les
//! couleurs (traits, texte, icônes) lui sont passées avec R et B échangés.

use std::collections::HashMap;
use std::path::Path;

use fontdue::{Font, FontSettings, Metrics};
use rr_core::scene::{Prim, Rgba};
use rr_vision::Catalog;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, IntSize, Paint, PathBuilder, Pixmap, PixmapPaint, Rect,
    Stroke, Transform,
};

/// Police de secours, embarquée : Liberation Sans Bold (SIL OFL 1.1, voir
/// `assets/OFL-LiberationSans.txt`).
const EMBEDDED_BOLD: &[u8] = include_bytes!("../assets/LiberationSans-Bold.ttf");

/// Marge ajoutée autour des bornes d'une scène dans la zone sale (anticrénelage).
const DIRTY_MARGIN: i32 = 2;

/// Polices du texte de l'overlay : Segoe UI du système si elle est là (celle du Python), sinon la
/// police embarquée.
pub struct Fonts {
    bold: Font,
    /// Police normale, si le système en a une ; sinon le gras sert pour tout.
    regular: Option<Font>,
    name: &'static str,
}

fn read_font(path: &Path) -> Option<Font> {
    let bytes = std::fs::read(path).ok()?;
    Font::from_bytes(bytes, FontSettings::default()).ok()
}

impl Fonts {
    /// `system_dir` : dossier des polices du système (`C:\Windows\Fonts`) ; `segoeuib.ttf` y est
    /// prise si elle existe et se lit (et `segoeui.ttf` pour le texte non gras), sinon la police
    /// embarquée.
    pub fn load(system_dir: Option<&Path>) -> Fonts {
        if let Some(bold) = system_dir.and_then(|d| read_font(&d.join("segoeuib.ttf"))) {
            return Fonts {
                bold,
                regular: system_dir.and_then(|d| read_font(&d.join("segoeui.ttf"))),
                name: "Segoe UI",
            };
        }
        Fonts {
            bold: Font::from_bytes(EMBEDDED_BOLD, FontSettings::default())
                .expect("police embarquée lisible"),
            regular: None,
            name: "Liberation Sans",
        }
    }

    /// Nom de la famille chargée (pour le journal).
    pub fn name(&self) -> &'static str {
        self.name
    }

    fn get(&self, bold: bool) -> &Font {
        match (&self.regular, bold) {
            (Some(r), false) => r,
            _ => &self.bold,
        }
    }
}

/// Icônes des objets, décodées à la demande et réduites une fois pour toutes.
pub struct IconCache {
    px: u32,
    icons: HashMap<String, Option<Pixmap>>,
    warnings: Vec<String>,
}

impl IconCache {
    /// Icônes réduites (ou agrandies) pour tenir dans `px` × `px`, proportions gardées.
    pub fn new(px: u32) -> IconCache {
        IconCache {
            px: px.max(1),
            icons: HashMap::new(),
            warnings: Vec::new(),
        }
    }

    /// Côté de la boîte des icônes en cache.
    pub fn px(&self) -> u32 {
        self.px
    }

    /// Icône de l'objet (prémultipliée, R et B échangés : prête pour le tampon BGRA). Illisible ou
    /// objet inconnu : `None`, mémorisé, avec un seul message (voir `take_warnings`).
    pub fn get(&mut self, cat: &Catalog, item_id: &str) -> Option<&Pixmap> {
        if !self.icons.contains_key(item_id) {
            let loaded = match cat.item(item_id) {
                Some(it) => load_icon(&it.icon, self.px),
                None => Err("objet absent du catalogue".to_string()),
            };
            let v = loaded
                .map_err(|e| {
                    self.warnings
                        .push(format!("Icône illisible : {item_id} ({e})"))
                })
                .ok();
            self.icons.insert(item_id.to_string(), v);
        }
        self.icons.get(item_id).and_then(Option::as_ref)
    }

    /// Messages des icônes illisibles depuis le dernier appel (un par icône).
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }
}

fn load_icon(path: &Path, px: u32) -> Result<Pixmap, String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("image vide".into());
    }
    let k = (px as f32 / w as f32).min(px as f32 / h as f32);
    let nw = ((w as f32 * k).round() as u32).clamp(1, px);
    let nh = ((h as f32 * k).round() as u32).clamp(1, px);
    // prémultiplié avant de réduire (pas de liseré sombre autour des bords transparents), BGRA
    let mut pre = image::RgbaImage::new(w, h);
    for (s, d) in img.pixels().zip(pre.pixels_mut()) {
        let a = s[3] as u32;
        let m = |c: u8| ((c as u32 * a + 127) / 255) as u8;
        *d = image::Rgba([m(s[2]), m(s[1]), m(s[0]), s[3]]);
    }
    let out = if (nw, nh) == (w, h) {
        pre
    } else {
        image::imageops::resize(&pre, nw, nh, image::imageops::FilterType::Triangle)
    };
    let mut data = out.into_raw();
    for p in data.as_chunks_mut::<4>().0 {
        let a = p[3];
        p[0] = p[0].min(a);
        p[1] = p[1].min(a);
        p[2] = p[2].min(a);
    }
    let size = IntSize::from_wh(nw, nh).ok_or("taille nulle")?;
    Pixmap::from_vec(data, size).ok_or_else(|| "tampon invalide".into())
}

/// Scène de démonstration (diagnostic, réglages) : 12 cadres sur deux grilles de 3 colonnes et le
/// panneau des 4 premiers sets du catalogue (premier objet de chacun vu), pour un écran `screen` à
/// l'échelle DPI `s`. Sans set au catalogue : les cadres seuls.
pub fn demo_scene(cat: &Catalog, screen: (i32, i32), s: f32) -> Vec<Prim> {
    use rr_core::annotate::{tint_for, Annotation, PanelEntry, Shown};
    use rr_core::scene::{scene, ViewOpts};
    let sets: Vec<_> = cat.collections().iter().take(4).collect();
    let mut shown = Shown::empty();
    let px = |v: i32| (v as f32 * s).round() as i32;
    for k in 0..12i32 {
        let (gx, row, col) = (if k < 6 { 367 } else { 900 }, (k % 6) / 3, k % 3);
        let set = sets.get(k as usize % sets.len().max(1));
        shown.annotations.push(Annotation {
            rect: [px(gx + col * 90), px(254 + row * 140), px(84), px(130)],
            tint: tint_for(set.map_or(50_000, |c| c.crate_value as u32)),
            set_ids: vec![set.map_or(k as u32 + 1, |c| c.id)],
            item_id: set.map_or_else(String::new, |c| c.items[0].clone()),
        });
    }
    for c in &sets {
        shown.panel.push(PanelEntry {
            set_id: c.id,
            crate_value: c.crate_value as u32,
            item_ids: c.items.clone(),
            found_ids: c.items.iter().take(1).cloned().collect(),
        });
    }
    shown.grid_left = px(367) as f32;
    shown.grids_right = px(1200) as f32;
    let opts = ViewOpts {
        enabled: true,
        show_panel: true,
        inverse: false,
        style: rr_core::scene::FrameStyle::default(),
    };
    scene(&shown, &opts, screen, s, cat)
}

/// Bornes `[gauche, haut, droite, bas]` (droite et bas exclus) en pixels.
type Bounds = [i32; 4];

fn union(a: Option<Bounds>, b: Option<Bounds>) -> Option<Bounds> {
    match (a, b) {
        (Some(a), Some(b)) => Some([
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]),
        (a, None) => a,
        (None, b) => b,
    }
}

/// Bornes entières qui contiennent le rect flottant `[x0, y0, x1, y1]`.
fn outer(x0: f32, y0: f32, x1: f32, y1: f32) -> Bounds {
    [
        x0.floor() as i32,
        y0.floor() as i32,
        x1.ceil() as i32,
        y1.ceil() as i32,
    ]
}

/// Couleur pour `tiny-skia` (RGBA) avec R et B échangés, pour un tampon BGRA.
fn skia_paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.2, c.1, c.0, c.3);
    p.anti_alias = true;
    p
}

/// Chemin d'un rectangle arrondi (rayon ramené à la moitié du plus petit côté, comme Qt).
fn round_rect(r: [f32; 4], radius: f32) -> Option<tiny_skia::Path> {
    let [x, y, w, h] = r;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let rad = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    if rad == 0.0 {
        return Some(PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?));
    }
    let k = 0.552_284_8 * rad;
    let (x1, y1) = (x + w, y + h);
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x1 - rad, y);
    pb.cubic_to(x1 - rad + k, y, x1, y + rad - k, x1, y + rad);
    pb.line_to(x1, y1 - rad);
    pb.cubic_to(x1, y1 - rad + k, x1 - rad + k, y1, x1 - rad, y1);
    pb.line_to(x + rad, y1);
    pb.cubic_to(x + rad - k, y1, x, y1 - rad + k, x, y1 - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

/// Glyphes déjà rastérisés : (gras, caractère, taille en bits de `f32`).
type GlyphCache = HashMap<(bool, char, u32), (Metrics, Vec<u8>)>;

/// Tampon de l'overlay, redessiné par zones.
pub struct Painter {
    pm: Pixmap,
    /// Scène dessinée en dernier (une scène identique ne redessine rien).
    last: Vec<Prim>,
    /// Bornes (avec la marge) de ce qui est dessiné dans le tampon ; tout le reste est à 0.
    drawn: Option<Bounds>,
    /// Zones changées pas encore envoyées à l'écran (voir `presented`).
    unsent: Option<Bounds>,
    glyphs: GlyphCache,
    /// Police des glyphes en cache (le cache est vidé si elle change).
    glyph_font: &'static str,
}

impl Painter {
    /// Tampon transparent de `w` × `h` pixels.
    pub fn new(w: u32, h: u32) -> Painter {
        Painter {
            pm: Pixmap::new(w.max(1), h.max(1)).expect("taille de l'overlay raisonnable"),
            last: Vec::new(),
            drawn: None,
            unsent: None,
            glyphs: HashMap::new(),
            glyph_font: "",
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.pm.width(), self.pm.height())
    }

    /// Pixels BGRA prémultipliés, ligne par ligne (`4·w` octets par ligne).
    pub fn pixels(&self) -> &[u8] {
        self.pm.data()
    }

    /// Remplace la scène dessinée par `scene` et renvoie la zone sale `[gauche, haut, droite, bas]`
    /// (droite et bas exclus, coupée au tampon) : union des bornes de l'ancienne scène et de la
    /// nouvelle, plus 2 px, et des zones pas encore envoyées. `None` : rien à envoyer (scène
    /// inchangée et tout déjà envoyé).
    ///
    /// Les zones s'accumulent jusqu'à `presented()`, à appeler après un `present` réussi : une zone
    /// non envoyée (overlay caché, envoi en échec) n'est jamais perdue. Oublier `presented()` ne
    /// coûte que des envois plus grands.
    pub fn update(
        &mut self,
        scene: &[Prim],
        fonts: &Fonts,
        icons: &mut IconCache,
        cat: &Catalog,
    ) -> Option<[i32; 4]> {
        if scene == self.last.as_slice() {
            return self.unsent;
        }
        if self.glyph_font != fonts.name() {
            self.glyphs.clear();
            self.glyph_font = fonts.name();
        }
        if let Some(b) = self.drawn {
            self.clear(b);
        }
        let mut ink = None;
        for p in scene {
            ink = union(ink, self.draw(p, fonts, icons, cat));
        }
        let ink = ink.and_then(|b| {
            self.clip([
                b[0] - DIRTY_MARGIN,
                b[1] - DIRTY_MARGIN,
                b[2] + DIRTY_MARGIN,
                b[3] + DIRTY_MARGIN,
            ])
        });
        self.unsent = union(self.unsent, union(self.drawn, ink));
        self.drawn = ink;
        self.last = scene.to_vec();
        self.unsent
    }

    /// La dernière zone renvoyée par `update` est à l'écran : elle n'est plus due.
    pub fn presented(&mut self) {
        self.unsent = None;
    }

    /// `b` coupé au tampon ; `None` s'il n'en reste rien.
    fn clip(&self, b: Bounds) -> Option<Bounds> {
        let (w, h) = (self.pm.width() as i32, self.pm.height() as i32);
        let c = [b[0].max(0), b[1].max(0), b[2].min(w), b[3].min(h)];
        (c[0] < c[2] && c[1] < c[3]).then_some(c)
    }

    /// Remet à 0 (transparent) la zone `b`, déjà coupée au tampon.
    fn clear(&mut self, b: Bounds) {
        let w = self.pm.width() as usize;
        let data = self.pm.data_mut();
        for y in b[1] as usize..b[3] as usize {
            data[(y * w + b[0] as usize) * 4..(y * w + b[2] as usize) * 4].fill(0);
        }
    }

    /// Dessine une forme ; renvoie ses bornes (avant la marge, non coupées).
    fn draw(
        &mut self,
        p: &Prim,
        fonts: &Fonts,
        icons: &mut IconCache,
        cat: &Catalog,
    ) -> Option<Bounds> {
        match p {
            Prim::RoundRect {
                rect,
                radius,
                fill,
                stroke,
            } => {
                let path = round_rect(*rect, *radius)?;
                if let Some(c) = fill {
                    let paint = skia_paint(*c);
                    self.pm.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
                let mut half = 0.0;
                if let Some((c, width)) = stroke {
                    let paint = skia_paint(*c);
                    let st = Stroke {
                        width: *width,
                        ..Stroke::default()
                    };
                    self.pm
                        .stroke_path(&path, &paint, &st, Transform::identity(), None);
                    half = width / 2.0;
                }
                (fill.is_some() || stroke.is_some()).then(|| {
                    let [x, y, w, h] = *rect;
                    outer(x - half, y - half, x + w + half, y + h + half)
                })
            }
            Prim::Text {
                rect,
                text,
                px,
                bold,
                color,
                center,
            } => self.text(*rect, text, *px, *bold, *color, *center, fonts),
            Prim::Icon {
                item_id,
                rect,
                opacity,
            } => {
                let icon = icons.get(cat, item_id)?;
                let (iw, ih) = (icon.width() as f32, icon.height() as f32);
                let [x, y, w, h] = *rect;
                let k = (w / iw).min(h / ih);
                if k.is_nan() || k <= 0.0 {
                    return None;
                }
                let mut paint = PixmapPaint {
                    opacity: opacity.clamp(0.0, 1.0),
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Bilinear,
                };
                if (k - 1.0).abs() < 1e-3 {
                    // même taille : copie au pixel près
                    paint.quality = FilterQuality::Nearest;
                    let (ix, iy) = (x.round() as i32, y.round() as i32);
                    self.pm
                        .draw_pixmap(ix, iy, icon.as_ref(), &paint, Transform::identity(), None);
                    Some([ix, iy, ix + icon.width() as i32, iy + icon.height() as i32])
                } else {
                    let t = Transform::from_row(k, 0.0, 0.0, k, x, y);
                    self.pm.draw_pixmap(0, 0, icon.as_ref(), &paint, t, None);
                    Some(outer(x, y, x + iw * k, y + ih * k))
                }
            }
        }
    }

    /// Une ligne de texte : centrée dans `rect`, ou alignée à gauche et centrée verticalement
    /// (la hauteur de ligne ascendante + descendante, comme `Qt::AlignVCenter`).
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        rect: [f32; 4],
        text: &str,
        px: f32,
        bold: bool,
        color: Rgba,
        center: bool,
        fonts: &Fonts,
    ) -> Option<Bounds> {
        if text.is_empty() || px.is_nan() || px <= 0.0 {
            return None;
        }
        let font = fonts.get(bold);
        let mut pen = Vec::with_capacity(text.len());
        let mut x = 0.0;
        let mut prev = None;
        for c in text.chars() {
            if let Some(p) = prev {
                x += font.horizontal_kern(p, c, px).unwrap_or(0.0);
            }
            pen.push((c, x));
            x += font.metrics(c, px).advance_width;
            prev = Some(c);
        }
        let [rx, ry, rw, rh] = rect;
        let x0 = if center { rx + (rw - x) / 2.0 } else { rx };
        let (ascent, descent) = font
            .horizontal_line_metrics(px)
            .map_or((px * 0.9, -px * 0.2), |m| (m.ascent, m.descent));
        let baseline = (ry + (rh - (ascent - descent)) / 2.0 + ascent).round() as i32;
        let mut ink = None;
        for (c, dx) in pen {
            let (m, mask) = self
                .glyphs
                .entry((bold, c, px.to_bits()))
                .or_insert_with(|| font.rasterize(c, px));
            if m.width == 0 || m.height == 0 {
                continue;
            }
            let gx = (x0 + dx).round() as i32 + m.xmin;
            let gy = baseline - m.ymin - m.height as i32;
            let b = blend_mask(&mut self.pm, gx, gy, m.width, m.height, mask, color);
            ink = union(ink, b);
        }
        ink
    }
}

/// Compose un masque de couverture de `color` en (x0, y0) (source sur destination, prémultiplié,
/// tampon BGRA) ; renvoie les bornes du masque (non coupées), ou `None` s'il est hors du tampon.
fn blend_mask(
    pm: &mut Pixmap,
    x0: i32,
    y0: i32,
    w: usize,
    h: usize,
    mask: &[u8],
    color: Rgba,
) -> Option<Bounds> {
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let src = [color.2 as u32, color.1 as u32, color.0 as u32];
    let data = pm.data_mut();
    let mut any = false;
    for my in 0..h {
        let y = y0 + my as i32;
        if y < 0 || y >= ph {
            continue;
        }
        for mx in 0..w {
            let x = x0 + mx as i32;
            let cov = mask[my * w + mx] as u32;
            if x < 0 || x >= pw || cov == 0 {
                continue;
            }
            any = true;
            let sa = (color.3 as u32 * cov + 127) / 255;
            let i = ((y * pw + x) * 4) as usize;
            let d = &mut data[i..i + 4];
            for k in 0..3 {
                let s = (src[k] * sa + 127) / 255;
                d[k] = (s + (d[k] as u32 * (255 - sa) + 127) / 255).min(255) as u8;
            }
            d[3] = (sa + (d[3] as u32 * (255 - sa) + 127) / 255).min(255) as u8;
        }
    }
    any.then_some([x0, y0, x0 + w as i32, y0 + h as i32])
}
