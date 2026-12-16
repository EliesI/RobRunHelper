//! `rr-vision` : à partir d'une image d'écran, trouve les grilles d'inventaire, découpe les objets,
//! les reconnaît et dit lesquels encadrer. Portage du pipeline Python `collection-overlay/rrcollect/`,
//! sans OpenCV ni dépendance Windows.

pub mod analyze;
pub mod catalog;
pub mod consts;
pub mod grid;
pub mod image;
pub mod matcher;
pub mod types;
pub mod segment;
pub mod track;

pub use crate::analyze::{analyze, analyze_grids, Frame, Observation};
pub use crate::catalog::{Catalog, CollectionSet, Item, Sprite};
pub use crate::image::{Bgr, BgrF32, Gray, GrayF32, Img};
pub use crate::grid::{find_grids, quick_present};
pub use crate::matcher::{Match, Matcher};
pub use crate::segment::Grid;
pub use crate::types::{ItemBox, Kind};
pub use crate::track::track_band;

/// Erreur de chargement (fichier, image ou JSON).
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Image(::image::ImageError),
    Json(serde_json::Error),
    /// Donnée incohérente (message en clair).
    Data(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "lecture : {e}"),
            Error::Image(e) => write!(f, "image : {e}"),
            Error::Json(e) => write!(f, "JSON : {e}"),
            Error::Data(m) => write!(f, "données : {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<::image::ImageError> for Error {
    fn from(e: ::image::ImageError) -> Self {
        Error::Image(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
