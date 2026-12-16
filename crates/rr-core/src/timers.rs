//! Timers de la base : tables de weed et établis de contrebande, durées selon les améliorations
//! (portage de `timers.py` et des parties sans Qt de `ui.py`).
//!
//! Les heures sont en secondes Unix (horloge murale), pour que les timers continuent pendant que
//! l'application est fermée.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use indexmap::IndexMap;
use serde_json::Value;

/// Une amélioration posable sur un poste.
#[derive(Debug, Clone, PartialEq)]
pub struct UpgradeSpec {
    /// Clé (`fan`, `labelPrinter`…), telle qu'elle est écrite dans `settings.json`.
    pub key: String,
    /// Nom affiché.
    pub name: String,
    /// Réduction de la durée, en %, par exemplaire.
    pub pct: f64,
    /// Exemplaires maximum sur un poste.
    pub max: u32,
}

/// Un type de poste : « Table weed », « Établi contrebande ».
#[derive(Debug, Clone, PartialEq)]
pub struct KindSpec {
    /// Nom affiché.
    pub label: String,
    /// Durée sans amélioration (s).
    pub base_s: f64,
    /// Améliorations, dans l'ordre de `grow-room.json`.
    pub upgrades: Vec<UpgradeSpec>,
}

impl KindSpec {
    /// Amélioration de clé `key`, si ce type en a une.
    pub fn upgrade(&self, key: &str) -> Option<&UpgradeSpec> {
        self.upgrades.iter().find(|u| u.key == key)
    }
}

/// Contrebande : 30 min par reconditionnement (rapport vidéo, timesaver.gg), Label Printer −15 %
/// chacun, jusqu'à 2 sur un établi (indication du joueur).
fn contraband() -> KindSpec {
    KindSpec {
        label: "Établi contrebande".into(),
        base_s: 1800.0,
        upgrades: vec![UpgradeSpec { key: "labelPrinter".into(), name: "Label Printer".into(), pct: 15.0, max: 2 }],
    }
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("grow-room.json : {msg}"))
}

/// Weed : durée de base et améliorations lues dans `grow-room.json` ; contrebande : valeurs fixes.
pub fn default_kinds(data: &Path) -> io::Result<IndexMap<String, KindSpec>> {
    let text = std::fs::read_to_string(data.join("grow-room.json"))?;
    let gr: Value = serde_json::from_str(&text).map_err(|e| bad(&e.to_string()))?;
    let base_s = gr["cycleSeconds"]["none"].as_f64().ok_or_else(|| bad("cycleSeconds.none absent"))?;
    let list = gr["upgrades"].as_array().ok_or_else(|| bad("upgrades absent"))?;
    let mut upgrades = Vec::with_capacity(list.len());
    for u in list {
        let key = u["id"].as_str().ok_or_else(|| bad("amélioration sans id"))?;
        let name = u["name"].as_str().ok_or_else(|| bad("amélioration sans nom"))?;
        let pct = u["growthSpeedPct"].as_f64().ok_or_else(|| bad("amélioration sans growthSpeedPct"))?;
        upgrades.push(UpgradeSpec { key: key.into(), name: name.into(), pct, max: 1 });
    }
    let weed = KindSpec { label: "Table weed".into(), base_s, upgrades };
    Ok(IndexMap::from([("weed".to_string(), weed), ("contraband".to_string(), contraband())]))
}

/// `round(x, n)` du Python : arrondi décimal exact de la valeur binaire.
pub(crate) fn py_round(x: f64, digits: usize) -> f64 {
    format!("{x:.digits$}").parse().unwrap_or(x)
}

/// Durée = base × (1 − somme des % × exemplaires / 100), arrondie au millième, jamais moins d'une
/// seconde. Les améliorations inconnues du type sont ignorées.
pub fn duration_s(spec: &KindSpec, ups: &BTreeMap<String, u32>) -> f64 {
    let pct: f64 = ups
        .iter()
        .filter(|(_, &n)| n > 0)
        .filter_map(|(k, &n)| spec.upgrade(k).map(|u| u.pct * f64::from(n.min(u.max))))
        .sum();
    py_round(spec.base_s * (1.0 - pct / 100.0), 3).max(1.0)
}

/// Un poste de la base.
#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    /// Identifiant (8 caractères hexadécimaux pour un poste créé ici).
    pub id: String,
    /// Nom affiché, modifiable.
    pub name: String,
    /// Type (`weed` ou `contraband`).
    pub kind: String,
    /// Amélioration → exemplaires posés.
    pub upgrades: BTreeMap<String, u32>,
    /// Heure de fin (secondes Unix), `None` = arrêté.
    pub ends_at: Option<f64>,
    /// Bip déjà joué (ou fin constatée au démarrage).
    pub notified: bool,
}

/// État d'un poste à un instant donné.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StationState {
    /// Arrêté.
    Idle,
    /// Compte à rebours en cours.
    Running,
    /// Fini.
    Ready,
}

/// Les postes et leurs types. Un identifiant inconnu est ignoré (aucune panique).
#[derive(Debug, Clone)]
pub struct Board {
    /// Types de postes (durées éventuellement corrigées par l'utilisateur).
    pub kinds: IndexMap<String, KindSpec>,
    /// Postes, dans l'ordre d'affichage.
    pub stations: Vec<Station>,
}

fn new_id() -> String {
    let mut b = [0u8; 4];
    if getrandom::fill(&mut b).is_err() {
        // sans source d'aléa, l'horloge suffit à distinguer deux postes créés à la main
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        b = (t.as_nanos() as u32).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Board {
    /// Tableau des postes.
    pub fn new(kinds: IndexMap<String, KindSpec>, stations: Vec<Station>) -> Board {
        Board { kinds, stations }
    }

    fn get(&self, sid: &str) -> Option<&Station> {
        self.stations.iter().find(|s| s.id == sid)
    }

    fn get_mut(&mut self, sid: &str) -> Option<&mut Station> {
        self.stations.iter_mut().find(|s| s.id == sid)
    }

    /// Ajoute un poste de type `kind`, nommé « {label} {n} » au plus petit `n` libre.
    pub fn add(&mut self, kind: &str) -> &Station {
        let label = self.kinds.get(kind).map_or(kind, |k| k.label.as_str());
        let mut n = 1;
        while self.stations.iter().any(|s| s.name == format!("{label} {n}")) {
            n += 1;
        }
        let st = Station {
            id: new_id(),
            name: format!("{label} {n}"),
            kind: kind.into(),
            upgrades: BTreeMap::new(),
            ends_at: None,
            notified: false,
        };
        self.stations.push(st);
        self.stations.last().expect("poste ajouté")
    }

    /// Retire le poste.
    pub fn remove(&mut self, sid: &str) {
        self.stations.retain(|s| s.id != sid);
    }

    /// Renomme le poste.
    pub fn rename(&mut self, sid: &str, name: &str) {
        if let Some(s) = self.get_mut(sid) {
            s.name = name.into();
        }
    }

    /// Nombre d'exemplaires posés, borné à 0..max (0 retire la clé) ; s'applique au prochain départ.
    pub fn set_upgrade_count(&mut self, sid: &str, key: &str, n: i64) -> u32 {
        let Some(kind) = self.get(sid).map(|s| s.kind.clone()) else { return 0 };
        let Some(top) = self.kinds.get(&kind).and_then(|k| k.upgrade(key)).map(|u| u.max) else { return 0 };
        let n = n.clamp(0, i64::from(top)) as u32;
        let st = self.get_mut(sid).expect("poste vérifié");
        if n > 0 {
            st.upgrades.insert(key.into(), n);
        } else {
            st.upgrades.remove(key);
        }
        n
    }

    /// 0 → 1 → … → max → 0 (un clic sur la pastille).
    pub fn cycle_upgrade(&mut self, sid: &str, key: &str) -> u32 {
        let Some(st) = self.get(sid) else { return 0 };
        let Some(top) = self.kinds.get(&st.kind).and_then(|k| k.upgrade(key)).map(|u| u.max) else { return 0 };
        let cur = st.upgrades.get(key).copied().unwrap_or(0);
        self.set_upgrade_count(sid, key, i64::from((cur + 1) % (top + 1)))
    }

    /// Durée d'un cycle du poste avec ses améliorations actuelles (0 si poste ou type inconnu).
    pub fn duration(&self, sid: &str) -> f64 {
        self.get(sid)
            .and_then(|s| self.kinds.get(&s.kind).map(|k| duration_s(k, &s.upgrades)))
            .unwrap_or(0.0)
    }

    /// Lance le compte à rebours à `now`.
    pub fn start(&mut self, sid: &str, now: f64) {
        let d = self.duration(sid);
        if let Some(s) = self.get_mut(sid) {
            s.ends_at = Some(now + d);
            s.notified = false;
        }
    }

    /// Arrête le poste.
    pub fn reset(&mut self, sid: &str) {
        if let Some(s) = self.get_mut(sid) {
            s.ends_at = None;
            s.notified = false;
        }
    }

    /// État du poste à `now`.
    pub fn state(&self, sid: &str, now: f64) -> StationState {
        match self.get(sid).and_then(|s| s.ends_at) {
            None => StationState::Idle,
            Some(end) if now >= end => StationState::Ready,
            Some(_) => StationState::Running,
        }
    }

    /// Secondes restantes (0 à l'arrêt ou fini).
    pub fn remaining(&self, sid: &str, now: f64) -> f64 {
        self.get(sid).and_then(|s| s.ends_at).map_or(0.0, |end| (end - now).max(0.0))
    }

    /// Postes qui viennent de finir (à signaler d'un bip) ; chacun n'est rendu qu'une fois.
    pub fn tick(&mut self, now: f64) -> Vec<String> {
        let mut done = Vec::new();
        for s in &mut self.stations {
            if !s.notified && s.ends_at.is_some_and(|end| now >= end) {
                s.notified = true;
                done.push(s.id.clone());
            }
        }
        done
    }

    /// Au démarrage : les timers finis pendant que l'appli était fermée sont « Prêt », sans bip.
    pub fn mark_finished_silently(&mut self, now: f64) {
        for s in &mut self.stations {
            if s.ends_at.is_some_and(|end| now >= end) {
                s.notified = true;
            }
        }
    }
}

/// `"h:mm:ss"` s'il y a des heures, sinon `"mm:ss"` (secondes arrondies comme le Python).
pub fn fmt_duration(s: f64) -> String {
    let s = s.round_ties_even() as i64;
    let (h, rem) = (s.div_euclid(3600), s.rem_euclid(3600));
    let (m, sec) = (rem / 60, rem % 60);
    if h != 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m:02}:{sec:02}")
    }
}

/// Ce qu'affiche la carte d'un poste.
#[derive(Debug, Clone, PartialEq)]
pub struct CardView {
    /// Durée d'un cycle avec les améliorations actuelles.
    pub duration: String,
    /// `"—"` à l'arrêt, `"PRÊT"` fini, sinon le compte à rebours.
    pub status: String,
    /// Part écoulée, bornée à 0..1.
    pub progress: f32,
    /// Fini.
    pub ready: bool,
}

/// Carte du poste `sid` à `now`.
pub fn card_view(b: &Board, sid: &str, now: f64) -> CardView {
    let total = b.duration(sid);
    let duration = fmt_duration(total);
    match b.state(sid, now) {
        StationState::Idle => CardView { duration, status: "—".into(), progress: 0.0, ready: false },
        StationState::Ready => CardView { duration, status: "PRÊT".into(), progress: 1.0, ready: true },
        StationState::Running => {
            let left = b.remaining(sid, now);
            // durée corrigée après le départ : la part écoulée reste bornée à 0–100 %
            let progress = if total > 0.0 { (1.0 - left / total).clamp(0.0, 1.0) as f32 } else { 0.0 };
            CardView { duration, status: fmt_duration(left), progress, ready: false }
        }
    }
}

/// Surcharges de durée et de pourcentage
/// `(type → durée de base en s, type → amélioration → %)`.
pub type Overrides = (IndexMap<String, f64>, IndexMap<String, IndexMap<String, f64>>);

/// Boîte « Durées » : seulement ce qui diffère des valeurs par défaut. `base_min` = durée de base
/// saisie par type (minutes), `pct` = pourcentage saisi par (type, amélioration) ; une saisie
/// absente compte comme la valeur par défaut.
pub fn overrides_from(
    defaults: &IndexMap<String, KindSpec>,
    base_min: &IndexMap<String, f64>,
    pct: &IndexMap<(String, String), f64>,
) -> Overrides {
    let mut base = IndexMap::new();
    let mut pcts: IndexMap<String, IndexMap<String, f64>> = IndexMap::new();
    for (key, spec) in defaults {
        if let Some(&m) = base_min.get(key) {
            let v = py_round(m * 60.0, 1);
            if (v - spec.base_s).abs() > 0.5 {
                base.insert(key.clone(), v);
            }
        }
        for u in &spec.upgrades {
            if let Some(&q) = pct.get(&(key.clone(), u.key.clone())) {
                if (q - u.pct).abs() > 1e-6 {
                    pcts.entry(key.clone()).or_default().insert(u.key.clone(), q);
                }
            }
        }
    }
    (base, pcts)
}
