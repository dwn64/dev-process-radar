//! **Apps & Services** view: automatic subprocess grouping turns noisy process trees
//! (`pnpm -> node -> esbuild`, `next -> jest-worker`, `uvicorn -> worker`) into clean,
//! human-scannable service cards alongside a traditional hierarchical Tree mode.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use egui_extras::{Column, TableBuilder};
use radar_core::{
    filter_process_refs, format_bytes, is_system_noise, ActionRequest, DevCategory, FilterOptions,
    KillMode, KillScope, OriginFilter, PortBinding, ProcessIdentity, ProcessInfo, ProcessOrigin,
    ProcessTree, SortColumn, SystemSnapshot, TrustStatus,
};

use crate::context_menu::{
    detect_rect_secondary_click, detect_row_secondary_click, menu_anchor_below_button,
    menu_anchor_below_chip, open_context_menu, ContextMenuTarget, GroupMenuData,
    PortOverflowMenuData, ProcessMenuData,
};
use crate::overlays::{PendingConfirm, PendingKillConfirm};
use crate::theme::{
    blend, clickable_inline_port, compact_dev_title, empty_state, human_purpose_and_title,
    inline_ghost_link, more_actions_button, paint_micro_bar, paint_process_icon,
    paint_selection_rail, paint_tree_chevron, static_scroll_source, truncate_ellipsis,
    RadarPalette,
};
use crate::{QuickFilter, RadarUiState, ViewMode};

/// Threshold for the `Heavy RAM` sidebar filter (256 MB).
pub const HIGH_MEM_THRESHOLD_BYTES: u64 = 256 * 1024 * 1024;

const MB: u64 = 1024 * 1024;
const STRIP_COL_HEADER_HEIGHT: f32 = 30.0;
const STRIP_ROW_HEIGHT: f32 = 54.0;
const GRID_CARD_HEIGHT: f32 = 134.0;
const TREE_ROW_HEIGHT: f32 = 56.0;
const TABLE_HEADER_HEIGHT: f32 = 34.0;
const LEFT_RAIL_PAD: f32 = 12.0;

struct AppListCols {
    left: f32,
    name_w: f32,
    origin_x: Option<f32>,
    origin_w: f32,
    port_x: Option<f32>,
    port_w: f32,
    mem_x: f32,
    mem_w: f32,
    cpu_x: Option<f32>,
    cpu_w: f32,
    actions_x: f32,
    actions_w: f32,
}

impl AppListCols {
    fn compute(inner: Rect) -> Self {
        let gap = 12.0;
        let actions_w = 32.0;
        let actions_x = inner.right() - actions_w;

        let (cpu_x, cpu_w, right_of_mem) = if inner.width() >= 480.0 {
            let cw = 64.0;
            let cx = actions_x - gap - cw;
            (Some(cx), cw, cx)
        } else {
            (None, 0.0, actions_x)
        };

        let mem_w = if inner.width() >= 360.0 { 104.0 } else { 82.0 };
        let mem_x = right_of_mem - gap - mem_w;

        let (port_x, port_w, right_of_origin) = if inner.width() >= 400.0 {
            let pw = if inner.width() >= 520.0 { 112.0 } else { 84.0 };
            let px = mem_x - gap - pw;
            (Some(px), pw, px)
        } else {
            (None, 0.0, mem_x)
        };

        let (origin_x, origin_w, right_of_name) = if inner.width() >= 660.0 {
            let ow = 112.0;
            let ox = right_of_origin - gap - ow;
            (Some(ox), ow, ox)
        } else {
            (None, 0.0, right_of_origin)
        };

        let name_w = (right_of_name - inner.left() - gap).max(40.0);

        Self {
            left: inner.left(),
            name_w,
            origin_x,
            origin_w,
            port_x,
            port_w,
            mem_x,
            mem_w,
            cpu_x,
            cpu_w,
            actions_x,
            actions_w,
        }
    }
}

fn col_rect(x: f32, w: f32, top: f32, bottom: f32) -> Rect {
    Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + w, bottom))
}

/// Active sort key for the Apps & Services / Processes view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcessSortKey {
    #[default]
    Relevance,
    Process,
    Cwd,
    Ports,
    Memory,
    Cpu,
}

impl ProcessSortKey {
    pub fn to_core_sort(self) -> SortColumn {
        match self {
            ProcessSortKey::Relevance => SortColumn::Relevance,
            ProcessSortKey::Process => SortColumn::Name,
            ProcessSortKey::Cwd => SortColumn::Name,
            ProcessSortKey::Ports => SortColumn::Port,
            ProcessSortKey::Memory => SortColumn::Memory,
            ProcessSortKey::Cpu => SortColumn::Cpu,
        }
    }

    pub fn default_descending(self) -> bool {
        match self {
            ProcessSortKey::Relevance => true,
            ProcessSortKey::Process | ProcessSortKey::Cwd | ProcessSortKey::Ports => false,
            ProcessSortKey::Memory | ProcessSortKey::Cpu => true,
        }
    }
}

/// Counts displayed on the sidebar quick-filter items.
#[derive(Debug, Clone, Copy, Default)]
pub struct QuickChipCounts {
    pub all: usize,
    pub listening: usize,
    pub high_mem: usize,
    pub windows: usize,
    pub wsl: usize,
}

/// An aggregated app or running service combining a root process and its child/sibling helpers
/// so each subprocess does not consume a noisy separate row.
#[derive(Debug, Clone)]
pub struct AppGroup<'a> {
    /// Stable UI expansion key across refreshes.
    pub group_key: String,
    /// Topmost process in this group (targeted by tree Stop actions).
    pub root: &'a ProcessInfo,
    /// Most informative representative process (selected when clicking the card).
    pub primary: &'a ProcessInfo,
    /// All member processes inside this group (ordered: primary first, then descending RAM).
    pub members: Vec<&'a ProcessInfo>,
    /// Friendly human title (e.g. `"landing-site"`, `"PostgreSQL"`, `"VS Code"`).
    pub display_title: String,
    /// Plain-English purpose (e.g. `"Vite Dev Server"`, `"Local Database Server"`).
    pub purpose_subtitle: String,
    /// Sum of memory across all members.
    pub total_memory_bytes: u64,
    /// Sum of CPU utilization across all members.
    pub total_cpu_percent: f32,
    /// Deduplicated listening TCP/UDP ports across all members.
    pub ports: Vec<&'a PortBinding>,
    /// True when the group belongs in "Active Servers & Services".
    pub is_service: bool,
}

/// One flattened visual row for Tree Mode rendering.
#[derive(Debug, Clone)]
struct VisualTreeRow {
    proc_idx: usize,
    depth: usize,
    ancestor_has_next: Vec<bool>,
    is_last_sibling: bool,
    has_children: bool,
    is_collapsed: bool,
    descendant_count: usize,
    subtree_memory_bytes: u64,
}

fn is_launcher_boundary(proc: &ProcessInfo) -> bool {
    if proc.dev.category == DevCategory::Terminal {
        return true;
    }
    matches!(
        proc.name.to_ascii_lowercase().as_str(),
        "windowsterminal.exe"
            | "wt.exe"
            | "pwsh.exe"
            | "powershell.exe"
            | "cmd.exe"
            | "conhost.exe"
            | "openconsole.exe"
            | "bash"
            | "bash.exe"
            | "zsh"
            | "fish"
            | "sh"
            | "tmux"
            | "explorer.exe"
            | "systemd"
            | "init"
            | "services.exe"
            | "svchost.exe"
            | "wininit.exe"
    )
}

fn can_absorb_child(parent: &ProcessInfo, child: &ProcessInfo) -> bool {
    if parent.origin != child.origin || is_launcher_boundary(parent) {
        return false;
    }
    if parent.dev.category == DevCategory::Editor {
        return child.name.eq_ignore_ascii_case(&parent.name)
            || child.dev.category == DevCategory::Editor;
    }
    true
}

fn is_multi_proc_sibling_app(exe_lower: &str) -> bool {
    matches!(
        exe_lower,
        "code.exe"
            | "code"
            | "cursor.exe"
            | "cursor"
            | "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "electron.exe"
            | "slack.exe"
            | "discord.exe"
            | "teams.exe"
            | "ms-teams.exe"
            | "postgres"
            | "postgres.exe"
            | "nginx"
            | "caddy"
            | "svchost.exe"
            | "runtimebroker.exe"
            | "searchhost.exe"
            | "conhost.exe"
            | "dllhost.exe"
            | "backgroundtaskhost.exe"
            | "msedgewebview2.exe"
    )
}

fn is_wrapper_process(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "pnpm.exe"
            | "pnpm"
            | "npm.exe"
            | "npm"
            | "yarn.exe"
            | "yarn"
            | "npx.exe"
            | "npx"
            | "cargo.exe"
            | "cargo"
            | "air.exe"
            | "air"
            | "nodemon"
            | "concurrently"
    )
}

/// Group visible processes into clean, human-readable [`AppGroup`] cards by folding
/// parent-child trees (stopping at terminal/shell boundaries) and merging detached
/// portless multi-process siblings (e.g. `Code.exe`, `chrome.exe`).
pub fn group_visible_processes<'a>(visible: &[&'a ProcessInfo]) -> Vec<AppGroup<'a>> {
    if visible.is_empty() {
        return Vec::new();
    }

    let mut pid_map: HashMap<(&ProcessOrigin, u32), usize> =
        HashMap::with_capacity(visible.len());
    for (idx, proc) in visible.iter().enumerate() {
        pid_map.insert((&proc.origin, proc.pid), idx);
    }

    let mut root_of: Vec<usize> = Vec::with_capacity(visible.len());
    for idx in 0..visible.len() {
        let mut cur = idx;
        let mut seen_hops = 0usize;
        while seen_hops < 64 {
            let cur_proc = visible[cur];
            if cur_proc.ppid == 0 || cur_proc.ppid == cur_proc.pid {
                break;
            }
            let Some(&parent_idx) = pid_map.get(&(&cur_proc.origin, cur_proc.ppid)) else {
                break;
            };
            if parent_idx == cur || !can_absorb_child(visible[parent_idx], cur_proc) {
                break;
            }
            cur = parent_idx;
            seen_hops += 1;
        }
        root_of.push(cur);
    }

    let mut cluster_order: Vec<usize> = Vec::new();
    let mut clusters: HashMap<usize, Vec<usize>> = HashMap::new();
    for (idx, &root_idx) in root_of.iter().enumerate() {
        clusters
            .entry(root_idx)
            .or_insert_with(|| {
                cluster_order.push(root_idx);
                Vec::new()
            })
            .push(idx);
    }

    // Merge detached portless sibling roots for multi-process desktop/browser apps.
    let mut merged_clusters: Vec<(usize, Vec<usize>)> = Vec::with_capacity(cluster_order.len());
    let mut sibling_slot: HashMap<(String, String), usize> = HashMap::new();

    for root_idx in cluster_order {
        let member_indices = clusters.remove(&root_idx).unwrap_or_default();
        let has_any_port = member_indices.iter().any(|&i| !visible[i].ports.is_empty());
        let exe_lower = visible[root_idx].name.to_ascii_lowercase();

        if !has_any_port && is_multi_proc_sibling_app(&exe_lower) {
            let origin_key = match &visible[root_idx].origin {
                ProcessOrigin::Windows => "win".to_string(),
                ProcessOrigin::Wsl(d) => format!("wsl:{d}"),
            };
            if let Some(&slot_idx) = sibling_slot.get(&(origin_key.clone(), exe_lower.clone())) {
                merged_clusters[slot_idx].1.extend(member_indices);
                continue;
            }
            sibling_slot.insert((origin_key, exe_lower), merged_clusters.len());
        }
        merged_clusters.push((root_idx, member_indices));
    }

    let mut groups = Vec::with_capacity(merged_clusters.len());
    for (root_idx, mut member_indices) in merged_clusters {
        member_indices.sort_unstable();
        member_indices.dedup();
        let root = visible[root_idx];

        let primary_idx = *member_indices
            .iter()
            .max_by_key(|&&idx| {
                let p = visible[idx];
                let has_port = !p.ports.is_empty();
                let non_wrapper = !is_wrapper_process(&p.name.to_ascii_lowercase());
                let is_runtime_or_app = !matches!(p.dev.category, DevCategory::Other);
                (
                    has_port,
                    non_wrapper,
                    is_runtime_or_app,
                    p.memory_bytes,
                    std::cmp::Reverse(p.pid),
                )
            })
            .unwrap_or(&root_idx);
        let primary = visible[primary_idx];

        let total_memory_bytes: u64 = member_indices
            .iter()
            .fold(0u64, |acc, &i| acc.saturating_add(visible[i].memory_bytes));
        let total_cpu_percent: f32 = member_indices
            .iter()
            .map(|&i| visible[i].cpu_percent.max(0.0))
            .sum();

        let mut ports: Vec<&'a PortBinding> = Vec::new();
        let mut seen_ports: HashSet<(radar_core::Protocol, u16)> = HashSet::new();
        for &idx in &member_indices {
            for binding in &visible[idx].ports {
                if seen_ports.insert((binding.protocol, binding.port)) {
                    ports.push(binding);
                }
            }
        }
        ports.sort_by_key(|b| (b.port, b.protocol));

        let mut members: Vec<&'a ProcessInfo> =
            member_indices.iter().map(|&i| visible[i]).collect();
        members.sort_by(|a, b| {
            let a_prim = a.origin == primary.origin && a.pid == primary.pid;
            let b_prim = b.origin == primary.origin && b.pid == primary.pid;
            b_prim
                .cmp(&a_prim)
                .then_with(|| (!b.ports.is_empty()).cmp(&(!a.ports.is_empty())))
                .then_with(|| b.memory_bytes.cmp(&a.memory_bytes))
                .then_with(|| a.pid.cmp(&b.pid))
        });

        let (display_title, purpose_subtitle) = human_purpose_and_title(primary);
        let is_service = !ports.is_empty()
            || matches!(
                primary.dev.category,
                DevCategory::Database | DevCategory::WebServer
            );
        let origin_tag = match &root.origin {
            ProcessOrigin::Windows => "win",
            ProcessOrigin::Wsl(d) => d.as_str(),
        };
        let group_key = format!("{origin_tag}:{}:{}", root.pid, root.start_time_ticks);

        groups.push(AppGroup {
            group_key,
            root,
            primary,
            members,
            display_title,
            purpose_subtitle,
            total_memory_bytes,
            total_cpu_percent,
            ports,
            is_service,
        });
    }

    groups
}

/// Collect the primary root and any detached sibling root identities in `group` so stopping a
/// merged multi-process app (such as `Code.exe` or `chrome.exe`) covers all grouped roots.
pub(crate) fn compute_group_roots(group: &AppGroup<'_>) -> (ProcessIdentity, Vec<ProcessIdentity>) {
    let mut member_pids: HashSet<(&ProcessOrigin, u32)> = HashSet::with_capacity(group.members.len());
    for m in &group.members {
        member_pids.insert((&m.origin, m.pid));
    }
    let root_id = group.root.identity();
    let mut seen: HashSet<(ProcessOrigin, u32)> = HashSet::new();
    seen.insert((root_id.origin.clone(), root_id.pid));

    let mut extra = Vec::new();
    for m in &group.members {
        let has_group_parent =
            m.ppid != 0 && m.ppid != m.pid && member_pids.contains(&(&m.origin, m.ppid));
        if !has_group_parent {
            let id = m.identity();
            if seen.insert((id.origin.clone(), id.pid)) {
                extra.push(id);
            }
        }
    }
    (root_id, extra)
}

/// Sort `AppGroup` items respecting active `state.process_sort`.
fn sort_app_groups(groups: &mut [AppGroup<'_>], state: &RadarUiState) {
    let desc = state.filter.sort_descending;
    match state.process_sort {
        ProcessSortKey::Relevance => {
            groups.sort_by(|a, b| {
                b.is_service
                    .cmp(&a.is_service)
                    .then_with(|| (!b.ports.is_empty()).cmp(&(!a.ports.is_empty())))
                    .then_with(|| b.total_memory_bytes.cmp(&a.total_memory_bytes))
                    .then_with(|| a.display_title.to_ascii_lowercase().cmp(&b.display_title.to_ascii_lowercase()))
            });
        }
        ProcessSortKey::Process => {
            groups.sort_by(|a, b| {
                let ord = a
                    .display_title
                    .to_ascii_lowercase()
                    .cmp(&b.display_title.to_ascii_lowercase());
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.primary.pid.cmp(&b.primary.pid))
            });
        }
        ProcessSortKey::Cwd => {
            groups.sort_by(|a, b| {
                let ord = cwd_sort_key(a.primary).cmp(&cwd_sort_key(b.primary));
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.primary.pid.cmp(&b.primary.pid))
            });
        }
        ProcessSortKey::Ports => {
            groups.sort_by(|a, b| {
                let pa = a.ports.iter().map(|p| p.port).min();
                let pb = b.ports.iter().map(|p| p.port).min();
                let ord = match (pa, pb) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Greater,
                    (Some(_), None) => Ordering::Less,
                    (Some(x), Some(y)) => {
                        let c = x.cmp(&y);
                        if desc { c.reverse() } else { c }
                    }
                };
                ord.then_with(|| a.primary.pid.cmp(&b.primary.pid))
            });
        }
        ProcessSortKey::Memory => {
            groups.sort_by(|a, b| {
                let ord = a.total_memory_bytes.cmp(&b.total_memory_bytes);
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.primary.pid.cmp(&b.primary.pid))
            });
        }
        ProcessSortKey::Cpu => {
            groups.sort_by(|a, b| {
                let ord = a
                    .total_cpu_percent
                    .partial_cmp(&b.total_cpu_percent)
                    .unwrap_or(Ordering::Equal);
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.primary.pid.cmp(&b.primary.pid))
            });
        }
    }
}

/// Find the [`AppGroup`] containing a selected process identity inside a pre-filtered slice.
pub(crate) fn find_group_in_visible<'a>(
    visible: &[&'a ProcessInfo],
    id: &ProcessIdentity,
) -> Option<AppGroup<'a>> {
    group_visible_processes(visible)
        .into_iter()
        .find(|g| g.members.iter().any(|m| id.matches_process(m)))
}

/// Find the [`AppGroup`] containing a selected process identity (used by Inspector drawer).
#[allow(dead_code)]
pub(crate) fn find_group_for_identity<'a>(
    snapshot: &'a SystemSnapshot,
    state: &RadarUiState,
    id: &ProcessIdentity,
) -> Option<AppGroup<'a>> {
    let visible = compute_visible_processes(snapshot, state);
    find_group_in_visible(&visible, id)
}

/// Compute the filtered and sorted list of processes for the Processes tab.
pub fn compute_visible_processes<'a>(
    snapshot: &'a SystemSnapshot,
    state: &RadarUiState,
) -> Vec<&'a ProcessInfo> {
    let all_procs = snapshot.all_processes();
    compute_visible_processes_from_refs(&all_procs, state)
}

/// Compute the filtered and sorted list of processes directly from a pre-collected
/// `&ProcessInfo` slice (zero `ProcessInfo` cloning).
pub(crate) fn compute_visible_processes_from_refs<'a>(
    all_procs: &[&'a ProcessInfo],
    state: &RadarUiState,
) -> Vec<&'a ProcessInfo> {
    let mut opts = state.filter.clone();
    opts.sort_by = state.process_sort.to_core_sort();
    opts.sort_descending = state.filter.sort_descending;

    match state.quick_filter {
        QuickFilter::All => {}
        QuickFilter::Listening => opts.only_with_ports = true,
        QuickFilter::HighMem => {}
        QuickFilter::Windows => opts.origin = OriginFilter::WindowsOnly,
        QuickFilter::Wsl => opts.origin = OriginFilter::WslOnly,
    }

    let mut filtered = filter_process_refs(all_procs, &opts);
    if state.quick_filter == QuickFilter::HighMem {
        filtered.retain(|fp| fp.process.memory_bytes >= HIGH_MEM_THRESHOLD_BYTES);
    }

    let mut out: Vec<&'a ProcessInfo> = filtered.into_iter().map(|fp| fp.process).collect();

    let desc = state.filter.sort_descending;
    match state.process_sort {
        ProcessSortKey::Relevance => {}
        ProcessSortKey::Process => {
            out.sort_by(|a, b| {
                let ta = compact_dev_title(&a.dev.badge, a.display_title()).to_ascii_lowercase();
                let tb = compact_dev_title(&b.dev.badge, b.display_title()).to_ascii_lowercase();
                let ord = ta.cmp(&tb);
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.pid.cmp(&b.pid))
            });
        }
        ProcessSortKey::Cwd => {
            out.sort_by(|a, b| {
                let ca = cwd_sort_key(a);
                let cb = cwd_sort_key(b);
                let ord = match (ca.is_empty(), cb.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => {
                        let c = ca.cmp(&cb);
                        if desc { c.reverse() } else { c }
                    }
                };
                ord.then_with(|| a.pid.cmp(&b.pid))
            });
        }
        ProcessSortKey::Ports => {
            out.sort_by(|a, b| {
                let pa = a.ports.iter().map(|p| p.port).min();
                let pb = b.ports.iter().map(|p| p.port).min();
                let ord = match (pa, pb) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Greater,
                    (Some(_), None) => Ordering::Less,
                    (Some(x), Some(y)) => {
                        let c = x.cmp(&y);
                        if desc { c.reverse() } else { c }
                    }
                };
                ord.then_with(|| a.pid.cmp(&b.pid))
            });
        }
        ProcessSortKey::Memory => {
            out.sort_by(|a, b| {
                let ord = a.memory_bytes.cmp(&b.memory_bytes);
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.pid.cmp(&b.pid))
            });
        }
        ProcessSortKey::Cpu => {
            out.sort_by(|a, b| {
                let ord = a
                    .cpu_percent
                    .partial_cmp(&b.cpu_percent)
                    .unwrap_or(Ordering::Equal);
                let ordered = if desc { ord.reverse() } else { ord };
                ordered.then_with(|| a.pid.cmp(&b.pid))
            });
        }
    }

    out
}

/// Ordered list of visible [`ProcessIdentity`] entries in the Processes tab.
pub fn visible_process_identities(
    snapshot: &SystemSnapshot,
    state: &RadarUiState,
) -> Vec<ProcessIdentity> {
    let procs = compute_visible_processes(snapshot, state);
    match state.view_mode {
        ViewMode::FlatList | ViewMode::Cards => {
            let mut groups = group_visible_processes(&procs);
            sort_app_groups(&mut groups, state);
            groups.into_iter().map(|g| g.primary.identity()).collect()
        }
        ViewMode::ProcessTree => {
            let tree = ProcessTree::build_refs(&procs);
            let rows = build_visual_tree_rows(&procs, &tree, &state.collapsed_nodes);
            rows.into_iter()
                .map(|r| procs[r.proc_idx].identity())
                .collect()
        }
    }
}

fn cwd_sort_key(p: &ProcessInfo) -> String {
    p.dev
        .short_cwd
        .as_deref()
        .or(p.dev.project_name.as_deref())
        .or(p.cwd.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub(crate) fn compute_chip_counts_from_refs(
    all_procs: &[&ProcessInfo],
    state: &RadarUiState,
) -> QuickChipCounts {
    let opts = FilterOptions {
        query: state.filter.query.clone(),
        show_system: state.filter.show_system,
        only_with_ports: false,
        origin: OriginFilter::All,
        category: state.filter.category,
        sort_by: SortColumn::Relevance,
        sort_descending: true,
    };
    let base = filter_process_refs(all_procs, &opts);
    if matches!(state.view_mode, ViewMode::FlatList | ViewMode::Cards) {
        let base_refs: Vec<&ProcessInfo> = base.into_iter().map(|fp| fp.process).collect();
        let groups = group_visible_processes(&base_refs);
        let mut counts = QuickChipCounts {
            all: groups.len(),
            ..Default::default()
        };
        for g in groups {
            if !g.ports.is_empty() {
                counts.listening += 1;
            }
            if g.total_memory_bytes >= HIGH_MEM_THRESHOLD_BYTES {
                counts.high_mem += 1;
            }
            if g.primary.origin.is_windows() {
                counts.windows += 1;
            } else {
                counts.wsl += 1;
            }
        }
        return counts;
    }

    let mut counts = QuickChipCounts {
        all: base.len(),
        ..Default::default()
    };
    for fp in base {
        if !fp.process.ports.is_empty() {
            counts.listening += 1;
        }
        if fp.process.memory_bytes >= HIGH_MEM_THRESHOLD_BYTES {
            counts.high_mem += 1;
        }
        if fp.process.origin.is_windows() {
            counts.windows += 1;
        } else {
            counts.wsl += 1;
        }
    }
    counts
}

fn compute_group_telemetry_ceilings(groups: &[AppGroup<'_>]) -> (u64, f32) {
    let max_mem = groups
        .iter()
        .map(|g| g.total_memory_bytes)
        .max()
        .unwrap_or(0);
    let mem_cap = max_mem.clamp(256 * MB, 2048 * MB);

    let max_cpu = groups
        .iter()
        .map(|g| g.total_cpu_percent)
        .fold(0.0_f32, f32::max);
    let cpu_cap = max_cpu.clamp(25.0, 100.0);

    (mem_cap, cpu_cap)
}

fn compute_telemetry_ceilings(visible: &[&ProcessInfo]) -> (u64, f32) {
    let max_mem = visible
        .iter()
        .map(|proc| proc.memory_bytes)
        .max()
        .unwrap_or(0);
    let mem_cap = max_mem.clamp(256 * MB, 2048 * MB);

    let max_cpu = visible
        .iter()
        .map(|proc| proc.cpu_percent)
        .fold(0.0_f32, f32::max);
    let cpu_cap = max_cpu.clamp(25.0, 100.0);

    (mem_cap, cpu_cap)
}

fn memory_bar_color(bytes: u64, p: &RadarPalette) -> Color32 {
    if bytes >= 1536 * MB {
        p.rose
    } else if bytes >= 512 * MB {
        p.amber
    } else if bytes >= 192 * MB {
        p.accent_sky
    } else {
        p.emerald
    }
}

fn cpu_bar_color(cpu_percent: f32, p: &RadarPalette) -> Color32 {
    if cpu_percent >= 40.0 {
        p.rose
    } else if cpu_percent >= 15.0 {
        p.amber
    } else if cpu_percent >= 4.0 {
        p.accent_sky
    } else {
        p.emerald
    }
}

/// Render the **Apps & Services** view (`List` strips, `Cards` grid, or detailed `Tree` table).
#[allow(dead_code)]
pub fn show_processes_tab(
    ui: &mut Ui,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let visible = compute_visible_processes(snapshot, state);
    show_processes_tab_with_visible(ui, state, &visible, full_tree, actions, p);
}

/// Render the **Apps & Services** view using a pre-filtered/cached `visible` slice.
pub(crate) fn show_processes_tab_with_visible(
    ui: &mut Ui,
    state: &mut RadarUiState,
    visible: &[&ProcessInfo],
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    if visible.is_empty() {
        let subtitle = if !state.filter.query.is_empty() {
            format!(
                "没有匹配 \"{}\" 的应用。按 Esc 清空搜索。",
                state.filter.query
            )
        } else if !state.filter.show_system {
            "当前筛选条件下没有开发应用。可在左侧栏开启「显示系统进程」查看系统服务。"
                .into()
        } else {
            "当前筛选条件下没有匹配的应用或进程。".into()
        };
        empty_state(ui, "暂无运行中的匹配项", &subtitle, p);
        return;
    }

    match state.view_mode {
        ViewMode::FlatList => {
            show_grouped_strip_list(ui, state, visible, actions, p);
        }
        ViewMode::Cards => {
            show_grouped_card_grid(ui, state, visible, actions, p);
        }
        ViewMode::ProcessTree => {
            show_tree_table(ui, state, visible, full_tree, actions, p);
        }
    }
}

fn show_grouped_strip_list(
    ui: &mut Ui,
    state: &mut RadarUiState,
    visible: &[&ProcessInfo],
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let mut groups = group_visible_processes(visible);
    sort_app_groups(&mut groups, state);
    let (mem_cap, _cpu_cap) = compute_group_telemetry_ceilings(&groups);

    let mut next_selected: Option<ProcessIdentity> = None;
    let mut toggle_expand_key: Option<String> = None;

    ScrollArea::vertical()
        .id_salt("radar_grouped_apps_scroll")
        .animated(false)
        .scroll_source(static_scroll_source())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(Margin::symmetric(22, 16))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;

                    if state.process_sort == ProcessSortKey::Relevance {
                        let services: Vec<&AppGroup<'_>> =
                            groups.iter().filter(|g| g.is_service).collect();
                        let apps: Vec<&AppGroup<'_>> =
                            groups.iter().filter(|g| !g.is_service).collect();

                        let mut showed_sort = false;
                        if !services.is_empty() {
                            render_section_header(
                                ui,
                                "正在运行的服务",
                                services.len(),
                                true,
                                state,
                                p,
                            );
                            showed_sort = true;
                            render_strip_section_panel(
                                ui,
                                "services",
                                &services,
                                mem_cap,
                                true,
                                state,
                                actions,
                                p,
                                &mut next_selected,
                                &mut toggle_expand_key,
                            );
                            if !apps.is_empty() {
                                ui.add_space(10.0);
                            }
                        }

                        if !apps.is_empty() {
                            let is_top_section = !showed_sort;
                            render_section_header(
                                ui,
                                "应用与开发工具",
                                apps.len(),
                                is_top_section,
                                state,
                                p,
                            );
                            render_strip_section_panel(
                                ui,
                                "apps",
                                &apps,
                                mem_cap,
                                is_top_section,
                                state,
                                actions,
                                p,
                                &mut next_selected,
                                &mut toggle_expand_key,
                            );
                        }
                    } else {
                        render_section_header(
                            ui,
                            "全部应用与服务",
                            groups.len(),
                            true,
                            state,
                            p,
                        );
                        let all_refs: Vec<&AppGroup<'_>> = groups.iter().collect();
                        render_strip_section_panel(
                            ui,
                            "all",
                            &all_refs,
                            mem_cap,
                            true,
                            state,
                            actions,
                            p,
                            &mut next_selected,
                            &mut toggle_expand_key,
                        );
                    }
                });
        });

    if let Some(key) = toggle_expand_key {
        if !state.expanded_groups.remove(&key) {
            state.expanded_groups.insert(key);
        }
    }
    if let Some(id) = next_selected {
        state.selected = Some(id);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_strip_section_panel(
    ui: &mut Ui,
    section_id: &str,
    section_groups: &[&AppGroup<'_>],
    mem_cap: u64,
    record_first_mem_center: bool,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
    next_selected: &mut Option<ProcessIdentity>,
    toggle_expand_key: &mut Option<String>,
) {
    egui::Frame::NONE
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(1))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;

            render_app_list_column_header(ui, section_id, state, p);
            let hdr_sep_w = ui.available_width().max(0.0);
            let (hdr_sep_rect, _) =
                ui.allocate_exact_size(Vec2::new(hdr_sep_w, 1.0), Sense::hover());
            if ui.is_rect_visible(hdr_sep_rect) {
                ui.painter().line_segment(
                    [
                        Pos2::new(hdr_sep_rect.left(), hdr_sep_rect.center().y),
                        Pos2::new(hdr_sep_rect.right(), hdr_sep_rect.center().y),
                    ],
                    Stroke::new(1.0_f32, p.row_separator),
                );
            }

            let count = section_groups.len();
            for (idx, g) in section_groups.iter().enumerate() {
                render_app_strip_row(
                    ui,
                    g,
                    mem_cap,
                    idx + 1 == count,
                    record_first_mem_center && idx == 0,
                    state,
                    actions,
                    p,
                    next_selected,
                    toggle_expand_key,
                );
                if idx + 1 < count {
                    let sep_w = ui.available_width().max(0.0);
                    let (sep_rect, _) =
                        ui.allocate_exact_size(Vec2::new(sep_w, 1.0), Sense::hover());
                    if ui.is_rect_visible(sep_rect) {
                        ui.painter().line_segment(
                            [
                                Pos2::new(sep_rect.left() + 14.0, sep_rect.center().y),
                                Pos2::new(sep_rect.right() - 14.0, sep_rect.center().y),
                            ],
                            Stroke::new(1.0_f32, p.row_separator),
                        );
                    }
                }
            }
        });
}

fn render_app_list_column_header(
    ui: &mut Ui,
    section_id: &str,
    state: &mut RadarUiState,
    p: &RadarPalette,
) {
    let avail_w = ui.available_width().max(0.0);
    let (header_rect, _) =
        ui.allocate_exact_size(Vec2::new(avail_w, STRIP_COL_HEADER_HEIGHT), Sense::hover());
    if ui.is_rect_visible(header_rect) {
        let cr = CornerRadius {
            nw: 9,
            ne: 9,
            sw: 0,
            se: 0,
        };
        ui.painter().rect_filled(header_rect, cr, p.bg_recessed);
    }

    let inner = Rect::from_min_max(
        Pos2::new(header_rect.left() + 14.0, header_rect.top()),
        Pos2::new(header_rect.right() - 14.0, header_rect.bottom()),
    );
    let cols = AppListCols::compute(inner);

    render_col_header(
        ui,
        section_id,
        col_rect(cols.left, cols.name_w, inner.top(), inner.bottom()),
        "应用 / 服务",
        Some(ProcessSortKey::Process),
        false,
        state,
        p,
    );
    if let Some(ox) = cols.origin_x {
        render_col_header(
            ui,
            section_id,
            col_rect(ox, cols.origin_w, inner.top(), inner.bottom()),
            "来源",
            None,
            false,
            state,
            p,
        );
    }
    if let Some(px) = cols.port_x {
        render_col_header(
            ui,
            section_id,
            col_rect(px, cols.port_w, inner.top(), inner.bottom()),
            "端口",
            Some(ProcessSortKey::Ports),
            false,
            state,
            p,
        );
    }
    render_col_header(
        ui,
        section_id,
        col_rect(cols.mem_x, cols.mem_w, inner.top(), inner.bottom()),
        "内存",
        Some(ProcessSortKey::Memory),
        true,
        state,
        p,
    );
    if let Some(cx) = cols.cpu_x {
        render_col_header(
            ui,
            section_id,
            col_rect(cx, cols.cpu_w, inner.top(), inner.bottom()),
            "CPU",
            Some(ProcessSortKey::Cpu),
            true,
            state,
            p,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_col_header(
    ui: &mut Ui,
    section_id: &str,
    rect: Rect,
    label: &str,
    sort_key: Option<ProcessSortKey>,
    right_aligned: bool,
    state: &mut RadarUiState,
    p: &RadarPalette,
) {
    let font = FontId::new(11.2, FontFamily::Proportional);
    let cy = rect.center().y;

    let Some(key) = sort_key else {
        if ui.is_rect_visible(rect) {
            let g = ui
                .painter()
                .layout_no_wrap(label.to_string(), font, p.text_muted);
            let x = if right_aligned {
                rect.right() - g.size().x
            } else {
                rect.left()
            };
            ui.painter()
                .galley(Pos2::new(x, cy - g.size().y * 0.5), g, p.text_muted);
        }
        return;
    };

    let active = state.process_sort == key;
    let measure = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.text_muted);
    let arrow_pad = if active { 14.0 } else { 6.0 };
    let hit_rect = if right_aligned {
        let left = (rect.right() - measure.size().x - arrow_pad).max(rect.left());
        Rect::from_min_max(Pos2::new(left, rect.top()), Pos2::new(rect.right(), rect.bottom()))
    } else {
        let right = (rect.left() + measure.size().x + arrow_pad).min(rect.right());
        Rect::from_min_max(Pos2::new(rect.left(), rect.top()), Pos2::new(right, rect.bottom()))
    };

    let resp = ui
        .interact(
            hit_rect,
            ui.id().with(("app_col_hdr", section_id, label)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let color = if active || hovered {
            p.text_primary
        } else {
            p.text_muted
        };
        let g = ui
            .painter()
            .layout_no_wrap(label.to_string(), font, color);
        let text_x = if right_aligned {
            rect.right() - g.size().x
        } else {
            rect.left()
        };
        let gw = g.size().x;
        ui.painter()
            .galley(Pos2::new(text_x, cy - g.size().y * 0.5), g, color);

        if active {
            let arrow_cx = if right_aligned {
                (text_x - 8.0).max(rect.left() + 4.0)
            } else {
                (text_x + gw + 8.0).min(rect.right() - 4.0)
            };
            paint_inline_sort_triangle(ui, Pos2::new(arrow_cx, cy), state.filter.sort_descending, p.accent_sky);
        }
    }

    if resp.clicked() {
        state.toggle_process_sort(key);
    }
}

fn paint_inline_sort_triangle(ui: &Ui, center: Pos2, descending: bool, color: Color32) {
    let pts = if descending {
        vec![
            Pos2::new(center.x - 3.0, center.y - 1.5),
            Pos2::new(center.x + 3.0, center.y - 1.5),
            Pos2::new(center.x, center.y + 2.3),
        ]
    } else {
        vec![
            Pos2::new(center.x - 3.0, center.y + 1.8),
            Pos2::new(center.x + 3.0, center.y + 1.8),
            Pos2::new(center.x, center.y - 2.0),
        ]
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

fn show_grouped_card_grid(
    ui: &mut Ui,
    state: &mut RadarUiState,
    visible: &[&ProcessInfo],
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let mut groups = group_visible_processes(visible);
    sort_app_groups(&mut groups, state);
    let (mem_cap, _cpu_cap) = compute_group_telemetry_ceilings(&groups);

    let mut next_selected: Option<ProcessIdentity> = None;
    let mut toggle_expand_key: Option<String> = None;

    ScrollArea::vertical()
        .id_salt("radar_grouped_cards_scroll")
        .animated(false)
        .scroll_source(static_scroll_source())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(Margin::symmetric(22, 16))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;

                    if state.process_sort == ProcessSortKey::Relevance {
                        let services: Vec<&AppGroup<'_>> =
                            groups.iter().filter(|g| g.is_service).collect();
                        let apps: Vec<&AppGroup<'_>> =
                            groups.iter().filter(|g| !g.is_service).collect();

                        let mut showed_sort = false;
                        if !services.is_empty() {
                            render_section_header(
                                ui,
                                "正在运行的服务",
                                services.len(),
                                true,
                                state,
                                p,
                            );
                            showed_sort = true;
                            render_card_grid_section(
                                ui,
                                &services,
                                mem_cap,
                                state,
                                actions,
                                p,
                                &mut next_selected,
                                &mut toggle_expand_key,
                            );
                            if !apps.is_empty() {
                                ui.add_space(10.0);
                            }
                        }

                        if !apps.is_empty() {
                            render_section_header(
                                ui,
                                "应用与开发工具",
                                apps.len(),
                                !showed_sort,
                                state,
                                p,
                            );
                            render_card_grid_section(
                                ui,
                                &apps,
                                mem_cap,
                                state,
                                actions,
                                p,
                                &mut next_selected,
                                &mut toggle_expand_key,
                            );
                        }
                    } else {
                        render_section_header(
                            ui,
                            "全部应用与服务",
                            groups.len(),
                            true,
                            state,
                            p,
                        );
                        let all_refs: Vec<&AppGroup<'_>> = groups.iter().collect();
                        render_card_grid_section(
                            ui,
                            &all_refs,
                            mem_cap,
                            state,
                            actions,
                            p,
                            &mut next_selected,
                            &mut toggle_expand_key,
                        );
                    }
                });
        });

    if let Some(key) = toggle_expand_key {
        if !state.expanded_groups.remove(&key) {
            state.expanded_groups.insert(key);
        }
    }
    if let Some(id) = next_selected {
        state.selected = Some(id);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_card_grid_section(
    ui: &mut Ui,
    section_groups: &[&AppGroup<'_>],
    mem_cap: u64,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
    next_selected: &mut Option<ProcessIdentity>,
    toggle_expand_key: &mut Option<String>,
) {
    let avail_w = ui.available_width();
    let gap = 12.0_f32;
    let cols = if avail_w >= 900.0 {
        3
    } else if avail_w >= 520.0 {
        2
    } else {
        1
    };
    let (base_w, rem_px) = if cols == 1 {
        (avail_w.max(160.0), 0usize)
    } else {
        let usable = (avail_w - gap * (cols - 1) as f32).max(220.0 * cols as f32);
        let bw = (usable / cols as f32).floor().max(220.0);
        let rem = (avail_w - gap * (cols - 1) as f32 - bw * cols as f32)
            .round()
            .max(0.0) as usize;
        (bw, rem)
    };

    for row_chunk in section_groups.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (col_idx, g) in row_chunk.iter().enumerate() {
                let card_w = if col_idx < rem_px {
                    base_w + 1.0
                } else {
                    base_w
                };
                render_app_grid_card(
                    ui,
                    g,
                    card_w,
                    mem_cap,
                    state,
                    actions,
                    p,
                    next_selected,
                    toggle_expand_key,
                );
            }
        });

        for g in row_chunk {
            if g.members.len() > 1 && state.expanded_groups.contains(&g.group_key) {
                render_expanded_card_members_panel(
                    ui,
                    g,
                    state,
                    actions,
                    p,
                    next_selected,
                    toggle_expand_key,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_expanded_card_members_panel(
    ui: &mut Ui,
    group: &AppGroup<'_>,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
    next_selected: &mut Option<ProcessIdentity>,
    toggle_expand_key: &mut Option<String>,
) {
    egui::Frame::NONE
        .fill(p.bg_recessed)
        .stroke(Stroke::new(1.0_f32, p.border_subtle))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;

            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 24.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(
                        RichText::new(format!(
                            "子进程 · {} ({})",
                            group.display_title,
                            group.members.len()
                        ))
                        .size(11.8)
                        .strong()
                        .color(p.text_secondary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if inline_ghost_link(ui, "收起", Some(p.accent_sky), p).clicked() {
                            *toggle_expand_key = Some(group.group_key.clone());
                        }
                    });
                },
            );
            ui.add_space(4.0);
            let count = group.members.len();
            for (idx, member) in group.members.iter().enumerate() {
                if render_expanded_member_row(ui, member, 6.0, state, actions, p) {
                    *next_selected = Some(member.identity());
                }
                if idx + 1 < count {
                    ui.painter().line_segment(
                        [
                            Pos2::new(ui.min_rect().left(), ui.cursor().top()),
                            Pos2::new(ui.min_rect().right(), ui.cursor().top()),
                        ],
                        Stroke::new(1.0_f32, p.row_separator),
                    );
                }
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn render_app_grid_card(
    ui: &mut Ui,
    group: &AppGroup<'_>,
    card_w: f32,
    mem_cap: u64,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
    next_selected: &mut Option<ProcessIdentity>,
    toggle_expand_key: &mut Option<String>,
) {
    let group_selected = state
        .selected
        .as_ref()
        .is_some_and(|sel| group.members.iter().any(|m| sel.matches_process(m)));
    let primary_selected = state
        .selected
        .as_ref()
        .is_some_and(|sel| sel.matches_process(group.primary));
    let total_members = group.members.len();
    let is_expanded = total_members > 1 && state.expanded_groups.contains(&group.group_key);

    let (card_rect, card_resp) =
        ui.allocate_exact_size(Vec2::new(card_w, GRID_CARD_HEIGHT), Sense::click());

    if state.scroll_to_selected && primary_selected {
        ui.scroll_to_rect(card_rect, Some(Align::Center));
        state.scroll_to_selected = false;
    }

    let pointer_pos = if state.pending_confirm.is_none() {
        ui.ctx().pointer_hover_pos()
    } else {
        None
    };
    let is_hovered = pointer_pos.is_some_and(|pos| {
        ui.clip_rect().y_range().contains(pos.y) && card_rect.contains(pos)
    });

    if ui.is_rect_visible(card_rect) {
        let fill = if group_selected {
            p.bg_row_selected
        } else if is_hovered {
            p.bg_row_hover
        } else {
            p.bg_elevated
        };
        let border = if group_selected {
            blend(p.border, p.selection_rail, 0.55)
        } else if is_hovered {
            p.border
        } else {
            p.border_subtle
        };
        ui.painter().rect(
            card_rect,
            CornerRadius::same(10),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        if group_selected {
            paint_selection_rail(ui, card_rect, p);
        }
    }

    if let Some(pos) = detect_row_secondary_click(ui, card_rect, state) {
        let menu_data = GroupMenuData::from_group(group, state, total_members > 1);
        *next_selected = Some(group.primary.identity());
        open_context_menu(
            state,
            ui.ctx(),
            pos,
            ContextMenuTarget::AppGroup(menu_data),
        );
    }

    let menu_open_here = state.context_menu.as_ref().is_some_and(|m| {
        matches!(
            &m.target,
            ContextMenuTarget::AppGroup(g) if g.group_key == group.group_key
        )
    });

    let inner = Rect::from_min_max(
        Pos2::new(card_rect.left() + 14.0, card_rect.top() + 12.0),
        Pos2::new(card_rect.right() - 14.0, card_rect.bottom() - 10.0),
    );
    let mut card_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::LEFT)),
    );
    card_ui.shrink_clip_rect(inner);
    card_ui.spacing_mut().item_spacing.y = 0.0;

    let mut action_clicked = false;

    // Row 1 (42px): 32x32 Avatar + Bold Title + Muted Subtitle + More actions (`⋯`) button
    card_ui.allocate_ui_with_layout(
        Vec2::new(inner.width(), 42.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let more_resp = more_actions_button(ui, is_hovered || group_selected, menu_open_here, p);
            if more_resp.clicked() {
                let menu_data = GroupMenuData::from_group(group, state, total_members > 1);
                *next_selected = Some(group.primary.identity());
                open_context_menu(
                    state,
                    ui.ctx(),
                    menu_anchor_below_button(more_resp.rect),
                    ContextMenuTarget::AppGroup(menu_data),
                );
                action_clicked = true;
            }

            let left_w = ui.available_width().max(100.0);
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 42.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    paint_process_icon(
                        ui,
                        state.lookup_group_icon(group.primary, &group.members),
                        group.primary.dev.category,
                        !group.ports.is_empty(),
                        30.0,
                        p,
                    );
                    let text_w = ui.available_width().max(60.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_w, 36.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&group.display_title)
                                        .size(14.5)
                                        .strong()
                                        .color(p.text_primary),
                                )
                                .truncate()
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&group.purpose_subtitle)
                                        .size(12.0)
                                        .color(p.text_secondary),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        },
                    );
                },
            );
        },
    );

    card_ui.add_space(8.0);

    // Row 2 (24px): clean metadata row — left: clickable :port (+ +N) or quiet "无监听端口"; right: WSL + expand link
    card_ui.allocate_ui_with_layout(
        Vec2::new(inner.width(), 24.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if total_members > 1
                && render_inline_expand_link(ui, &format!("{total_members} 进程"), is_expanded, p)
                    .clicked()
            {
                *toggle_expand_key = Some(group.group_key.clone());
                action_clicked = true;
            }
            if let ProcessOrigin::Wsl(distro) = &group.primary.origin {
                ui.add(
                    egui::Label::new(
                        RichText::new(truncate_ellipsis(&format!("WSL · {distro}"), 16))
                            .size(11.8)
                            .color(p.teal),
                    )
                    .truncate()
                    .selectable(false),
                );
            }

            let left_w = ui.available_width().max(60.0);
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 24.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if let Some(first_binding) = group.ports.first() {
                        if clickable_inline_port(ui, &first_binding.display_port(), p.emerald, p)
                            .on_hover_text(format!(
                                "点击复制 localhost:{} ({})",
                                first_binding.port,
                                first_binding.display_endpoint()
                            ))
                            .clicked()
                        {
                            actions.push(ActionRequest::CopyText {
                                text: format!("localhost:{}", first_binding.port),
                            });
                            action_clicked = true;
                        }
                        let mut unique_ports: Vec<u16> = group.ports.iter().map(|b| b.port).collect();
                        unique_ports.sort_unstable();
                        unique_ports.dedup();
                        if unique_ports.len() > 1 {
                            let over_resp = clickable_inline_port(
                                ui,
                                &format!("+{}", unique_ports.len() - 1),
                                p.text_secondary,
                                p,
                            )
                            .on_hover_text("点击查看并复制全部端口");
                            if over_resp.clicked() {
                                open_context_menu(
                                    state,
                                    ui.ctx(),
                                    menu_anchor_below_chip(over_resp.rect),
                                    ContextMenuTarget::PortOverflow(PortOverflowMenuData {
                                        ports: unique_ports,
                                        app_title: group.display_title.clone(),
                                        exe_name: Some(group.primary.name.clone()),
                                    }),
                                );
                                action_clicked = true;
                            }
                        }
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new("无监听端口").size(11.8).color(p.text_muted),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    }
                },
            );
        },
    );

    card_ui.add_space(7.0);

    // Hairline divider above card telemetry footer
    let (sep_r, _) = card_ui.allocate_exact_size(Vec2::new(inner.width(), 1.0), Sense::hover());
    if card_ui.is_rect_visible(sep_r) {
        card_ui.painter().line_segment(
            [
                Pos2::new(sep_r.left(), sep_r.center().y),
                Pos2::new(sep_r.right(), sep_r.center().y),
            ],
            Stroke::new(1.0_f32, p.row_separator),
        );
    }

    card_ui.add_space(6.0);

    // Row 3 (24px): right-to-left CPU first so RAM/CPU never collide on narrow 220px cards
    card_ui.allocate_ui_with_layout(
        Vec2::new(inner.width(), 24.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                RichText::new(format!("{:.1}% CPU", group.total_cpu_percent))
                    .monospace()
                    .size(11.8)
                    .color(p.cpu_color(group.total_cpu_percent)),
            );

            let left_w = ui.available_width().max(70.0);
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 24.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        RichText::new(format_bytes(group.total_memory_bytes))
                            .monospace()
                            .size(13.2)
                            .strong()
                            .color(p.memory_color(group.total_memory_bytes)),
                    );

                    let bar_w = (ui.available_width() - 2.0).clamp(24.0, 48.0);
                    let (bar_rect, _) =
                        ui.allocate_exact_size(Vec2::new(bar_w, 4.0), Sense::hover());
                    if ui.is_rect_visible(bar_rect) {
                        let ratio =
                            (group.total_memory_bytes as f64 / mem_cap.max(1) as f64) as f32;
                        paint_micro_bar(
                            ui,
                            bar_rect,
                            ratio,
                            memory_bar_color(group.total_memory_bytes, p),
                            p.track_bg,
                        );
                    }
                },
            );
        },
    );

    if card_resp.double_clicked() && !action_clicked && total_members > 1 {
        *next_selected = Some(group.primary.identity());
        *toggle_expand_key = Some(group.group_key.clone());
    } else if card_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        && !action_clicked
    {
        *next_selected = Some(group.primary.identity());
    }
}

fn quick_filter_label_zh(filter: QuickFilter) -> Option<&'static str> {
    match filter {
        QuickFilter::All => None,
        QuickFilter::Listening => Some("监听端口"),
        QuickFilter::HighMem => Some("高内存"),
        QuickFilter::Windows => Some("仅 Windows"),
        QuickFilter::Wsl => Some("仅 WSL2"),
    }
}

fn render_section_header(
    ui: &mut Ui,
    title: &str,
    count: usize,
    show_sort_controls: bool,
    state: &mut RadarUiState,
    p: &RadarPalette,
) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), 22.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                RichText::new(title)
                    .size(12.0)
                    .strong()
                    .color(p.text_muted),
            );
            ui.label(
                RichText::new(count.to_string())
                    .monospace()
                    .size(12.0)
                    .color(p.text_muted),
            );

            if show_sort_controls && !state.sidebar_open {
                if let Some(filter_label) = quick_filter_label_zh(state.quick_filter) {
                    let text = format!("筛选: {filter_label} ×");
                    let font = FontId::new(11.5, FontFamily::Proportional);
                    let fg = p.accent_sky;
                    let g = ui.painter().layout_no_wrap(text, font, fg);
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new((g.size().x + 14.0).ceil(), 22.0),
                        Sense::click(),
                    );
                    if ui.is_rect_visible(rect) {
                        let fill = if resp.hovered() {
                            blend(p.bg_chip_active, p.accent_sky, 0.14)
                        } else {
                            p.bg_chip_active
                        };
                        let border = blend(
                            p.border,
                            p.accent_sky,
                            if resp.hovered() { 0.65 } else { 0.40 },
                        );
                        ui.painter().rect(
                            rect,
                            CornerRadius::same(5),
                            fill,
                            Stroke::new(1.0_f32, border),
                            StrokeKind::Inside,
                        );
                        ui.painter().galley(rect.center() - g.size() * 0.5, g, fg);
                    }
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("点击清除当前筛选")
                        .clicked()
                    {
                        state.quick_filter = QuickFilter::All;
                    }
                }
            }

            if show_sort_controls {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (label, key) in [
                        ("名称", ProcessSortKey::Process),
                        ("CPU", ProcessSortKey::Cpu),
                        ("内存", ProcessSortKey::Memory),
                        ("智能", ProcessSortKey::Relevance),
                    ] {
                        let active = state.process_sort == key;
                        let font = FontId::new(12.0, FontFamily::Proportional);
                        let fg = if active {
                            p.text_primary
                        } else {
                            p.text_muted
                        };
                        let g = ui.painter().layout_no_wrap(label.into(), font, fg);
                        let (rect, resp) = ui.allocate_exact_size(
                            Vec2::new(g.size().x + 14.0, 22.0),
                            Sense::click(),
                        );
                        if ui.is_rect_visible(rect) {
                            if active {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(5),
                                    p.surface_raised,
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(5),
                                    p.bg_row_hover,
                                );
                            }
                            ui.painter()
                                .galley(rect.center() - g.size() * 0.5, g, fg);
                        }
                        if resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            if key == ProcessSortKey::Relevance {
                                state.process_sort = ProcessSortKey::Relevance;
                                state.filter.sort_by = SortColumn::Relevance;
                                state.filter.sort_descending = true;
                            } else {
                                state.toggle_process_sort(key);
                            }
                        }
                    }
                });
            }
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn render_app_strip_row(
    ui: &mut Ui,
    group: &AppGroup<'_>,
    mem_cap: u64,
    is_last: bool,
    record_mem_test_pos: bool,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
    next_selected: &mut Option<ProcessIdentity>,
    toggle_expand_key: &mut Option<String>,
) {
    let group_selected = state
        .selected
        .as_ref()
        .is_some_and(|sel| group.members.iter().any(|m| sel.matches_process(m)));
    let primary_selected = state
        .selected
        .as_ref()
        .is_some_and(|sel| sel.matches_process(group.primary));
    let is_expanded =
        group.members.len() > 1 && state.expanded_groups.contains(&group.group_key);

    let avail_w = ui.available_width();
    let (strip_rect, strip_resp) =
        ui.allocate_exact_size(Vec2::new(avail_w, STRIP_ROW_HEIGHT), Sense::click());

    if state.scroll_to_selected && primary_selected {
        ui.scroll_to_rect(strip_rect, Some(Align::Center));
        state.scroll_to_selected = false;
    }

    let pointer_pos = if state.pending_confirm.is_none() {
        ui.ctx().pointer_hover_pos()
    } else {
        None
    };
    let is_hovered = pointer_pos.is_some_and(|pos| {
        ui.clip_rect().y_range().contains(pos.y) && strip_rect.contains(pos)
    });

    if ui.is_rect_visible(strip_rect) {
        let cr = CornerRadius {
            nw: 0,
            ne: 0,
            sw: if is_last && !is_expanded { 9 } else { 0 },
            se: if is_last && !is_expanded { 9 } else { 0 },
        };
        if group_selected {
            ui.painter().rect_filled(strip_rect, cr, p.bg_row_selected);
            paint_selection_rail(ui, strip_rect, p);
        } else if is_hovered {
            ui.painter().rect_filled(strip_rect, cr, p.bg_row_hover);
        }
    }

    let total_members = group.members.len();
    if let Some(pos) = detect_row_secondary_click(ui, strip_rect, state) {
        let menu_data = GroupMenuData::from_group(group, state, total_members > 1);
        *next_selected = Some(group.primary.identity());
        open_context_menu(
            state,
            ui.ctx(),
            pos,
            ContextMenuTarget::AppGroup(menu_data),
        );
    }

    let menu_open_here = state.context_menu.as_ref().is_some_and(|m| {
        matches!(
            &m.target,
            ContextMenuTarget::AppGroup(g) if g.group_key == group.group_key
        )
    });

    let inner = Rect::from_min_max(
        Pos2::new(strip_rect.left() + 14.0, strip_rect.top()),
        Pos2::new(strip_rect.right() - 14.0, strip_rect.bottom()),
    );
    let cols = AppListCols::compute(inner);
    let mut action_clicked = false;

    // 1. Name column: 30x30 avatar + 2 aligned text lines (no pill clutter)
    let name_rect = col_rect(cols.left, cols.name_w, inner.top(), inner.bottom());
    let mut name_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(name_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    name_ui.shrink_clip_rect(name_rect);
    name_ui.spacing_mut().item_spacing.x = 12.0;

    paint_process_icon(
        &mut name_ui,
        state.lookup_group_icon(group.primary, &group.members),
        group.primary.dev.category,
        !group.ports.is_empty(),
        28.0,
        p,
    );

    let text_w = name_ui.available_width().max(40.0);
    name_ui.allocate_ui_with_layout(
        Vec2::new(text_w, 38.0),
        Layout::top_down(Align::LEFT),
        |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;

            // Line 1: Title (+ subtle muted · WSL only when origin column is hidden)
            ui.allocate_ui_with_layout(
                Vec2::new(text_w, 20.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let show_inline_wsl =
                        cols.origin_x.is_none() && group.primary.origin.is_wsl();
                    if show_inline_wsl {
                        let wsl_font = FontId::new(11.8, FontFamily::Proportional);
                        let wsl_g = ui.painter().layout_no_wrap(
                            "· WSL".into(),
                            wsl_font,
                            p.text_muted,
                        );
                        let suffix_w = wsl_g.size().x + 8.0;
                        let max_title_w = (text_w - suffix_w).max(40.0);
                        let title_g = ui.painter().layout_no_wrap(
                            group.display_title.clone(),
                            FontId::new(14.5, FontFamily::Proportional),
                            p.text_primary,
                        );
                        let title_rt = RichText::new(&group.display_title)
                            .size(14.5)
                            .strong()
                            .color(p.text_primary);
                        if title_g.size().x + 4.0 > max_title_w {
                            ui.allocate_ui_with_layout(
                                Vec2::new(max_title_w, 20.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(title_rt)
                                            .truncate()
                                            .selectable(false),
                                    );
                                },
                            );
                        } else {
                            ui.add(egui::Label::new(title_rt).truncate().selectable(false));
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new("· WSL").size(11.8).color(p.text_muted),
                            )
                            .selectable(false),
                        );
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&group.display_title)
                                    .size(14.5)
                                    .strong()
                                    .color(p.text_primary),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    }
                },
            );

            // Line 2: Quiet purpose subtitle + inline clickable expand link (no pill box)
            ui.allocate_ui_with_layout(
                Vec2::new(text_w, 18.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if total_members > 1 {
                        let expand_base = format!("· {total_members} 进程");
                        let base_g = ui.painter().layout_no_wrap(
                            expand_base.clone(),
                            FontId::new(12.0, FontFamily::Proportional),
                            p.text_muted,
                        );
                        let link_w = base_g.size().x + 20.0;
                        let max_sub_w = (text_w - link_w).max(30.0);
                        let sub_g = ui.painter().layout_no_wrap(
                            group.purpose_subtitle.clone(),
                            FontId::new(12.2, FontFamily::Proportional),
                            p.text_secondary,
                        );
                        let sub_rt = RichText::new(&group.purpose_subtitle)
                            .size(12.2)
                            .color(p.text_secondary);
                        if sub_g.size().x + 2.0 > max_sub_w {
                            ui.allocate_ui_with_layout(
                                Vec2::new(max_sub_w, 18.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(sub_rt)
                                            .truncate()
                                            .selectable(false),
                                    );
                                },
                            );
                        } else {
                            ui.add(egui::Label::new(sub_rt).truncate().selectable(false));
                        }
                        if render_inline_expand_link(ui, &expand_base, is_expanded, p).clicked()
                        {
                            *toggle_expand_key = Some(group.group_key.clone());
                            action_clicked = true;
                        }
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&group.purpose_subtitle)
                                    .size(12.2)
                                    .color(p.text_secondary),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    }
                },
            );
        },
    );

    // 2. Origin column (when wide enough)
    if let Some(ox) = cols.origin_x {
        let origin_rect = col_rect(ox, cols.origin_w, inner.top(), inner.bottom());
        let mut origin_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(origin_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        origin_ui.shrink_clip_rect(origin_rect);
        let (origin_text, origin_col) = match &group.primary.origin {
            ProcessOrigin::Windows => ("Windows".to_string(), p.text_muted),
            ProcessOrigin::Wsl(distro) => (format!("WSL · {distro}"), p.teal),
        };
        origin_ui.add(
            egui::Label::new(RichText::new(origin_text).size(12.2).color(origin_col))
                .truncate()
                .selectable(false),
        );
    }

    // 3. Port column
    if let Some(port_x) = cols.port_x {
        let port_rect = col_rect(port_x, cols.port_w, inner.top(), inner.bottom());
        let mut port_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(port_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        port_ui.shrink_clip_rect(port_rect);
        port_ui.spacing_mut().item_spacing.x = 4.0;
        if let Some(first_binding) = group.ports.first() {
            if clickable_inline_port(&mut port_ui, &first_binding.display_port(), p.emerald, p)
                .on_hover_text(format!(
                    "点击复制 localhost:{} ({})",
                    first_binding.port,
                    first_binding.display_endpoint()
                ))
                .clicked()
            {
                actions.push(ActionRequest::CopyText {
                    text: format!("localhost:{}", first_binding.port),
                });
                action_clicked = true;
            }
            let mut unique_ports: Vec<u16> = group.ports.iter().map(|b| b.port).collect();
            unique_ports.sort_unstable();
            unique_ports.dedup();
            if unique_ports.len() > 1 {
                let over_resp = clickable_inline_port(
                    &mut port_ui,
                    &format!("+{}", unique_ports.len() - 1),
                    p.text_secondary,
                    p,
                )
                .on_hover_text("点击查看并复制全部端口");
                if over_resp.clicked() {
                    open_context_menu(
                        state,
                        ui.ctx(),
                        menu_anchor_below_chip(over_resp.rect),
                        ContextMenuTarget::PortOverflow(PortOverflowMenuData {
                            ports: unique_ports,
                            app_title: group.display_title.clone(),
                            exe_name: Some(group.primary.name.clone()),
                        }),
                    );
                    action_clicked = true;
                }
            }
        } else {
            port_ui.add(
                egui::Label::new(RichText::new("—").size(12.2).color(p.text_muted)).selectable(false),
            );
        }
    }

    // 4. Memory column: right-aligned monospace RAM + micro bar flush to mem_rect.right()
    let mem_rect = col_rect(cols.mem_x, cols.mem_w, inner.top(), inner.bottom());
    #[cfg(test)]
    if record_mem_test_pos {
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                Id::new("radar_processes_test_first_row_mem_center"),
                mem_rect.center(),
            );
        });
    }
    #[cfg(not(test))]
    let _ = record_mem_test_pos;
    if ui.is_rect_visible(mem_rect) {
        let right_x = mem_rect.right();
        let bar_w = (cols.mem_w - 16.0).clamp(40.0, 74.0);
        let bar_h = 3.5_f32;
        let val_color = p.memory_color(group.total_memory_bytes);
        let val_galley = ui.painter().layout_no_wrap(
            format_bytes(group.total_memory_bytes),
            FontId::new(13.2, FontFamily::Monospace),
            val_color,
        );
        let gap = 4.0_f32;
        let top_y = mem_rect.center().y - (val_galley.size().y + gap + bar_h) * 0.5;
        ui.painter().galley(
            Pos2::new(right_x - val_galley.size().x, top_y),
            val_galley.clone(),
            val_color,
        );
        let bar_rect = Rect::from_min_size(
            Pos2::new(right_x - bar_w, top_y + val_galley.size().y + gap),
            Vec2::new(bar_w, bar_h),
        );
        let ratio = (group.total_memory_bytes as f64 / mem_cap.max(1) as f64) as f32;
        paint_micro_bar(
            ui,
            bar_rect,
            ratio,
            memory_bar_color(group.total_memory_bytes, p),
            p.track_bg,
        );
    }

    // 5. CPU column: right-aligned monospace vertically centered at cpu_rect.center().y
    if let Some(cpu_x) = cols.cpu_x {
        let cpu_rect = col_rect(cpu_x, cols.cpu_w, inner.top(), inner.bottom());
        if ui.is_rect_visible(cpu_rect) {
            let cpu_color = p.cpu_color(group.total_cpu_percent);
            let cpu_galley = ui.painter().layout_no_wrap(
                format!("{:.1}%", group.total_cpu_percent),
                FontId::new(12.2, FontFamily::Monospace),
                cpu_color,
            );
            ui.painter().galley(
                Pos2::new(
                    cpu_rect.right() - cpu_galley.size().x,
                    cpu_rect.center().y - cpu_galley.size().y * 0.5,
                ),
                cpu_galley,
                cpu_color,
            );
        }
    }

    // 6. Actions column: centered ⋯ button
    let actions_rect = col_rect(cols.actions_x, cols.actions_w, inner.top(), inner.bottom());
    let btn_rect = Rect::from_center_size(actions_rect.center(), Vec2::splat(26.0));
    let mut actions_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(btn_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let more_resp =
        more_actions_button(&mut actions_ui, is_hovered || group_selected, menu_open_here, p);
    if more_resp.clicked() {
        let menu_data = GroupMenuData::from_group(group, state, total_members > 1);
        *next_selected = Some(group.primary.identity());
        open_context_menu(
            state,
            ui.ctx(),
            menu_anchor_below_button(more_resp.rect),
            ContextMenuTarget::AppGroup(menu_data),
        );
        action_clicked = true;
    }

    if strip_resp.double_clicked() && !action_clicked && total_members > 1 {
        *next_selected = Some(group.primary.identity());
        *toggle_expand_key = Some(group.group_key.clone());
    } else if strip_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        && !action_clicked
    {
        *next_selected = Some(group.primary.identity());
    }

    // Expanded inline subprocess breakdown nested neatly inside the strip container
    if is_expanded {
        let sep_w = ui.available_width().max(0.0);
        let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(sep_w, 1.0), Sense::hover());
        if ui.is_rect_visible(sep_rect) {
            ui.painter().line_segment(
                [
                    Pos2::new(sep_rect.left() + 14.0, sep_rect.center().y),
                    Pos2::new(sep_rect.right() - 14.0, sep_rect.center().y),
                ],
                Stroke::new(1.0_f32, p.row_separator),
            );
        }

        let cr = CornerRadius {
            nw: 0,
            ne: 0,
            sw: if is_last { 9 } else { 0 },
            se: if is_last { 9 } else { 0 },
        };
        egui::Frame::NONE
            .fill(p.bg_recessed)
            .corner_radius(cr)
            .inner_margin(Margin {
                left: 14,
                right: 14,
                top: 4,
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                let count = group.members.len();
                for (idx, member) in group.members.iter().enumerate() {
                    if render_expanded_member_row(ui, member, 42.0, state, actions, p) {
                        *next_selected = Some(member.identity());
                    }
                    if idx + 1 < count {
                        ui.painter().line_segment(
                            [
                                Pos2::new(ui.min_rect().left(), ui.cursor().top()),
                                Pos2::new(ui.min_rect().right(), ui.cursor().top()),
                            ],
                            Stroke::new(1.0_f32, p.row_separator),
                        );
                    }
                }
            });
    }
}

fn render_inline_expand_link(
    ui: &mut Ui,
    label: &str,
    expanded: bool,
    p: &RadarPalette,
) -> egui::Response {
    let font = FontId::new(12.0, FontFamily::Proportional);
    let rest_fg = if expanded { p.accent_sky } else { p.text_muted };
    let measure = ui.painter().layout_no_wrap(label.to_string(), font.clone(), rest_fg);
    let desired = Vec2::new((measure.size().x + 18.0).ceil(), 18.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        if hovered {
            let hover_fill = blend(
                p.bg_elevated,
                p.accent_sky,
                if p.dark_mode { 0.14 } else { 0.10 },
            );
            ui.painter()
                .rect_filled(rect, CornerRadius::same(4), hover_fill);
        }
        let fg = if expanded || hovered {
            p.accent_sky
        } else {
            p.text_muted
        };
        let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
        let text_x = rect.left() + 4.0;
        let chev_cx = text_x + galley.size().x + 7.0;
        let cy = rect.center().y;
        ui.painter()
            .galley(Pos2::new(text_x, cy - galley.size().y * 0.5), galley, fg);

        let pts = if expanded {
            vec![
                Pos2::new(chev_cx - 3.0, cy - 1.5),
                Pos2::new(chev_cx + 3.0, cy - 1.5),
                Pos2::new(chev_cx, cy + 2.1),
            ]
        } else {
            vec![
                Pos2::new(chev_cx - 1.6, cy - 3.0),
                Pos2::new(chev_cx + 2.2, cy),
                Pos2::new(chev_cx - 1.6, cy + 3.0),
            ]
        };
        ui.painter()
            .add(egui::Shape::convex_polygon(pts, fg, Stroke::NONE));
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("点击展开或收起子进程")
}

fn render_expanded_member_row(
    ui: &mut Ui,
    member: &ProcessInfo,
    name_indent: f32,
    state: &mut RadarUiState,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) -> bool {
    let is_sel = state
        .selected
        .as_ref()
        .is_some_and(|s| s.origin == member.origin && s.pid == member.pid);
    let avail_w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail_w, 34.0), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);

    if ui.is_rect_visible(rect) && (is_sel || hovered) {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(5),
            if is_sel {
                p.bg_row_selected
            } else {
                p.bg_row_hover
            },
        );
    }

    let member_id = member.identity();
    if let Some(pos) = detect_row_secondary_click(ui, rect, state) {
        state.selected = Some(member_id.clone());
        open_context_menu(
            state,
            ui.ctx(),
            pos,
            ContextMenuTarget::Process(ProcessMenuData::from_process(
                member,
                None,
                0,
                false,
                false,
                false,
            )),
        );
    }

    let menu_open_here = state.context_menu.as_ref().is_some_and(|m| {
        matches!(
            &m.target,
            ContextMenuTarget::Process(d)
                if d.identity.origin == member_id.origin && d.identity.pid == member_id.pid
        )
    });

    let cols = AppListCols::compute(rect);
    let mut action_clicked = false;

    // Left: member.name + purpose aligned under parent title
    let name_left = rect.left() + name_indent;
    let right_of_name = cols.origin_x.or(cols.port_x).unwrap_or(cols.mem_x);
    let name_right = (right_of_name - 12.0).max(name_left + 40.0);
    let name_rect = Rect::from_min_max(
        Pos2::new(name_left, rect.top()),
        Pos2::new(name_right, rect.bottom()),
    );
    let mut name_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(name_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    name_ui.shrink_clip_rect(name_rect);
    name_ui.spacing_mut().item_spacing.x = 8.0;
    name_ui.add(
        egui::Label::new(
            RichText::new(&member.name)
                .monospace()
                .size(12.2)
                .strong()
                .color(p.text_primary),
        )
        .selectable(false),
    );
    let (_, role) = human_purpose_and_title(member);
    name_ui.add(
        egui::Label::new(
            RichText::new(role)
                .size(12.0)
                .color(p.text_secondary),
        )
        .truncate()
        .selectable(false),
    );

    // Optional first port inside port_x..port_x+port_w
    if let Some(port_x) = cols.port_x {
        let port_rect = col_rect(port_x, cols.port_w, rect.top(), rect.bottom());
        if let Some(first_port) = member.ports.first() {
            let mut port_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(port_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            port_ui.shrink_clip_rect(port_rect);
            if clickable_inline_port(&mut port_ui, &first_port.display_port(), p.emerald, p)
                .on_hover_text(format!(
                    "点击复制 localhost:{} ({})",
                    first_port.port,
                    first_port.display_endpoint()
                ))
                .clicked()
            {
                actions.push(ActionRequest::CopyText {
                    text: format!("localhost:{}", first_port.port),
                });
                action_clicked = true;
            }
        }
    }

    // Memory right-aligned inside mem_x..mem_x+mem_w
    let mem_rect = col_rect(cols.mem_x, cols.mem_w, rect.top(), rect.bottom());
    if ui.is_rect_visible(mem_rect) {
        let mem_col = p.memory_color(member.memory_bytes);
        let mem_g = ui.painter().layout_no_wrap(
            format_bytes(member.memory_bytes),
            FontId::new(12.2, FontFamily::Monospace),
            mem_col,
        );
        ui.painter().galley(
            Pos2::new(
                mem_rect.right() - mem_g.size().x,
                mem_rect.center().y - mem_g.size().y * 0.5,
            ),
            mem_g,
            mem_col,
        );
    }

    // PID right-aligned inside cpu_x..cpu_x+cpu_w
    if let Some(cpu_x) = cols.cpu_x {
        let pid_rect = col_rect(cpu_x, cols.cpu_w, rect.top(), rect.bottom());
        if ui.is_rect_visible(pid_rect) {
            let pid_g = ui.painter().layout_no_wrap(
                format!("PID {}", member.pid),
                FontId::new(11.5, FontFamily::Monospace),
                p.text_muted,
            );
            ui.painter().galley(
                Pos2::new(
                    pid_rect.right() - pid_g.size().x,
                    pid_rect.center().y - pid_g.size().y * 0.5,
                ),
                pid_g,
                p.text_muted,
            );
        }
    }

    // Actions button centered inside actions_x..actions_x+actions_w
    let actions_rect = col_rect(cols.actions_x, cols.actions_w, rect.top(), rect.bottom());
    let btn_rect = Rect::from_center_size(actions_rect.center(), Vec2::splat(26.0));
    let mut actions_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(btn_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let more_resp = more_actions_button(&mut actions_ui, hovered || is_sel, menu_open_here, p);
    if more_resp.clicked() {
        state.selected = Some(member_id.clone());
        open_context_menu(
            state,
            ui.ctx(),
            menu_anchor_below_button(more_resp.rect),
            ContextMenuTarget::Process(ProcessMenuData::from_process(
                member,
                None,
                0,
                false,
                false,
                false,
            )),
        );
        action_clicked = true;
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !action_clicked
}

fn show_tree_table(
    ui: &mut Ui,
    state: &mut RadarUiState,
    visible: &[&ProcessInfo],
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let local_tree = ProcessTree::build_refs(visible);
    let tree_rows = build_visual_tree_rows(visible, &local_tree, &state.collapsed_nodes);
    let (mem_cap, cpu_cap) = compute_telemetry_ceilings(visible);

    let selected_idx = state.selected.as_ref().and_then(|sel| {
        tree_rows
            .iter()
            .position(|r| sel.matches_process(visible[r.proc_idx]))
    });

    let hover_state_id = Id::new("radar_processes_tree_hovered_row");
    let prev_hovered_row: Option<usize> = if state.pending_confirm.is_none() {
        ui.data(|d| d.get_temp::<Option<usize>>(hover_state_id))
            .flatten()
    } else {
        None
    };
    let mut next_hovered_row: Option<usize> = None;
    let mut next_selected: Option<ProcessIdentity> = None;
    let mut toggle_collapse: Option<(ProcessOrigin, u32)> = None;
    let mut pending_tree_menu: Option<(Pos2, ContextMenuTarget)> = None;

    egui::Frame::NONE
        .inner_margin(Margin::symmetric(10, 0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
            let table_outer_rect = ui.available_rect_before_wrap();
            let tree_ctx = ui.ctx().clone();
            let mut tree_clip = ui.clip_rect();
            tree_clip.min.y = tree_clip
                .min
                .y
                .max(table_outer_rect.top() + TABLE_HEADER_HEIGHT);
            let pointer_pos = if state.pending_confirm.is_none() {
                ui.ctx().pointer_hover_pos()
            } else {
                None
            };

            let mut builder = TableBuilder::new(ui)
                .id_salt("radar_processes_tree_table")
                .striped(false)
                .animate_scrolling(false)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false, false])
                .column(Column::remainder().at_least(150.0).clip(true))
                .column(Column::initial(118.0).at_least(72.0).clip(true))
                .column(Column::initial(96.0).at_least(72.0).clip(true))
                .column(Column::exact(92.0))
                .column(Column::exact(52.0))
                .column(Column::exact(60.0));

            if state.scroll_to_selected {
                if let Some(idx) = selected_idx {
                    builder = builder.scroll_to_row(idx, None);
                }
                state.scroll_to_selected = false;
            }

            let mut header_left = table_outer_rect.left();

            builder
                .header(TABLE_HEADER_HEIGHT, |mut header| {
                    header.col(|ui| {
                        header_left = ui.max_rect().left();
                        ui.add_space(LEFT_RAIL_PAD);
                        sort_header_cell(
                            ui,
                            "进程树",
                            ProcessSortKey::Process,
                            false,
                            state,
                            p,
                        );
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "项目路径", ProcessSortKey::Cwd, false, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "端口", ProcessSortKey::Ports, false, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "内存", ProcessSortKey::Memory, true, state, p);
                    });
                    header.col(|ui| {
                        sort_header_cell(ui, "CPU", ProcessSortKey::Cpu, true, state, p);
                    });
                    header.col(|ui| {
                        let rect = ui.max_rect();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(4.0);
                            if !state.collapsed_nodes.is_empty() {
                                let expand = ui
                                    .add(
                                        egui::Label::new(
                                            RichText::new("全部展开")
                                                .size(11.5)
                                                .color(p.accent_sky),
                                        )
                                        .sense(Sense::click())
                                        .selectable(false),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if expand.clicked() {
                                    state.collapsed_nodes.clear();
                                }
                            }
                        });
                        paint_full_row_divider(
                            ui,
                            header_left,
                            rect.right(),
                            rect.bottom() - 0.5,
                            p.border_subtle,
                        );
                    });
                })
                .body(|body| {
                    body.rows(TREE_ROW_HEIGHT, tree_rows.len(), |mut row| {
                        let row_idx = row.index();
                        let tr = &tree_rows[row_idx];
                        let proc = visible[tr.proc_idx];
                        let is_selected = state
                            .selected
                            .as_ref()
                            .is_some_and(|s| s.matches_process(proc));
                        row.set_selected(is_selected);
                        if prev_hovered_row == Some(row_idx) && !is_selected {
                            row.set_hovered(true);
                        }

                        let mut row_action_clicked = false;
                        let mut row_left = table_outer_rect.left();
                        let mut row_band_rect = Rect::NOTHING;
                        let mut is_row_hovered = prev_hovered_row == Some(row_idx);

                        let desc_count = full_tree.descendant_count(&proc.origin, proc.pid);
                        let parent_id = local_tree
                            .parent_index(tr.proc_idx)
                            .map(|p_idx| visible[p_idx].identity());

                        row.col(|ui| {
                            let cell_rect = ui.max_rect();
                            row_left = cell_rect.left();
                            let row_band = Rect::from_min_max(
                                Pos2::new(table_outer_rect.left(), cell_rect.top()),
                                Pos2::new(table_outer_rect.right(), cell_rect.bottom()),
                            );
                            row_band_rect = row_band;
                            let live_hover = pointer_pos.is_some_and(|pos| {
                                ui.clip_rect().y_range().contains(pos.y) && row_band.contains(pos)
                            });
                            is_row_hovered = live_hover;
                            if live_hover {
                                next_hovered_row = Some(row_idx);
                            }

                            if is_selected {
                                paint_selection_rail(ui, cell_rect, p);
                            }

                            ui.add_space(LEFT_RAIL_PAD);
                            ui.spacing_mut().item_spacing.x = 4.0;
                            paint_tree_indent_guides(ui, tr, p);

                            if tr.has_children {
                                let chev =
                                    paint_tree_chevron(ui, !tr.is_collapsed, p.text_muted);
                                if chev.clicked() {
                                    toggle_collapse = Some((proc.origin.clone(), proc.pid));
                                    row_action_clicked = true;
                                }
                            } else {
                                let _ = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            }

                            render_process_cell_with_tree_meta(
                                ui,
                                proc,
                                state.lookup_process_icon(proc),
                                is_selected,
                                tr.descendant_count,
                                p,
                            );
                        });

                        row.col(|ui| {
                            render_cwd_cell(ui, proc, p);
                        });

                        row.col(|ui| {
                            match render_ports_cell(ui, proc, actions, p) {
                                PortsCellAction::None => {}
                                PortsCellAction::Handled => row_action_clicked = true,
                                PortsCellAction::OpenOverflow(anchor, ports) => {
                                    pending_tree_menu = Some((
                                        anchor,
                                        ContextMenuTarget::PortOverflow(PortOverflowMenuData {
                                            ports,
                                            app_title: proc.display_title().to_string(),
                                            exe_name: Some(proc.name.clone()),
                                        }),
                                    ));
                                    row_action_clicked = true;
                                }
                            }
                        });

                        row.col(|ui| {
                            let subtree = if tr.descendant_count > 0 {
                                Some((tr.subtree_memory_bytes, tr.descendant_count))
                            } else {
                                None
                            };
                            render_memory_cell(ui, proc.memory_bytes, subtree, mem_cap, p);
                        });

                        row.col(|ui| {
                            render_cpu_cell(ui, proc.cpu_percent, cpu_cap, p);
                        });

                        row.col(|ui| {
                            let cell_rect = ui.max_rect();
                            let emphasized = is_row_hovered || is_selected;
                            let menu_open_here = state.context_menu.as_ref().is_some_and(|m| {
                                matches!(
                                    &m.target,
                                    ContextMenuTarget::Process(d)
                                        if d.identity.origin == proc.origin && d.identity.pid == proc.pid
                                )
                            });
                            if let Some(anchor) = render_row_actions(ui, emphasized, menu_open_here, p) {
                                next_selected = Some(proc.identity());
                                pending_tree_menu = Some((
                                    anchor,
                                    ContextMenuTarget::Process(ProcessMenuData::from_process(
                                        proc,
                                        parent_id.clone(),
                                        desc_count,
                                        true,
                                        tr.has_children,
                                        tr.is_collapsed,
                                    )),
                                ));
                                row_action_clicked = true;
                            }
                            paint_full_row_divider(
                                ui,
                                row_left,
                                cell_rect.right(),
                                cell_rect.bottom() - 0.5,
                                p.row_separator,
                            );
                        });

                        if !row_action_clicked {
                            if let Some(pos) = detect_rect_secondary_click(
                                &tree_ctx,
                                tree_clip,
                                row_band_rect,
                                state,
                            ) {
                                next_selected = Some(proc.identity());
                                pending_tree_menu = Some((
                                    pos,
                                    ContextMenuTarget::Process(ProcessMenuData::from_process(
                                        proc,
                                        parent_id,
                                        desc_count,
                                        true,
                                        tr.has_children,
                                        tr.is_collapsed,
                                    )),
                                ));
                            } else if row.response().double_clicked() && tr.has_children {
                                next_selected = Some(proc.identity());
                                toggle_collapse = Some((proc.origin.clone(), proc.pid));
                            } else if row.response().clicked() {
                                next_selected = Some(proc.identity());
                            }
                        }
                    });
                });
        });

    let ctx_ref = ui.ctx().clone();
    ui.data_mut(|d| d.insert_temp(hover_state_id, next_hovered_row));

    if let Some((pos, target)) = pending_tree_menu {
        open_context_menu(state, &ctx_ref, pos, target);
    }
    if let Some(key) = toggle_collapse {
        if !state.collapsed_nodes.remove(&key) {
            state.collapsed_nodes.insert(key);
        }
    }
    if let Some(id) = next_selected {
        state.selected = Some(id);
    }
}

fn build_visual_tree_rows(
    procs: &[&ProcessInfo],
    tree: &ProcessTree,
    collapsed: &HashSet<(ProcessOrigin, u32)>,
) -> Vec<VisualTreeRow> {
    let mut rows = Vec::with_capacity(procs.len());
    let mut visited = HashSet::new();
    let roots = tree.roots();
    for (i, &root_idx) in roots.iter().enumerate() {
        let is_last = i + 1 == roots.len();
        let mut guides = Vec::new();
        push_tree_node(
            procs,
            tree,
            collapsed,
            root_idx,
            0,
            &mut guides,
            is_last,
            &mut visited,
            &mut rows,
        );
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn push_tree_node(
    procs: &[&ProcessInfo],
    tree: &ProcessTree,
    collapsed: &HashSet<(ProcessOrigin, u32)>,
    idx: usize,
    depth: usize,
    ancestor_has_next: &mut Vec<bool>,
    is_last_sibling: bool,
    visited: &mut HashSet<usize>,
    out: &mut Vec<VisualTreeRow>,
) {
    if !visited.insert(idx) {
        return;
    }
    let proc = procs[idx];
    let children = tree.child_indices(idx);
    let has_children = !children.is_empty();
    let is_collapsed = collapsed.contains(&(proc.origin.clone(), proc.pid));
    let descendant_count = tree.descendant_count_by_index(idx);
    let subtree_memory_bytes = tree.subtree_memory_by_index(idx);

    out.push(VisualTreeRow {
        proc_idx: idx,
        depth,
        ancestor_has_next: ancestor_has_next.clone(),
        is_last_sibling,
        has_children,
        is_collapsed,
        descendant_count,
        subtree_memory_bytes,
    });

    if !is_collapsed {
        ancestor_has_next.push(!is_last_sibling);
        for (i, &child_idx) in children.iter().enumerate() {
            let child_last = i + 1 == children.len();
            push_tree_node(
                procs,
                tree,
                collapsed,
                child_idx,
                depth + 1,
                ancestor_has_next,
                child_last,
                visited,
                out,
            );
        }
        ancestor_has_next.pop();
    }
}

fn paint_tree_indent_guides(ui: &mut Ui, tr: &VisualTreeRow, p: &RadarPalette) {
    if tr.depth == 0 {
        return;
    }
    let clamped_depth = tr.depth.min(5);
    let step = 18.0;
    let total_w = clamped_depth as f32 * step;
    let row_h = ui.max_rect().height().max(TREE_ROW_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, row_h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let guide_color = blend(p.bg_canvas, p.border_strong, 0.72);
    let stroke = Stroke::new(1.0_f32, guide_color);
    let mid_y = rect.center().y;

    for level in 0..clamped_depth.saturating_sub(1) {
        let has_next = tr
            .ancestor_has_next
            .get(level + 1)
            .copied()
            .unwrap_or(false);
        if has_next {
            let x = rect.left() + level as f32 * step + 8.5;
            painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], stroke);
        }
    }

    let x = rect.left() + (clamped_depth - 1) as f32 * step + 8.5;
    let bottom_y = if tr.is_last_sibling {
        mid_y
    } else {
        rect.bottom()
    };
    painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, bottom_y)], stroke);
    painter.line_segment(
        [Pos2::new(x, mid_y), Pos2::new(rect.right() - 1.0, mid_y)],
        stroke,
    );
}

fn render_process_cell_with_tree_meta(
    ui: &mut Ui,
    proc: &ProcessInfo,
    icon: Option<&egui::TextureHandle>,
    is_selected: bool,
    tree_descendants: usize,
    p: &RadarPalette,
) {
    let badge_text = if proc.dev.badge.is_empty() {
        proc.dev.category.display_name()
    } else {
        proc.dev.badge.as_str()
    };
    let (friendly_title, _) = human_purpose_and_title(proc);
    let cat_color = p.category_color(proc.dev.category);
    let sys_noise = is_system_noise(proc);

    let full = ui.max_rect();
    let stack_h = 38.0_f32;
    let top_y = (full.center().y - stack_h * 0.5).max(full.top() + 3.0);
    let left_x = ui.cursor().left().min(full.max.x);
    let centered_rect = Rect::from_min_max(Pos2::new(left_x, top_y), full.max);

    ui.scope_builder(egui::UiBuilder::new().max_rect(centered_rect), |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                if let Some(tex) = icon {
                    paint_process_icon(
                        ui,
                        Some(tex),
                        proc.dev.category,
                        !proc.ports.is_empty(),
                        16.0,
                        p,
                    );
                } else {
                    let (dot_rect, _) =
                        ui.allocate_exact_size(Vec2::new(10.0, 14.0), Sense::hover());
                    if ui.is_rect_visible(dot_rect) {
                        ui.painter().circle_filled(dot_rect.center(), 3.2, cat_color);
                    }
                }

                let title_col = if sys_noise && !is_selected {
                    p.text_secondary
                } else {
                    p.text_primary
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(friendly_title)
                            .size(14.0)
                            .strong()
                            .color(title_col),
                    )
                    .truncate()
                    .selectable(false),
                );

                if tree_descendants > 0 {
                    ui.label(
                        RichText::new(format!("+{tree_descendants}"))
                            .monospace()
                            .size(11.5)
                            .color(p.accent_indigo),
                    );
                }
            });

            let meta = match (&proc.origin, sys_noise) {
                (ProcessOrigin::Windows, false) => {
                    format!("{badge_text} · {} · PID {}", proc.name, proc.pid)
                }
                (ProcessOrigin::Windows, true) => {
                    format!("{badge_text} · {} · PID {} · 系统", proc.name, proc.pid)
                }
                (ProcessOrigin::Wsl(distro), _) => {
                    format!(
                        "{badge_text} · {} · PID {} · WSL {distro}",
                        proc.name, proc.pid
                    )
                }
            };
            ui.add(
                egui::Label::new(
                    RichText::new(meta)
                        .monospace()
                        .size(11.5)
                        .color(p.text_muted),
                )
                .truncate()
                .selectable(false),
            );
        });
    });
}

fn render_cwd_cell(ui: &mut Ui, proc: &ProcessInfo, p: &RadarPalette) {
    let display = proc
        .dev
        .short_cwd
        .as_deref()
        .or(proc.dev.project_name.as_deref());

    if let Some(short) = display {
        let label = ui.add(
            egui::Label::new(
                RichText::new(truncate_ellipsis(short, 24))
                    .monospace()
                    .size(12.2)
                    .color(p.text_secondary),
            )
            .truncate()
            .selectable(false),
        );
        if let Some(full) = &proc.cwd {
            label.on_hover_text(full);
        }
    } else {
        ui.add(
            egui::Label::new(RichText::new("—").size(12.2).color(p.text_muted)).selectable(false),
        );
    }
}

enum PortsCellAction {
    None,
    Handled,
    OpenOverflow(Pos2, Vec<u16>),
}

fn render_ports_cell(
    ui: &mut Ui,
    proc: &ProcessInfo,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) -> PortsCellAction {
    if proc.ports.is_empty() {
        ui.add(
            egui::Label::new(RichText::new("—").size(12.2).color(p.text_muted)).selectable(false),
        );
        return PortsCellAction::None;
    }

    let mut unique_ports: Vec<u16> = proc.ports.iter().map(|b| b.port).collect();
    unique_ports.sort_unstable();
    unique_ports.dedup();

    let mut result = PortsCellAction::None;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let first_port = unique_ports[0];
        let resp = clickable_inline_port(ui, &format!(":{first_port}"), p.emerald, p)
            .on_hover_text(format!("点击复制 localhost:{first_port}"));
        if resp.clicked() {
            actions.push(ActionRequest::CopyText {
                text: format!("localhost:{first_port}"),
            });
            result = PortsCellAction::Handled;
        }

        if unique_ports.len() > 1 {
            let extra = unique_ports.len() - 1;
            let all_summary = proc.listening_ports_summary();
            let over_resp =
                clickable_inline_port(ui, &format!("+{extra}"), p.text_secondary, p)
                    .on_hover_text(format!("监听端口: {all_summary}\n点击查看并复制全部端口"));
            if over_resp.clicked() {
                result = PortsCellAction::OpenOverflow(
                    menu_anchor_below_chip(over_resp.rect),
                    unique_ports.clone(),
                );
            }
        }
    });
    result
}

fn render_memory_cell(
    ui: &mut Ui,
    memory_bytes: u64,
    subtree: Option<(u64, usize)>,
    mem_cap: u64,
    p: &RadarPalette,
) {
    let rect = ui.max_rect();
    let (_, resp) = ui.allocate_exact_size(rect.size(), Sense::hover());

    if ui.is_rect_visible(rect) {
        let right_x = rect.right() - 2.0;
        let bar_w = (rect.width() - 8.0).clamp(48.0, 74.0);
        let ratio = (memory_bytes as f64 / mem_cap.max(1) as f64) as f32;
        let bar_color = memory_bar_color(memory_bytes, p);

        let val_font = FontId::new(12.8, FontFamily::Monospace);
        let val_color = p.memory_color(memory_bytes);
        let val_galley = ui
            .painter()
            .layout_no_wrap(format_bytes(memory_bytes), val_font, val_color);

        if let Some((subtree_bytes, _)) = subtree {
            let sub_font = FontId::new(10.8, FontFamily::Monospace);
            let sub_galley = ui.painter().layout_no_wrap(
                format!("树总计 {}", format_bytes(subtree_bytes)),
                sub_font,
                p.accent_sky,
            );
            let bar_h = 3.0_f32;
            let gap_bar = 3.0_f32;
            let gap_sub = 3.0_f32;
            let total_h = val_galley.size().y + gap_bar + bar_h + gap_sub + sub_galley.size().y;
            let top_y = rect.center().y - total_h * 0.5;

            let val_pos = Pos2::new(right_x - val_galley.size().x, top_y);
            let bar_y = top_y + val_galley.size().y + gap_bar;
            let bar_rect =
                Rect::from_min_size(Pos2::new(right_x - bar_w, bar_y), Vec2::new(bar_w, bar_h));
            let sub_y = bar_y + bar_h + gap_sub;
            let sub_pos = Pos2::new(right_x - sub_galley.size().x, sub_y);

            ui.painter().galley(val_pos, val_galley, val_color);
            paint_micro_bar(ui, bar_rect, ratio, bar_color, p.track_bg);
            ui.painter().galley(sub_pos, sub_galley, p.accent_sky);
        } else {
            let bar_h = 3.0_f32;
            let gap = 4.0_f32;
            let total_h = val_galley.size().y + gap + bar_h;
            let top_y = rect.center().y - total_h * 0.5;

            let val_pos = Pos2::new(right_x - val_galley.size().x, top_y);
            let bar_y = top_y + val_galley.size().y + gap;
            let bar_rect =
                Rect::from_min_size(Pos2::new(right_x - bar_w, bar_y), Vec2::new(bar_w, bar_h));

            ui.painter().galley(val_pos, val_galley, val_color);
            paint_micro_bar(ui, bar_rect, ratio, bar_color, p.track_bg);
        }
    }

    if let Some((subtree_bytes, desc_count)) = subtree {
        resp.on_hover_text(format!(
            "进程内存 (RSS): {}\n进程树总计 (+{} 个子进程): {}",
            format_bytes(memory_bytes),
            desc_count,
            format_bytes(subtree_bytes)
        ));
    }
}

fn render_cpu_cell(ui: &mut Ui, cpu_percent: f32, cpu_cap: f32, p: &RadarPalette) {
    let rect = ui.max_rect();
    ui.allocate_exact_size(rect.size(), Sense::hover());

    if !ui.is_rect_visible(rect) {
        return;
    }

    let right_x = rect.right() - 2.0;
    let bar_w = (rect.width() - 8.0).clamp(38.0, 56.0);
    let bar_h = 3.0_f32;
    let gap = 4.0_f32;
    let ratio = (cpu_percent / cpu_cap.max(1.0)).clamp(0.0, 1.0);
    let bar_color = cpu_bar_color(cpu_percent, p);

    let val_font = FontId::new(12.8, FontFamily::Monospace);
    let val_color = p.cpu_color(cpu_percent);
    let val_galley = ui
        .painter()
        .layout_no_wrap(format!("{cpu_percent:.1}%"), val_font, val_color);

    let total_h = val_galley.size().y + gap + bar_h;
    let top_y = rect.center().y - total_h * 0.5;

    let val_pos = Pos2::new(right_x - val_galley.size().x, top_y);
    let bar_y = top_y + val_galley.size().y + gap;
    let bar_rect = Rect::from_min_size(Pos2::new(right_x - bar_w, bar_y), Vec2::new(bar_w, bar_h));

    ui.painter().galley(val_pos, val_galley, val_color);
    paint_micro_bar(ui, bar_rect, ratio, bar_color, p.track_bg);
}

fn render_row_actions(
    ui: &mut Ui,
    emphasized: bool,
    menu_open: bool,
    p: &RadarPalette,
) -> Option<Pos2> {
    let mut clicked_anchor = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(4.0);
        let resp = more_actions_button(ui, emphasized, menu_open, p);
        if resp.clicked() {
            clicked_anchor = Some(menu_anchor_below_button(resp.rect));
        }
    });
    clicked_anchor
}

/// Shared confirmation router: ALL destructive process actions always open the confirmation modal
/// instead of immediately emitting `ActionRequest::KillProcess`.
pub fn dispatch_or_confirm_kill(
    proc: &ProcessInfo,
    mode: KillMode,
    scope: KillScope,
    descendant_count: usize,
    state: &mut RadarUiState,
    _actions: &mut Vec<ActionRequest>,
) {
    state.context_menu = None;
    state.pending_confirm = Some(PendingConfirm::Process(PendingKillConfirm::from_process(
        proc,
        mode,
        scope,
        descendant_count,
    )));
}

/// Confirm stopping/killing an entire grouped app (including detached multi-process siblings).
pub(crate) fn confirm_group_kill(
    group: &AppGroup<'_>,
    mode: KillMode,
    state: &mut RadarUiState,
) {
    let (root_id, extra_targets) = compute_group_roots(group);
    let mut ports: Vec<u16> = group.ports.iter().map(|b| b.port).collect();
    ports.sort_unstable();
    ports.dedup();
    let port_labels: Vec<String> = ports.into_iter().map(|p| format!(":{p}")).collect();
    let mut confirm = PendingKillConfirm::from_process(
        group.root,
        mode,
        KillScope::ProcessTree,
        group.members.len().saturating_sub(1),
    )
    .with_display_title(&group.display_title)
    .with_extra_targets(extra_targets)
    .with_affected_ports(port_labels);
    confirm.target = root_id;
    confirm.is_protected = group
        .members
        .iter()
        .any(|m| m.trust == TrustStatus::Protected || m.access_denied);
    confirm.is_high_risk = group
        .members
        .iter()
        .any(|m| crate::overlays::is_high_risk_kill(m));

    state.context_menu = None;
    state.pending_confirm = Some(PendingConfirm::Process(confirm));
}

fn sort_header_cell(
    ui: &mut Ui,
    label: &str,
    key: ProcessSortKey,
    right_aligned: bool,
    state: &mut RadarUiState,
    p: &RadarPalette,
) {
    let rect = ui.max_rect();
    let cy = rect.center().y;
    let active = state.process_sort == key;
    let font = FontId::new(11.2, FontFamily::Proportional);
    let measure = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.text_muted);
    let arrow_pad = if active { 14.0 } else { 6.0 };
    let right_edge = rect.right() - 2.0;

    let hit_rect = if right_aligned {
        let left = (right_edge - measure.size().x - arrow_pad).max(rect.left());
        Rect::from_min_max(Pos2::new(left, rect.top()), Pos2::new(right_edge, rect.bottom()))
    } else {
        let start_x = ui.cursor().left().max(rect.left());
        let right = (start_x + measure.size().x + arrow_pad).min(rect.right());
        Rect::from_min_max(Pos2::new(start_x, rect.top()), Pos2::new(right, rect.bottom()))
    };

    let resp = ui
        .interact(hit_rect, ui.id().with(("tree_col_hdr", label)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let color = if active || hovered {
            p.text_primary
        } else {
            p.text_muted
        };
        let g = ui.painter().layout_no_wrap(label.to_string(), font, color);
        let text_x = if right_aligned {
            right_edge - g.size().x
        } else {
            hit_rect.left()
        };
        let gw = g.size().x;
        ui.painter()
            .galley(Pos2::new(text_x, cy - g.size().y * 0.5), g, color);

        if active {
            let arrow_cx = if right_aligned {
                (text_x - 8.0).max(rect.left() + 4.0)
            } else {
                (text_x + gw + 8.0).min(rect.right() - 4.0)
            };
            paint_inline_sort_triangle(ui, Pos2::new(arrow_cx, cy), state.filter.sort_descending, p.accent_sky);
        }
    }

    if resp.clicked() {
        state.toggle_process_sort(key);
    }
}

/// Paint a crisp continuous 1px horizontal divider spanning across the full table row width.
pub(crate) fn paint_full_row_divider(
    ui: &Ui,
    left_x: f32,
    right_x: f32,
    y: f32,
    color: Color32,
) {
    if right_x <= left_x {
        return;
    }
    ui.painter().line_segment(
        [Pos2::new(left_x, y), Pos2::new(right_x, y)],
        Stroke::new(1.0_f32, color),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::DemoDataProvider;

    #[test]
    fn groups_collapse_child_chains_without_swallowing_terminal_or_tools() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let state = RadarUiState::new();
        let visible = compute_visible_processes(&snap, &state);
        let groups = group_visible_processes(&visible);

        // Fewer visual cards than raw processes thanks to grouping!
        assert!(
            groups.len() < visible.len(),
            "expected grouping to reduce count ({} vs {})",
            groups.len(),
            visible.len()
        );

        // pnpm -> vite -> esbuild must become ONE card led by vite (port 5173).
        let landing = groups
            .iter()
            .find(|g| g.display_title == "landing-site")
            .expect("landing-site group");
        assert_eq!(landing.members.len(), 3);
        assert_eq!(landing.root.pid, 13100);
        assert_eq!(landing.primary.pid, 13188);
        assert_eq!(landing.ports.iter().map(|p| p.port).collect::<Vec<_>>(), vec![5173]);

        // next + jest-worker must collapse to 1 group.
        let admin = groups
            .iter()
            .find(|g| g.display_title == "admin-web")
            .expect("admin-web group");
        assert_eq!(admin.members.len(), 2);

        // uvicorn reloader + worker -> 1 group.
        let billing = groups
            .iter()
            .find(|g| g.display_title == "billing-api")
            .expect("billing-api group");
        assert_eq!(billing.members.len(), 2);
        assert_eq!(billing.primary.pid, 14088);

        // cargo watch + radar-api -> 1 group.
        let radar = groups
            .iter()
            .find(|g| g.display_title == "radar-backend")
            .expect("radar-backend group");
        assert_eq!(radar.members.len(), 2);
        assert_eq!(radar.primary.pid, 15344);

        // postgres master + background writer -> 1 group.
        let pg = groups
            .iter()
            .find(|g| g.display_title == "PostgreSQL")
            .expect("PostgreSQL group");
        assert_eq!(pg.members.len(), 2);

        // WindowsTerminal.exe must remain separate from servers it launched.
        assert!(groups.iter().any(|g| g.display_title == "Windows Terminal"));
        // VS Code must NOT swallow Rust Analyzer or Gradle Daemon.
        assert!(groups.iter().any(|g| g.display_title == "VS Code"));
        assert!(groups.iter().any(|g| g.display_title == "Rust Analyzer"));
        assert!(groups.iter().any(|g| g.display_title == "Gradle Daemon"));
    }

    #[test]
    fn telemetry_ceilings_clamp_cleanly_for_hogs_and_small_lists() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let state = RadarUiState::new();
        let visible = compute_visible_processes(&snap, &state);

        let (mem_cap, cpu_cap) = compute_telemetry_ceilings(&visible);
        assert_eq!(mem_cap, 2048 * MB);
        assert!((cpu_cap - 25.0).abs() < f32::EPSILON);

        let (empty_mem, empty_cpu) = compute_telemetry_ceilings(&[]);
        assert_eq!(empty_mem, 256 * MB);
        assert!((empty_cpu - 25.0).abs() < f32::EPSILON);
    }

    #[test]
    fn bar_colors_escalate_from_calm_to_amber_to_rose() {
        let dark = RadarPalette::DARK;
        assert_eq!(memory_bar_color(64 * MB, &dark), dark.emerald);
        assert_eq!(memory_bar_color(300 * MB, &dark), dark.accent_sky);
        assert_eq!(memory_bar_color(600 * MB, &dark), dark.amber);
        assert_eq!(memory_bar_color(2000 * MB, &dark), dark.rose);

        assert_eq!(cpu_bar_color(1.0, &dark), dark.emerald);
        assert_eq!(cpu_bar_color(6.5, &dark), dark.accent_sky);
        assert_eq!(cpu_bar_color(20.0, &dark), dark.amber);
        assert_eq!(cpu_bar_color(55.0, &dark), dark.rose);
    }

    #[test]
    fn multi_port_flat_and_tree_tables_render_cleanly_in_dark_and_light() {
        let mut demo = DemoDataProvider::new();
        let mut snap = demo.collect_system_snapshot();
        if let Some(first) = snap.host_processes.first_mut() {
            first.ports.push(radar_core::PortBinding::tcp("127.0.0.1", 3001));
            first.ports.push(radar_core::PortBinding::tcp("127.0.0.1", 9229));
        }

        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.select_first_visible(&snap);

        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));
        for (mode, dark) in [
            (ViewMode::FlatList, true),
            (ViewMode::FlatList, false),
            (ViewMode::Cards, true),
            (ViewMode::Cards, false),
            (ViewMode::ProcessTree, true),
            (ViewMode::ProcessTree, false),
        ] {
            state.set_view_mode(mode);
            state.set_dark_mode(dark);
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let _ = state.show_frame(ctx, &snap);
            });
        }
    }

    #[test]
    fn clicking_memory_cell_still_selects_table_row() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));

        // Frame 1: settle layout
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );
        assert!(state.selected.is_none());

        let click_pos = ctx
            .data(|d| d.get_temp::<Pos2>(Id::new("radar_processes_test_first_row_mem_center")))
            .expect("first row memory cell center recorded");
        let press = egui::RawInput {
            screen_rect: Some(screen),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(press, |ctx| {
            let _ = state.show_frame(ctx, &snap);
        });
        let release = egui::RawInput {
            screen_rect: Some(screen),
            events: vec![
                egui::Event::PointerMoved(click_pos),
                egui::Event::PointerButton {
                    pos: click_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(release, |ctx| {
            let _ = state.show_frame(ctx, &snap);
        });

        assert!(
            state.selected.is_some(),
            "clicking on the Memory area of an app card must select it"
        );
    }

    #[test]
    fn card_grid_view_renders_cleanly_with_and_without_inspector() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.set_view_mode(ViewMode::Cards);

        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );

        assert!(state.select_first_visible(&snap));
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let _ = state.show_frame(ctx, &snap);
            },
        );
        assert!(!out.shapes.is_empty());
    }

    #[test]
    fn app_list_cols_never_overlap_across_widths() {
        for w in [240.0_f32, 282.0, 380.0, 460.0, 560.0, 680.0, 960.0] {
            let inner = Rect::from_min_size(Pos2::new(20.0, 0.0), Vec2::new(w, 54.0));
            let cols = AppListCols::compute(inner);
            let mut spans = vec![(cols.left, cols.left + cols.name_w)];
            if let Some(ox) = cols.origin_x {
                spans.push((ox, ox + cols.origin_w));
            }
            if let Some(px) = cols.port_x {
                spans.push((px, px + cols.port_w));
            }
            spans.push((cols.mem_x, cols.mem_x + cols.mem_w));
            if let Some(cx) = cols.cpu_x {
                spans.push((cx, cx + cols.cpu_w));
            }
            spans.push((cols.actions_x, cols.actions_x + cols.actions_w));

            for pair in spans.windows(2) {
                assert!(
                    pair[0].1 <= pair[1].0 + 0.01,
                    "overlap at width {w}: {:?} vs {:?}",
                    pair[0],
                    pair[1]
                );
            }
            assert!(spans[0].0 >= inner.left() - 0.01);
            assert!(spans.last().unwrap().1 <= inner.right() + 0.01);
        }
    }
}
