//! Fenêtre principale (portage de `ui.HelperWindow`) : en-tête (titre, état de l'overlay,
//! interrupteur, touche) et trois onglets, Overlay, Timers et Sets ; plus la fenêtre d'aperçu.
//!
//! `HelperApp` ne parle aux fils que par le [`Hub`] et ne reçoit d'eux que des [`UiMsg`] ; les
//! réglages lui appartiennent et sont enregistrés à chaque modification, comme le Python.

pub mod theme;
pub mod widgets;

pub mod demo;
pub mod dialogs;
pub mod sets_tab;

mod overlay_tab;
mod preview;
mod timers_tab;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use egui::{
    Align, CentralPanel, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Pos2, Rect,
    RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use indexmap::IndexMap;
use rr_core::annotate::Shown;
use rr_core::consts::{BEEP_GAP_MS, KEY_POLL_MS, LOG_LINES};
use rr_core::keys::{Capture, KeyCapture};
use rr_core::origins::Origin;
use rr_core::sets::{sets_view, SetCard, SetsMemory};
use rr_core::settings::{apply_overrides, save_settings, vk_of, Settings};
use rr_core::timers::{overrides_from, Board, KindSpec};
use rr_vision::Catalog;

use crate::msg::{Ctl, DispMsg, Hub, KeyCmd, UiMsg};
use crate::runtime::Runtime;
use dialogs::{DurationsForm, KeyDialog, KEY_PROMPT, KEY_REFUSED};
use theme::{COLORS, PX_H1, PX_SMALL};
use widgets::Icon;

/// Onglet affiché.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overlay,
    Timers,
    Sets,
}

/// Lecture de l'état d'une touche (code virtuel), partageable entre fils.
pub type ReadKey = Arc<dyn Fn(u16) -> bool + Send + Sync>;
/// Horloge murale (secondes Unix), partageable entre fils.
pub type Wall = Arc<dyn Fn() -> f64 + Send + Sync>;

/// Ce dont l'interface a besoin.
pub struct AppCfg {
    pub hub: Hub,
    pub rx: Receiver<UiMsg>,
    pub settings: Settings,
    /// `settings.json`, réécrit à chaque modification.
    pub settings_path: PathBuf,
    /// Types de postes par défaut (sans les durées corrigées).
    pub kinds: IndexMap<String, KindSpec>,
    /// Postes, relus des réglages.
    pub board: Board,
    pub cat: Arc<Catalog>,
    pub origins: Arc<HashMap<String, Origin>>,
    /// Dossier des polices de Windows (Segoe UI, Consolas), s'il existe.
    pub system_fonts: Option<PathBuf>,
    /// Un bip (fin d'un timer).
    pub beep: Arc<dyn Fn() + Send + Sync>,
    /// État d'une touche (code virtuel) : boîte « Touche de l'overlay ».
    pub read_key: ReadKey,
    /// Heure murale (secondes Unix) : les timers continuent appli fermée.
    pub wall: Wall,
}

/// Délai accordé aux fils pour finir à la fermeture.
pub const STOP_TIMEOUT: Duration = Duration::from_millis(1500);

/// La fenêtre principale.
pub struct HelperApp {
    hub: Hub,
    rx: Receiver<UiMsg>,
    settings: Settings,
    settings_path: PathBuf,
    default_kinds: IndexMap<String, KindSpec>,
    board: Board,
    cat: Arc<Catalog>,
    origins: Arc<HashMap<String, Origin>>,
    system_fonts: Option<PathBuf>,
    beep: Arc<dyn Fn() + Send + Sync>,
    read_key: ReadKey,
    wall: Wall,
    themed: bool,
    tab: Tab,
    enabled: bool,
    excluded: bool,
    log: VecDeque<String>,
    preview: Option<preview::Preview>,
    /// Dernier panneau non vide et ses cartes.
    sets: SetsMemory,
    cards: Vec<SetCard>,
    key_dialog: Option<KeyDialog>,
    durations: Option<DurationsForm>,
    /// Noms des postes en cours de saisie.
    names: HashMap<String, String>,
    /// Dernier coffre où quelque chose était encadré : (objets encadrés, sets concernés).
    last_chest: Option<(usize, usize)>,
}

impl HelperApp {
    pub fn new(cfg: AppCfg) -> HelperApp {
        let mut board = cfg.board;
        board.kinds = apply_overrides(&cfg.kinds, &cfg.settings);
        HelperApp {
            hub: cfg.hub,
            rx: cfg.rx,
            settings: cfg.settings,
            settings_path: cfg.settings_path,
            default_kinds: cfg.kinds,
            board,
            cat: cfg.cat,
            origins: cfg.origins,
            system_fonts: cfg.system_fonts,
            beep: cfg.beep,
            read_key: cfg.read_key,
            wall: cfg.wall,
            themed: false,
            tab: Tab::Overlay,
            enabled: true,
            excluded: true,
            log: VecDeque::with_capacity(LOG_LINES),
            preview: None,
            sets: SetsMemory::default(),
            cards: Vec::new(),
            key_dialog: None,
            durations: None,
            names: HashMap::new(),
            last_chest: None,
        }
    }

    /// Applique le thème (fait aussi à la première image s'il ne l'a pas été).
    pub fn apply_theme(&mut self, ctx: &egui::Context) {
        theme::apply(ctx, self.system_fonts.as_deref());
        self.themed = true;
    }

    // --- état lisible (tests, main) --------------------------------------------------------

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn select_tab(&mut self, tab: Tab) {
        self.tab = tab;
    }

    /// Overlay actif (affiché dans l'en-tête).
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Exclusion des captures accordée (vrai tant que le fil d'affichage n'a rien dit).
    pub fn excluded(&self) -> bool {
        self.excluded
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    /// Lignes du journal, « HH:MM:SS  texte », de la plus ancienne à la plus récente.
    pub fn log_lines(&self) -> Vec<String> {
        self.log.iter().cloned().collect()
    }

    /// Ajoute une ligne au journal (au plus `LOG_LINES` lignes gardées).
    pub fn log(&mut self, text: &str) {
        if self.log.len() >= LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(format!("{}  {text}", chrono::Local::now().format("%H:%M:%S")));
    }

    pub fn preview_open(&self) -> bool {
        self.preview.is_some()
    }

    pub fn preview_has_image(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| p.has_image())
    }

    // --- actions de l'onglet Overlay --------------------------------------------------------

    /// Clic sur l'interrupteur de l'en-tête : le fil des touches diffuse la bascule (et l'écrit au
    /// journal) comme pour la touche.
    pub fn set_enabled_clicked(&mut self, on: bool) {
        self.enabled = on;
        let _ = self.hub.keys.send(KeyCmd::SetEnabled(on));
    }

    /// Panneau des sets à côté du coffre.
    pub fn set_panel(&mut self, on: bool) {
        self.settings.show_panel = on;
        let _ = self.hub.disp.send(DispMsg::Panel(on));
        self.save();
    }

    /// Mode inverse : cadres rouges sur ce qui ne sert à aucun set.
    pub fn set_inverse(&mut self, on: bool) {
        self.settings.inverse = on;
        let _ = self.hub.disp.send(DispMsg::Inverse(on));
        self.log(if on {
            "Mode inverse : cadres rouges sur ce qu'on peut jeter."
        } else {
            "Mode normal : cadres des sets."
        });
        self.save();
    }

    /// Façon de marquer les objets (liseré fin, halo intérieur ou point).
    pub fn set_frame_style(&mut self, style: rr_core::scene::FrameStyle) {
        self.settings.frame_style = style;
        let _ = self.hub.disp.send(DispMsg::Style(style));
        self.log(&format!("Cadres : {}.", style.label().to_lowercase()));
        self.save();
    }

    /// Nouvelle touche de bascule (nom de `KEY_NAMES` ; F8 et les noms inconnus sont ignorés).
    pub fn set_toggle_key(&mut self, name: &str) {
        let Some(vk) = vk_of(name) else { return };
        self.settings.toggle_key = name.to_string();
        let _ = self.hub.keys.send(KeyCmd::SetVk(vk));
        self.save();
    }

    /// Ouvre la fenêtre d'aperçu (ou la ramène devant si elle l'est déjà).
    pub fn open_preview(&mut self) {
        if let Some(p) = &mut self.preview {
            p.raise();
            return;
        }
        self.preview = Some(preview::Preview::default());
        let _ = self.hub.ctl.send(Ctl::Preview(true));
        self.log("Aperçu ouvert : à partager comme application dans Discord (fenêtre « ROB RUN Helper — aperçu »).");
    }

    /// Ferme la fenêtre d'aperçu : le fil d'analyse n'en produit plus.
    pub fn close_preview(&mut self) {
        if self.preview.take().is_some() {
            let _ = self.hub.ctl.send(Ctl::Preview(false));
        }
    }

    /// Ouvre la boîte « Touche de l'overlay » (les touches déjà enfoncées sont ignorées).
    pub fn open_key_dialog(&mut self) {
        let read = self.read_key.clone();
        self.key_dialog = Some(KeyDialog {
            capture: KeyCapture::new(&|vk| read(vk)),
            text: KEY_PROMPT,
            last_poll: None,
        });
    }

    /// Texte de la boîte « Touche de l'overlay », si elle est ouverte.
    pub fn key_dialog_text(&self) -> Option<&'static str> {
        self.key_dialog.as_ref().map(|d| d.text)
    }

    /// Une lecture des touches pour la boîte (toutes les `KEY_POLL_MS` pendant qu'elle est
    /// ouverte) : touche autorisée → choisie ; F8 → refus affiché ; Échap → annulé.
    pub fn poll_key_dialog(&mut self) {
        let read = self.read_key.clone();
        let Some(d) = &mut self.key_dialog else { return };
        d.last_poll = Some(Instant::now());
        match d.capture.poll(&|vk| read(vk)) {
            Some(Capture::Key(name)) => {
                self.key_dialog = None;
                self.set_toggle_key(name);
            }
            Some(Capture::Refused) => d.text = KEY_REFUSED,
            Some(Capture::Cancelled) => self.key_dialog = None,
            None => {}
        }
    }

    // --- onglet Timers ---------------------------------------------------------------------

    /// Ajoute un poste ; rend son identifiant.
    pub fn add_station(&mut self, kind: &str) -> String {
        let id = self.board.add(kind).id.clone();
        self.save();
        id
    }

    pub fn remove_station(&mut self, sid: &str) {
        self.board.remove(sid);
        self.names.remove(sid);
        self.save();
    }

    /// Renomme un poste (espaces retirés ; un nom vide est ignoré).
    pub fn rename_station(&mut self, sid: &str, name: &str) {
        let name = name.trim();
        if !name.is_empty() {
            self.board.rename(sid, name);
            self.save();
        }
    }

    /// Exemplaires d'une amélioration (pastille), pris en compte au prochain départ.
    pub fn set_upgrade_count(&mut self, sid: &str, key: &str, n: u32) {
        self.board.set_upgrade_count(sid, key, i64::from(n));
        self.save();
    }

    pub fn start_station(&mut self, sid: &str) {
        self.board.start(sid, (self.wall)());
        self.save();
    }

    pub fn reset_station(&mut self, sid: &str) {
        self.board.reset(sid);
        self.save();
    }

    /// Durées saisies dans la boîte « Durées » : seules les valeurs qui diffèrent des valeurs par
    /// défaut sont gardées.
    pub fn apply_durations(&mut self, base_min: &IndexMap<String, f64>, pct: &IndexMap<(String, String), f64>) {
        let (base, pcts) = overrides_from(&self.default_kinds, base_min, pct);
        self.settings.base_overrides = base;
        self.settings.pct_overrides = pcts;
        self.board.kinds = apply_overrides(&self.default_kinds, &self.settings);
        self.save();
    }

    /// Ouvre la boîte « Durées » avec les durées actuelles.
    pub fn open_durations(&mut self) {
        self.durations = Some(DurationsForm::from_kinds(&apply_overrides(&self.default_kinds, &self.settings)));
    }

    /// Valeurs saisies dans la boîte « Durées », si elle est ouverte.
    pub fn durations_form_mut(&mut self) -> Option<&mut DurationsForm> {
        self.durations.as_mut()
    }

    /// « Valeurs par défaut » : la boîte reprend les durées de base.
    pub fn durations_reset(&mut self) {
        if self.durations.is_some() {
            self.durations = Some(DurationsForm::from_kinds(&self.default_kinds));
        }
    }

    /// OK : applique les valeurs saisies et ferme la boîte.
    pub fn durations_ok(&mut self) {
        if let Some(f) = self.durations.take() {
            self.apply_durations(&f.base, &f.pct);
        }
    }

    /// Annuler : ferme la boîte sans rien changer.
    pub fn durations_cancel(&mut self) {
        self.durations = None;
    }

    /// Chaque seconde : les postes qui viennent de finir sonnent (un bip chacun, espacés de
    /// `BEEP_GAP_MS` : sous Windows un bip immédiat coupe le précédent), puis les réglages sont
    /// enregistrés. Rend le nombre de fins.
    pub fn tick(&mut self, now_wall: f64) -> usize {
        let done = self.board.tick(now_wall);
        let n = done.len();
        if n > 0 {
            let beep = self.beep.clone();
            let _ = std::thread::Builder::new().name("bip".into()).spawn(move || {
                for i in 0..n {
                    if i > 0 {
                        std::thread::sleep(Duration::from_millis(BEEP_GAP_MS));
                    }
                    beep();
                }
            });
            self.save();
        }
        n
    }

    // --- onglet Sets -----------------------------------------------------------------------

    /// Texte d'aide en tête de l'onglet Sets.
    pub fn sets_hint(&self) -> &'static str {
        if self.sets.panel().is_empty() {
            sets_tab::HINT_EMPTY
        } else {
            sets_tab::HINT_RESULT
        }
    }

    /// Résultat d'une analyse : l'onglet Sets garde le dernier panneau non vide.
    pub fn offer_sets(&mut self, s: Arc<Shown>) {
        if !s.annotations.is_empty() {
            self.last_chest = Some((s.annotations.len(), s.panel.len()));
        }
        if self.sets.offer(&s) {
            self.cards = sets_view(self.sets.panel(), &self.cat, &self.origins);
        }
    }

    /// Dernier coffre où quelque chose était encadré : (objets encadrés, sets concernés).
    pub fn last_chest(&self) -> Option<(usize, usize)> {
        self.last_chest
    }

    pub fn catalog(&self) -> &Catalog {
        &self.cat
    }

    /// Sets du dernier coffre non vide, les plus complets en premier.
    pub fn set_cards(&self) -> &[SetCard] {
        &self.cards
    }

    /// Fermeture de la fenêtre : réglages enregistrés, aperçu fermé, fils arrêtés (au plus
    /// `STOP_TIMEOUT`). Vrai si tous les fils ont fini à temps.
    pub fn on_close(&mut self, rt: Runtime) -> bool {
        self.save();
        self.close_preview();
        rt.stop(STOP_TIMEOUT)
    }

    // --- commun ----------------------------------------------------------------------------

    /// Enregistre les réglages (postes compris) ; un échec est écrit au journal.
    fn save(&mut self) {
        self.settings.stations = self.board.stations.clone();
        if let Err(e) = save_settings(&self.settings_path, &self.settings) {
            self.log(&format!("Réglages non enregistrés : {e}"));
        }
    }

    /// Messages des fils.
    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                UiMsg::Log(t) => self.log(&t),
                UiMsg::Enabled(on) => self.enabled = on,
                UiMsg::Sets(s) => self.offer_sets(s),
                UiMsg::Preview(img) => {
                    if let Some(p) = &mut self.preview {
                        p.set_image(ctx, &img);
                    }
                }
                UiMsg::Excluded(ok) => self.excluded = ok,
            }
        }
    }

    /// Une image complète de l'interface.
    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.themed {
            self.apply_theme(&ctx);
        }
        self.drain(&ctx);
        self.tick((self.wall)());
        // les comptes à rebours avancent même sans événement
        ctx.request_repaint_after(Duration::from_secs(1));
        if let Some(d) = &self.key_dialog {
            let every = Duration::from_millis(KEY_POLL_MS);
            if d.last_poll.is_none_or(|t| t.elapsed() >= every) {
                self.poll_key_dialog();
            }
            ctx.request_repaint_after(every);
        }

        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
            let full = ui.max_rect();
            widgets::background(ui.painter(), full);
            let inner = full.shrink(20.0);
            let side = Rect::from_min_size(inner.min, Vec2::new(SIDEBAR_W, inner.height()));
            let main = Rect::from_min_max(Pos2::new(side.right() + 20.0, inner.top()), inner.max);
            self.sidebar(ui, side);
            let mut ui = ui.new_child(UiBuilder::new().max_rect(main).layout(Layout::top_down(Align::Min)));
            ui.spacing_mut().item_spacing = Vec2::splat(GAP);
            match self.tab {
                Tab::Overlay => overlay_tab::show(self, &mut ui),
                Tab::Timers => timers_tab::show(self, &mut ui),
                Tab::Sets => sets_tab::show(self, &mut ui),
            }
        });

        if let Some(p) = &mut self.preview {
            if p.show(&ctx) {
                self.close_preview();
            }
        }
        dialogs::show_key(self, &ctx);
        dialogs::show_durations(self, &ctx);
    }

    /// Barre latérale : logo, écrans, et en bas l'état de l'overlay avec sa touche (clic =
    /// bascule).
    fn sidebar(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        p.rect(r, CornerRadius::same(20), COLORS.card, Stroke::new(1.0, COLORS.border), StrokeKind::Inside);
        let cx = r.center().x;
        widgets::logo(&p, Rect::from_center_size(Pos2::new(cx, r.top() + 36.0), Vec2::splat(40.0)), true);
        let mut y = r.top() + 84.0;
        for (tab, icon, name) in [(Tab::Overlay, Icon::Overlay, "Overlay"), (Tab::Timers, Icon::Timer, "Timers"), (Tab::Sets, Icon::Sets, "Sets")] {
            let rect = Rect::from_center_size(Pos2::new(cx, y + 24.0), Vec2::splat(48.0));
            let resp = ui.interact(rect, egui::Id::unique(("rr-ecran", name)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, self.tab == tab, name));
            let selected = self.tab == tab;
            let color = if selected {
                p.add(egui::epaint::Shadow { offset: [0, 0], blur: 18, spread: 0, color: widgets::alpha(COLORS.accent, 80) }.as_shape(rect, CornerRadius::same(14)));
                p.rect(rect, CornerRadius::same(14), widgets::alpha(COLORS.accent, 46), Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 170, 255, 90)), StrokeKind::Inside);
                Color32::from_rgb(0x8f, 0xb4, 0xff)
            } else if resp.hovered() {
                p.rect_filled(rect, CornerRadius::same(14), Color32::from_white_alpha(10));
                COLORS.soft
            } else {
                Color32::from_rgb(0x7e, 0x8a, 0xa6)
            };
            widgets::draw_icon(&p, Rect::from_center_size(rect.center(), Vec2::splat(22.0)), icon, color, 2.0);
            if resp.on_hover_text(name).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.tab = tab;
            }
            y += 58.0;
        }

        // en bas : état de l'overlay et sa touche
        let key = self.settings.toggle_key.clone();
        let zone = Rect::from_min_max(Pos2::new(r.left() + 6.0, r.bottom() - 78.0), Pos2::new(r.right() - 6.0, r.bottom() - 10.0));
        let resp = ui.interact(zone, egui::Id::unique("rr-etat-overlay"), Sense::click());
        if resp.hovered() {
            p.rect_filled(zone, CornerRadius::same(12), Color32::from_white_alpha(8));
        }
        let (state, dot) = if self.enabled { ("Actif", COLORS.ready) } else { ("Pause", COLORS.muted) };
        let font = FontId::proportional(PX_SMALL - 1.0);
        let g = p.layout_no_wrap(state.to_string(), font, COLORS.soft);
        let line_w = g.size().x + 12.0;
        let top = zone.top() + 10.0;
        let dot_c = Pos2::new(cx - line_w / 2.0 + 3.5, top + g.size().y / 2.0);
        if self.enabled {
            p.circle_filled(dot_c, 7.0, widgets::alpha(dot, 50));
        }
        p.circle_filled(dot_c, 3.5, dot);
        p.galley(Pos2::new(dot_c.x + 9.0, top), g, COLORS.soft);
        let kg = p.layout_no_wrap(key.clone(), FontId::new(PX_SMALL, theme::bold()), COLORS.text);
        let kr = Rect::from_center_size(Pos2::new(cx, zone.bottom() - 20.0), Vec2::new(kg.size().x + 16.0, 26.0));
        p.rect(kr, CornerRadius::same(7), Color32::from_white_alpha(15), Stroke::new(1.0, Color32::from_white_alpha(30)), StrokeKind::Inside);
        p.galley(kr.center() - kg.size() / 2.0, kg, COLORS.text);
        let tip = if self.enabled {
            format!("Overlay actif : clic ou {key} pour le mettre en pause")
        } else {
            format!("Overlay en pause : clic ou {key} pour le réactiver")
        };
        if resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.set_enabled_clicked(!self.enabled);
        }
    }
}

/// Largeur de la barre latérale.
pub const SIDEBAR_W: f32 = 72.0;
/// Écart entre cartes.
pub const GAP: f32 = 16.0;

/// En-tête d'un écran : petite ligne grisée, titre, et à droite ce que `right` y met.
pub(crate) fn screen_header(ui: &mut Ui, subtitle: &str, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(subtitle).size(PX_SMALL + 0.5).color(COLORS.muted));
            ui.label(RichText::new(title).font(FontId::new(PX_H1, theme::bold())).color(COLORS.text));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
}

/// Texte grisé (`QLabel#muted`).
pub(crate) fn muted(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(COLORS.muted)
}

/// Couleur RVBA de `rr_core::scene` en couleur egui.
pub(crate) fn color_of(c: rr_core::scene::Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.0, c.1, c.2, c.3)
}
