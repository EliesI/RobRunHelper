//! Constantes reprises à l'identique du Python (`collection-overlay/rrcollect/`, commit `a9f9c45`) :
//! même nom, même valeur, même commentaire. Les valeurs que le Python écrivait en dur portent ici un
//! nom et la mention de leur source. Tout écart est noté au journal du plan (ligne `Ruling:`).

// --- config.py ----------------------------------------------------------------------------------

/// Reconnaissance : score minimal (Pearson masqué) et écart minimal avec le 2e candidat (constantes
/// de `rr-vision`, en `f64` comme les comparaisons du Python).
pub use rr_vision::consts::{MIN_MARGIN, MIN_SCORE};

/// Détection de changement (écart absolu moyen du bloc le plus modifié, sur une miniature des grilles).
pub const CHANGE_THRESHOLD: f32 = 8.0;

/// Fréquence d'analyse de l'écran (ms), coffre fermé. Python : 150 ; 250 pour ménager le jeu (une
/// image entière coûte une copie GPU de l'écran), le coffre est vu au plus 0,25 s après.
pub const SCAN_INTERVAL_MS: u64 = 250;

/// Défilement entre deux images entières en deçà duquel la fenêtre est immobile (px d'écran) :
/// pendant un défilement, aucune réanalyse (chaque position intermédiaire coûterait sa
/// reconnaissance), une seule à l'arrêt.
pub const SCROLL_STILL_PX: f32 = 1.0;

/// Réanalyse forcée (s) tant qu'un inventaire est ouvert, même sans changement visible.
pub const RESCAN_S: f64 = 1.5;

/// Attente maximale (s) d'une image stable quand un inventaire apparaît (fondu d'ouverture).
pub const SETTLE_MAX_S: f64 = 0.3; // les cadres s'affichent au fur et à mesure : une analyse un peu tôt coûte peu

/// Écart moyen (sur 255) entre la zone du coffre affiché et l'écran au-delà duquel il est fermé.
pub const CLOSE_DIFF: f32 = 10.0; // mesuré : infobulle ≈ 1, décor qui bouge derrière le panneau ≤ 7,2, fondu de fermeture à 25 % ≈ 15, fermé ≈ 60

// --- pipeline.py --------------------------------------------------------------------------------

/// Hauteur d'analyse.
pub const WORK_HEIGHT: u32 = 1080;
/// En dessous, la structure de la grille est trop peu visible pour juger.
pub const STRUCTURE_MIN: f32 = 0.15;

// --- change.py ----------------------------------------------------------------------------------

/// Côté d'un bloc dans la miniature (≈ une case : 48 px / 6 colonnes).
pub const BLOCK: u32 = 8;

// --- follow.py ----------------------------------------------------------------------------------

/// Nouvelle image de référence après ce nombre de cases de défilement.
pub const KEY_SPAN: f32 = 1.5;
/// Cadre coupé par le bord de la fenêtre : gardé s'il en reste au moins cette part.
pub const MIN_KEEP: f32 = 0.35;
/// Cadre coupé repris par le suivi (R3) : écart absolu moyen maximal (niveaux de gris, 0–255) de sa
/// bande visible entre l'image d'avant et la nouvelle. Bruit de compression entre deux images d'un
/// coffre immobile : quelques niveaux ; objet retiré ou remplacé, infobulle : plusieurs dizaines.
pub const CARRY_MAX_DIFF: f32 = 12.0;
/// Rayon de recherche du suivi autour du défilement attendu, en cases (`radius=0.6 * cell` dans `_Track.feed`).
pub const TRACK_RADIUS_CELLS: f32 = 0.6;
/// Attente maximale d'une image entière demandée au fil de capture (`FrameSource.grab(timeout=2.0)`).
pub const GRAB_TIMEOUT_S: f64 = 2.0;
/// Écart minimal entre deux captures du fil de capture (`min_period=0.004`).
pub const MIN_PERIOD_S: f64 = 0.004;

// --- app.py -------------------------------------------------------------------------------------

/// Vérification de fermeture entre deux analyses (capture ≈ 16 ms).
pub const QUICK_CHECK_S: f64 = 0.05;
/// Écart entre deux images entières quand des cadres sont affichés (Python : `QUICK_CHECK_S`) ; 0,1
/// pour ménager le jeu : les cadres disparaissent au plus 0,1 s après la fermeture.
pub const OPEN_CHECK_S: f64 = 0.1;
/// Panne de capture : nouvel essai chaque seconde (`self._stop.wait(1.0)`).
pub const CAPTURE_RETRY_S: f64 = 1.0;
/// En pause : aucune capture, mais F8 reste réactif (`self._stop.wait(0.05)`).
pub const PAUSED_WAIT_S: f64 = 0.05;

// --- preview.py ---------------------------------------------------------------------------------

/// Largeur de l'image envoyée à la fenêtre.
pub const PREVIEW_W: u32 = 1280;
/// 5 images par seconde : assez pour suivre, presque gratuit.
pub const PREVIEW_EVERY_S: f64 = 0.2;

// --- ui.py --------------------------------------------------------------------------------------

/// Lignes gardées dans le journal de l'onglet Overlay.
pub const LOG_LINES: usize = 200;
/// Écart entre deux bips.
pub const BEEP_GAP_MS: u64 = 700;
/// Lecture des touches (un appui bref dure ~60-120 ms).
pub const KEY_POLL_MS: u64 = 25;

// --- overlay.py ---------------------------------------------------------------------------------

/// Suivi du premier plan : le jeu est-il devant ? (`follow_game(every_ms=250)`).
pub const FOCUS_POLL_MS: u64 = 250;

// --- nouveau (Rust) -----------------------------------------------------------------------------

/// Transitions gardées dans la trace de la machine à états (rapport F8).
pub const TRACE_LEN: usize = 500;
