//! Réglages de ROB RUN Helper (`settings.json`) et noms des touches autorisées (portage de
//! `settings.py`).
//!
//! Le fichier est **le même** que celui du Python : relu avec les mêmes règles de tolérance, et
//! réécrit octet pour octet comme `json.dump(..., ensure_ascii=False, indent=1)` le ferait.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Serialize;

use crate::timers::{KindSpec, Station};

/// Touche de bascule par défaut.
pub const DEFAULT_TOGGLE: &str = "F9";
/// Version du format écrite dans le fichier.
pub const VERSION: u32 = 1;

/// Touches utilisables pour la bascule (codes virtuels Windows). F8 est réservée au signalement.
pub const KEY_NAMES: &[(&str, u16)] = &[
    ("F1", 0x70), ("F2", 0x71), ("F3", 0x72), ("F4", 0x73), ("F5", 0x74), ("F6", 0x75), ("F7", 0x76),
    ("F9", 0x78), ("F10", 0x79), ("F11", 0x7A), ("F12", 0x7B),
    ("0", 0x30), ("1", 0x31), ("2", 0x32), ("3", 0x33), ("4", 0x34),
    ("5", 0x35), ("6", 0x36), ("7", 0x37), ("8", 0x38), ("9", 0x39),
    ("A", 0x41), ("B", 0x42), ("C", 0x43), ("D", 0x44), ("E", 0x45), ("F", 0x46), ("G", 0x47),
    ("H", 0x48), ("I", 0x49), ("J", 0x4A), ("K", 0x4B), ("L", 0x4C), ("M", 0x4D), ("N", 0x4E),
    ("O", 0x4F), ("P", 0x50), ("Q", 0x51), ("R", 0x52), ("S", 0x53), ("T", 0x54), ("U", 0x55),
    ("V", 0x56), ("W", 0x57), ("X", 0x58), ("Y", 0x59), ("Z", 0x5A),
    ("Inser", 0x2D), ("Suppr", 0x2E), ("Début", 0x24), ("Fin", 0x23), ("Pause", 0x13),
];

/// Code virtuel d'une touche autorisée (`None` pour F8 et les noms inconnus).
pub fn vk_of(name: &str) -> Option<u16> {
    KEY_NAMES.iter().find(|(n, _)| *n == name).map(|&(_, vk)| vk)
}

/// Nom d'une touche autorisée d'après son code virtuel.
pub fn name_of(vk: u16) -> Option<&'static str> {
    KEY_NAMES.iter().find(|&&(_, v)| v == vk).map(|&(n, _)| n)
}

/// Contenu de `settings.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Toujours [`VERSION`] (le fichier relu peut en porter une autre, ignorée comme en Python).
    pub version: u32,
    /// Nom de la touche de bascule (clé de [`KEY_NAMES`]).
    pub toggle_key: String,
    /// Panneau des sets à côté du coffre (masqué : overlay plus discret).
    pub show_panel: bool,
    /// Mode inverse : cadres rouges sur les objets qui ne servent à aucun set.
    pub inverse: bool,
    /// Façon de marquer les objets (`frame_style`, absent du fichier quand c'est le défaut).
    pub frame_style: crate::scene::FrameStyle,
    /// Type → durée de base (s).
    pub base_overrides: IndexMap<String, f64>,
    /// Type → amélioration → %.
    pub pct_overrides: IndexMap<String, IndexMap<String, f64>>,
    /// Postes des timers.
    pub stations: Vec<Station>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            version: VERSION,
            toggle_key: DEFAULT_TOGGLE.into(),
            show_panel: false,
            inverse: false,
            frame_style: crate::scene::FrameStyle::default(),
            base_overrides: IndexMap::new(),
            pct_overrides: IndexMap::new(),
            stations: Vec::new(),
        }
    }
}

/// Types de postes avec les durées et pourcentages corrigés par l'utilisateur (copie).
pub fn apply_overrides(kinds: &IndexMap<String, KindSpec>, s: &Settings) -> IndexMap<String, KindSpec> {
    kinds
        .iter()
        .map(|(key, spec)| {
            let mut k = spec.clone();
            if let Some(&b) = s.base_overrides.get(key) {
                k.base_s = b;
            }
            if let Some(p) = s.pct_overrides.get(key) {
                for u in &mut k.upgrades {
                    if let Some(&v) = p.get(&u.key) {
                        u.pct = v;
                    }
                }
            }
            (key.clone(), k)
        })
        .collect()
}

// --- lecture ------------------------------------------------------------------------------------

/// Valeur JSON telle que le Python la voit : objets dans l'ordre du fichier (une clé répétée garde
/// sa première place et sa dernière valeur), entiers distingués des flottants.
#[derive(Debug, Clone)]
enum J {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// `bool(v)` du Python.
    fn truthy(&self) -> bool {
        match self {
            J::Null => false,
            J::Bool(b) => *b,
            J::Int(n) => *n != 0,
            J::Float(f) => *f != 0.0,
            J::Str(s) => !s.is_empty(),
            J::Arr(a) => !a.is_empty(),
            J::Obj(o) => !o.is_empty(),
        }
    }

    /// `_finite` du Python : nombre fini (entier ou flottant, pas un booléen).
    fn finite(&self) -> Option<f64> {
        match self {
            J::Int(n) => Some(*n as f64),
            J::Float(f) if f.is_finite() => Some(*f),
            _ => None,
        }
    }

    /// `str(v)` du Python (pour un nom de poste qui ne serait pas une chaîne).
    fn py_str(&self) -> String {
        match self {
            J::Str(s) => s.clone(),
            other => other.py_repr(),
        }
    }

    fn py_repr(&self) -> String {
        match self {
            J::Null => "None".into(),
            J::Bool(true) => "True".into(),
            J::Bool(false) => "False".into(),
            J::Int(n) => n.to_string(),
            J::Float(f) => py_float_repr(*f),
            J::Str(s) => {
                let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
                let mut out = String::from(q);
                for c in s.chars() {
                    match c {
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        c if c == q => {
                            out.push('\\');
                            out.push(c);
                        }
                        c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                            let _ = write!(out, "\\x{:02x}", c as u32);
                        }
                        c => out.push(c),
                    }
                }
                out.push(q);
                out
            }
            J::Arr(a) => format!("[{}]", a.iter().map(J::py_repr).collect::<Vec<_>>().join(", ")),
            J::Obj(o) => format!(
                "{{{}}}",
                o.iter().map(|(k, v)| format!("{}: {}", J::Str(k.clone()).py_repr(), v.py_repr())).collect::<Vec<_>>().join(", ")
            ),
        }
    }
}

struct JVisitor;

impl<'de> Visitor<'de> for JVisitor {
    type Value = J;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("une valeur JSON")
    }
    fn visit_unit<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }
    fn visit_none<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<J, E> {
        Ok(J::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<J, E> {
        Ok(J::Int(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<J, E> {
        Ok(J::Int(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<J, E> {
        Ok(J::Float(v))
    }
    fn visit_str<E>(self, v: &str) -> Result<J, E> {
        Ok(J::Str(v.into()))
    }
    fn visit_string<E>(self, v: String) -> Result<J, E> {
        Ok(J::Str(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<J, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element::<J>()? {
            out.push(v);
        }
        Ok(J::Arr(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<J, A::Error> {
        let mut out: Vec<(String, J)> = Vec::new();
        while let Some((k, v)) = map.next_entry::<String, J>()? {
            match out.iter_mut().find(|(key, _)| *key == k) {
                Some(slot) => slot.1 = v,
                None => out.push((k, v)),
            }
        }
        Ok(J::Obj(out))
    }
}

impl<'de> Deserialize<'de> for J {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<J, D::Error> {
        d.deserialize_any(JVisitor)
    }
}

/// Le module `json` du Python accepte `NaN`, `Infinity`, `-Infinity` et les nombres qui débordent
/// (`1e400` → inf) ; `serde_json` non. Hors des chaînes, on les remplace par `null`, que les règles
/// de lecture traitent comme le Python traite un nombre non fini (valeur ignorée).
fn sanitize(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut start = 0; // début du morceau à recopier tel quel
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'N' | b'I' | b'-' if [&b"NaN"[..], b"Infinity", b"-Infinity"].iter().any(|t| b[i..].starts_with(t)) => {
                let len = [&b"NaN"[..], b"Infinity", b"-Infinity"].iter().find(|t| b[i..].starts_with(t)).unwrap().len();
                out.push_str(&text[start..i]);
                out.push_str("null");
                i += len;
                start = i;
            }
            b'-' | b'0'..=b'9' => {
                let j = i + b[i..].iter().take_while(|c| matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')).count();
                if text[i..j].parse::<f64>().is_ok_and(|v| v.is_infinite()) {
                    out.push_str(&text[start..i]);
                    out.push_str("null");
                    start = j;
                }
                i = j;
            }
            _ => i += 1,
        }
    }
    out.push_str(&text[start.min(text.len())..]);
    out
}

/// Exemplaires maximum par amélioration (lecture seulement : les types complets sont dans `timers`).
fn max_of(key: &str) -> i128 {
    if key == "labelPrinter" {
        2
    } else {
        1
    }
}

/// Ancien format (liste) → 1 exemplaire chacune ; nouveau (objet) → entiers > 0 bornés.
fn counts(ups: Option<&J>) -> BTreeMap<String, u32> {
    match ups {
        Some(J::Arr(a)) => a.iter().filter_map(|u| match u { J::Str(s) => Some((s.clone(), 1)), _ => None }).collect(),
        Some(J::Obj(o)) => o
            .iter()
            .filter_map(|(k, v)| match v {
                J::Int(n) if *n > 0 => Some((k.clone(), (*n).min(max_of(k)) as u32)),
                _ => None,
            })
            .collect(),
        _ => BTreeMap::new(),
    }
}

fn station(d: &J) -> Option<Station> {
    let Some(J::Str(id)) = d.get("id") else { return None };
    let Some(J::Str(kind)) = d.get("kind") else { return None };
    if kind != "weed" && kind != "contraband" {
        return None;
    }
    let name = match d.get("name") {
        Some(n) if n.truthy() => n.py_str(),
        _ => id.clone(),
    };
    Some(Station {
        id: id.clone(),
        name,
        kind: kind.clone(),
        upgrades: counts(d.get("upgrades")),
        ends_at: d.get("ends_at").and_then(J::finite),
        notified: d.get("notified").is_some_and(J::truthy),
    })
}

fn floats(d: Option<&J>, strict: bool) -> IndexMap<String, f64> {
    let Some(J::Obj(o)) = d else { return IndexMap::new() };
    o.iter()
        .filter_map(|(k, v)| v.finite().map(|f| (k.clone(), f)))
        .filter(|&(_, f)| if strict { f > 0.0 } else { f >= 0.0 })
        .collect()
}

/// Relit `path`. Jamais d'erreur : fichier absent, vide, corrompu ou d'une autre version → valeurs
/// par défaut ; une entrée abîmée est ignorée, pas tout le fichier.
pub fn load_settings(path: &Path) -> Settings {
    let Ok(text) = std::fs::read_to_string(path) else { return Settings::default() };
    let Ok(raw) = serde_json::from_str::<J>(&sanitize(&text)) else { return Settings::default() };
    if !matches!(raw, J::Obj(_)) {
        return Settings::default();
    }
    let toggle_key = match raw.get("toggle_key") {
        Some(J::Str(k)) if vk_of(k).is_some() => k.clone(),
        _ => DEFAULT_TOGGLE.into(),
    };
    let stations = match raw.get("stations") {
        Some(J::Arr(a)) => a.iter().filter_map(station).collect(),
        _ => Vec::new(),
    };
    let pct_overrides = match raw.get("pct_overrides") {
        Some(J::Obj(o)) => o
            .iter()
            .map(|(k, v)| (k.clone(), floats(Some(v), false)))
            .filter(|(_, f)| !f.is_empty())
            .collect(),
        _ => IndexMap::new(),
    };
    Settings {
        version: VERSION,
        toggle_key,
        show_panel: matches!(raw.get("show_panel"), Some(J::Bool(true))),
        inverse: matches!(raw.get("inverse"), Some(J::Bool(true))),
        frame_style: match raw.get("frame_style") {
            Some(J::Str(k)) => crate::scene::FrameStyle::from_key(k).unwrap_or_default(),
            _ => crate::scene::FrameStyle::default(),
        },
        base_overrides: floats(raw.get("base_overrides"), true),
        pct_overrides,
        stations,
    }
}

// --- écriture -----------------------------------------------------------------------------------

/// `repr(float)` du Python : chiffres les plus courts, notation scientifique hors de [1e-4, 1e16[.
pub(crate) fn py_float_repr(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let e = format!("{v:e}"); // ex. « -1.765812345678e9 », chiffres les plus courts
    let (mant, exp) = e.split_once('e').expect("format {:e}");
    let exp: i32 = exp.parse().expect("exposant");
    let (sign, mant) = mant.strip_prefix('-').map_or(("", mant), |m| ("-", m));
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let body = if (-4..16).contains(&exp) {
        if exp >= 0 {
            let int_len = exp as usize + 1;
            if digits.len() <= int_len {
                format!("{digits}{}.0", "0".repeat(int_len - digits.len()))
            } else {
                format!("{}.{}", &digits[..int_len], &digits[int_len..])
            }
        } else {
            format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
        }
    } else {
        let m = if digits.len() > 1 { format!("{}.{}", &digits[..1], &digits[1..]) } else { digits };
        format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    };
    format!("{sign}{body}")
}

/// Mise en forme de `json.dump(indent=1)` : celle de `serde_json` (indentation d'un espace,
/// `": "`, `{}` et `[]` vides), sauf les flottants, écrits comme `repr` du Python.
struct PyFormatter(serde_json::ser::PrettyFormatter<'static>);

impl serde_json::ser::Formatter for PyFormatter {
    fn write_f64<W: ?Sized + Write>(&mut self, w: &mut W, value: f64) -> io::Result<()> {
        w.write_all(py_float_repr(value).as_bytes())
    }
    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_array(w)
    }
    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array(w)
    }
    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_array_value(w, first)
    }
    fn end_array_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_array_value(w)
    }
    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object(w)
    }
    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object(w)
    }
    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.0.begin_object_key(w, first)
    }
    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.begin_object_value(w)
    }
    fn end_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.0.end_object_value(w)
    }
}

#[derive(Serialize)]
struct FileOut<'a> {
    version: u32,
    toggle_key: &'a str,
    show_panel: bool,
    inverse: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame_style: Option<&'static str>,
    base_overrides: &'a IndexMap<String, f64>,
    pct_overrides: &'a IndexMap<String, IndexMap<String, f64>>,
    stations: Vec<StationOut<'a>>,
}

#[derive(Serialize)]
struct StationOut<'a> {
    id: &'a str,
    name: &'a str,
    kind: &'a str,
    upgrades: &'a BTreeMap<String, u32>, // triées, comme `dict(sorted(...))`
    ends_at: Option<f64>,
    notified: bool,
}

fn to_bytes(s: &Settings) -> Vec<u8> {
    let data = FileOut {
        version: VERSION,
        toggle_key: &s.toggle_key,
        show_panel: s.show_panel,
        inverse: s.inverse,
        frame_style: (s.frame_style != crate::scene::FrameStyle::default()).then(|| s.frame_style.key()),
        base_overrides: &s.base_overrides,
        pct_overrides: &s.pct_overrides,
        stations: s
            .stations
            .iter()
            .map(|st| StationOut {
                id: &st.id,
                name: &st.name,
                kind: &st.kind,
                upgrades: &st.upgrades,
                ends_at: st.ends_at,
                notified: st.notified,
            })
            .collect(),
    };
    let mut out = Vec::new();
    let fmt = PyFormatter(serde_json::ser::PrettyFormatter::with_indent(b" "));
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    data.serialize(&mut ser).expect("écriture en mémoire");
    out
}

/// Fichier temporaire `.settings-*.tmp` créé dans `dir` (jamais un fichier existant).
fn create_temp(dir: &Path) -> io::Result<(PathBuf, std::fs::File)> {
    loop {
        let mut r = [0u8; 6];
        getrandom::fill(&mut r).map_err(|e| io::Error::other(e.to_string()))?;
        let name: String = r.iter().map(|x| format!("{x:02x}")).collect();
        let p = dir.join(format!(".settings-{name}.tmp"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Écriture atomique : un fichier temporaire du même dossier remplace l'ancien d'un coup (jamais de
/// fichier à moitié écrit). En cas d'erreur, le temporaire est effacé.
pub fn save_settings(path: &Path, s: &Settings) -> io::Result<()> {
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let (tmp, mut f) = create_temp(dir)?;
    let res = f.write_all(&to_bytes(s)).and_then(|_| f.flush());
    drop(f);
    let res = res.and_then(|_| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

// --- import depuis l'installation Python ---------------------------------------------------------

/// Résultat de l'import unique des réglages du Python.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    /// `settings.json` existe déjà : rien n'est fait.
    AlreadyThere,
    /// Réglages repris de ce fichier.
    Imported(PathBuf),
    /// Aucun réglage à reprendre : rien n'est écrit.
    Fresh,
}

/// Où chercher les réglages du Python : `<app>/../RobRunHelper/settings.json`, puis
/// `C:\rr\RobRunHelper\settings.json`.
pub fn legacy_candidates(app: &Path) -> Vec<PathBuf> {
    let parent = app.parent().unwrap_or(app);
    vec![parent.join("RobRunHelper").join("settings.json"), PathBuf::from(r"C:\rr\RobRunHelper\settings.json")]
}

/// Au premier lancement : si `own` n'existe pas, le premier candidat existant est relu par
/// [`load_settings`] et écrit dans `own`. Une écriture impossible donne `Fresh` (nouvel essai au
/// lancement suivant).
pub fn import_once(own: &Path, candidates: &[PathBuf]) -> ImportOutcome {
    if own.exists() {
        return ImportOutcome::AlreadyThere;
    }
    for c in candidates {
        if c.is_file() {
            return match save_settings(own, &load_settings(c)) {
                Ok(()) => ImportOutcome::Imported(c.clone()),
                Err(_) => ImportOutcome::Fresh,
            };
        }
    }
    ImportOutcome::Fresh
}
