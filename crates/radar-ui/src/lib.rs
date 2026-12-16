//! `egui` UI library for **Dev Process Radar** (**Linear × OrbStack** quiet desktop craft).
//!
//! Pure presentation layer: consumes [`SystemSnapshot`]s and emits [`ActionRequest`]s
//! plus frame lifecycle signals ([`UiFrameOutput`]) without directly invoking OS APIs,
//! so it runs identically on Windows (native Win32 CPU renderer) and Linux (`--demo` mode).

pub mod context_menu;
pub mod header;
pub mod inspector;
pub mod overlays;
pub mod ports_view;
pub mod processes_view;
pub mod theme;
pub mod wsl_view;

use std::collections::{HashMap, HashSet};
use std::fmt;

use egui::{CornerRadius, Id, Key, Margin, Pos2, RichText, Sense, Stroke};
use radar_core::{
    is_system_noise, normalize_icon_cache_key, ActionOutcome, ActionRequest, DevCategory,
    FilterOptions, KillMode, KillScope, ProcessIdentity, ProcessInfo, ProcessOrigin, ProcessTree,
    SnapshotStats, SystemSnapshot,
};

const MAX_EXE_ICON_TEXTURES: usize = 256;

#[derive(Default)]
pub(crate) struct ExeIconTextures(HashMap<String, egui::TextureHandle>);

impl fmt::Debug for ExeIconTextures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ExeIconTextures")
            .field(&self.0.len())
            .finish()
    }
}

use crate::context_menu::{
    show_context_menu_overlay, ContextMenuState, ContextMenuTarget,
};
use crate::header::{render_footer, search_input_id, show_header, show_sidebar, HeaderSignals, TabCounts};
use crate::inspector::show_inspector_panel;
use crate::overlays::{
    show_kill_confirm_overlay, show_toast_stack, PendingConfirm, TimedToast,
};
use crate::ports_view::{
    compute_port_chip_counts, compute_visible_ports_from_refs, show_ports_tab_with_rows,
    visible_port_identities, PortChipCounts, PortQuickFilter, PortSortKey,
};
use crate::processes_view::{
    compute_chip_counts_from_refs, compute_visible_processes, compute_visible_processes_from_refs,
    confirm_group_kill, dispatch_or_confirm_kill, group_visible_processes,
    show_processes_tab_with_visible, visible_process_identities, ProcessSortKey, QuickChipCounts,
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

/// Process & Port view presentation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    /// Horizontal compact strips (`条形`).
    #[default]
    FlatList,
    /// Multi-column responsive card grid (`卡片`).
    Cards,
    /// Hierarchical parent-child process tree (`树形`).
    ProcessTree,
}

/// Quick filter selection on the **Processes** tab.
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
    DismissedMenu,
    ClearedSearch,
    ClosedInspector,
    RequestedHide,
}

/// Maximum number of rolling telemetry samples retained per process.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const TELEMETRY_HISTORY_CAPACITY: usize = 24;
#[cfg_attr(not(test), allow(dead_code))]
const TELEMETRY_SEED_SAMPLES: usize = 20;

/// Rolling per-process CPU% and Memory (MB) samples retained for unit telemetry checks.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone)]
pub(crate) struct ProcessHistory {
    pub cpu_samples: Vec<f32>,
    pub mem_mb_samples: Vec<f32>,
}

impl ProcessHistory {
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcessFilterCacheKey {
    snapshot_fp: u64,
    query: String,
    show_system: bool,
    quick_filter: QuickFilter,
    process_sort: ProcessSortKey,
    sort_descending: bool,
    view_mode: ViewMode,
    category: Option<DevCategory>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChipCountsCacheKey {
    snapshot_fp: u64,
    query: String,
    show_system: bool,
    view_mode: ViewMode,
    category: Option<DevCategory>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PortFilterCacheKey {
    snapshot_fp: u64,
    query: String,
    show_system: bool,
    port_quick_filter: PortQuickFilter,
    port_sort: PortSortKey,
    port_sort_descending: bool,
}

#[derive(Debug, Default)]
pub(crate) struct FrameCache {
    initialized: bool,
    snapshot_fp: u64,
    full_tree: ProcessTree,
    stats: SnapshotStats,
    proc_key: Option<ProcessFilterCacheKey>,
    visible_proc_indices: Vec<usize>,
    processes_tab_count: usize,
    chip_key: Option<ChipCountsCacheKey>,
    chip_counts: QuickChipCounts,
    port_key: Option<PortFilterCacheKey>,
    visible_port_pairs: Vec<(usize, usize)>,
    port_counts: PortChipCounts,
    all_ports_count: usize,
    wsl_key: Option<(u64, String)>,
    wsl_items_count: usize,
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
    pub port_quick_filter: PortQuickFilter,
    pub(crate) process_sort: ProcessSortKey,
    pub(crate) port_sort: PortSortKey,
    pub(crate) port_sort_descending: bool,
    pub(crate) dark_mode: bool,
    pub(crate) applied_theme_mode: Option<bool>,
    pub sidebar_open: bool,
    pub(crate) paused: bool,
    pub(crate) hotkey_label: String,
    pub(crate) focus_search_requested: bool,
    pub(crate) scroll_to_selected: bool,
    pub(crate) select_first_pending: bool,
    pub(crate) collapsed_nodes: HashSet<(ProcessOrigin, u32)>,
    pub(crate) expanded_groups: HashSet<String>,
    pub(crate) context_menu: Option<ContextMenuState>,
    pub(crate) last_window_focused: bool,
    pub(crate) pending_confirm: Option<PendingConfirm>,
    pub(crate) toasts: Vec<TimedToast>,
    pub(crate) next_toast_id: u64,
    pub(crate) telemetry_history: HashMap<ProcessIdentity, ProcessHistory>,
    pub(crate) last_telemetry_timestamp_ms: Option<u64>,
    pub(crate) exe_icons: ExeIconTextures,
    pub(crate) frame_cache: Option<FrameCache>,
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
            port_quick_filter: PortQuickFilter::All,
            process_sort: ProcessSortKey::Relevance,
            port_sort: PortSortKey::Port,
            port_sort_descending: false,
            dark_mode: true,
            applied_theme_mode: None,
            sidebar_open: true,
            paused: false,
            hotkey_label: String::new(),
            focus_search_requested: false,
            scroll_to_selected: false,
            select_first_pending: false,
            collapsed_nodes: HashSet::new(),
            expanded_groups: HashSet::new(),
            context_menu: None,
            last_window_focused: true,
            pending_confirm: None,
            toasts: Vec::new(),
            next_toast_id: 1,
            telemetry_history: HashMap::new(),
            last_telemetry_timestamp_ms: None,
            exe_icons: ExeIconTextures::default(),
            frame_cache: None,
        }
    }
}

impl RadarUiState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply_theme(ctx: &egui::Context) {
        apply_theme_mode(ctx, true);
    }

    pub fn apply_theme_mode(ctx: &egui::Context, dark_mode: bool) {
        apply_theme_mode(ctx, dark_mode);
    }

    pub fn set_tab(&mut self, tab: UiTab) {
        self.active_tab = tab;
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.view_mode = mode;
    }

    pub fn set_dark_mode(&mut self, dark_mode: bool) {
        if self.dark_mode != dark_mode {
            self.dark_mode = dark_mode;
            self.applied_theme_mode = None;
        }
    }

    pub fn is_dark_mode(&self) -> bool {
        self.dark_mode
    }

    pub fn is_sidebar_open(&self) -> bool {
        self.sidebar_open
    }

    pub fn set_sidebar_open(&mut self, open: bool) {
        self.sidebar_open = open;
    }

    pub fn process_sort(&self) -> (ProcessSortKey, bool) {
        (self.process_sort, self.filter.sort_descending)
    }

    pub fn set_process_sort(&mut self, key: ProcessSortKey, descending: bool) {
        self.process_sort = key;
        self.filter.sort_by = key.to_core_sort();
        self.filter.sort_descending = descending;
    }

    pub fn port_sort(&self) -> (PortSortKey, bool) {
        (self.port_sort, self.port_sort_descending)
    }

    pub fn set_port_sort(&mut self, key: PortSortKey, descending: bool) {
        self.port_sort = key;
        self.port_sort_descending = descending;
    }

    /// Upload an extracted local `.exe` RGBA icon bitmap into the `egui` texture atlas.
    pub fn ingest_exe_icon(
        &mut self,
        ctx: &egui::Context,
        key: String,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let Some(expected_len) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return;
        };
        if rgba.len() != expected_len {
            return;
        }
        if !self.exe_icons.0.contains_key(&key) && self.exe_icons.0.len() >= MAX_EXE_ICON_TEXTURES
        {
            return;
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [width as usize, height as usize],
            rgba,
        );
        let handle = ctx.load_texture(
            format!("radar_exe_icon:{key}"),
            image,
            egui::TextureOptions::LINEAR,
        );
        self.exe_icons.0.insert(key, handle);
    }

    pub(crate) fn lookup_process_icon(&self, proc: &ProcessInfo) -> Option<&egui::TextureHandle> {
        if !proc.origin.is_windows() {
            return None;
        }
        let exe_path = proc.exe_path.as_deref()?;
        let key = normalize_icon_cache_key(exe_path)?;
        self.exe_icons.0.get(&key)
    }

    pub(crate) fn lookup_group_icon(
        &self,
        primary: &ProcessInfo,
        members: &[&ProcessInfo],
    ) -> Option<&egui::TextureHandle> {
        if let Some(tex) = self.lookup_process_icon(primary) {
            return Some(tex);
        }
        members
            .iter()
            .find_map(|member| self.lookup_process_icon(member))
    }

    pub fn set_show_system(&mut self, show_system: bool) {
        self.filter.show_system = show_system;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.filter.query = query.into();
    }

    pub fn set_hotkey_label(&mut self, label: impl Into<String>) {
        self.hotkey_label = label.into().trim().to_string();
    }

    pub fn focus_search(&mut self) {
        self.focus_search_requested = true;
    }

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

    pub fn request_select_first(&mut self) {
        self.select_first_pending = true;
    }

    pub fn push_outcome(&mut self, outcome: ActionOutcome) {
        self.push_toast(outcome.ok, outcome.message);
    }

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
        if self.toasts.len() > 8 {
            let overflow = self.toasts.len() - 8;
            self.toasts.drain(0..overflow);
        }
    }

    pub fn toggle_process_sort(&mut self, key: ProcessSortKey) {
        if self.process_sort == key {
            self.filter.sort_descending = !self.filter.sort_descending;
        } else {
            self.process_sort = key;
            self.filter.sort_by = key.to_core_sort();
            self.filter.sort_descending = key.default_descending();
        }
    }

    pub fn toggle_port_sort(&mut self, key: PortSortKey) {
        if self.port_sort == key {
            self.port_sort_descending = !self.port_sort_descending;
        } else {
            self.port_sort = key;
            self.port_sort_descending = key.default_descending();
        }
    }

    pub fn handle_escape(&mut self) -> EscapeEffect {
        if self.pending_confirm.is_some() {
            self.pending_confirm = None;
            return EscapeEffect::DismissedConfirm;
        }
        if self.context_menu.is_some() {
            self.context_menu = None;
            return EscapeEffect::DismissedMenu;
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

    pub fn move_selection(&mut self, delta: isize, snapshot: &SystemSnapshot) -> bool {
        let ids = self.visible_identities_for_active_tab(snapshot);
        if ids.is_empty() {
            return false;
        }
        let next_idx = match &self.selected {
            Some(sel) => {
                if let Some(cur) = ids
                    .iter()
                    .position(|id| id.origin == sel.origin && sel.matches_live(id.pid, id.start_time_ticks))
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

    /// Record rolling CPU% and Memory MB samples for developer processes + currently selected
    /// process (avoids allocating history vectors for hundreds of hidden OS system processes).
    pub(crate) fn record_snapshot_telemetry(&mut self, snapshot: &SystemSnapshot) {
        let is_new_tick = self.last_telemetry_timestamp_ms != Some(snapshot.timestamp_ms);
        let mut any_proc = false;

        const BYTES_PER_MB: f32 = 1024.0 * 1024.0;
        let mut live = HashSet::new();
        for proc in snapshot.iter_processes() {
            any_proc = true;
            let is_selected = self
                .selected
                .as_ref()
                .is_some_and(|s| s.matches_process(proc));
            if !self.filter.show_system && !is_selected && is_system_noise(proc) {
                continue;
            }
            let id = proc.identity();
            let cpu = proc.cpu_percent.max(0.0);
            let mem_mb = proc.memory_bytes as f32 / BYTES_PER_MB;
            if is_new_tick {
                live.insert(id.clone());
            }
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

        if !any_proc {
            if is_new_tick {
                self.telemetry_history.clear();
                self.last_telemetry_timestamp_ms = Some(snapshot.timestamp_ms);
            }
            return;
        }

        if is_new_tick {
            self.telemetry_history.retain(|id, _| live.contains(id));
            self.last_telemetry_timestamp_ms = Some(snapshot.timestamp_ms);
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn process_history(&self, id: &ProcessIdentity) -> Option<&ProcessHistory> {
        self.telemetry_history.get(id)
    }

    /// Render one frame of **Dev Process Radar** using the calm **OrbStack × Linear** spatial layout.
    pub fn show_frame(
        &mut self,
        ctx: &egui::Context,
        snapshot: &SystemSnapshot,
    ) -> UiFrameOutput {
        if self.applied_theme_mode != Some(self.dark_mode) {
            apply_theme_mode(ctx, self.dark_mode);
            self.applied_theme_mode = Some(self.dark_mode);
        }

        // Clear stale selection if the PID exited or was reused by a different process instance.
        let snap_has_procs =
            !snapshot.host_processes.is_empty() || !snapshot.wsl_distros.is_empty();
        if snap_has_procs {
            if let Some(ref sel) = self.selected {
                if snapshot.find_process_identity(sel).is_none() {
                    self.selected = None;
                }
            }
        }

        self.record_snapshot_telemetry(snapshot);

        let all_procs = snapshot.all_processes();
        let fp = snapshot_fingerprint(snapshot);
        let mut cache = self.frame_cache.take().unwrap_or_default();
        if !cache.initialized || cache.snapshot_fp != fp {
            cache.initialized = true;
            cache.snapshot_fp = fp;
            cache.full_tree = ProcessTree::build_refs(&all_procs);
            cache.stats = snapshot.summary_stats();
        }

        if self.select_first_pending && !all_procs.is_empty() {
            self.select_first_visible(snapshot);
        }

        let mut output = UiFrameOutput::default();
        self.handle_keyboard(ctx, snapshot, &cache.full_tree, &mut output);

        let ptr_to_idx: Option<HashMap<usize, usize>> = {
            let need_proc = cache.proc_key.as_ref().is_none_or(|k| {
                k.snapshot_fp != fp
                    || k.query != self.filter.query
                    || k.show_system != self.filter.show_system
                    || k.quick_filter != self.quick_filter
                    || k.process_sort != self.process_sort
                    || k.sort_descending != self.filter.sort_descending
                    || k.view_mode != self.view_mode
                    || k.category != self.filter.category
            });
            let need_port = cache.port_key.as_ref().is_none_or(|k| {
                k.snapshot_fp != fp
                    || k.query != self.filter.query
                    || k.show_system != self.filter.show_system
                    || k.port_quick_filter != self.port_quick_filter
                    || k.port_sort != self.port_sort
                    || k.port_sort_descending != self.port_sort_descending
            });
            if need_proc || need_port {
                Some(
                    all_procs
                        .iter()
                        .enumerate()
                        .map(|(i, &p)| (p as *const ProcessInfo as usize, i))
                        .collect(),
                )
            } else {
                None
            }
        };

        let proc_key = ProcessFilterCacheKey {
            snapshot_fp: fp,
            query: self.filter.query.clone(),
            show_system: self.filter.show_system,
            quick_filter: self.quick_filter,
            process_sort: self.process_sort,
            sort_descending: self.filter.sort_descending,
            view_mode: self.view_mode,
            category: self.filter.category,
        };
        if cache.proc_key.as_ref() != Some(&proc_key) {
            let vis = compute_visible_processes_from_refs(&all_procs, self);
            let map = ptr_to_idx.as_ref().expect("ptr_to_idx computed");
            cache.visible_proc_indices = vis
                .iter()
                .filter_map(|&p| map.get(&(p as *const ProcessInfo as usize)).copied())
                .collect();
            cache.processes_tab_count = if matches!(self.view_mode, ViewMode::FlatList | ViewMode::Cards) {
                group_visible_processes(&vis).len()
            } else {
                vis.len()
            };
            cache.proc_key = Some(proc_key);
        }
        let visible_procs: Vec<&ProcessInfo> = cache
            .visible_proc_indices
            .iter()
            .filter_map(|&i| all_procs.get(i).copied())
            .collect();

        let chip_key = ChipCountsCacheKey {
            snapshot_fp: fp,
            query: self.filter.query.clone(),
            show_system: self.filter.show_system,
            view_mode: self.view_mode,
            category: self.filter.category,
        };
        if cache.chip_key.as_ref() != Some(&chip_key) {
            cache.chip_counts = compute_chip_counts_from_refs(&all_procs, self);
            cache.chip_key = Some(chip_key);
        }

        let port_key = PortFilterCacheKey {
            snapshot_fp: fp,
            query: self.filter.query.clone(),
            show_system: self.filter.show_system,
            port_quick_filter: self.port_quick_filter,
            port_sort: self.port_sort,
            port_sort_descending: self.port_sort_descending,
        };
        if cache.port_key.as_ref() != Some(&port_key) {
            let all_matching =
                compute_visible_ports_from_refs(&all_procs, self, PortQuickFilter::All);
            cache.all_ports_count = all_matching.len();
            cache.port_counts = compute_port_chip_counts(&all_matching);
            let map = ptr_to_idx.as_ref().expect("ptr_to_idx computed");
            let quick = self.port_quick_filter;
            cache.visible_port_pairs = all_matching
                .into_iter()
                .filter(|(p, b)| quick.matches(p, b))
                .filter_map(|(p, b)| {
                    let proc_idx = *map.get(&(p as *const ProcessInfo as usize))?;
                    let port_idx = p.ports.iter().position(|pb| std::ptr::eq(pb, b))?;
                    Some((proc_idx, port_idx))
                })
                .collect();
            cache.port_key = Some(port_key);
        }
        let visible_ports: Vec<(&ProcessInfo, &radar_core::PortBinding)> = cache
            .visible_port_pairs
            .iter()
            .filter_map(|&(proc_idx, port_idx)| {
                let p = all_procs.get(proc_idx).copied()?;
                let b = p.ports.get(port_idx)?;
                Some((p, b))
            })
            .collect();

        if cache.wsl_key.as_ref().is_none_or(|(kfp, kq)| *kfp != fp || kq != &self.filter.query) {
            cache.wsl_items_count = wsl_tab_item_count(snapshot, self);
            cache.wsl_key = Some((fp, self.filter.query.clone()));
        }

        let tab_counts = TabCounts {
            processes: cache.processes_tab_count,
            ports: cache.all_ports_count,
            wsl_items: cache.wsl_items_count,
        };

        let palette = RadarPalette::for_mode(self.dark_mode);
        let confirm_was_none = self.pending_confirm.is_none();
        let menu_was_open = self.context_menu.is_some();

        // 1. Quiet 28px full-width bottom status bar
        render_footer(ctx, self, snapshot, &cache.stats, tab_counts, &palette);

        // 2. Unified full-width 52px Top Command & Navigation Bar (must precede Left SidePanel)
        let header_signals = show_header(ctx, self, snapshot, &cache.stats, tab_counts, &palette);
        if header_signals.theme_toggled {
            apply_theme_mode(ctx, self.dark_mode);
            self.applied_theme_mode = Some(self.dark_mode);
        }
        let palette = RadarPalette::for_mode(self.dark_mode);

        // 3. Instant-collapsible 192px Left Filter & Telemetry Sidebar (0ms toggle)
        let sidebar_signals = if self.sidebar_open {
            show_sidebar(
                ctx,
                self,
                snapshot,
                &cache.stats,
                tab_counts,
                cache.chip_counts,
                cache.port_counts,
                &palette,
            )
        } else {
            HeaderSignals::default()
        };
        if sidebar_signals.theme_toggled {
            apply_theme_mode(ctx, self.dark_mode);
            self.applied_theme_mode = Some(self.dark_mode);
        }
        let palette = RadarPalette::for_mode(self.dark_mode);
        if header_signals.refresh_requested || sidebar_signals.refresh_requested {
            output.refresh_requested = true;
        }

        // 4. Collapsible Right-Hand Process Inspector Drawer
        show_inspector_panel(
            ctx,
            self,
            snapshot,
            &all_procs,
            &visible_procs,
            &cache.full_tree,
            &mut output.actions,
            &palette,
        );

        // 5. Spacious Central Panel (Active View + blank-canvas interactions)
        let mut canvas_bg_clicked = false;
        let mut canvas_bg_secondary: Option<Pos2> = None;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(palette.bg_canvas)
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                let bg_rect = ui.max_rect();
                let bg_resp = ui.interact(
                    bg_rect,
                    Id::new("radar_central_bg_canvas"),
                    Sense::click(),
                );

                if !snapshot.warnings.is_empty() {
                    render_warnings_strip(ui, &snapshot.warnings, &palette);
                }

                match self.active_tab {
                    UiTab::Processes => {
                        show_processes_tab_with_visible(
                            ui,
                            self,
                            &visible_procs,
                            &cache.full_tree,
                            &mut output.actions,
                            &palette,
                        );
                    }
                    UiTab::Ports => {
                        show_ports_tab_with_rows(
                            ui,
                            self,
                            &visible_ports,
                            &cache.full_tree,
                            &mut output.actions,
                            &palette,
                        );
                    }
                    UiTab::WslAndContainers => {
                        if show_wsl_tab(
                            ui,
                            self,
                            snapshot,
                            &cache.full_tree,
                            &mut output.actions,
                            &palette,
                        ) {
                            output.refresh_requested = true;
                        }
                    }
                }

                canvas_bg_clicked = bg_resp.clicked();
                if bg_resp.secondary_clicked() {
                    canvas_bg_secondary = ui.ctx().pointer_interact_pos();
                }
            });

        self.frame_cache = Some(cache);

        let current_frame = ctx.cumulative_frame_nr();
        let menu_opened_this_frame = self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.opened_frame == current_frame);
        if !menu_was_open
            && !menu_opened_this_frame
            && confirm_was_none
            && self.pending_confirm.is_none()
        {
            if let Some(pos) = canvas_bg_secondary {
                crate::context_menu::open_context_menu(
                    self,
                    ctx,
                    pos,
                    ContextMenuTarget::Canvas,
                );
            } else if canvas_bg_clicked {
                self.selected = None;
            }
        }

        // 6. Foreground Overlays (Menu rendered before Confirmation Modal so Confirm sits above)
        let mut menu_refresh = false;
        let mut menu_theme_toggled = false;
        show_context_menu_overlay(
            ctx,
            self,
            snapshot,
            &mut output.actions,
            &mut menu_refresh,
            &mut menu_theme_toggled,
            &palette,
        );
        if menu_refresh {
            output.refresh_requested = true;
        }
        if menu_theme_toggled {
            apply_theme_mode(ctx, self.dark_mode);
            self.applied_theme_mode = Some(self.dark_mode);
        }
        let palette = RadarPalette::for_mode(self.dark_mode);

        if confirm_was_none {
            if let Some(ref mut confirm) = self.pending_confirm {
                if confirm.opened_frame() == 0 {
                    let frame = ctx.cumulative_frame_nr();
                    match confirm {
                        PendingConfirm::Process(c) => c.opened_frame = frame,
                        PendingConfirm::Container(c) => c.opened_frame = frame,
                    }
                }
            }
        }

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
        full_tree: &ProcessTree,
        output: &mut UiFrameOutput,
    ) {
        let search_id = search_input_id();
        let search_focused = ctx.memory(|m| m.has_focus(search_id));
        let typing = search_focused || ctx.wants_keyboard_input();
        let confirm_open = self.pending_confirm.is_some();
        let menu_open = self.context_menu.is_some();

        let key_with_cmd = |i: &egui::InputState, target: Key| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if *key == target
                        && (modifiers.ctrl || modifiers.command || i.modifiers.ctrl || i.modifiers.command)
                        && !modifiers.alt
                        && !modifiers.shift
                        && !i.modifiers.alt
                        && !i.modifiers.shift
                )
            })
        };

        let (
            esc,
            esc_key,
            focus_k,
            focus_slash,
            toggle_sidebar,
            refresh,
            quit,
            tab1,
            tab2,
            tab3,
            arrow_down,
            arrow_up,
            enter_inspect,
            delete_confirm,
            copy_selected,
        ) = ctx.input(|i| {
            let no_mods =
                !i.modifiers.ctrl && !i.modifiers.command && !i.modifiers.alt && !i.modifiers.shift;
            let no_cmd_alt = !i.modifiers.ctrl && !i.modifiers.command && !i.modifiers.alt;
            let unlocked = !typing && !confirm_open && !menu_open;
            let esc_pressed = i.key_pressed(Key::Escape);
            (
                no_cmd_alt && esc_pressed,
                esc_pressed,
                !confirm_open && key_with_cmd(i, Key::K),
                unlocked && no_mods && i.key_pressed(Key::Slash),
                !confirm_open && !menu_open && !typing && key_with_cmd(i, Key::B),
                !confirm_open
                    && !menu_open
                    && ((no_mods && i.key_pressed(Key::F5)) || key_with_cmd(i, Key::R)),
                !confirm_open && !typing && key_with_cmd(i, Key::Q),
                unlocked && no_mods && i.key_pressed(Key::Num1),
                unlocked && no_mods && i.key_pressed(Key::Num2),
                unlocked && no_mods && i.key_pressed(Key::Num3),
                unlocked && no_mods && i.key_pressed(Key::ArrowDown),
                unlocked && no_mods && i.key_pressed(Key::ArrowUp),
                unlocked && no_mods && i.key_pressed(Key::Enter),
                unlocked && no_mods && i.key_pressed(Key::Delete),
                unlocked && i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
            )
        });

        if quit {
            output.quit_requested = true;
        }
        if refresh {
            output.refresh_requested = true;
        }
        if toggle_sidebar {
            self.sidebar_open = !self.sidebar_open;
        }
        if focus_k || focus_slash {
            self.context_menu = None;
            self.focus_search_requested = true;
            if focus_slash {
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
                EscapeEffect::DismissedConfirm
                | EscapeEffect::DismissedMenu
                | EscapeEffect::ClosedInspector => {}
            }
        } else if !esc_key {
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
            } else if delete_confirm {
                if let Some(sel) = self.selected.clone() {
                    if self.active_tab == UiTab::Processes
                        && matches!(self.view_mode, ViewMode::FlatList | ViewMode::Cards)
                    {
                        let visible = compute_visible_processes(snapshot, self);
                        let groups = group_visible_processes(&visible);
                        if let Some(grp) = groups
                            .iter()
                            .find(|g| g.members.iter().any(|m| sel.matches_process(m)))
                        {
                            confirm_group_kill(grp, KillMode::Graceful, self);
                        } else if let Some(proc) = snapshot.find_process_identity(&sel) {
                            dispatch_or_confirm_kill(
                                proc,
                                KillMode::Graceful,
                                KillScope::Single,
                                0,
                                self,
                                &mut output.actions,
                            );
                        }
                    } else if let Some(proc) = snapshot.find_process_identity(&sel) {
                        let desc_count = full_tree.descendant_count(&proc.origin, proc.pid);
                        let scope = if desc_count > 0 {
                            KillScope::ProcessTree
                        } else {
                            KillScope::Single
                        };
                        dispatch_or_confirm_kill(
                            proc,
                            KillMode::Graceful,
                            scope,
                            desc_count,
                            self,
                            &mut output.actions,
                        );
                    }
                    if let Some(PendingConfirm::Process(ref mut c)) = self.pending_confirm {
                        c.opened_frame = ctx.cumulative_frame_nr();
                    }
                }
            } else if copy_selected {
                if let Some(sel) = &self.selected {
                    if let Some(proc) = snapshot.find_process_identity(sel) {
                        let text = proc
                            .cmdline
                            .clone()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| format!("PID {}", proc.pid));
                        output.actions.push(ActionRequest::CopyText { text });
                    }
                }
            } else if enter_inspect {
                if self.selected.is_none() {
                    self.select_first_visible(snapshot);
                } else if let Some(sel) = self.selected.clone() {
                    if self.active_tab == UiTab::Processes
                        && matches!(self.view_mode, ViewMode::FlatList | ViewMode::Cards)
                    {
                        let visible = compute_visible_processes(snapshot, self);
                        let groups = group_visible_processes(&visible);
                        if let Some(grp) = groups.iter().find(|g| {
                            g.members.len() > 1 && g.members.iter().any(|m| sel.matches_process(m))
                        }) {
                            let key = grp.group_key.clone();
                            if !self.expanded_groups.remove(&key) {
                                self.expanded_groups.insert(key);
                            }
                        }
                    } else if self.active_tab == UiTab::Processes
                        && self.view_mode == ViewMode::ProcessTree
                    {
                        let visible = compute_visible_processes(snapshot, self);
                        let tree = ProcessTree::build_refs(&visible);
                        if let Some(idx) = visible.iter().position(|p| sel.matches_process(p)) {
                            if !tree.child_indices(idx).is_empty() {
                                let key = (sel.origin, sel.pid);
                                if !self.collapsed_nodes.remove(&key) {
                                    self.collapsed_nodes.insert(key);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn snapshot_fingerprint(snapshot: &SystemSnapshot) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;
    #[inline]
    fn mix(h: &mut u64, v: u64) {
        *h ^= v;
        *h = h.wrapping_mul(FNV_PRIME);
    }

    let mut h = FNV_OFFSET;
    mix(&mut h, snapshot.timestamp_ms);
    mix(&mut h, snapshot.used_memory_bytes);
    mix(&mut h, snapshot.total_memory_bytes);
    mix(&mut h, u64::from(snapshot.total_cpu_percent.to_bits()));
    mix(&mut h, u64::from(snapshot.is_demo));
    mix(&mut h, snapshot.warnings.len() as u64);
    mix(&mut h, snapshot.host_processes.len() as u64);
    for p in &snapshot.host_processes {
        mix(&mut h, u64::from(p.pid));
        mix(&mut h, u64::from(p.ppid));
        mix(&mut h, p.start_time_ticks);
        mix(&mut h, p.memory_bytes);
        mix(&mut h, u64::from(p.cpu_percent.to_bits()));
        mix(&mut h, p.ports.len() as u64);
        mix(&mut h, p.trust as u64);
        mix(&mut h, u64::from(p.is_system));
    }
    mix(&mut h, snapshot.wsl_distros.len() as u64);
    for d in &snapshot.wsl_distros {
        mix(&mut h, d.collected_at_ms);
        mix(&mut h, d.processes.len() as u64);
        for p in &d.processes {
            mix(&mut h, u64::from(p.pid));
            mix(&mut h, u64::from(p.ppid));
            mix(&mut h, p.start_time_ticks);
            mix(&mut h, p.memory_bytes);
            mix(&mut h, u64::from(p.cpu_percent.to_bits()));
            mix(&mut h, p.ports.len() as u64);
        }
        mix(&mut h, d.containers.len() as u64);
        for c in &d.containers {
            mix(&mut h, c.id.len() as u64);
            mix(&mut h, c.state as u64);
            mix(&mut h, c.status.len() as u64);
        }
    }
    match &snapshot.wsl_status {
        radar_core::WslHostStatus::Sleeping => mix(&mut h, 1),
        radar_core::WslHostStatus::Active { running_distros } => {
            mix(&mut h, 2);
            mix(&mut h, running_distros.len() as u64);
        }
        radar_core::WslHostStatus::Unavailable => mix(&mut h, 3),
        radar_core::WslHostStatus::Error { message } => {
            mix(&mut h, 4);
            mix(&mut h, message.len() as u64);
        }
    }
    h
}

fn render_warnings_strip(ui: &mut egui::Ui, warnings: &[String], p: &RadarPalette) {
    egui::Frame::NONE
        .fill(blend(p.bg_canvas, p.amber, if p.dark_mode { 0.12 } else { 0.08 }))
        .stroke(Stroke::new(1.0_f32, blend(p.bg_canvas, p.amber, 0.32)))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::symmetric(16, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("提示")
                        .size(11.2)
                        .strong()
                        .color(p.amber),
                );
                ui.label(
                    RichText::new(warnings.join("  ·  "))
                        .size(11.2)
                        .color(p.text_primary),
                );
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlays::{is_high_risk_kill, PendingContainerConfirm, PendingKillConfirm};
    use crate::ports_view::compute_visible_ports;
    use egui::{Rect, Vec2};
    use radar_core::{ContainerActionKind, ContainerRuntime, DemoDataProvider, KillMode, KillScope, WslHostStatus};

    fn demo_snapshot() -> SystemSnapshot {
        let mut demo = DemoDataProvider::new();
        demo.collect_system_snapshot()
    }

    #[test]
    fn filtering_smart_system_toggle_and_quick_chips() {
        let snap = demo_snapshot();
        let mut state = RadarUiState::new();

        let dev_only = compute_visible_processes(&snap, &state);
        assert!(dev_only.len() >= 20);
        assert!(dev_only.iter().all(|p| !radar_core::is_system_noise(p)));

        state.set_show_system(true);
        let with_sys = compute_visible_processes(&snap, &state);
        assert!(with_sys.len() > dev_only.len());

        state.set_show_system(false);
        state.quick_filter = QuickFilter::Listening;
        let listening = compute_visible_processes(&snap, &state);
        assert!(!listening.is_empty());
        assert!(listening.iter().all(|p| !p.ports.is_empty()));

        state.quick_filter = QuickFilter::HighMem;
        let high_mem = compute_visible_processes(&snap, &state);
        assert!(!high_mem.is_empty());
        assert!(high_mem
            .iter()
            .all(|p| p.memory_bytes >= processes_view::HIGH_MEM_THRESHOLD_BYTES));

        state.quick_filter = QuickFilter::Windows;
        let win_only = compute_visible_processes(&snap, &state);
        assert!(!win_only.is_empty());
        assert!(win_only.iter().all(|p| p.origin.is_windows()));

        state.quick_filter = QuickFilter::Wsl;
        let wsl_only = compute_visible_processes(&snap, &state);
        assert!(!wsl_only.is_empty());
        assert!(wsl_only.iter().all(|p| p.origin.is_wsl()));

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

        state.toggle_process_sort(ProcessSortKey::Memory);
        assert!(state.filter.sort_descending);
        let mem_desc = compute_visible_processes(&snap, &state);
        assert!(mem_desc.len() >= 2);
        assert!(mem_desc.first().unwrap().memory_bytes >= mem_desc.last().unwrap().memory_bytes);

        state.toggle_process_sort(ProcessSortKey::Memory);
        assert!(!state.filter.sort_descending);
        let mem_asc = compute_visible_processes(&snap, &state);
        assert!(mem_asc.first().unwrap().memory_bytes <= mem_asc.last().unwrap().memory_bytes);

        state.toggle_process_sort(ProcessSortKey::Cpu);
        assert!(state.filter.sort_descending);
        let cpu_desc = compute_visible_processes(&snap, &state);
        assert!(cpu_desc.first().unwrap().cpu_percent >= cpu_desc.last().unwrap().cpu_percent);

        let ports_asc = compute_visible_ports(&snap, &state);
        assert!(ports_asc.len() >= 6);
        assert!(ports_asc.first().unwrap().1.port <= ports_asc.last().unwrap().1.port);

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

        assert!(state.move_selection(1, &snap));
        let second = state.selected.clone().unwrap();
        assert_ne!(first.pid, second.pid);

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
        assert!(is_high_risk_kill(sys_proc));
        state.pending_confirm = Some(
            PendingKillConfirm::from_process(
                sys_proc,
                KillMode::Force,
                KillScope::Single,
                0,
            )
            .into(),
        );

        assert_eq!(state.handle_escape(), EscapeEffect::DismissedConfirm);
        assert!(state.pending_confirm.is_none());
        assert_eq!(state.filter.query, "node");
        assert!(state.selected.is_some());

        crate::context_menu::open_context_menu(
            &mut state,
            &egui::Context::default(),
            Pos2::new(100.0, 100.0),
            ContextMenuTarget::Canvas,
        );
        assert_eq!(state.handle_escape(), EscapeEffect::DismissedMenu);
        assert!(state.context_menu.is_none());
        assert_eq!(state.filter.query, "node");

        assert_eq!(state.handle_escape(), EscapeEffect::ClearedSearch);
        assert!(state.filter.query.is_empty());
        assert!(state.selected.is_some());

        assert_eq!(state.handle_escape(), EscapeEffect::ClosedInspector);
        assert!(state.selected.is_none());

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

        // Even non-system dev processes must prompt in the confirmation modal (never direct-kill).
        let next_dev = snap.find_by_port(3000)[0];
        assert!(!is_high_risk_kill(next_dev));
        let mut actions = Vec::new();
        dispatch_or_confirm_kill(
            next_dev,
            KillMode::Graceful,
            KillScope::ProcessTree,
            0,
            &mut state,
            &mut actions,
        );
        assert!(actions.is_empty());
        assert!(state.pending_confirm.is_some());

        let sys = snap
            .all_processes()
            .into_iter()
            .find(|p| radar_core::is_system_noise(p))
            .unwrap();
        assert!(is_high_risk_kill(sys));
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

        let out = render_step(&mut state, &snap, egui::RawInput::default());
        assert!(!out.hide_requested);
        assert!(!out.paused);
        assert!(!out.show_system);
        assert!(state.selected.is_some());

        state.set_view_mode(ViewMode::ProcessTree);
        state.set_dark_mode(false);
        let _ = render_step(&mut state, &snap, egui::RawInput::default());
        assert!(!ctx.style().visuals.dark_mode);

        state.set_tab(UiTab::Ports);
        let _ = render_step(&mut state, &snap, egui::RawInput::default());

        state.set_dark_mode(true);
        state.set_tab(UiTab::WslAndContainers);
        let _ = render_step(&mut state, &snap, egui::RawInput::default());
        assert!(ctx.style().visuals.dark_mode);

        let mut stopped_snap = snap.clone();
        stopped_snap.wsl_status = WslHostStatus::Sleeping;
        stopped_snap.wsl_distros.clear();
        let _ = render_step(&mut state, &stopped_snap, egui::RawInput::default());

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

        run_key(&mut state, Key::Num2, egui::Modifiers::NONE);
        assert_eq!(state.active_tab, UiTab::Ports);
        run_key(&mut state, Key::Num3, egui::Modifiers::NONE);
        assert_eq!(state.active_tab, UiTab::WslAndContainers);
        run_key(&mut state, Key::Num1, egui::Modifiers::NONE);
        assert_eq!(state.active_tab, UiTab::Processes);

        run_key(&mut state, Key::ArrowDown, egui::Modifiers::NONE);
        let first_pid = state.selected.as_ref().expect("selected on ArrowDown").pid;
        run_key(&mut state, Key::ArrowDown, egui::Modifiers::NONE);
        let second_pid = state.selected.as_ref().unwrap().pid;
        assert_ne!(first_pid, second_pid);

        let refresh_out = run_key(&mut state, Key::F5, egui::Modifiers::NONE);
        assert!(refresh_out.refresh_requested);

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

        state
            .collapsed_nodes
            .insert((ProcessOrigin::Windows, 13100));
        let collapsed_ids = visible_process_identities(&snap, &state);
        assert_eq!(collapsed_ids.len() + 2, all_ids.len());
        assert!(!collapsed_ids.iter().any(|id| id.pid == 13188));
        assert!(!collapsed_ids.iter().any(|id| id.pid == 13204));

        let wsl_count = wsl_tab_item_count(&snap, &state);
        assert!(wsl_count >= 9);
    }

    #[test]
    fn header_stays_compact_and_tab_bar_visible_at_1240x780() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(1240.0, 780.0));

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

        // Unified 52px full-width top bar + 192px collapsible sidebar + 28px footer -> >= 690px canvas height!
        let header_h = central_rect.top();
        assert!(
            (48.0..=58.0).contains(&header_h),
            "expected compact 52px top command bar, got {header_h:.1}px"
        );
        assert!(
            central_rect.height() >= 690.0,
            "expected spacious central panel >= 690px, got {:.1}px",
            central_rect.height()
        );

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
            (48.0..=58.0).contains(&central_rect.top()),
            "header height bloated with inspector open: {:.1}px",
            central_rect.top()
        );
        assert!(
            central_rect.width() >= 640.0 && central_rect.width() <= 690.0,
            "expected central width ~668px with 192px sidebar + 380px inspector, got {:.1}px",
            central_rect.width()
        );
        let footer_h = screen.bottom() - central_rect.bottom();
        assert!(
            (26.0..=32.0).contains(&footer_h),
            "expected quiet ~28px footer height, got {footer_h:.1}px"
        );

        state.set_sidebar_open(false);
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
            central_rect.left().abs() <= 1.0,
            "expected full-bleed left edge when sidebar collapsed, got {:.1}px",
            central_rect.left()
        );
    }

    #[test]
    fn telemetry_history_seeds_appends_caps_and_prunes() {
        let mut demo = DemoDataProvider::new();
        let snap1 = demo.collect_system_snapshot();
        let mut state = RadarUiState::new();

        state.record_snapshot_telemetry(&snap1);
        let next_dev = snap1.find_by_port(3000)[0];
        let id = next_dev.identity();
        let hist = state.process_history(&id).expect("seeded history");
        assert_eq!(hist.cpu_samples.len(), TELEMETRY_SEED_SAMPLES);
        assert_eq!(hist.mem_mb_samples.len(), TELEMETRY_SEED_SAMPLES);
        assert!((hist.cpu_samples.last().unwrap() - next_dev.cpu_percent).abs() < 1e-4);

        state.record_snapshot_telemetry(&snap1);
        assert_eq!(
            state.process_history(&id).unwrap().cpu_samples.len(),
            TELEMETRY_SEED_SAMPLES
        );

        for _ in 0..10 {
            let next_snap = demo.collect_system_snapshot();
            state.record_snapshot_telemetry(&next_snap);
        }
        let capped = state.process_history(&id).unwrap();
        assert_eq!(capped.cpu_samples.len(), TELEMETRY_HISTORY_CAPACITY);
        assert_eq!(capped.mem_mb_samples.len(), TELEMETRY_HISTORY_CAPACITY);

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

    fn simulate_click(
        ctx: &egui::Context,
        state: &mut RadarUiState,
        snap: &SystemSnapshot,
        screen: Rect,
        pos: Pos2,
        button: egui::PointerButton,
    ) -> UiFrameOutput {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, snap);
            },
        );
        let mut out = UiFrameOutput::default();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                out = state.show_frame(ctx, snap);
            },
        );
        out
    }

    #[test]
    fn right_click_opens_context_menu_and_esc_dismisses_menu_first() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0));

        // 1. Processes Strip view right-click -> selects row & opens AppGroup menu; Esc closes menu before Inspector.
        let mut state = RadarUiState::new();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );
        simulate_click(
            &ctx,
            &mut state,
            &snap,
            screen,
            Pos2::new(450.0, 145.0),
            egui::PointerButton::Secondary,
        );
        assert!(
            matches!(
                state.context_menu.as_ref().map(|m| &m.target),
                Some(ContextMenuTarget::AppGroup(_))
            ),
            "right-click on Strip row should open AppGroup context menu"
        );
        assert!(state.selected.is_some());

        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::Key {
                    key: Key::Escape,
                    physical_key: Some(Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );
        assert!(state.context_menu.is_none(), "Esc should close context menu");
        assert!(
            state.selected.is_some(),
            "Esc should close context menu before closing Inspector"
        );

        // 2. Processes Cards view right-click -> opens AppGroup context menu.
        let mut state_cards = RadarUiState::new();
        state_cards.set_view_mode(ViewMode::Cards);
        let ctx_cards = egui::Context::default();
        let _ = ctx_cards.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state_cards.show_frame(ctx, &snap);
            },
        );
        simulate_click(
            &ctx_cards,
            &mut state_cards,
            &snap,
            screen,
            Pos2::new(360.0, 165.0),
            egui::PointerButton::Secondary,
        );
        assert!(
            matches!(
                state_cards.context_menu.as_ref().map(|m| &m.target),
                Some(ContextMenuTarget::AppGroup(_))
            ),
            "right-click on Card should open AppGroup context menu"
        );

        // 3. Ports Strip view right-click -> opens Port context menu.
        let mut state_ports = RadarUiState::new();
        state_ports.set_tab(UiTab::Ports);
        let ctx_ports = egui::Context::default();
        let _ = ctx_ports.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state_ports.show_frame(ctx, &snap);
            },
        );
        simulate_click(
            &ctx_ports,
            &mut state_ports,
            &snap,
            screen,
            Pos2::new(450.0, 145.0),
            egui::PointerButton::Secondary,
        );
        assert!(
            matches!(
                state_ports.context_menu.as_ref().map(|m| &m.target),
                Some(ContextMenuTarget::Port(_))
            ),
            "right-click on Port row should open Port context menu"
        );
    }

    #[test]
    fn delete_key_opens_confirm_without_direct_kill_and_enter_defaults_to_cancel() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0));
        let mut state = RadarUiState::new();
        let dev_id = snap.find_by_port(3000)[0].identity();
        state.selected = Some(dev_id);

        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );

        let mut del_out = UiFrameOutput::default();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::Key {
                    key: Key::Delete,
                    physical_key: Some(Key::Delete),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                del_out = state.show_frame(ctx, &snap);
            },
        );
        assert!(del_out.actions.is_empty(), "Delete must not directly kill");
        assert!(matches!(state.pending_confirm, Some(PendingConfirm::Process(_))));

        let mut enter_out = UiFrameOutput::default();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::Key {
                    key: Key::Enter,
                    physical_key: Some(Key::Enter),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                enter_out = state.show_frame(ctx, &snap);
            },
        );
        assert!(state.pending_confirm.is_none(), "Enter defaults to Cancel");
        assert!(enter_out.actions.is_empty(), "Enter on Cancel emits no kill");
    }

    #[test]
    fn port_pill_click_copies_localhost_and_card_expand_shows_subprocesses() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0));

        // 1. Clicking :PORT tile in Ports tab emits CopyText("localhost:<port>") without touching filter.query.
        let mut state_ports = RadarUiState::new();
        state_ports.set_tab(UiTab::Ports);
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let _ = state_ports.show_frame(ctx, &snap);
                },
            );
        }
        let tile_rect = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("radar_ports_test_tile_rect")))
            .expect("first port tile rect recorded");
        let click_out = simulate_click(
            &ctx,
            &mut state_ports,
            &snap,
            screen,
            tile_rect.center(),
            egui::PointerButton::Primary,
        );
        assert!(
            click_out
                .actions
                .iter()
                .any(|a| matches!(a, ActionRequest::CopyText { text } if text.starts_with("localhost:"))),
            "expected localhost:<port> copy action, got {:?}",
            click_out.actions
        );
        assert!(
            state_ports.filter.query.is_empty(),
            "clicking port pill must not unexpectedly alter search query"
        );

        // 2. Cards view expansion + container confirmation render cleanly.
        let mut state_cards = RadarUiState::new();
        state_cards.set_view_mode(ViewMode::Cards);
        let visible = compute_visible_processes(&snap, &state_cards);
        let groups = group_visible_processes(&visible);
        let multi = groups
            .iter()
            .find(|g| g.members.len() > 1)
            .expect("demo includes multi-process group");
        state_cards.expanded_groups.insert(multi.group_key.clone());
        state_cards.pending_confirm = Some(PendingConfirm::Container(PendingContainerConfirm {
            distro: "Ubuntu".into(),
            runtime: ContainerRuntime::Docker,
            container_id: "abc123def456".into(),
            short_id: "abc123def456".into(),
            name: "postgres-dev".into(),
            image: "postgres:16-alpine".into(),
            ports: vec![":5432 → 5432/tcp".into()],
            action: ContainerActionKind::Stop,
            opened_frame: 0,
            focus_confirm: false,
        }));
        let ctx_cards = egui::Context::default();
        let out = ctx_cards.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state_cards.show_frame(ctx, &snap);
            },
        );
        assert!(!out.shapes.is_empty());
    }

    #[test]
    fn modified_os_chords_and_modal_states_do_not_conflict_with_app_shortcuts() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));

        let mut state = RadarUiState::new();
        assert!(state.hotkey_label.is_empty(), "default hotkey label must be empty");
        state.set_hotkey_label("Ctrl+Shift+Space");
        assert_eq!(state.hotkey_label, "Ctrl+Shift+Space");
        state.set_hotkey_label("");
        assert!(state.hotkey_label.is_empty(), "set_hotkey_label(\"\") must clear label");

        let dev_id = snap.find_by_port(3000)[0].identity();
        state.selected = Some(dev_id.clone());
        state.set_query("node");

        let run_key = |state: &mut RadarUiState, key: Key, modifiers: egui::Modifiers| -> UiFrameOutput {
            let mut out = UiFrameOutput::default();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    modifiers,
                    events: vec![
                        egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed: true,
                            repeat: false,
                            modifiers,
                        },
                        egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed: false,
                            repeat: false,
                            modifiers,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    out = state.show_frame(ctx, &snap);
                },
            );
            out
        };

        // Warm up one frame so layout/focus state is initialized.
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );

        // 1. OS/system chords with Escape must NEVER trigger Esc clear/close/hide.
        let ctrl_shift = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let ctrl_alt = egui::Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        for mods in [ctrl_shift, egui::Modifiers::ALT, egui::Modifiers::CTRL] {
            let out = run_key(&mut state, Key::Escape, mods);
            assert!(!out.hide_requested);
            assert_eq!(state.filter.query, "node");
            assert_eq!(state.selected.as_ref(), Some(&dev_id));
        }
        state.set_query("");

        // 2. Ctrl+Alt and Ctrl+Shift chords must NEVER fire Ctrl-only Q/R/K shortcuts.
        for mods in [ctrl_alt, ctrl_shift] {
            let out_q = run_key(&mut state, Key::Q, mods);
            assert!(!out_q.quit_requested);
            let out_r = run_key(&mut state, Key::R, mods);
            assert!(!out_r.refresh_requested);
            let _ = run_key(&mut state, Key::K, mods);
            assert!(!ctx.memory(|m| m.has_focus(search_input_id())));
        }

        // 3. Modified single keys must NEVER fire Shift+/, Alt+Arrows, Ctrl+Arrows, Alt+F5, Shift+F5.
        let _ = run_key(&mut state, Key::Slash, egui::Modifiers::SHIFT);
        assert!(!ctx.memory(|m| m.has_focus(search_input_id())));
        let _ = run_key(&mut state, Key::ArrowDown, egui::Modifiers::ALT);
        assert_eq!(state.selected.as_ref(), Some(&dev_id));
        let _ = run_key(&mut state, Key::ArrowUp, egui::Modifiers::CTRL);
        assert_eq!(state.selected.as_ref(), Some(&dev_id));
        let out_alt_f5 = run_key(&mut state, Key::F5, egui::Modifiers::ALT);
        assert!(!out_alt_f5.refresh_requested);
        let out_shift_f5 = run_key(&mut state, Key::F5, egui::Modifiers::SHIFT);
        assert!(!out_shift_f5.refresh_requested);

        // 4. While confirmation modal is open, Ctrl+Q, Ctrl+K, F5, Ctrl+R must all be ignored.
        let proc_info = snap.find_by_port(3000)[0];
        state.pending_confirm = Some(PendingConfirm::Process(
            crate::overlays::PendingKillConfirm::from_process(
                proc_info,
                KillMode::Graceful,
                KillScope::Single,
                0,
            ),
        ));
        let out_modal_q = run_key(&mut state, Key::Q, egui::Modifiers::CTRL);
        assert!(!out_modal_q.quit_requested);
        let out_modal_f5 = run_key(&mut state, Key::F5, egui::Modifiers::NONE);
        assert!(!out_modal_f5.refresh_requested);
        let out_modal_r = run_key(&mut state, Key::R, egui::Modifiers::CTRL);
        assert!(!out_modal_r.refresh_requested);
        let _ = run_key(&mut state, Key::K, egui::Modifiers::CTRL);
        assert!(!ctx.memory(|m| m.has_focus(search_input_id())));
        assert!(state.pending_confirm.is_some());

        // Shift+Esc also cleanly dismisses the open confirmation modal (no regression on keyboard layouts).
        let _ = run_key(&mut state, Key::Escape, egui::Modifiers::SHIFT);
        assert!(state.pending_confirm.is_none(), "Shift+Esc should dismiss confirmation modal");

        // 5. While search box has focus, Ctrl+Q, 1/2/3, /, Delete, ArrowDown must not fire app shortcuts.
        let _ = run_key(&mut state, Key::K, egui::Modifiers::CTRL);
        assert!(
            ctx.memory(|m| m.has_focus(search_input_id())),
            "Ctrl+K should focus search box when modal is closed"
        );
        let out_search_q = run_key(&mut state, Key::Q, egui::Modifiers::CTRL);
        assert!(!out_search_q.quit_requested);
        let _ = run_key(&mut state, Key::Num2, egui::Modifiers::NONE);
        assert_eq!(state.active_tab, UiTab::Processes);
        let _ = run_key(&mut state, Key::Slash, egui::Modifiers::NONE);
        let _ = run_key(&mut state, Key::Delete, egui::Modifiers::NONE);
        assert!(state.pending_confirm.is_none());
        let _ = run_key(&mut state, Key::ArrowDown, egui::Modifiers::NONE);
        assert_eq!(state.selected.as_ref(), Some(&dev_id));
    }

    #[test]
    fn pid_reuse_clears_selected_identity_on_snapshot_refresh() {
        let mut snap1 = demo_snapshot();
        let target = snap1.find_by_port(3000)[0].clone();
        let orig_id = target.identity();
        assert_ne!(orig_id.start_time_ticks, 0);

        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));
        let mut state = RadarUiState::new();
        state.selected = Some(orig_id);

        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap1);
            },
        );
        assert!(state.selected.is_some(), "matching identity remains selected");

        // Replace that PID in a newer snapshot with a reused process having a different start time.
        snap1.timestamp_ms += 1_500;
        for p in &mut snap1.host_processes {
            if p.pid == target.pid {
                p.start_time_ticks = target.start_time_ticks.wrapping_add(99_999);
                p.name = "reused-worker.exe".into();
            }
        }
        for d in &mut snap1.wsl_distros {
            for p in &mut d.processes {
                if p.origin == target.origin && p.pid == target.pid {
                    p.start_time_ticks = target.start_time_ticks.wrapping_add(99_999);
                    p.name = "reused-worker".into();
                }
            }
        }

        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap1);
            },
        );
        assert!(
            state.selected.is_none(),
            "PID reused with a different start_time_ticks must clear selection instead of selecting the new process"
        );
    }

    #[test]
    fn ctrl_b_toggles_sidebar_without_conflicting_with_modifiers_or_search_focus() {
        let snap = demo_snapshot();
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));
        let mut state = RadarUiState::new();
        assert!(state.is_sidebar_open());

        let run_key = |state: &mut RadarUiState, key: Key, modifiers: egui::Modifiers| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    modifiers,
                    events: vec![
                        egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed: true,
                            repeat: false,
                            modifiers,
                        },
                        egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed: false,
                            repeat: false,
                            modifiers,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    let _ = state.show_frame(ctx, &snap);
                },
            );
        };

        // Warm up frame
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );

        // Ctrl+B collapses sidebar
        run_key(&mut state, Key::B, egui::Modifiers::CTRL);
        assert!(!state.is_sidebar_open(), "Ctrl+B must toggle sidebar closed");

        // Ctrl+Shift+B and Ctrl+Alt+B must NOT toggle sidebar
        let ctrl_shift = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let ctrl_alt = egui::Modifiers {
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        run_key(&mut state, Key::B, ctrl_shift);
        assert!(!state.is_sidebar_open());
        run_key(&mut state, Key::B, ctrl_alt);
        assert!(!state.is_sidebar_open());

        // Ctrl+B when search focused must NOT hijack typing
        run_key(&mut state, Key::K, egui::Modifiers::CTRL);
        assert!(ctx.memory(|m| m.has_focus(search_input_id())));
        run_key(&mut state, Key::B, egui::Modifiers::CTRL);
        assert!(!state.is_sidebar_open());

        // Escape clears focus; holding Ctrl+B must reopen once and ignore auto-repeat frames
        run_key(&mut state, Key::Escape, egui::Modifiers::NONE);
        let send_key_event = |state: &mut RadarUiState, pressed: bool, repeat: bool| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    modifiers: egui::Modifiers::CTRL,
                    events: vec![egui::Event::Key {
                        key: Key::B,
                        physical_key: Some(Key::B),
                        pressed,
                        repeat,
                        modifiers: egui::Modifiers::CTRL,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    let _ = state.show_frame(ctx, &snap);
                },
            );
        };
        send_key_event(&mut state, true, false);
        assert!(state.is_sidebar_open(), "Ctrl+B must reopen sidebar");
        send_key_event(&mut state, true, true);
        assert!(
            state.is_sidebar_open(),
            "Held Ctrl+B auto-repeat must not toggle sidebar"
        );
        send_key_event(&mut state, false, false);
        run_key(&mut state, Key::B, egui::Modifiers::CTRL);
        assert!(!state.is_sidebar_open(), "Released Ctrl+B must toggle closed");
        run_key(&mut state, Key::B, egui::Modifiers::CTRL);
        assert!(state.is_sidebar_open(), "Ctrl+B must reopen sidebar again");
    }

    #[test]
    fn narrow_900x560_renders_all_tabs_with_sidebar_and_inspector_cleanly() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.set_sidebar_open(true);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 560.0));

        assert!(state.select_first_visible(&snap));

        for (tab, view) in [
            (UiTab::Processes, ViewMode::FlatList),
            (UiTab::Processes, ViewMode::Cards),
            (UiTab::Processes, ViewMode::ProcessTree),
            (UiTab::Ports, ViewMode::FlatList),
            (UiTab::Ports, ViewMode::Cards),
            (UiTab::WslAndContainers, ViewMode::FlatList),
        ] {
            state.set_tab(tab);
            state.set_view_mode(view);
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let _ = state.show_frame(ctx, &snap);
                },
            );
            assert!(
                !out.shapes.is_empty(),
                "expected valid shapes at 900x560 for {tab:?}/{view:?}"
            );
        }
    }
}
