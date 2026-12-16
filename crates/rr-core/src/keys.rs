//! État marche/pause de l'overlay et détection des appuis (portage de `control.py` et de la boîte
//! « Changer… » de `ui.py`).
//!
//! L'état des touches est lu par une fonction injectée `read(vk) -> enfoncée` : en vrai
//! `GetAsyncKeyState` (lecture seule, sans hook), dans les tests un clavier simulé.

use crate::settings::KEY_NAMES;

/// F8 : signalement (PNG et JSON de détection).
pub const VK_F8: u16 = 0x77;
/// Échap : annule le choix d'une touche.
pub const VK_ESCAPE: u16 = 0x1B;

/// Marche/pause de l'overlay et touche de bascule courante.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    /// Overlay actif.
    pub enabled: bool,
    /// Touche de bascule (code virtuel Windows).
    pub vk: u16,
}

impl Control {
    /// Overlay actif, bascule sur `vk`.
    pub fn new(vk: u16) -> Control {
        Control { enabled: true, vk }
    }

    /// Inverse l'état ; rend le nouvel état.
    pub fn toggle(&mut self) -> bool {
        self.enabled = !self.enabled;
        self.enabled
    }

    /// Fixe l'état.
    pub fn set(&mut self, on: bool) {
        self.enabled = on;
    }
}

/// Vrai une seule fois par appui. Un appui commencé pendant que les touches sont « supprimées »
/// (fenêtre de l'appli au premier plan, saisie d'un nom) ne déclenche rien, même s'il se termine
/// hors de la fenêtre.
#[derive(Debug, Clone, Default)]
pub struct KeyEdge {
    down: bool,
}

impl KeyEdge {
    /// Touche supposée relâchée.
    pub fn new() -> KeyEdge {
        KeyEdge::default()
    }

    /// `down` : état lu à ce sondage. Vrai au début d'un appui non supprimé.
    pub fn pressed(&mut self, down: bool, suppressed: bool) -> bool {
        let fire = down && !self.down && !suppressed;
        self.down = down;
        fire
    }
}

/// Résultat d'un sondage des touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Poll {
    /// La touche de bascule vient d'être enfoncée : basculer l'overlay.
    pub toggled: bool,
    /// F8 vient d'être enfoncée : faire un signalement.
    pub report: bool,
}

/// Sondé souvent (`KEY_POLL_MS`) : un appui bref n'est pas manqué.
#[derive(Debug, Clone)]
pub struct KeyPoller {
    vk: u16,
    toggle: KeyEdge,
    f8: KeyEdge,
}

impl KeyPoller {
    /// Bascule sur `vk`.
    pub fn new(vk: u16) -> KeyPoller {
        KeyPoller { vk, toggle: KeyEdge::new(), f8: KeyEdge::new() }
    }

    /// Nouvelle touche de bascule : un appui déjà en cours ne compte pas.
    pub fn set_vk(&mut self, vk: u16, read: &dyn Fn(u16) -> bool) {
        self.vk = vk;
        self.toggle = KeyEdge { down: read(vk) };
    }

    /// Un sondage. `suppressed` (appli au premier plan) bloque la bascule, jamais F8.
    pub fn poll(&mut self, read: &dyn Fn(u16) -> bool, suppressed: bool) -> Poll {
        Poll {
            report: self.f8.pressed(read(VK_F8), false),
            toggled: self.toggle.pressed(read(self.vk), suppressed),
        }
    }
}

/// Issue de la boîte « Changer… ».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    /// Touche autorisée choisie (nom de `KEY_NAMES`).
    Key(&'static str),
    /// F8 : réservée au signalement, la boîte reste ouverte.
    Refused,
    /// Échap : choix annulé.
    Cancelled,
}

/// Boîte « Changer… » : attend l'appui d'une touche. Les touches déjà enfoncées à l'ouverture ne
/// comptent qu'une fois relâchées puis enfoncées de nouveau.
#[derive(Debug, Clone)]
pub struct KeyCapture {
    /// (touche, enfoncée au dernier sondage), dans l'ordre de priorité : Échap, F8, puis `KEY_NAMES`.
    held: Vec<(u16, bool)>,
}

impl KeyCapture {
    /// Mémorise les touches déjà enfoncées.
    pub fn new(read: &dyn Fn(u16) -> bool) -> KeyCapture {
        let keys = [VK_ESCAPE, VK_F8].into_iter().chain(KEY_NAMES.iter().map(|&(_, vk)| vk));
        KeyCapture { held: keys.map(|vk| (vk, read(vk))).collect() }
    }

    /// Un sondage : la première touche nouvellement enfoncée, s'il y en a une.
    pub fn poll(&mut self, read: &dyn Fn(u16) -> bool) -> Option<Capture> {
        let mut out = None;
        for (vk, was) in &mut self.held {
            let down = read(*vk);
            if down && !*was && out.is_none() {
                out = Some(match *vk {
                    VK_ESCAPE => Capture::Cancelled,
                    VK_F8 => Capture::Refused,
                    v => Capture::Key(crate::settings::name_of(v).expect("touche de KEY_NAMES")),
                });
            }
            *was = down;
        }
        out
    }
}
