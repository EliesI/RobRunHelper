//! Messages entre les fils et vers l'interface. Aucun état partagé modifiable : chaque donnée a un
//! seul propriétaire, tout le reste passe par ces canaux (`crossbeam-channel`).

use std::sync::Arc;

use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use rr_core::annotate::Shown;
use rr_core::model::{DisplayModel, Shot};
pub use rr_core::preview::Rgba8;
use rr_win::capture::CaptureError;

/// Secondes monotones depuis le lancement (horloge simulée en test).
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

/// Vers le fil d'analyse.
#[derive(Debug, Clone, PartialEq)]
pub enum Ctl {
    Enabled(bool),
    /// Jeu au premier plan (ou non).
    Focus(bool),
    /// Signalement F8 à la prochaine image.
    Report,
    /// Fenêtre d'aperçu ouverte (ou fermée).
    Preview(bool),
    Quit,
}

/// Réponse à une demande d'image entière.
pub type FullReply = Sender<Result<Shot, CaptureError>>;

/// Vers le fil de capture.
#[derive(Debug, Clone)]
pub enum CapMsg {
    /// Image entière demandée par le fil d'analyse. `fresh` : attendre d'abord une image produite
    /// après la demande (reprise après une pause, un Alt-Tab ou une panne : la dernière image connue
    /// peut dater d'avant).
    Full { reply: FullReply, fresh: bool },
    /// Nouveau modèle publié : cadres à suivre au défilement.
    Model(Arc<DisplayModel>),
    Quit,
}

/// Vers le fil d'affichage de l'overlay.
#[derive(Debug, Clone, PartialEq)]
pub enum DispMsg {
    Paint {
        gen: u64,
        shown: Arc<Shown>,
        /// Heure (`Clock`) de la capture dont viennent ces cadres.
        captured_at: f64,
    },
    Enabled(bool),
    /// Panneau des sets à côté du coffre.
    Panel(bool),
    /// Mode inverse.
    Inverse(bool),
    /// Façon de marquer les objets.
    Style(rr_core::scene::FrameStyle),
    Quit,
}

/// Vers le fil des touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCmd {
    /// Nouvelle touche de bascule (code virtuel).
    SetVk(u16),
    /// Clic sur l'interrupteur de l'interface : mêmes diffusions qu'une bascule au clavier.
    SetEnabled(bool),
    Quit,
}

/// Vers l'interface.
#[derive(Debug, Clone, PartialEq)]
pub enum UiMsg {
    /// Ligne du journal (sans l'heure, ajoutée à l'affichage).
    Log(String),
    /// Overlay actif ou en pause (bascule au clavier).
    Enabled(bool),
    /// Résultat d'une analyse : l'onglet Sets en garde le dernier panneau non vide.
    Sets(Arc<Shown>),
    /// Image pour la fenêtre d'aperçu.
    Preview(Rgba8),
    /// Exclusion des captures accordée (ou refusée) par Windows.
    Excluded(bool),
}

/// Émetteurs de l'interface vers les fils.
#[derive(Clone)]
pub struct Hub {
    pub ctl: Sender<Ctl>,
    pub disp: Sender<DispMsg>,
    pub keys: Sender<KeyCmd>,
}

/// Côté réception des canaux d'un [`Hub`].
pub struct HubRx {
    pub ctl: Receiver<Ctl>,
    pub disp: Receiver<DispMsg>,
    pub keys: Receiver<KeyCmd>,
}

impl Hub {
    /// Les trois canaux, émetteurs et récepteurs.
    pub fn channels() -> (Hub, HubRx) {
        let (ctl, ctl_rx) = unbounded();
        let (disp, disp_rx) = unbounded();
        let (keys, keys_rx) = unbounded();
        (
            Hub { ctl, disp, keys },
            HubRx {
                ctl: ctl_rx,
                disp: disp_rx,
                keys: keys_rx,
            },
        )
    }
}

/// Émetteur vers l'interface : chaque message réveille egui par `repaint`.
#[derive(Clone)]
pub struct UiTx {
    tx: Sender<UiMsg>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl UiTx {
    pub fn new(tx: Sender<UiMsg>, repaint: Arc<dyn Fn() + Send + Sync>) -> UiTx {
        UiTx { tx, repaint }
    }

    /// Émetteur sans rafraîchissement (tests, fils sans interface) et son récepteur.
    pub fn channel() -> (UiTx, Receiver<UiMsg>) {
        let (tx, rx) = unbounded();
        (UiTx::new(tx, Arc::new(|| {})), rx)
    }

    /// Envoie `m` puis demande un rafraîchissement. Interface fermée : ignoré.
    pub fn send(&self, m: UiMsg) {
        if self.tx.send(m).is_ok() {
            (self.repaint)();
        }
    }

    /// Ligne du journal.
    pub fn log(&self, text: impl Into<String>) {
        self.send(UiMsg::Log(text.into()));
    }
}

/// Côté fil d'analyse : demandes d'images entières au fil de capture.
#[derive(Clone)]
pub struct CaptureClient {
    tx: Sender<CapMsg>,
}

/// Délai dépassé ou fil de capture arrêté.
pub const NO_IMAGE: &str = "pas d'image reçue";

impl CaptureClient {
    pub fn new(tx: Sender<CapMsg>) -> CaptureClient {
        CaptureClient { tx }
    }

    /// Image entière de l'écran, au plus `timeout_s` d'attente.
    pub fn full(&self, timeout_s: f64) -> Result<Shot, CaptureError> {
        self.request(timeout_s, false)
    }

    /// Comme [`full`](Self::full) ; `fresh` : image produite après la demande (voir [`CapMsg::Full`]).
    pub fn request(&self, timeout_s: f64, fresh: bool) -> Result<Shot, CaptureError> {
        let (reply, rx) = bounded(1);
        if self.tx.send(CapMsg::Full { reply, fresh }).is_err() {
            return Err(CaptureError(NO_IMAGE.into()));
        }
        match rx.recv_timeout(std::time::Duration::from_secs_f64(timeout_s.max(0.0))) {
            Ok(r) => r,
            Err(_) => Err(CaptureError(NO_IMAGE.into())),
        }
    }
}
