//! Centralized zero-animation desktop right-click & `⋯` action context menu.
//!
//! Uses an explicit [`ContextMenuState`] owned by [`RadarUiState`] so:
//! - right-clicking anywhere on a row/card/cell works cleanly even when nested `:PORT` pills
//!   or expand chips exist inside the row;
//! - pressing `Esc` closes the open menu first (`EscapeEffect::DismissedMenu`);
//! - clicking `⋯` opens the exact same menu anchored below the trigger button;
//! - all destructive actions (`Stop`, `Force Kill`, `Kill Tree`, container `Stop`/`Restart`/`Kill`)
//!   always route into [`PendingConfirm`] instead of executing immediately.

use egui::{
    Area, CornerRadius, FontFamily, FontId, Id, Margin, Order, Pos2, Rect, Sense, Stroke, Ui, Vec2,
};
use radar_core::{
    ActionRequest, ContainerActionKind, ContainerInfo, ContainerRuntime, ContainerState, KillMode,
    KillScope, ProcessIdentity, ProcessInfo, ProcessOrigin, Protocol, SystemSnapshot,
    TrustStatus,
};

use crate::overlays::{is_high_risk_kill, PendingConfirm, PendingContainerConfirm, PendingKillConfirm};
use crate::processes_view::{compute_group_roots, AppGroup};
use crate::theme::{blend, darken, lighten, truncate_ellipsis, RadarPalette};
use crate::{RadarUiState, UiTab, ViewMode};

/// Active right-click or `⋯` context menu state.
#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub anchor_pos: Pos2,
    pub opened_frame: u64,
    pub last_rect: Option<Rect>,
    pub target: ContextMenuTarget,
}

/// Owned payload describing the right-clicked target so menus stay safe across frames.
#[derive(Debug, Clone)]
pub enum ContextMenuTarget {
    AppGroup(GroupMenuData),
    Process(ProcessMenuData),
    Port(PortMenuData),
    Container(ContainerMenuData),
    PortOverflow(PortOverflowMenuData),
    Canvas,
}

#[derive(Debug, Clone)]
pub struct GroupMenuData {
    pub primary_identity: ProcessIdentity,
    pub root_identity: ProcessIdentity,
    pub extra_root_identities: Vec<ProcessIdentity>,
    pub display_title: String,
    pub exe_name: String,
    pub trust: TrustStatus,
    pub is_protected: bool,
    pub is_high_risk: bool,
    pub group_key: String,
    pub expandable: bool,
    pub is_expanded: bool,
    pub member_count: usize,
    pub cwd: Option<String>,
    pub exe_path: Option<String>,
    pub cmdline: Option<String>,
    pub ports: Vec<u16>,
    pub filter_term: String,
}

impl GroupMenuData {
    pub fn from_group(group: &AppGroup<'_>, state: &RadarUiState, expandable: bool) -> Self {
        let (root_identity, extra_root_identities) = compute_group_roots(group);
        let cwd = group
            .primary
            .cwd
            .clone()
            .or_else(|| group.members.iter().find_map(|m| m.cwd.clone()));
        let exe_path = group
            .primary
            .exe_path
            .clone()
            .or_else(|| group.members.iter().find_map(|m| m.exe_path.clone()));
        let mut ports: Vec<u16> = group.ports.iter().map(|b| b.port).collect();
        ports.sort_unstable();
        ports.dedup();
        let filter_term = group
            .primary
            .dev
            .project_name
            .clone()
            .unwrap_or_else(|| group.display_title.clone());
        let is_protected = group
            .members
            .iter()
            .any(|m| m.trust == TrustStatus::Protected || m.access_denied);
        let is_high_risk = group.members.iter().any(|m| is_high_risk_kill(m));

        Self {
            primary_identity: group.primary.identity(),
            root_identity,
            extra_root_identities,
            display_title: group.display_title.clone(),
            exe_name: group.root.name.clone(),
            trust: group.root.trust,
            is_protected,
            is_high_risk,
            group_key: group.group_key.clone(),
            expandable,
            is_expanded: expandable && state.expanded_groups.contains(&group.group_key),
            member_count: group.members.len(),
            cwd,
            exe_path,
            cmdline: group.primary.cmdline.clone(),
            ports,
            filter_term,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessMenuData {
    pub identity: ProcessIdentity,
    pub parent_identity: Option<ProcessIdentity>,
    pub display_title: String,
    pub exe_name: String,
    pub trust: TrustStatus,
    pub is_protected: bool,
    pub is_high_risk: bool,
    pub desc_count: usize,
    pub in_tree_view: bool,
    pub has_children: bool,
    pub is_collapsed: bool,
    pub cwd: Option<String>,
    pub exe_path: Option<String>,
    pub cmdline: Option<String>,
    pub ports: Vec<u16>,
}

impl ProcessMenuData {
    pub fn from_process(
        proc: &ProcessInfo,
        parent_identity: Option<ProcessIdentity>,
        desc_count: usize,
        in_tree_view: bool,
        has_children: bool,
        is_collapsed: bool,
    ) -> Self {
        let mut ports: Vec<u16> = proc.ports.iter().map(|b| b.port).collect();
        ports.sort_unstable();
        ports.dedup();
        Self {
            identity: proc.identity(),
            parent_identity,
            display_title: proc.display_title().to_string(),
            exe_name: proc.name.clone(),
            trust: proc.trust,
            is_protected: proc.trust == TrustStatus::Protected || proc.access_denied,
            is_high_risk: is_high_risk_kill(proc),
            desc_count,
            in_tree_view,
            has_children,
            is_collapsed,
            cwd: proc.cwd.clone(),
            exe_path: proc.exe_path.clone(),
            cmdline: proc.cmdline.clone(),
            ports,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PortMenuData {
    pub identity: ProcessIdentity,
    pub display_title: String,
    pub exe_name: String,
    pub trust: TrustStatus,
    pub is_protected: bool,
    pub is_high_risk: bool,
    pub desc_count: usize,
    pub port: u16,
    pub protocol: Protocol,
    pub bind_summary: String,
    pub cwd: Option<String>,
    pub all_ports: Vec<u16>,
}

impl PortMenuData {
    pub fn from_port_proc(
        proc: &ProcessInfo,
        port: u16,
        protocol: Protocol,
        bind_summary: String,
        desc_count: usize,
    ) -> Self {
        let mut all_ports: Vec<u16> = proc.ports.iter().map(|b| b.port).collect();
        all_ports.sort_unstable();
        all_ports.dedup();
        if all_ports.is_empty() {
            all_ports.push(port);
        }
        Self {
            identity: proc.identity(),
            display_title: proc.display_title().to_string(),
            exe_name: proc.name.clone(),
            trust: proc.trust,
            is_protected: proc.trust == TrustStatus::Protected || proc.access_denied,
            is_high_risk: is_high_risk_kill(proc),
            desc_count,
            port,
            protocol,
            bind_summary,
            cwd: proc.cwd.clone(),
            all_ports,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ContainerMenuData {
    pub distro: String,
    pub runtime: ContainerRuntime,
    pub container_id: String,
    pub short_id: String,
    pub name: String,
    pub image: String,
    pub state: ContainerState,
    pub ports: Vec<String>,
}

impl ContainerMenuData {
    pub fn from_container(c: &ContainerInfo) -> Self {
        let ports = c
            .ports
            .iter()
            .map(|pm| match pm.host_port {
                Some(hp) => format!(":{hp} → {}/{}", pm.container_port, pm.protocol),
                None => format!("{}/{}", pm.container_port, pm.protocol),
            })
            .collect();
        Self {
            distro: c.distro.clone(),
            runtime: c.runtime,
            container_id: c.id.clone(),
            short_id: c.short_id.clone(),
            name: c.name.clone(),
            image: c.image.clone(),
            state: c.state,
            ports,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PortOverflowMenuData {
    pub ports: Vec<u16>,
    pub app_title: String,
    pub exe_name: Option<String>,
}

/// Anchor position just below-left of a clicked `⋯` button (final menu rect is clamped to screen).
pub fn menu_anchor_below_button(btn_rect: Rect) -> Pos2 {
    Pos2::new((btn_rect.right() - 240.0).max(8.0), btn_rect.bottom() + 4.0)
}

/// Anchor position directly below a left-aligned chip (such as `+N` port overflow badges).
pub fn menu_anchor_below_chip(chip_rect: Rect) -> Pos2 {
    Pos2::new(chip_rect.left().max(8.0), chip_rect.bottom() + 4.0)
}

/// Open the centralized context menu for `target` at `anchor_pos`.
pub fn open_context_menu(
    state: &mut RadarUiState,
    ctx: &egui::Context,
    anchor_pos: Pos2,
    target: ContextMenuTarget,
) {
    state.context_menu = Some(ContextMenuState {
        anchor_pos,
        opened_frame: ctx.cumulative_frame_nr(),
        last_rect: None,
        target,
    });
}

/// Detect whether the user secondary-clicked inside `rect` (immune to nested child button hit-testing).
pub fn detect_row_secondary_click(
    ui: &Ui,
    rect: Rect,
    state: &RadarUiState,
) -> Option<Pos2> {
    detect_rect_secondary_click(ui.ctx(), ui.clip_rect(), rect, state)
}

/// Variant taking an explicit `egui::Context` and `clip_rect` for contexts such as `TableBuilder::body`.
pub fn detect_rect_secondary_click(
    ctx: &egui::Context,
    clip_rect: Rect,
    rect: Rect,
    state: &RadarUiState,
) -> Option<Pos2> {
    if state.pending_confirm.is_some() {
        return None;
    }
    let secondary = ctx.input(|i| i.pointer.secondary_clicked());
    if !secondary {
        return None;
    }
    let pos = ctx.pointer_interact_pos()?;
    if let Some(menu) = &state.context_menu {
        if menu.last_rect.is_some_and(|r| r.contains(pos)) {
            return None;
        }
    }
    let clipped = rect.intersect(clip_rect);
    if clipped.contains(pos) {
        Some(pos)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
enum MenuTone {
    Normal,
    Warning,
    Danger,
}

enum MenuOutcome {
    None,
    Inspect(ProcessIdentity),
    ToggleGroupExpand(String),
    ToggleTreeNode((ProcessOrigin, u32)),
    RevealInTree(ProcessIdentity),
    SelectParent(ProcessIdentity),
    OpenFolder(String, ProcessOrigin),
    CopyText(String),
    FilterQuery(String),
    SwitchPortsTab,
    Confirm(PendingConfirm),
    StartContainer {
        distro: String,
        runtime: ContainerRuntime,
        container_id: String,
    },
    RefreshNow,
    TogglePaused,
    ToggleShowSystem,
    ToggleTheme,
}

/// Render the centralized context menu overlay if one is open.
pub fn show_context_menu_overlay(
    ctx: &egui::Context,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    actions: &mut Vec<ActionRequest>,
    refresh_requested: &mut bool,
    theme_toggled: &mut bool,
    p: &RadarPalette,
) {
    let Some(menu) = state.context_menu.clone() else {
        let focused = ctx.input(|i| i.focused);
        state.last_window_focused = focused;
        return;
    };

    let (scrolled, focused, left_pressed, right_pressed) = ctx.input(|i| {
        (
            i.raw_scroll_delta != Vec2::ZERO || i.smooth_scroll_delta != Vec2::ZERO,
            i.focused,
            i.pointer.primary_pressed(),
            i.pointer.secondary_pressed(),
        )
    });
    let lost_focus = state.last_window_focused && !focused;
    state.last_window_focused = focused;

    let current_frame = ctx.cumulative_frame_nr();
    if scrolled || lost_focus {
        state.context_menu = None;
        return;
    }

    let can_dismiss_outside = current_frame > menu.opened_frame;
    let mut dismiss = false;
    let screen = ctx.content_rect();

    // Transparent click-catcher scrim below the menu panel inside Order::Foreground.
    Area::new(Id::new("radar_ctx_menu_scrim"))
        .fixed_pos(screen.min)
        .movable(false)
        .order(Order::Foreground)
        .interactable(true)
        .show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            if can_dismiss_outside
                && (resp.clicked() || resp.secondary_clicked() || left_pressed || right_pressed)
            {
                // Ignore if pointer press landed inside last rendered menu panel (panel widgets handle it).
                let inside_panel = ui
                    .ctx()
                    .pointer_interact_pos()
                    .is_some_and(|pos| menu.last_rect.is_some_and(|r| r.contains(pos)));
                if !inside_panel {
                    dismiss = true;
                }
            }
        });

    let menu_w = 244.0_f32;
    let est_h = estimate_menu_height(&menu.target);
    let safe_bounds = screen.shrink(8.0);
    let clamped_x = menu
        .anchor_pos
        .x
        .clamp(safe_bounds.left(), (safe_bounds.right() - menu_w).max(safe_bounds.left()));
    let clamped_y = menu
        .anchor_pos
        .y
        .clamp(safe_bounds.top(), (safe_bounds.bottom() - est_h).max(safe_bounds.top()));

    let mut outcome = MenuOutcome::None;
    let mut rendered_rect: Option<Rect> = None;

    Area::new(Id::new("radar_ctx_menu_panel"))
        .fixed_pos(Pos2::new(clamped_x, clamped_y))
        .movable(false)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            let frame_resp = egui::Frame::NONE
                .fill(p.bg_elevated)
                .stroke(Stroke::new(1.0_f32, p.border_strong))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(5))
                .shadow(ctx.style().visuals.popup_shadow)
                .show(ui, |ui| {
                    ui.set_width(menu_w - 10.0);
                    ui.spacing_mut().item_spacing.y = 1.0;

                    match &menu.target {
                        ContextMenuTarget::AppGroup(g) => {
                            render_app_group_menu(ui, g, current_frame, &mut outcome, p);
                        }
                        ContextMenuTarget::Process(proc_data) => {
                            render_process_menu(ui, proc_data, current_frame, &mut outcome, p);
                        }
                        ContextMenuTarget::Port(port_data) => {
                            render_port_menu(ui, port_data, current_frame, &mut outcome, p);
                        }
                        ContextMenuTarget::Container(c) => {
                            render_container_menu(ui, c, current_frame, &mut outcome, p);
                        }
                        ContextMenuTarget::PortOverflow(over) => {
                            render_port_overflow_menu(ui, over, &mut outcome, p);
                        }
                        ContextMenuTarget::Canvas => {
                            render_canvas_menu(ui, state, &mut outcome, p);
                        }
                    }
                });
            rendered_rect = Some(frame_resp.response.rect);
        });

    if let Some(ref mut live_menu) = state.context_menu {
        live_menu.last_rect = rendered_rect;
    }

    match outcome {
        MenuOutcome::None => {
            if dismiss {
                state.context_menu = None;
            }
        }
        MenuOutcome::Inspect(id) => {
            state.selected = Some(id);
            state.scroll_to_selected = true;
            state.context_menu = None;
        }
        MenuOutcome::ToggleGroupExpand(key) => {
            if !state.expanded_groups.remove(&key) {
                state.expanded_groups.insert(key);
            }
            state.context_menu = None;
        }
        MenuOutcome::ToggleTreeNode(key) => {
            if !state.collapsed_nodes.remove(&key) {
                state.collapsed_nodes.insert(key);
            }
            state.context_menu = None;
        }
        MenuOutcome::RevealInTree(id) => {
            state.active_tab = UiTab::Processes;
            state.view_mode = ViewMode::ProcessTree;
            // Expand all ancestors in `full_tree` so target is immediately visible.
            let all_procs = snapshot.all_processes();
            let cur_origin = id.origin.clone();
            let mut cur_pid = id.pid;
            let mut hops = 0usize;
            while hops < 64 {
                if let Some(&p_info) = all_procs
                    .iter()
                    .find(|p| p.origin == cur_origin && p.pid == cur_pid)
                {
                    if p_info.ppid == 0 || p_info.ppid == cur_pid {
                        break;
                    }
                    state
                        .collapsed_nodes
                        .remove(&(cur_origin.clone(), p_info.ppid));
                    cur_pid = p_info.ppid;
                    hops += 1;
                } else {
                    break;
                }
            }
            state.selected = Some(id);
            state.scroll_to_selected = true;
            state.context_menu = None;
        }
        MenuOutcome::SelectParent(parent_id) => {
            state.selected = Some(parent_id);
            state.scroll_to_selected = true;
            state.context_menu = None;
        }
        MenuOutcome::OpenFolder(path, origin) => {
            actions.push(ActionRequest::OpenFolder { path, origin });
            state.context_menu = None;
        }
        MenuOutcome::CopyText(text) => {
            actions.push(ActionRequest::CopyText { text });
            state.context_menu = None;
        }
        MenuOutcome::FilterQuery(q) => {
            state.filter.query = q;
            state.context_menu = None;
        }
        MenuOutcome::SwitchPortsTab => {
            state.active_tab = UiTab::Ports;
            state.context_menu = None;
        }
        MenuOutcome::Confirm(confirm) => {
            state.pending_confirm = Some(confirm);
            state.context_menu = None;
        }
        MenuOutcome::StartContainer {
            distro,
            runtime,
            container_id,
        } => {
            actions.push(ActionRequest::ContainerAction {
                distro,
                runtime,
                container_id,
                action: ContainerActionKind::Start,
            });
            state.context_menu = None;
        }
        MenuOutcome::RefreshNow => {
            *refresh_requested = true;
            state.context_menu = None;
        }
        MenuOutcome::TogglePaused => {
            state.paused = !state.paused;
            state.context_menu = None;
        }
        MenuOutcome::ToggleShowSystem => {
            state.filter.show_system = !state.filter.show_system;
            state.context_menu = None;
        }
        MenuOutcome::ToggleTheme => {
            state.set_dark_mode(!state.dark_mode);
            *theme_toggled = true;
            state.context_menu = None;
        }
    }
}

fn render_app_group_menu(
    ui: &mut Ui,
    g: &GroupMenuData,
    current_frame: u64,
    outcome: &mut MenuOutcome,
    p: &RadarPalette,
) {
    menu_header(ui, &truncate_ellipsis(&g.display_title, 26), p);

    if menu_item(ui, "查看详情", Some("Enter"), true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::Inspect(g.primary_identity.clone());
    }
    if g.expandable {
        let lbl = if g.is_expanded {
            "收起子进程".to_string()
        } else {
            format!("展开子进程 ({})", g.member_count)
        };
        if menu_item(ui, &lbl, None, true, MenuTone::Normal, p) {
            *outcome = MenuOutcome::ToggleGroupExpand(g.group_key.clone());
        }
    }
    if menu_item(
        ui,
        "打开工作目录",
        None,
        g.cwd.is_some(),
        MenuTone::Normal,
        p,
    ) {
        if let Some(path) = &g.cwd {
            *outcome = MenuOutcome::OpenFolder(path.clone(), g.primary_identity.origin.clone());
        }
    }

    menu_separator(ui, p);

    if menu_item(
        ui,
        &format!("复制 PID ({})", g.primary_identity.pid),
        None,
        true,
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::CopyText(g.primary_identity.pid.to_string());
    }
    if menu_item(
        ui,
        "复制命令行",
        Some("Ctrl+C"),
        g.cmdline.is_some(),
        MenuTone::Normal,
        p,
    ) {
        if let Some(cmd) = &g.cmdline {
            *outcome = MenuOutcome::CopyText(cmd.clone());
        }
    }
    let copy_path = g.cwd.as_deref().or(g.exe_path.as_deref());
    if menu_item(ui, "复制路径", None, copy_path.is_some(), MenuTone::Normal, p) {
        if let Some(path) = copy_path {
            *outcome = MenuOutcome::CopyText(path.to_string());
        }
    }
    let urls_label = if g.ports.len() > 1 {
        format!("复制全部监听地址 ({})", g.ports.len())
    } else {
        "复制监听地址".to_string()
    };
    if menu_item(ui, &urls_label, None, !g.ports.is_empty(), MenuTone::Normal, p) {
        let text = g
            .ports
            .iter()
            .map(|port| format!("http://localhost:{port}"))
            .collect::<Vec<_>>()
            .join("\n");
        *outcome = MenuOutcome::CopyText(text);
    }
    if menu_item(
        ui,
        &format!("筛选 \"{}\"", truncate_ellipsis(&g.filter_term, 14)),
        None,
        !g.filter_term.trim().is_empty(),
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::FilterQuery(g.filter_term.clone());
    }

    menu_separator(ui, p);

    let stop_label = if g.member_count > 1 {
        "优雅停止应用"
    } else {
        "优雅停止进程"
    };
    let port_labels: Vec<String> = g.ports.iter().map(|port| format!(":{port}")).collect();
    if menu_item(ui, stop_label, Some("Del"), true, MenuTone::Warning, p) {
        *outcome = MenuOutcome::Confirm(PendingConfirm::Process(PendingKillConfirm {
            target: g.root_identity.clone(),
            extra_targets: g.extra_root_identities.clone(),
            display_title: g.display_title.clone(),
            exe_name: g.exe_name.clone(),
            trust: g.trust,
            mode: KillMode::Graceful,
            scope: KillScope::ProcessTree,
            descendant_count: g.member_count.saturating_sub(1),
            is_protected: g.is_protected,
            is_high_risk: g.is_high_risk,
            affected_ports: port_labels.clone(),
            opened_frame: current_frame,
            focus_confirm: false,
        }));
    }

    let force_label = if g.member_count > 1 {
        format!("强制结束进程树 ({})", g.member_count)
    } else {
        "强制结束进程".to_string()
    };
    if menu_item(ui, &force_label, None, true, MenuTone::Danger, p) {
        *outcome = MenuOutcome::Confirm(PendingConfirm::Process(PendingKillConfirm {
            target: g.root_identity.clone(),
            extra_targets: g.extra_root_identities.clone(),
            display_title: g.display_title.clone(),
            exe_name: g.exe_name.clone(),
            trust: g.trust,
            mode: KillMode::Force,
            scope: KillScope::ProcessTree,
            descendant_count: g.member_count.saturating_sub(1),
            is_protected: g.is_protected,
            is_high_risk: g.is_high_risk,
            affected_ports: port_labels,
            opened_frame: current_frame,
            focus_confirm: false,
        }));
    }
}

fn render_process_menu(
    ui: &mut Ui,
    d: &ProcessMenuData,
    current_frame: u64,
    outcome: &mut MenuOutcome,
    p: &RadarPalette,
) {
    menu_header(
        ui,
        &format!("{} · PID {}", truncate_ellipsis(&d.display_title, 18), d.identity.pid),
        p,
    );

    if menu_item(ui, "查看进程详情", None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::Inspect(d.identity.clone());
    }
    if d.in_tree_view && d.has_children {
        let lbl = if d.is_collapsed {
            "展开子树"
        } else {
            "收起子树"
        };
        if menu_item(ui, lbl, Some("Enter"), true, MenuTone::Normal, p) {
            *outcome = MenuOutcome::ToggleTreeNode((d.identity.origin.clone(), d.identity.pid));
        }
    } else if !d.in_tree_view && menu_item(ui, "在进程树中定位", None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::RevealInTree(d.identity.clone());
    }
    if let Some(parent_id) = &d.parent_identity {
        if menu_item(
            ui,
            &format!("选中父进程 (PID {})", parent_id.pid),
            None,
            true,
            MenuTone::Normal,
            p,
        ) {
            *outcome = MenuOutcome::SelectParent(parent_id.clone());
        }
    }
    if menu_item(
        ui,
        "打开工作目录",
        None,
        d.cwd.is_some(),
        MenuTone::Normal,
        p,
    ) {
        if let Some(path) = &d.cwd {
            *outcome = MenuOutcome::OpenFolder(path.clone(), d.identity.origin.clone());
        }
    }

    menu_separator(ui, p);

    if menu_item(
        ui,
        &format!("复制 PID ({})", d.identity.pid),
        None,
        true,
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::CopyText(d.identity.pid.to_string());
    }
    if menu_item(
        ui,
        "复制命令行",
        Some("Ctrl+C"),
        d.cmdline.is_some(),
        MenuTone::Normal,
        p,
    ) {
        if let Some(cmd) = &d.cmdline {
            *outcome = MenuOutcome::CopyText(cmd.clone());
        }
    }
    if menu_item(
        ui,
        "复制可执行文件路径",
        None,
        d.exe_path.is_some(),
        MenuTone::Normal,
        p,
    ) {
        if let Some(path) = &d.exe_path {
            *outcome = MenuOutcome::CopyText(path.clone());
        }
    }
    if !d.ports.is_empty()
        && menu_item(
            ui,
            &format!("复制全部监听地址 ({})", d.ports.len()),
            None,
            true,
            MenuTone::Normal,
            p,
        )
    {
        let text = d
            .ports
            .iter()
            .map(|port| format!("http://localhost:{port}"))
            .collect::<Vec<_>>()
            .join("\n");
        *outcome = MenuOutcome::CopyText(text);
    }

    menu_separator(ui, p);

    let port_labels: Vec<String> = d.ports.iter().map(|port| format!(":{port}")).collect();
    if menu_item(ui, "优雅停止进程", Some("Del"), true, MenuTone::Warning, p) {
        *outcome = MenuOutcome::Confirm(PendingConfirm::Process(PendingKillConfirm {
            target: d.identity.clone(),
            extra_targets: Vec::new(),
            display_title: d.display_title.clone(),
            exe_name: d.exe_name.clone(),
            trust: d.trust,
            mode: KillMode::Graceful,
            scope: KillScope::Single,
            descendant_count: d.desc_count,
            is_protected: d.is_protected,
            is_high_risk: d.is_high_risk,
            affected_ports: port_labels.clone(),
            opened_frame: current_frame,
            focus_confirm: false,
        }));
    }
    if menu_item(ui, "强制结束进程", None, true, MenuTone::Danger, p) {
        *outcome = MenuOutcome::Confirm(PendingConfirm::Process(PendingKillConfirm {
            target: d.identity.clone(),
            extra_targets: Vec::new(),
            display_title: d.display_title.clone(),
            exe_name: d.exe_name.clone(),
            trust: d.trust,
            mode: KillMode::Force,
            scope: KillScope::Single,
            descendant_count: d.desc_count,
            is_protected: d.is_protected,
            is_high_risk: d.is_high_risk,
            affected_ports: port_labels.clone(),
            opened_frame: current_frame,
            focus_confirm: false,
        }));
    }
    if d.desc_count > 0
        && menu_item(
            ui,
            &format!("强制结束进程树 ({})", d.desc_count + 1),
            None,
            true,
            MenuTone::Danger,
            p,
        )
    {
        *outcome = MenuOutcome::Confirm(PendingConfirm::Process(PendingKillConfirm {
            target: d.identity.clone(),
            extra_targets: Vec::new(),
            display_title: d.display_title.clone(),
            exe_name: d.exe_name.clone(),
            trust: d.trust,
            mode: KillMode::Force,
            scope: KillScope::ProcessTree,
            descendant_count: d.desc_count,
            is_protected: d.is_protected,
            is_high_risk: d.is_high_risk,
            affected_ports: port_labels,
            opened_frame: current_frame,
            focus_confirm: false,
        }));
    }
}

fn render_port_menu(
    ui: &mut Ui,
    d: &PortMenuData,
    current_frame: u64,
    outcome: &mut MenuOutcome,
    p: &RadarPalette,
) {
    menu_header(
        ui,
        &format!(":{} · {}", d.port, truncate_ellipsis(&d.display_title, 20)),
        p,
    );

    if menu_item(ui, "查看所属进程", None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::Inspect(d.identity.clone());
    }
    if menu_item(
        ui,
        "打开应用目录",
        None,
        d.cwd.is_some(),
        MenuTone::Normal,
        p,
    ) {
        if let Some(path) = &d.cwd {
            *outcome = MenuOutcome::OpenFolder(path.clone(), d.identity.origin.clone());
        }
    }

    menu_separator(ui, p);

    if menu_item(ui, &format!("复制 :{}", d.port), None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::CopyText(format!(":{}", d.port));
    }
    if menu_item(
        ui,
        &format!("复制 localhost:{}", d.port),
        None,
        true,
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::CopyText(format!("localhost:{}", d.port));
    }
    if menu_item(
        ui,
        &format!("复制 http://localhost:{}", d.port),
        None,
        true,
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::CopyText(format!("http://localhost:{}", d.port));
    }
    if menu_item(ui, "复制完整绑定地址", None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::CopyText(d.bind_summary.clone());
    }
    if menu_item(
        ui,
        &format!("仅看端口 :{}", d.port),
        None,
        true,
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::FilterQuery(format!(":{}", d.port));
    }

    menu_separator(ui, p);

    let port_labels: Vec<String> = d.all_ports.iter().map(|port| format!(":{port}")).collect();
    let free_scope = if d.desc_count > 0 {
        KillScope::ProcessTree
    } else {
        KillScope::Single
    };
    if menu_item(
        ui,
        &format!("释放 :{} — 优雅停止", d.port),
        Some("Del"),
        true,
        MenuTone::Warning,
        p,
    ) {
        *outcome = MenuOutcome::Confirm(PendingConfirm::Process(PendingKillConfirm {
            target: d.identity.clone(),
            extra_targets: Vec::new(),
            display_title: d.display_title.clone(),
            exe_name: d.exe_name.clone(),
            trust: d.trust,
            mode: KillMode::Graceful,
            scope: free_scope,
            descendant_count: d.desc_count,
            is_protected: d.is_protected,
            is_high_risk: d.is_high_risk,
            affected_ports: port_labels.clone(),
            opened_frame: current_frame,
            focus_confirm: false,
        }));
    }
    if menu_item(ui, "强制结束进程", None, true, MenuTone::Danger, p) {
        *outcome = MenuOutcome::Confirm(PendingConfirm::Process(PendingKillConfirm {
            target: d.identity.clone(),
            extra_targets: Vec::new(),
            display_title: d.display_title.clone(),
            exe_name: d.exe_name.clone(),
            trust: d.trust,
            mode: KillMode::Force,
            scope: KillScope::Single,
            descendant_count: d.desc_count,
            is_protected: d.is_protected,
            is_high_risk: d.is_high_risk,
            affected_ports: port_labels.clone(),
            opened_frame: current_frame,
            focus_confirm: false,
        }));
    }
    if d.desc_count > 0
        && menu_item(
            ui,
            &format!("强制结束进程树 ({})", d.desc_count + 1),
            None,
            true,
            MenuTone::Danger,
            p,
        )
    {
        *outcome = MenuOutcome::Confirm(PendingConfirm::Process(PendingKillConfirm {
            target: d.identity.clone(),
            extra_targets: Vec::new(),
            display_title: d.display_title.clone(),
            exe_name: d.exe_name.clone(),
            trust: d.trust,
            mode: KillMode::Force,
            scope: KillScope::ProcessTree,
            descendant_count: d.desc_count,
            is_protected: d.is_protected,
            is_high_risk: d.is_high_risk,
            affected_ports: port_labels,
            opened_frame: current_frame,
            focus_confirm: false,
        }));
    }
}

fn render_container_menu(
    ui: &mut Ui,
    c: &ContainerMenuData,
    current_frame: u64,
    outcome: &mut MenuOutcome,
    p: &RadarPalette,
) {
    menu_header(ui, &truncate_ellipsis(&c.name, 26), p);

    if menu_item(ui, "复制容器名称", None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::CopyText(c.name.clone());
    }
    if menu_item(
        ui,
        &format!("复制容器 ID ({})", c.short_id),
        None,
        true,
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::CopyText(c.short_id.clone());
    }
    if menu_item(ui, "复制镜像名", None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::CopyText(c.image.clone());
    }
    if menu_item(
        ui,
        "复制端口映射",
        None,
        !c.ports.is_empty(),
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::CopyText(c.ports.join(", "));
    }
    let cli_bin = match c.runtime {
        ContainerRuntime::Docker => "docker",
        ContainerRuntime::Podman => "podman",
    };
    let is_active = c.state.is_running()
        || matches!(
            c.state,
            ContainerState::Paused | ContainerState::Restarting
        );
    let cli_hint = if is_active {
        format!("{cli_bin} logs -f {}", c.name)
    } else {
        format!("{cli_bin} start {}", c.name)
    };
    if menu_item(
        ui,
        &format!("复制 `{cli_bin}` 命令"),
        None,
        true,
        MenuTone::Normal,
        p,
    ) {
        *outcome = MenuOutcome::CopyText(cli_hint);
    }

    menu_separator(ui, p);

    if is_active {
        if menu_item(ui, "重启容器", None, true, MenuTone::Warning, p) {
            *outcome = MenuOutcome::Confirm(PendingConfirm::Container(PendingContainerConfirm {
                distro: c.distro.clone(),
                runtime: c.runtime,
                container_id: c.container_id.clone(),
                short_id: c.short_id.clone(),
                name: c.name.clone(),
                image: c.image.clone(),
                ports: c.ports.clone(),
                action: ContainerActionKind::Restart,
                opened_frame: current_frame,
                focus_confirm: false,
            }));
        }
        if menu_item(ui, "优雅停止容器", None, true, MenuTone::Danger, p) {
            *outcome = MenuOutcome::Confirm(PendingConfirm::Container(PendingContainerConfirm {
                distro: c.distro.clone(),
                runtime: c.runtime,
                container_id: c.container_id.clone(),
                short_id: c.short_id.clone(),
                name: c.name.clone(),
                image: c.image.clone(),
                ports: c.ports.clone(),
                action: ContainerActionKind::Stop,
                opened_frame: current_frame,
                focus_confirm: false,
            }));
        }
        if menu_item(ui, "强制终止容器", None, true, MenuTone::Danger, p) {
            *outcome = MenuOutcome::Confirm(PendingConfirm::Container(PendingContainerConfirm {
                distro: c.distro.clone(),
                runtime: c.runtime,
                container_id: c.container_id.clone(),
                short_id: c.short_id.clone(),
                name: c.name.clone(),
                image: c.image.clone(),
                ports: c.ports.clone(),
                action: ContainerActionKind::Kill,
                opened_frame: current_frame,
                focus_confirm: false,
            }));
        }
    } else if menu_item(ui, "启动容器", None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::StartContainer {
            distro: c.distro.clone(),
            runtime: c.runtime,
            container_id: c.container_id.clone(),
        };
    }
}

fn render_port_overflow_menu(
    ui: &mut Ui,
    over: &PortOverflowMenuData,
    outcome: &mut MenuOutcome,
    p: &RadarPalette,
) {
    let header_title = match &over.exe_name {
        Some(exe) if !exe.is_empty() && !exe.eq_ignore_ascii_case(&over.app_title) => {
            format!(
                "监听端口 · {} ({})",
                truncate_ellipsis(&over.app_title, 16),
                truncate_ellipsis(exe, 12)
            )
        }
        _ => format!("监听端口 · {}", truncate_ellipsis(&over.app_title, 22)),
    };
    menu_header(ui, &header_title, p);
    let shown = over.ports.iter().take(12);
    for port in shown {
        if menu_item(
            ui,
            &format!("localhost:{port}"),
            Some("复制"),
            true,
            MenuTone::Normal,
            p,
        ) {
            *outcome = MenuOutcome::CopyText(format!("localhost:{port}"));
        }
    }
    menu_separator(ui, p);
    if menu_item(ui, "打开「端口」视图", None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::SwitchPortsTab;
    }
}

fn render_canvas_menu(
    ui: &mut Ui,
    state: &RadarUiState,
    outcome: &mut MenuOutcome,
    p: &RadarPalette,
) {
    menu_header(ui, "Dev Process Radar", p);
    if menu_item(ui, "立即刷新", Some("F5"), true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::RefreshNow;
    }
    let pause_lbl = if state.paused {
        "恢复实时刷新"
    } else {
        "暂停实时刷新"
    };
    if menu_item(ui, pause_lbl, None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::TogglePaused;
    }
    let sys_lbl = if state.filter.show_system {
        "隐藏系统进程"
    } else {
        "显示系统进程"
    };
    if menu_item(ui, sys_lbl, None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::ToggleShowSystem;
    }
    menu_separator(ui, p);
    let theme_lbl = if state.dark_mode {
        "切换浅色主题"
    } else {
        "切换深色主题"
    };
    if menu_item(ui, theme_lbl, None, true, MenuTone::Normal, p) {
        *outcome = MenuOutcome::ToggleTheme;
    }
}

fn estimate_menu_height(target: &ContextMenuTarget) -> f32 {
    let rows = match target {
        ContextMenuTarget::AppGroup(g) => {
            11 + usize::from(g.expandable)
        }
        ContextMenuTarget::Process(d) => {
            10 + usize::from(d.parent_identity.is_some())
                + usize::from(!d.ports.is_empty())
                + usize::from(d.desc_count > 0)
        }
        ContextMenuTarget::Port(d) => 11 + usize::from(d.desc_count > 0),
        ContextMenuTarget::Container(c) => {
            let active = c.state.is_running()
                || matches!(
                    c.state,
                    ContainerState::Paused | ContainerState::Restarting
                );
            7 + if active { 3 } else { 1 }
        }
        ContextMenuTarget::PortOverflow(o) => o.ports.len().min(12) + 3,
        ContextMenuTarget::Canvas => 6,
    };
    (rows as f32 * 29.0 + 36.0).clamp(140.0, 420.0)
}

fn menu_header(ui: &mut Ui, label: &str, p: &RadarPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let g = ui.painter().layout_no_wrap(
            label.to_string(),
            FontId::new(11.0, FontFamily::Proportional),
            p.text_muted,
        );
        ui.painter().galley(
            Pos2::new(rect.left() + 8.0, rect.center().y - g.size().y * 0.5),
            g,
            p.text_muted,
        );
    }
}

fn menu_separator(ui: &mut Ui, p: &RadarPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 7.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().line_segment(
            [
                Pos2::new(rect.left() + 6.0, rect.center().y),
                Pos2::new(rect.right() - 6.0, rect.center().y),
            ],
            Stroke::new(1.0_f32, p.border_subtle),
        );
    }
}

fn menu_item(
    ui: &mut Ui,
    label: &str,
    hint: Option<&str>,
    enabled: bool,
    tone: MenuTone,
    p: &RadarPalette,
) -> bool {
    let w = ui.available_width();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), sense);

    if ui.is_rect_visible(rect) {
        let hovered = enabled && resp.hovered();
        if hovered {
            let hover_fill = match tone {
                MenuTone::Normal => p.bg_row_hover,
                MenuTone::Warning => {
                    blend(p.bg_elevated, p.amber, if p.dark_mode { 0.14 } else { 0.09 })
                }
                MenuTone::Danger => {
                    blend(p.bg_elevated, p.rose, if p.dark_mode { 0.16 } else { 0.10 })
                }
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(5), hover_fill);
        }

        let fg = if !enabled {
            p.text_muted
        } else {
            match tone {
                MenuTone::Normal => p.text_primary,
                MenuTone::Warning => {
                    if p.dark_mode {
                        lighten(p.amber, 0.15)
                    } else {
                        darken(p.amber, 0.18)
                    }
                }
                MenuTone::Danger => {
                    if p.dark_mode {
                        lighten(p.rose, 0.16)
                    } else {
                        darken(p.rose, 0.16)
                    }
                }
            }
        };

        let galley = ui.painter().layout_no_wrap(
            label.to_string(),
            FontId::new(12.6, FontFamily::Proportional),
            fg,
        );
        ui.painter().galley(
            Pos2::new(rect.left() + 9.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );

        if let Some(hint_text) = hint {
            let hint_family = if hint_text.is_ascii() {
                FontFamily::Monospace
            } else {
                FontFamily::Proportional
            };
            let hint_g = ui.painter().layout_no_wrap(
                hint_text.to_string(),
                FontId::new(11.0, hint_family),
                p.text_muted,
            );
            ui.painter().galley(
                Pos2::new(
                    rect.right() - hint_g.size().x - 8.0,
                    rect.center().y - hint_g.size().y * 0.5,
                ),
                hint_g,
                p.text_muted,
            );
        }
    }

    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}
