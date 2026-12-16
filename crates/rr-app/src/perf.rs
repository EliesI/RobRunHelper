//! Mesures de performance (`--perf`) : chaque fil envoie ses durées par un [`PerfTx`], muet sans
//! l'option ; un fil `perf` les agrège ([`Stats`]) et relève le CPU du processus chaque période,
//! rangé selon que des cadres sont affichés ou non.

use std::collections::BTreeMap;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};

/// Une mesure : nom et durée (ms, ou % d'un cœur pour le CPU).
pub type Sample = (&'static str, f32);

/// Pas une mesure : état de la machine (1 : cadres affichés, 0 : rien), envoyé par le fil
/// d'analyse pour ranger le CPU en `cpu.ouvert` ou `cpu.ferme`.
pub const PHASE: &str = "phase";

/// Émetteur de mesures ; [`PerfTx::off`] n'envoie rien.
#[derive(Clone, Debug, Default)]
pub struct PerfTx {
    tx: Option<Sender<Sample>>,
}

impl PerfTx {
    /// Muet (usage normal).
    pub fn off() -> PerfTx {
        PerfTx { tx: None }
    }

    /// Mesures envoyées à `tx`.
    pub fn on(tx: Sender<Sample>) -> PerfTx {
        PerfTx { tx: Some(tx) }
    }

    /// Vrai si les mesures sont relevées.
    pub fn active(&self) -> bool {
        self.tx.is_some()
    }

    pub fn record(&self, name: &'static str, ms: f32) {
        if let Some(tx) = &self.tx {
            let _ = tx.send((name, ms));
        }
    }
}

/// Valeurs relevées, par mesure.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    values: BTreeMap<&'static str, Vec<f32>>,
}

impl Stats {
    pub fn push(&mut self, name: &'static str, v: f32) {
        self.values.entry(name).or_default().push(v);
    }

    pub fn count(&self, name: &str) -> usize {
        self.values.get(name).map_or(0, Vec::len)
    }

    fn sorted(&self, name: &str) -> Option<Vec<f32>> {
        let mut v = self.values.get(name)?.clone();
        if v.is_empty() {
            return None;
        }
        v.sort_by(f32::total_cmp);
        Some(v)
    }

    /// Médiane (moyenne des deux du milieu pour un nombre pair).
    pub fn median(&self, name: &str) -> Option<f32> {
        let v = self.sorted(name)?;
        let n = v.len();
        Some(if n % 2 == 1 {
            v[n / 2]
        } else {
            (v[n / 2 - 1] + v[n / 2]) / 2.0
        })
    }

    /// 95ᵉ centile (rang le plus proche : la ⌈0,95·n⌉ᵉ valeur).
    pub fn p95(&self, name: &str) -> Option<f32> {
        let v = self.sorted(name)?;
        let k = ((0.95 * v.len() as f64).ceil() as usize).clamp(1, v.len());
        Some(v[k - 1])
    }

    pub fn max(&self, name: &str) -> Option<f32> {
        self.sorted(name).and_then(|v| v.last().copied())
    }

    /// Une ligne par mesure : `nom : n=… médiane=… p95=… max=…`.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        for name in self.values.keys() {
            if let (Some(m), Some(p), Some(x)) = (self.median(name), self.p95(name), self.max(name))
            {
                out.push_str(&format!(
                    "{name} : n={} médiane={m:.1} p95={p:.1} max={x:.1}\n",
                    self.count(name)
                ));
            }
        }
        out
    }
}

/// Le fil `perf` en marche.
pub struct PerfRun {
    stop: Sender<()>,
    handle: Option<JoinHandle<Stats>>,
}

impl PerfRun {
    /// Arrête le fil et rend tout ce qu'il a relevé.
    pub fn finish(mut self) -> Stats {
        let _ = self.stop.send(());
        self.handle
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    }
}

/// Lance le fil `perf` : agrège les mesures reçues et, chaque `every`, le CPU du processus
/// (`cpu()` en secondes cumulées) en % d'un cœur, rangé selon la dernière [`PHASE`] reçue.
pub fn start(cpu: Box<dyn Fn() -> f64 + Send>, every: Duration) -> (PerfTx, PerfRun) {
    let (tx, rx): (Sender<Sample>, Receiver<Sample>) = unbounded();
    let (stop, stop_rx) = bounded::<()>(1);
    let handle = std::thread::Builder::new()
        .name("perf".into())
        .spawn(move || {
            let mut stats = Stats::default();
            let mut open = false;
            let mut last = (Instant::now(), cpu());
            let first = last;
            let mut next = Instant::now() + every;
            loop {
                if stop_rx.try_recv().is_ok() {
                    break;
                }
                match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok((PHASE, v)) => open = v > 0.5,
                    Ok((name, v)) => stats.push(name, v),
                    Err(RecvTimeoutError::Timeout) => {
                        let (t, c) = (Instant::now(), cpu());
                        let dt = t.duration_since(last.0).as_secs_f64();
                        if dt > 0.0 {
                            let pct = ((c - last.1) / dt * 100.0) as f32;
                            stats.push(if open { "cpu.ouvert" } else { "cpu.ferme" }, pct);
                        }
                        last = (t, c);
                        next = t + every;
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        let _ = stop_rx.recv();
                        break;
                    }
                }
            }
            // mesures arrivées avant l'arrêt
            for (name, v) in rx.try_iter() {
                if name != PHASE {
                    stats.push(name, v);
                }
            }
            // ms de CPU du processus et ms écoulées, pour rapporter les `fil.*` à la session
            stats.push("fil.total", ((cpu() - first.1) * 1000.0) as f32);
            stats.push("durée", first.0.elapsed().as_secs_f32() * 1000.0);
            stats
        })
        .ok();
    (
        PerfTx::on(tx),
        PerfRun { stop, handle },
    )
}

/// Seuils de la spec (§2) et du plan : (mesure, statistique, limite).
pub const THRESHOLDS: [(&str, &str, f32); 6] = [
    ("analyse.premiere", "médiane", 150.0),
    ("analyse.suivante", "médiane", 10.0),
    ("capture.region", "médiane", 3.0),
    ("latence.suivi", "p95", 16.0),
    ("cpu.ferme", "médiane", 2.0),
    ("cpu.ouvert", "médiane", 15.0),
];

/// Une ligne par seuil : `OK`, `ÉCHEC` ou `?` (aucune mesure), la valeur et la limite.
pub fn verdicts(s: &Stats) -> String {
    let mut out = String::new();
    for (name, stat, limit) in THRESHOLDS {
        let v = if stat == "p95" {
            s.p95(name)
        } else {
            s.median(name)
        };
        let line = match v {
            Some(v) if v <= limit => format!("OK    {name} {stat} {v:.1} ≤ {limit}"),
            Some(v) => format!("ÉCHEC {name} {stat} {v:.1} > {limit}"),
            None => format!("?     {name} {stat} (aucune mesure) ≤ {limit}"),
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// Lance le fil `key` sans son préfixe `fil.` (`fil.capture` → `capture`) ; à sa fin, enregistre
/// le CPU qu'il a consommé (`cpu()`, lu dans le fil, en s) sous `key`, en ms.
pub fn spawn_measured(
    key: &'static str,
    perf: PerfTx,
    cpu: impl Fn() -> f64 + Send + 'static,
    f: impl FnOnce() + Send + 'static,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(key.trim_start_matches("fil.").into())
        .spawn(move || {
            f();
            perf.record(key, (cpu() * 1000.0) as f32);
        })
        .ok()
}
