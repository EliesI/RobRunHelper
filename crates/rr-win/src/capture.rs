//! Capture d'écran, partie pure : le trait `Grabber`, la reprise après panne (`Recovering`), le
//! choix de l'écran principal et les conversions BGRA → BGR ou gris. Les grabbers Windows (DXGI,
//! BitBlt) sont dans `capture_win`.

use rr_vision::{Bgr, Gray};

/// Panne de capture (message en clair).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureError(pub String);

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "capture : {}", self.0)
    }
}

impl std::error::Error for CaptureError {}

/// Source d'images de l'écran principal.
pub trait Grabber {
    /// Taille de l'écran capturé, en pixels physiques.
    fn size(&self) -> (u32, u32);
    /// Écran entier.
    fn grab(&mut self) -> Result<Bgr, CaptureError>;
    /// Région `r` = gauche, haut, droite, bas (px de l'écran principal), en gris ; `None` si aucune
    /// image nouvelle n'est arrivée depuis l'appel précédent (au plus `wait_ms` d'attente).
    fn grab_region(&mut self, r: [i32; 4], wait_ms: u32) -> Result<Option<Gray>, CaptureError>;
    /// Vrai si `grab_region` attend lui-même la prochaine image (DXGI) : l'appelant n'a pas à
    /// dormir entre deux appels.
    fn paced(&self) -> bool;
    /// Nom court de la méthode (« DXGI », « BitBlt »).
    fn name(&self) -> &'static str;
}

/// Grabber qui se recrée après une panne : sur erreur, le grabber courant est jeté et le suivant
/// est créé au prochain appel (duplication perdue après une invite UAC, un changement de
/// résolution ou de mode d'affichage). Portage de `RecoveringGrabber` (Python).
pub struct Recovering<F: FnMut() -> Result<Box<dyn Grabber>, CaptureError>> {
    make: F,
    g: Option<Box<dyn Grabber>>,
    /// Dernières caractéristiques connues, servies quand aucun grabber n'existe.
    last: Option<((u32, u32), bool, &'static str)>,
    /// Échecs consécutifs (remis à 0 au premier succès).
    pub failures: u32,
}

impl<F: FnMut() -> Result<Box<dyn Grabber>, CaptureError>> Recovering<F> {
    pub fn new(make: F) -> Self {
        Recovering {
            make,
            g: None,
            last: None,
            failures: 0,
        }
    }

    fn call<T>(
        &mut self,
        f: impl FnOnce(&mut dyn Grabber) -> Result<T, CaptureError>,
    ) -> Result<T, CaptureError> {
        let res = match self.g.as_mut() {
            Some(g) => f(g.as_mut()),
            None => (self.make)().and_then(|mut g| {
                self.last = Some((g.size(), g.paced(), g.name()));
                let r = f(g.as_mut());
                self.g = Some(g);
                r
            }),
        };
        match res {
            Ok(v) => {
                self.failures = 0;
                Ok(v)
            }
            Err(e) => {
                self.failures += 1;
                self.g = None;
                Err(e)
            }
        }
    }
}

impl<F: FnMut() -> Result<Box<dyn Grabber>, CaptureError>> Grabber for Recovering<F> {
    fn size(&self) -> (u32, u32) {
        match &self.g {
            Some(g) => g.size(),
            None => self.last.map_or((0, 0), |l| l.0),
        }
    }

    fn grab(&mut self) -> Result<Bgr, CaptureError> {
        self.call(|g| g.grab())
    }

    fn grab_region(&mut self, r: [i32; 4], wait_ms: u32) -> Result<Option<Gray>, CaptureError> {
        self.call(|g| g.grab_region(r, wait_ms))
    }

    fn paced(&self) -> bool {
        match &self.g {
            Some(g) => g.paced(),
            None => self.last.is_some_and(|l| l.1),
        }
    }

    fn name(&self) -> &'static str {
        match &self.g {
            Some(g) => g.name(),
            None => self.last.map_or("aucune", |l| l.2),
        }
    }
}

/// Indice de l'écran principal parmi des sorties (gauche, haut, droite, bas) en coordonnées du
/// bureau : celui dont le coin haut gauche est (0, 0).
pub fn pick_primary(outputs: &[[i32; 4]]) -> Option<usize> {
    outputs.iter().position(|o| o[0] == 0 && o[1] == 0)
}

/// Image BGRA (lignes de `stride` octets) → BGR, alpha ignoré.
pub fn bgra_to_bgr(src: &[u8], w: u32, h: u32, stride: usize) -> Bgr {
    let row = w as usize * 4;
    let mut data = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h as usize {
        for p in src[y * stride..y * stride + row].as_chunks::<4>().0.iter() {
            data.extend_from_slice(&p[..3]);
        }
    }
    Bgr::new(w, h, data)
}

/// Image BGRA (lignes de `stride` octets) → gris, avec les poids et l'arrondi de
/// `rr_vision::Bgr::to_gray` (OpenCV 5, virgule fixe sur 15 bits) : résultat identique.
pub fn bgra_to_gray(src: &[u8], w: u32, h: u32, stride: usize) -> Gray {
    const SHIFT: u32 = 15;
    const B: u32 = 3735;
    const G: u32 = 19235;
    const R: u32 = 9798;
    let row = w as usize * 4;
    let mut data = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h as usize {
        data.extend(
            src[y * stride..y * stride + row]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| {
                    ((p[0] as u32 * B + p[1] as u32 * G + p[2] as u32 * R + (1 << (SHIFT - 1)))
                        >> SHIFT) as u8
                }),
        );
    }
    Gray::new(w, h, data)
}

/// Région (gauche, haut, droite, bas) coupée à l'écran `size` ; `None` si elle est vide.
pub fn clamp_region(r: [i32; 4], size: (u32, u32)) -> Option<[i32; 4]> {
    let (w, h) = (size.0 as i32, size.1 as i32);
    let c = [r[0].max(0), r[1].max(0), r[2].min(w), r[3].min(h)];
    (c[0] < c[2] && c[1] < c[3]).then_some(c)
}
