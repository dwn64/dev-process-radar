//! `egui` UI library for **Dev Process Radar** (Raycast / OrbStack inspired UX).
//!
//! Pure presentation layer: consumes [`SystemSnapshot`]s and emits [`ActionRequest`]s
//! plus frame lifecycle signals ([`UiFrameOutput`]) without directly invoking OS APIs,
//! so it runs identically on Windows and Linux (`--demo` mode).

pub mod header;
pub mod inspector;
pub mod overlays;
pub mod ports_view;
pub mod processes_view;
pub mod theme;
pub mod wsl_view;

use std::collections::{HashMap, HashSet};

use egui::{CornerRadius, Key, Margin, RichText, Stroke};
use radar_core::{
    ActionOutcome, ActionRequest, FilterOptions, ProcessIdentity, ProcessInfo, ProcessOrigin,
    ProcessTree, SystemSnapshot,
};

use crate::header::{render_footer, search_input_id, show_header, TabCounts};
use crate::inspector::show_inspector_panel;
use crate::overlays::{
    show_kill_confirm_overlay, show_toast_stack, PendingKillConfirm, TimedToast,
};
use crate::ports_view::{
    compute_visible_ports, show_ports_tab, visible_port_identities, PortSortKey,
};
use crate::processes_view::{
    compute_visible_processes, show_processes_tab, visible_process_identities, ProcessSortKey,
};
use crate::theme::{apply_theme_mode, blend, RadarPalette};
use crate::wsl_view::{show_wsl_tab, visible_wsl_identities, wsl_tab_item_count};

/// Active top-level navigation view inside the Radar window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiTab {
    #[default]
    Processes,
    Ports,
    WslAndContainers,
}

/// Process table presentation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    #[default]
    FlatList,
    ProcessTree,
}

/// Quick filter chip selection on the **Processes** tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuickFilter {
    #[default]
    All,
    Listening,
    HighMem,
    Windows,
    Wsl,
}

/// Transient status notification displayed in the UI toast stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastNotice {
    pub ok: bool,
    pub message: String,
}

/// Rich per-frame output returned by [`RadarUiState::show_frame`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiFrameOutput {
    pub actions: Vec<ActionRequest>,
    pub hide_requested: bool,
    pub refresh_requested: bool,
    pub quit_requested: bool,
    pub paused: bool,
    pub show_system: bool,
}

/// Outcome of processing a single `Escape` key press through the Raycast-style state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeEffect {
    DismissedConfirm,
    ClearedSearch,
    ClosedInspector,
    RequestedHide,
}

/// Maximum number of rolling telemetry samples retained per process for Inspector sparklines.
pub(crate) const TELEMETRY_HISTORY_CAPACITY: usize = 24;
const TELEMETRY_SEED_SAMPLES: usize = 20;

/// Rolling per-process CPU% and Memory (MB) samples rendered by the Process Inspector sparklines.
#[derive(Debug, Clone)]
pub(crate) struct ProcessHistory {
    pub cpu_samples: Vec<f32>,
    pub mem_mb_samples: Vec<f32>,
}

impl ProcessHistory {
    /// Seed a deterministic, calm baseline tail ending at the exact current `(cpu, mem_mb)` so
    /// static `--demo` / `--screenshot` frames render crisp sparklines while live runs append real
    /// samples on every new snapshot timestamp.
    pub(crate) fn seeded(pid: u32, cpu: f32, mem_mb: f32) -> Self {
        let cpu = if cpu.is_finite() { cpu.max(0.0) } else { 0.0 };
        let mem_mb = if mem_mb.is_finite() {
            mem_mb.max(0.0)
        } else {
            0.0
        };

        let mut cpu_samples = Vec::with_capacity(TELEMETRY_HISTORY_CAPACITY);
        let mut mem_mb_samples = Vec::with_capacity(TELEMETRY_HISTORY_CAPACITY);

        let phase = ((pid.wrapping_mul(37) % 31) as f32) * 0.21;
        let denom = (TELEMETRY_SEED_SAMPLES - 1) as f32;

        for i in 0..TELEMETRY_SEED_SAMPLES {
            if i + 1 == TELEMETRY_SEED_SAMPLES {
                cpu_samples.push(cpu);
                mem_mb_samples.push(mem_mb);
                continue;
            }
            let t = i as f32 / denom;
            let fade = 1.0 - t;

            let c = if cpu <= 0.05 {
                cpu
            } else {
                let wave = ((t * 7.2 + phase).sin() * 0.16
                    + (t * 13.5 + phase * 1.6).cos() * 0.07)
                    * (0.35 + 0.65 * fade);
                (cpu * (1.0 + wave - 0.04 * fade)).max(0.0)
            };
            cpu_samples.push(c);

            let m = if mem_mb <= 0.1 {
                mem_mb
            } else {
                let wave = ((t * 5.2 + phase * 0.9).sin() * 0.035
                    + (t * 10.5 + phase).cos() * 0.015)
                    * (0.25 + 0.75 * fade);
                let ramp = -0.06 * fade;
                (mem_mb * (1.0 + ramp + wave)).max(0.0)
            };
            mem_mb_samples.push(m);
        }

        Self {
            cpu_samples,
            mem_mb_samples,
        }
    }

    /// Append a new live `(cpu, mem_mb)` sample, evicting the oldest entry past capacity.
    pub(crate) fn push_sample(&mut self, cpu: f32, mem_mb: f32) {
        let cpu = if cpu.is_finite() { cpu.max(0.0) } else { 0.0 };
        let mem_mb = if mem_mb.is_finite() {
            mem_mb.max(0.0)
        } else {
            0.0
        };

        if self.cpu_samples.len() >= TELEMETRY_HISTORY_CAPACITY {
            self.cpu_samples.remove(0);
        }
        self.cpu_samples.push(cpu);

        if self.mem_mb_samples.len() >= TELEMETRY_HISTORY_CAPACITY {
            self.mem_mb_samples.remove(0);
        }
        self.mem_mb_samples.push(mem_mb);
    }
}

/// Stateful controller for the `egui` Dev Process Radar interface.
#[derive(Debug)]
pub struct RadarUiState {
    pub active_tab: UiTab,
    pub view_mode: ViewMode,
    pub filter: FilterOptions,
    pub selected: Option<ProcessIdentity>,
    pub last_toast: Option<ToastNotice>,

    // Extended interactive presentation state
    pub quick_filter: QuickFilter,
    pub(crate) process_sort: ProcessSortKey,
    pub(crate) port_sort: PortSortKey,
    pub(crate) port_sort_descending: bool,
    pub(crate) dark_mode: bool,
    pub(crate) applied_theme_mode: Option<bool>,
    pub(crate) paused: bool,
    pub(crate) hotkey_label: String,
    pub(crate) focus_search_requested: bool,
    pub(crate) scroll_to_selected: bool,
    pub(crate) select_first_pending: bool,
    pub(crate) collapsed_nodes: HashSet<(ProcessOrigin, u32)>,
    pub(crate) pending_confirm: Option<PendingKillConfirm>,
    pub(crate) toasts: Vec<TimedToast>,
    pub(crate) next_toast_id: u64,
    pub(crate) telemetry_history: HashMap<ProcessIdentity, ProcessHistory>,
    pub(crate) last_telemetry_timestamp_ms: Option<u64>,
}

impl Default for RadarUiState {
    fn default() -> Self {
        Self {
            active_tab: UiTab::Processes,
            view_mode: ViewMode::FlatList,
            filter: FilterOptions::default(),
            selected: None,
            last_toast: None,
            quick_filter: QuickFilter::All,
            process_sort: ProcessSortKey::Relevance,
            port_sort: PortSortKey::Port,
            port_sort_descending: false,
            dark_mode: true,
            applied_theme_mode: None,
            paused: false,
            hotkey_label: "Alt+Space".to_string(),
            focus_search_requested: false,
            scroll_to_selected: false,
            select_first_pending: false,
            collapsed_nodes: HashSet::new(),
            pending_confirm: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            telemetry_history: HashMap::new(),
            last_telemetry_timestamp_ms: None,
        }
    }
}

impl RadarUiState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply Dev Process Radar's default Obsidian Dark theme & typography to an `egui::Context`.
    pub fn apply_theme(ctx: &egui::Context) {
        apply_theme_mode(ctx, true);
    }

    /// Apply either Obsidian Dark (`dark_mode = true`) or Daylight Light (`dark_mode = false`).
    pub fn apply_theme_mode(ctx: &egui::Context, dark_mode: bool) {
        apply_theme_mode(ctx, dark_mode);
    }

    /// Switch the active top-level navigation tab.
    pub fn set_tab(&mut self, tab: UiTab) {
        self.active_tab = tab;
    }

    /// Switch between flat sortable table and hierarchical process tree view.
    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.view_mode = mode;
    }

    /// Set Dark (`true`) or Light (`false`) visual theme mode.
    pub fn set_dark_mode(&mut self, dark_mode: bool) {
        if self.dark_mode != dark_mode {
            self.dark_mode = dark_mode;
            self.applied_theme_mode = None;
        }
    }

    /// Returns `true` when Obsidian Dark theme is active.
    pub fn is_dark_mode(&self) -> bool {
        self.dark_mode
    }

    /// Toggle whether OS system processes are shown (`false` = Smart Dev Filter).
    pub fn set_show_system(&mut self, show_system: bool) {
        self.filter.show_system = show_system;
    }

    /// Pause or resume live polling indicator.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Returns `true` when live updates are paused by the user.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Programmatically set the command search query.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.filter.query = query.into();
    }

    /// Set the global toggle hotkey hint rendered in the top header (e.g. `"Alt+Space"`).
    pub fn set_hotkey_label(&mut self, label: impl Into<String>) {
        let s = label.into();
        if !s.trim().is_empty() {
            self.hotkey_label = s;
        }
    }

    /// Request focus on the command-palette search input on the next frame.
    pub fn focus_search(&mut self) {
        self.focus_search_requested = true;
    }

    /// Immediately select the first visible process in `snapshot` according to the active
    /// tab and filters, opening the Process Inspector drawer. Returns `true` if a row was selected.
    pub fn select_first_visible(&mut self, snapshot: &SystemSnapshot) -> bool {
        let ids = self.visible_identities_for_active_tab(snapshot);
        if let Some(first) = ids.into_iter().next() {
            self.selected = Some(first);
            self.scroll_to_selected = true;
            self.select_first_pending = false;
            true
        } else {
            false
        }
    }

    /// Queue selecting the first visible process on the next [`Self::show_frame`] that receives
    /// a non-empty snapshot (handy for `--select-first` when snapshots arrive asynchronously).
    pub fn request_select_first(&mut self) {
        self.select_first_pending = true;
    }

    /// Record the outcome of an executed [`ActionRequest`] as a transient toast.
    pub fn push_outcome(&mut self, outcome: ActionOutcome) {
        self.push_toast(outcome.ok, outcome.message);
    }

    /// Push a transient notification toast onto the bottom-right toast stack.
    pub fn push_toast(&mut self, ok: bool, message: impl Into<String>) {
        let notice = ToastNotice {
            ok,
            message: message.into(),
        };
        self.last_toast = Some(notice.clone());
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1);
        self.toasts.push(TimedToast {
            id,
            notice,
            shown_at_secs: None,
        });
        // Keep bounded history
        if self.toasts.len() > 8 {
            let overflow = self.toasts.len() - 8;
            self.toasts.drain(0..overflow);
        }
    }

    /// Toggle or switch the active column sort on the Processes tab.
    pub fn toggle_process_sort(&mut self, key: ProcessSortKey) {
        if self.process_sort == key {
            self.filter.sort_descending = !self.filter.sort_descending;
        } else {
            self.process_sort = key;
            self.filter.sort_by = key.to_core_sort();
            self.filter.sort_descending = key.default_descending();
        }
    }

    /// Toggle or switch the active column sort on the Ports tab.
    pub fn toggle_port_sort(&mut self, key: PortSortKey) {
        if self.port_sort == key {
            self.port_sort_descending = !self.port_sort_descending;
        } else {
            self.port_sort = key;
            self.port_sort_descending = key.default_descending();
        }
    }

    /// Execute one step of the `Esc` state machine:
    /// 1. Dismiss pending kill confirmation modal
    /// 2. Clear active search query
    /// 3. Close open Process Inspector drawer
    /// 4. Request window hide (`hide_requested = true`)
    pub fn handle_escape(&mut self) -> EscapeEffect {
        if self.pending_confirm.is_some() {
            self.pending_confirm = None;
            return EscapeEffect::DismissedConfirm;
        }
        if !self.filter.query.is_empty() {
            self.filter.query.clear();
            return EscapeEffect::ClearedSearch;
        }
        if self.selected.is_some() {
            self.selected = None;
            return EscapeEffect::ClosedInspector;
        }
        EscapeEffect::RequestedHide
    }

    /// Move selection up (`delta < 0`) or down (`delta > 0`) through the currently visible
    /// rows of the active tab. Returns `true` if a selection is active after moving.
    pub fn move_selection(&mut self, delta: isize, snapshot: &SystemSnapshot) -> bool {
        let ids = self.visible_identities_for_active_tab(snapshot);
        if ids.is_empty() {
            return false;
        }
        let next_idx = match &self.selected {
            Some(sel) => {
                if let Some(cur) = ids
                    .iter()
                    .position(|id| id.origin == sel.origin && id.pid == sel.pid)
                {
                    let len = ids.len() as isize;
                    (cur as isize + delta).clamp(0, len - 1) as usize
                } else if delta >= 0 {
                    0
                } else {
                    ids.len() - 1
                }
            }
            None => {
                if delta >= 0 {
                    0
                } else {
                    ids.len() - 1
                }
            }
        };
        self.selected = Some(ids[next_idx].clone());
        self.scroll_to_selected = true;
        true
    }

    fn visible_identities_for_active_tab(&self, snapshot: &SystemSnapshot) -> Vec<ProcessIdentity> {
        match self.active_tab {
            UiTab::Processes => visible_process_identities(snapshot, self),
            UiTab::Ports => visible_port_identities(snapshot, self),
            UiTab::WslAndContainers => visible_wsl_identities(snapshot, self),
        }
    }

    /// Record or seed per-process rolling CPU% and Memory MB telemetry samples for `snapshot`.
    /// Appends live samples whenever `snapshot.timestamp_ms` advances and prunes exited processes.
    pub(crate) fn record_snapshot_telemetry(&mut self, snapshot: &SystemSnapshot) {
        let is_new_tick = self.last_telemetry_timestamp_ms != Some(snapshot.timestamp_ms);
        let all_procs = snapshot.all_processes();

        if all_procs.is_empty() {
            if is_new_tick {
                self.telemetry_history.clear();
                self.last_telemetry_timestamp_ms = Some(snapshot.timestamp_ms);
            }
            return;
        }

        const BYTES_PER_MB: f32 = 1024.0 * 1024.0;
        for proc in &all_procs {
            let id = proc.identity();
            let cpu = proc.cpu_percent.max(0.0);
            let mem_mb = proc.memory_bytes as f32 / BYTES_PER_MB;
            match self.telemetry_history.get_mut(&id) {
                Some(hist) => {
                    if is_new_tick {
                        hist.push_sample(cpu, mem_mb);
                    }
                }
                None => {
                    self.telemetry_history
                        .insert(id, ProcessHistory::seeded(proc.pid, cpu, mem_mb));
                }
            }
        }

        if is_new_tick {
            let live: HashSet<ProcessIdentity> = all_procs.iter().map(|p| p.identity()).collect();
            self.telemetry_history.retain(|id, _| live.contains(id));
            self.last_telemetry_timestamp_ms = Some(snapshot.timestamp_ms);
        }
    }

    /// Look up the rolling CPU% and Memory MB telemetry history for a live process identity.
    pub(crate) fn process_history(&self, id: &ProcessIdentity) -> Option<&ProcessHistory> {
        self.telemetry_history.get(id)
    }

    /// Render one frame of **Dev Process Radar** and return rich frame outputs
    /// (user actions, hide/refresh/quit requests, and live toggle states).
    ///
    /// Note: Refresh button / `F5` / `Ctrl+R` sets `output.refresh_requested = true`
    /// without duplicating [`ActionRequest::RefreshNow`] inside `output.actions`.
    pub fn show_frame(
        &mut self,
        ctx: &egui::Context,
        snapshot: &SystemSnapshot,
    ) -> UiFrameOutput {
        // Ensure theme matches `self.dark_mode` on first frame or whenever toggled
        if self.applied_theme_mode != Some(self.dark_mode) {
            apply_theme_mode(ctx, self.dark_mode);
            self.applied_theme_mode = Some(self.dark_mode);
        }

        // Update per-process rolling sparkline telemetry buffer
        self.record_snapshot_telemetry(snapshot);

        // Apply queued `--select-first` once processes arrive
        if self.select_first_pending && !snapshot.all_processes().is_empty() {
            self.select_first_visible(snapshot);
        }

        let mut output = UiFrameOutput::default();

        // Keyboard shortcuts & Esc state machine
        self.handle_keyboard(ctx, snapshot, &mut output);

        let palette = RadarPalette::for_mode(self.dark_mode);
        let stats = snapshot.summary_stats();
        let all_procs: Vec<ProcessInfo> = snapshot.all_processes().into_iter().cloned().collect();
        let full_tree = ProcessTree::build(&all_procs);

        let tab_counts = TabCounts {
            processes: compute_visible_processes(snapshot, self).len(),
            ports: compute_visible_ports(snapshot, self).len(),
            wsl_items: wsl_tab_item_count(snapshot, self),
        };

        // 1. Top Command Header + Search + Controls + Tab Bar
        let header_signals = show_header(ctx, self, snapshot, &stats, tab_counts, &palette);
        if header_signals.refresh_requested {
            output.refresh_requested = true;
        }
        if header_signals.theme_toggled {
            apply_theme_mode(ctx, self.dark_mode);
            self.applied_theme_mode = Some(self.dark_mode);
        }

        // Refresh palette if user toggled Dark/Light inside the header
        let palette = RadarPalette::for_mode(self.dark_mode);

        // 2. Bottom Raycast-Style Status & Shortcut Footer (spans full width before Inspector & CentralPanel)
        render_footer(ctx, self, snapshot, &stats, tab_counts, &palette);

        // 3. Collapsible Right-Hand Process Inspector Drawer (must precede CentralPanel)
        show_inspector_panel(
            ctx,
            self,
            snapshot,
            &all_procs,
            &full_tree,
            &mut output.actions,
            &palette,
        );

        // 3. Central Panel: Optional Warning Strip + Active Tab View
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg_canvas)
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                if !snapshot.warnings.is_empty() {
                    render_warnings_strip(ui, &snapshot.warnings, &palette);
                }

                match self.active_tab {
                    UiTab::Processes => {
                        show_processes_tab(
                            ui,
                            self,
                            snapshot,
                            &full_tree,
                            &mut output.actions,
                            &palette,
                        );
                    }
                    UiTab::Ports => {
                        show_ports_tab(
                            ui,
                            self,
                            snapshot,
                            &full_tree,
                            &mut output.actions,
                            &palette,
                        );
                    }
                    UiTab::WslAndContainers => {
                        if show_wsl_tab(
                            ui,
                            self,
                            snapshot,
                            &full_tree,
                            &mut output.actions,
                            &palette,
                        ) {
                            output.refresh_requested = true;
                        }
                    }
                }
            });

        // 4. Foreground Overlays: Inline System-Kill Confirmation & Bottom-Right Toast Stack
        show_kill_confirm_overlay(
            ctx,
            &mut self.pending_confirm,
            &mut output.actions,
            &palette,
        );
        show_toast_stack(ctx, &mut self.toasts, &palette);

        output.paused = self.paused;
        output.show_system = self.filter.show_system;
        output
    }

    /// Backwards-compatible per-frame entrypoint returning user-triggered [`ActionRequest`]s
    /// (includes [`ActionRequest::RefreshNow`] when the user clicks Refresh or presses `F5`).
    pub fn show(&mut self, ctx: &egui::Context, snapshot: &SystemSnapshot) -> Vec<ActionRequest> {
        let mut out = self.show_frame(ctx, snapshot);
        if out.refresh_requested && !out.actions.contains(&ActionRequest::RefreshNow) {
            out.actions.push(ActionRequest::RefreshNow);
        }
        out.actions
    }

    fn handle_keyboard(
        &mut self,
        ctx: &egui::Context,
        snapshot: &SystemSnapshot,
        output: &mut UiFrameOutput,
    ) {
        let search_id = search_input_id();
        let search_focused = ctx.memory(|m| m.has_focus(search_id));
        let confirm_open = self.pending_confirm.is_some();

        let key_with_cmd = |i: &egui::InputState, target: Key| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if *key == target
                        && (modifiers.ctrl || modifiers.command || i.modifiers.ctrl || i.modifiers.command)
                )
            })
        };

        let (
            esc,
            focus_k,
            focus_slash,
            refresh,
            quit,
            tab1,
            tab2,
            tab3,
            arrow_down,
            arrow_up,
            enter_inspect,
        ) = ctx.input(|i| {
            let no_mods = !i.modifiers.ctrl && !i.modifiers.command && !i.modifiers.alt;
            (
                i.key_pressed(Key::Escape),
                key_with_cmd(i, Key::K),
                !search_focused && !confirm_open && no_mods && i.key_pressed(Key::Slash),
                i.key_pressed(Key::F5) || key_with_cmd(i, Key::R),
                key_with_cmd(i, Key::Q),
                !search_focused && !confirm_open && no_mods && i.key_pressed(Key::Num1),
                !search_focused && !confirm_open && no_mods && i.key_pressed(Key::Num2),
                !search_focused && !confirm_open && no_mods && i.key_pressed(Key::Num3),
                !confirm_open && i.key_pressed(Key::ArrowDown),
                !confirm_open && i.key_pressed(Key::ArrowUp),
                !search_focused && !confirm_open && no_mods && i.key_pressed(Key::Enter),
            )
        });

        if quit {
            output.quit_requested = true;
        }
        if refresh {
            output.refresh_requested = true;
        }
        if focus_k || focus_slash {
            self.focus_search_requested = true;
            if focus_slash {
                // Prevent the `/` text event from being typed into the search field on focus
                ctx.input_mut(|i| {
                    i.events
                        .retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
                });
            }
        }

        if esc {
            match self.handle_escape() {
                EscapeEffect::ClearedSearch => {
                    if search_focused {
                        ctx.memory_mut(|m| m.surrender_focus(search_id));
                    }
                }
                EscapeEffect::RequestedHide => {
                    if search_focused {
                        ctx.memory_mut(|m| m.surrender_focus(search_id));
                    }
                    output.hide_requested = true;
                }
                EscapeEffect::DismissedConfirm | EscapeEffect::ClosedInspector => {}
            }
        } else {
            if tab1 {
                self.active_tab = UiTab::Processes;
            } else if tab2 {
                self.active_tab = UiTab::Ports;
            } else if tab3 {
                self.active_tab = UiTab::WslAndContainers;
            }

            if arrow_down {
                self.move_selection(1, snapshot);
            } else if arrow_up {
                self.move_selection(-1, snapshot);
            } else if enter_inspect && self.selected.is_none() {
                self.select_first_visible(snapshot);
            }
        }
    }
}

fn render_warnings_strip(ui: &mut egui::Ui, warnings: &[String], p: &RadarPalette) {
    egui::Frame::NONE
        .fill(blend(p.bg_canvas, p.amber, if p.dark_mode { 0.14 } else { 0.10 }))
        .stroke(Stroke::new(1.0_f32, blend(p.bg_canvas, p.amber, 0.42)))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::symmetric(14, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Notice:")
                        .size(11.3)
                        .strong()
                        .color(p.amber),
                );
                ui.label(
                    RichText::new(warnings.join("  ·  "))
                        .size(11.3)
                        .color(p.text_primary),
                );
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlays::requires_kill_confirmation;
    use radar_core::{DemoDataProvider, KillMode, KillScope, WslHostStatus};

    fn demo_snapshot() -> SystemSnapshot {
        let mut demo = DemoDataProvider::new();
        demo.collect_system_snapshot()
    }

    #[test]
    fn filtering_smart_system_toggle_and_quick_chips() {
        let snap = demo_snapshot();
        let mut state = RadarUiState::new();

        // Default: Smart Filter hides OS noise
        let dev_only = compute_visible_processes(&snap, &state);
        assert!(dev_only.len() >= 20);
        assert!(dev_only.iter().all(|p| !radar_core::is_system_noise(p)));

        // Enabling Show System reveals system processes immediately
        state.set_show_system(true);
        let with_sys = compute_visible_processes(&snap, &state);
        assert!(with_sys.len() > dev_only.len());

        // QuickFilter::Listening returns only port-binding processes
        state.set_show_system(false);
        state.quick_filter = QuickFilter::Listening;
        let listening = compute_visible_processes(&snap, &state);
        assert!(!listening.is_empty());
        assert!(listening.iter().all(|p| !p.ports.is_empty()));

        // QuickFilter::HighMem returns only processes >= 256 MB
        state.quick_filter = QuickFilter::HighMem;
        let high_mem = compute_visible_processes(&snap, &state);
        assert!(!high_mem.is_empty());
        assert!(high_mem
            .iter()
            .all(|p| p.memory_bytes >= processes_view::HIGH_MEM_THRESHOLD_BYTES));

        // QuickFilter::Windows & QuickFilter::Wsl partition origins cleanly
        state.quick_filter = QuickFilter::Windows;
        let win_only = compute_visible_processes(&snap, &state);
        assert!(!win_only.is_empty());
        assert!(win_only.iter().all(|p| p.origin.is_windows()));

        state.quick_filter = QuickFilter::Wsl;
        let wsl_only = compute_visible_processes(&snap, &state);
        assert!(!wsl_only.is_empty());
        assert!(wsl_only.iter().all(|p| p.origin.is_wsl()));

        // Port query `:3000` matches Next.js dev server
        state.quick_filter = QuickFilter::All;
        state.set_query(":3000");
        let port_3000 = compute_visible_processes(&snap, &state);
        assert_eq!(port_3000.len(), 1);
        assert!(port_3000[0].ports.iter().any(|b| b.port == 3000));
    }

    #[test]
    fn process_and_port_sorting_toggles_asc_desc() {
        let snap = demo_snapshot();
        let mut state = RadarUiState::new();

        // Sort by Memory descending (default on first click)
        state.toggle_process_sort(ProcessSortKey::Memory);
        assert!(state.filter.sort_descending);
        let mem_desc = compute_visible_processes(&snap, &state);
        assert!(mem_desc.len() >= 2);
        assert!(mem_desc.first().unwrap().memory_bytes >= mem_desc.last().unwrap().memory_bytes);

        // Clicking Memory again flips to ascending
        state.toggle_process_sort(ProcessSortKey::Memory);
        assert!(!state.filter.sort_descending);
        let mem_asc = compute_visible_processes(&snap, &state);
        assert!(mem_asc.first().unwrap().memory_bytes <= mem_asc.last().unwrap().memory_bytes);

        // Sort by CPU descending
        state.toggle_process_sort(ProcessSortKey::Cpu);
        assert!(state.filter.sort_descending);
        let cpu_desc = compute_visible_processes(&snap, &state);
        assert!(cpu_desc.first().unwrap().cpu_percent >= cpu_desc.last().unwrap().cpu_percent);

        // Ports tab defaults to Port ascending
        let ports_asc = compute_visible_ports(&snap, &state);
        assert!(ports_asc.len() >= 6);
        assert!(ports_asc.first().unwrap().1.port <= ports_asc.last().unwrap().1.port);

        // Toggle Port sort to descending
        state.toggle_port_sort(PortSortKey::Port);
        assert!(state.port_sort_descending);
        let ports_desc = compute_visible_ports(&snap, &state);
        assert!(ports_desc.first().unwrap().1.port >= ports_desc.last().unwrap().1.port);
    }

    #[test]
    fn selection_navigation_and_select_first_visible() {
        let snap = demo_snapshot();
        let mut state = RadarUiState::new();

        assert!(state.selected.is_none());
        assert!(state.select_first_visible(&snap));
        let first = state.selected.clone().unwrap();

        // Moving down advances to second row
        assert!(state.move_selection(1, &snap));
        let second = state.selected.clone().unwrap();
        assert_ne!(first.pid, second.pid);

        // Moving up returns to first row and clamps at 0
        assert!(state.move_selection(-1, &snap));
        assert_eq!(state.selected.as_ref().unwrap().pid, first.pid);
        assert!(state.move_selection(-1, &snap));
        assert_eq!(state.selected.as_ref().unwrap().pid, first.pid);
    }

    #[test]
    fn escape_state_machine_order_confirm_search_inspector_hide() {
        let snap = demo_snapshot();
        let mut state = RadarUiState::new();
        state.select_first_visible(&snap);
        state.set_query("node");

        let sys_proc = snap
            .all_processes()
            .into_iter()
            .find(|p| radar_core::is_system_noise(p))
            .expect("demo has system processes");
        assert!(requires_kill_confirmation(sys_proc));
        state.pending_confirm = Some(PendingKillConfirm::from_process(
            sys_proc,
            KillMode::Force,
            KillScope::Single,
            0,
        ));

        // 1. Dismiss confirm dialog
        assert_eq!(state.handle_escape(), EscapeEffect::DismissedConfirm);
        assert!(state.pending_confirm.is_none());
        assert_eq!(state.filter.query, "node");
        assert!(state.selected.is_some());

        // 2. Clear search query
        assert_eq!(state.handle_escape(), EscapeEffect::ClearedSearch);
        assert!(state.filter.query.is_empty());
        assert!(state.selected.is_some());

        // 3. Close inspector drawer
        assert_eq!(state.handle_escape(), EscapeEffect::ClosedInspector);
        assert!(state.selected.is_none());

        // 4. Request window hide
        assert_eq!(state.handle_escape(), EscapeEffect::RequestedHide);
    }

    #[test]
    fn tab_switching_theme_toggling_and_safety_gating() {
        let snap = demo_snapshot();
        let mut state = RadarUiState::new();

        assert_eq!(state.active_tab, UiTab::Processes);
        state.set_tab(UiTab::Ports);
        assert_eq!(state.active_tab, UiTab::Ports);
        state.set_tab(UiTab::WslAndContainers);
        assert_eq!(state.active_tab, UiTab::WslAndContainers);

        assert!(state.is_dark_mode());
        state.set_dark_mode(false);
        assert!(!state.is_dark_mode());
        state.set_dark_mode(true);
        assert!(state.is_dark_mode());

        // Normal dev server does NOT require safety confirmation
        let next_dev = snap.find_by_port(3000)[0];
        assert!(!requires_kill_confirmation(next_dev));

        // System / protected processes DO require confirmation
        let sys = snap
            .all_processes()
            .into_iter()
            .find(|p| radar_core::is_system_noise(p))
            .unwrap();
        assert!(requires_kill_confirmation(sys));
    }

    #[test]
    fn headless_egui_render_smoke_across_tabs_themes_and_shortcuts() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.set_hotkey_label("Ctrl+Shift+Space");
        state.request_select_first();
        state.push_toast(true, "Demo toast active");

        let render_step = |state: &mut RadarUiState,
                           snapshot: &SystemSnapshot,
                           raw: egui::RawInput|
         -> UiFrameOutput {
            let mut out = UiFrameOutput::default();
            let _ = ctx.run(raw, |ctx| {
                out = state.show_frame(ctx, snapshot);
            });
            out
        };

        // Frame 1: Processes Flat Dark (auto-selects first visible)
        let out = render_step(&mut state, &snap, egui::RawInput::default());
        assert!(!out.hide_requested);
        assert!(!out.paused);
        assert!(!out.show_system);
        assert!(state.selected.is_some());

        // Frame 2: Processes Tree + Light theme
        state.set_view_mode(ViewMode::ProcessTree);
        state.set_dark_mode(false);
        let _ = render_step(&mut state, &snap, egui::RawInput::default());
        assert!(!ctx.style().visuals.dark_mode);

        // Frame 3: Ports tab
        state.set_tab(UiTab::Ports);
        let _ = render_step(&mut state, &snap, egui::RawInput::default());

        // Frame 4: WSL Active tab (Dark)
        state.set_dark_mode(true);
        state.set_tab(UiTab::WslAndContainers);
        let _ = render_step(&mut state, &snap, egui::RawInput::default());
        assert!(ctx.style().visuals.dark_mode);

        // Frame 5: WSL Sleeping Zero-Wake idle card
        let mut stopped_snap = snap.clone();
        stopped_snap.wsl_status = WslHostStatus::Sleeping;
        stopped_snap.wsl_distros.clear();
        let _ = render_step(&mut state, &stopped_snap, egui::RawInput::default());

        // Frame 6: Escape closes inspector, second Escape requests hide
        let esc_input = || egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let out_close = render_step(&mut state, &snap, esc_input());
        assert!(!out_close.hide_requested);
        assert!(state.selected.is_none());

        let out_hide = render_step(&mut state, &snap, esc_input());
        assert!(out_hide.hide_requested);

        // Backwards-compatible `show()` compiles and runs cleanly
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let _actions = state.show(ctx, &snap);
        });
    }

    #[test]
    fn keyboard_shortcuts_switch_tabs_navigate_refresh_and_quit() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();

        let key_input = |key: Key, modifiers: egui::Modifiers| egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };

        let run_key = |state: &mut RadarUiState, key: Key, mods: egui::Modifiers| -> UiFrameOutput {
            let mut out = UiFrameOutput::default();
            let _ = ctx.run(key_input(key, mods), |ctx| {
                out = state.show_frame(ctx, &snap);
            });
            out
        };

        // `2` switches to Ports, `3` to WSL & Containers, `1` back to Processes
        run_key(&mut state, Key::Num2, egui::Modifiers::NONE);
        assert_eq!(state.active_tab, UiTab::Ports);
        run_key(&mut state, Key::Num3, egui::Modifiers::NONE);
        assert_eq!(state.active_tab, UiTab::WslAndContainers);
        run_key(&mut state, Key::Num1, egui::Modifiers::NONE);
        assert_eq!(state.active_tab, UiTab::Processes);

        // `ArrowDown` selects first process, second `ArrowDown` moves to next
        run_key(&mut state, Key::ArrowDown, egui::Modifiers::NONE);
        let first_pid = state.selected.as_ref().expect("selected on ArrowDown").pid;
        run_key(&mut state, Key::ArrowDown, egui::Modifiers::NONE);
        let second_pid = state.selected.as_ref().unwrap().pid;
        assert_ne!(first_pid, second_pid);

        // `F5` sets `refresh_requested`
        let refresh_out = run_key(&mut state, Key::F5, egui::Modifiers::NONE);
        assert!(refresh_out.refresh_requested);

        // `Ctrl+Q` sets `quit_requested`
        let quit_out = run_key(&mut state, Key::Q, egui::Modifiers::CTRL);
        assert!(quit_out.quit_requested);
    }

    #[test]
    fn tree_mode_identities_respect_collapse_and_wsl_tab_counts() {
        let snap = demo_snapshot();
        let mut state = RadarUiState::new();
        state.set_view_mode(ViewMode::ProcessTree);

        let all_ids = visible_process_identities(&snap, &state);
        assert!(all_ids.len() >= 20);

        // Collapse pnpm (PID 13100) which owns Vite (13188) and esbuild (13204) in demo data
        state
            .collapsed_nodes
            .insert((ProcessOrigin::Windows, 13100));
        let collapsed_ids = visible_process_identities(&snap, &state);
        assert_eq!(collapsed_ids.len() + 2, all_ids.len());
        assert!(!collapsed_ids.iter().any(|id| id.pid == 13188));
        assert!(!collapsed_ids.iter().any(|id| id.pid == 13204));

        // WSL tab item count includes WSL dev processes + 5 demo containers
        let wsl_count = wsl_tab_item_count(&snap, &state);
        assert!(wsl_count >= 9);
    }

    #[test]
    fn header_stays_compact_and_tab_bar_visible_at_1240x780() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(1240.0, 780.0));

        // Run 2 frames so egui panel sizes settle
        let mut central_rect = egui::Rect::NOTHING;
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let _ = state.show_frame(ctx, &snap);
                central_rect = ctx.available_rect();
            });
        }

        // Compact 3-row header must stay well under 130px (leaving >= 650px for table content)
        let header_h = central_rect.top();
        assert!(
            (85.0..=130.0).contains(&header_h),
            "expected compact header height in 85..=130px, got {header_h:.1}px"
        );
        assert!(
            central_rect.height() >= 640.0,
            "expected spacious central panel >= 640px, got {:.1}px",
            central_rect.height()
        );

        // Selecting a process opens the right-hand inspector without bloating the header
        state.select_first_visible(&snap);
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let _ = state.show_frame(ctx, &snap);
                central_rect = ctx.available_rect();
            });
        }
        assert!(
            (85.0..=130.0).contains(&central_rect.top()),
            "header height bloated with inspector open: {:.1}px",
            central_rect.top()
        );
        assert!(
            central_rect.width() < 1000.0 && central_rect.width() > 600.0,
            "expected inspector side panel to reserve ~360px, remaining width {:.1}px",
            central_rect.width()
        );
        // Bottom 26px footer anchors cleanly along bottom edge of the 780px window
        let footer_h = screen.bottom() - central_rect.bottom();
        assert!(
            (22.0..=30.0).contains(&footer_h),
            "expected compact ~26px footer height, got {footer_h:.1}px"
        );
    }

    #[test]
    fn telemetry_history_seeds_appends_caps_and_prunes() {
        let mut demo = DemoDataProvider::new();
        let snap1 = demo.collect_system_snapshot();
        let mut state = RadarUiState::new();

        // First call seeds baseline history ending at exact current value
        state.record_snapshot_telemetry(&snap1);
        let next_dev = snap1.find_by_port(3000)[0];
        let id = next_dev.identity();
        let hist = state.process_history(&id).expect("seeded history");
        assert_eq!(hist.cpu_samples.len(), TELEMETRY_SEED_SAMPLES);
        assert_eq!(hist.mem_mb_samples.len(), TELEMETRY_SEED_SAMPLES);
        assert!((hist.cpu_samples.last().unwrap() - next_dev.cpu_percent).abs() < 1e-4);

        // Same timestamp does NOT double-push
        state.record_snapshot_telemetry(&snap1);
        assert_eq!(
            state.process_history(&id).unwrap().cpu_samples.len(),
            TELEMETRY_SEED_SAMPLES
        );

        // Advancing timestamps appends up to TELEMETRY_HISTORY_CAPACITY (24) and stays capped
        for _ in 0..10 {
            let next_snap = demo.collect_system_snapshot();
            state.record_snapshot_telemetry(&next_snap);
        }
        let capped = state.process_history(&id).unwrap();
        assert_eq!(capped.cpu_samples.len(), TELEMETRY_HISTORY_CAPACITY);
        assert_eq!(capped.mem_mb_samples.len(), TELEMETRY_HISTORY_CAPACITY);

        // Removing a process prunes its telemetry entry on the next tick
        let mut pruned_snap = demo.collect_system_snapshot();
        pruned_snap.host_processes.retain(|p| p.pid != id.pid);
        state.record_snapshot_telemetry(&pruned_snap);
        assert!(state.process_history(&id).is_none());
    }

    #[test]
    fn wsl_process_inspector_and_enter_shortcut_render_cleanly() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(1240.0, 780.0));

        // Pressing Enter with no selection selects the first visible process
        let enter_raw = egui::RawInput {
            screen_rect: Some(screen),
            events: vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(enter_raw, |ctx| {
            let _ = state.show_frame(ctx, &snap);
        });
        assert!(state.selected.is_some());

        // Selecting a WSL process exercises the WSL / Linux badge + sparklines in both themes
        let wsl_proc = snap
            .all_processes()
            .into_iter()
            .find(|p| p.origin.is_wsl() && !p.ports.is_empty())
            .expect("demo has listening WSL process");
        state.selected = Some(wsl_proc.identity());
        for dark in [true, false] {
            state.set_dark_mode(dark);
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let _ = state.show_frame(ctx, &snap);
            });
            assert!(state.process_history(&wsl_proc.identity()).is_some());
        }
    }
}
