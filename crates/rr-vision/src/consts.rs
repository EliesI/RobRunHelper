//! Constantes reprises à l'identique du Python (`collection-overlay/rrcollect/`) : même nom, même
//! valeur, même commentaire. Tout écart est noté au journal du plan (ligne `Ruling:`).

// --- catalog.py ---------------------------------------------------------------------------------

pub const ICON_CELL_PX: u32 = 124; // taille d'une case dans les sprites MetaForge

// --- config.py ----------------------------------------------------------------------------------
// Seuils de score en f64 : le Python compare en double des scores calculés en float32.

// Reconnaissance : score minimal (Pearson masqué) et écart minimal avec le 2e candidat.
pub const MIN_SCORE: f64 = 0.75;
pub const MIN_MARGIN: f64 = 0.04;

// --- matcher.py ---------------------------------------------------------------------------------
// Ruling : les fragments de commentaire placés en Python au bout de PRE_STEP et de BLUR (« candidats
// gardés après le pré-tri », « côté des vues comparées à l'affinage ») sont rendus à PREFILTER et à
// REFINE_THUMB, qu'ils décrivent.

pub const SHIFT: u32 = 3;
pub const CORNER_W: f64 = 0.24;
pub const CORNER_H: f64 = 0.30;
pub const CORNER_MAJORITY: f64 = 0.5; // part d'une tache dans un coin au-delà de laquelle c'est la loupe ou la quantité
pub const FG_DIFF: i16 = 14; // écart au fond pour qu'un pixel appartienne à l'icône
pub const MAX_ASPECT_LOG: f64 = 0.8; // écart maximal (log) entre le rapport L/H de l'icône et celui du sprite (le jeu étire)
pub const CACHE_SIZE: usize = 4000;
pub const THUMB: u32 = 24; // côté des miniatures du pré-tri
pub const PREFILTER: usize = 10; // candidats gardés après le pré-tri
pub const NEAR_DIFF: f64 = 4.0; // écart moyen (sur 255) sous lequel deux images d'une case sont « la même »
pub const NEAR_MOVED: f64 = 3.0; // idem pour un objet vu à un autre emplacement (défilement)
pub const NEAR_MAX: i16 = 40; // écart maximal sur un point (sur 255)
pub const MIN_MARGIN_SEEN: f64 = 0.04; // avance minimale d'une réponse resservie par ressemblance
pub const SEEN_PER_SHAPE: usize = 400; // images reconnues gardées par taille d'objet
pub const PER_CAND: usize = 3; // candidats qui ont droit à une finition au pixel près…
pub const CONFIDENT: f64 = 0.85; // …quand le meilleur score dépasse ce seuil (sinon : aussi tous les objets de collection)
pub const PIXEL_ITERS: usize = 6; // pas de finition au plus
pub const CLEAR_WIN: f64 = 0.92; // finition sautée si le meilleur dépasse ce score…
pub const SKIP_FINISH_GAP: f64 = 0.15; // …avec cette avance sur le second (aucun résultat changé sur les captures)
pub const PRE_STEP: f64 = 0.06; // décalage des zones essayées au pré-tri
pub const REFINE_THUMB: u32 = 40; // côté des vues comparées à l'affinage
pub const BLUR: f64 = 1.0; // écart-type du flou, en pixels d'une vue 40×40
pub const REFINE_STEP: f64 = 0.06; // variation des bords de la zone (part de sa taille), puis la moitié
pub const INVERSE_MIN_SCORE: f64 = 0.85; // « à jeter » seulement si l'objet est reconnu nettement
pub const INVERSE_MIN_GAP: f64 = 0.15; // et ne ressemble pas de près à un objet de set
// --- segment.py ---------------------------------------------------------------------------------

pub const INSET: i32 = 5; // marge intérieure pour juger une case (on évite les séparateurs)
pub const OCC_BOTTOM_SAT: f32 = 24.0; // saturation du bas d'un fond de rareté (mesuré ≥ 30 ; décor vu à travers ≤ 18)
pub const OCC_EDGE: f32 = 60.0; // gradient d'un contour d'icône
pub const OCC_EDGE_FRAC: f64 = 0.06; // contours nets d'une icône (mesuré ≥ 0,17 ; décor flou vu à travers ≤ 0,04)
pub const SEAM_SPLIT: f64 = 0.7; // ligne de séparation sur au moins 70 % de la frontière = deux objets (mesuré : ≥ 0,9 entre objets, ≤ 0,45 dans un objet)
pub const CLIP_TOL: f64 = 0.15; // part de case masquée au-delà de laquelle un objet est « coupé »
pub const MAX_SPAN: u32 = 3; // un objet occupe au plus 3 cases dans une direction
                             // ligne de séparation entre deux objets : gris semi-transparent, teinté par le fond
pub const SEPARATOR_CHROMA: i16 = 14;
pub const SEPARATOR_LUM: (f64, f64) = (48.0, 78.0);
// sur un fond très saturé (doré), la ligne est plus teintée : acceptée si bien moins saturée que ses voisins
pub const TINTED_CHROMA: i16 = 22;
pub const TINTED_LUM: (f64, f64) = (48.0, 92.0);
pub const TINTED_RATIO: f64 = 0.3;
// creux de saturation : fond ≥ DIP_MIN_CHROMA des deux côtés, ligne ≤ DIP_RATIO × ce fond
pub const DIP_MIN_CHROMA: i16 = 60;
pub const DIP_RATIO: f64 = 0.6;
// ligne fine : écart à chaque voisin > LINE_CONTRAST, voisins semblables (≤ LINE_SIDES)
pub const LINE_CONTRAST: i16 = 22;
pub const LINE_SIDES: i16 = 10;
// haut de case : gris sombre neutre (≈ 38, 38, 38) sous un fond coloré
pub const RESTART_CHROMA: i16 = 8;
pub const RESTART_LUM: f64 = 50.0;
pub const RESTART_ABOVE_CHROMA: i16 = 25;
