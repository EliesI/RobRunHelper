//! Surface d'affichage de l'overlay, vue par l'appli : une fenêtre qui reçoit le tampon du
//! `Painter`. Partie pure : le trait et la politique d'exclusion des captures.

use crate::paint::Painter;

/// `SetWindowDisplayAffinity` : fenêtre absente des captures (DXGI, BitBlt, OBS). Avant Windows 10
/// 2004 (build 19041), la même valeur vaut `WDA_MONITOR` : la fenêtre deviendrait un pavé noir.
pub const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;

/// Premier build de Windows qui connaît `WDA_EXCLUDEFROMCAPTURE` (Windows 10 2004).
pub const EXCLUSION_MIN_BUILD: u32 = 19041;

/// L'exclusion des captures existe-t-elle sur ce build ? (0 = inconnu : non.)
pub fn exclusion_supported(build: u32) -> bool {
    build >= EXCLUSION_MIN_BUILD
}

/// Message pour l'utilisateur quand l'overlay n'est pas exclu des captures. `code` : erreur Win32
/// de `SetWindowDisplayAffinity` (0 : build trop ancien, ou affinité relue différente).
pub fn exclusion_message(code: u32, build: u32) -> String {
    if !exclusion_supported(build) {
        format!(
            "Windows trop ancien (build {build}, il faut {EXCLUSION_MIN_BUILD} ou plus) pour exclure \
             l'overlay des captures : il n'est jamais affiché."
        )
    } else {
        format!(
            "Exclusion des captures refusée par Windows (erreur {code}, build {build}) : l'overlay \
             n'est jamais affiché."
        )
    }
}

/// Fenêtre de l'overlay. Elle n'est jamais affichée si elle n'est pas exclue des captures.
pub trait Surface {
    /// Envoie à l'écran la zone sale `dirty` (`[gauche, haut, droite, bas]`, droite et bas exclus)
    /// du tampon de `p`. Après un succès, appeler `p.presented()` ; après un échec, le prochain
    /// envoi repart de toute la fenêtre.
    fn present(&mut self, p: &Painter, dirty: [i32; 4]) -> Result<(), String>;
    /// Affiche ou cache ; afficher est sans effet si `!excluded()`.
    fn show(&mut self, on: bool);
    /// Exclusion des captures posée et relue.
    fn excluded(&self) -> bool;
    /// Traite les messages en attente de la fenêtre, sans bloquer.
    fn pump(&mut self);
    /// Échelle DPI de l'écran de la fenêtre (`dpi / 96`), si elle la connaît.
    fn dpi_scale(&self) -> Option<f32> {
        None
    }
    /// Si l'exclusion a échoué : (code d'erreur Win32, build de Windows), s'ils sont connus.
    fn exclusion_error(&self) -> Option<(u32, u32)> {
        None
    }
    /// Remarques pour le journal depuis le dernier appel (fenêtre recréée…).
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }
}
