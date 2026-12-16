//! **Ports** view: focused, spacious listening TCP/UDP endpoint cards driven by the sidebar
//! protocol/origin filter, with clear Local vs LAN bind scope and one-click Stop actions.

use std::collections::HashMap;

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, Rect, Response,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};
#[cfg(test)]
use egui::Id;
use radar_core::{
    format_bytes, fuzzy_score, is_system_noise, ActionRequest, PortBinding, ProcessIdentity,
    ProcessInfo, ProcessOrigin, ProcessTree, Protocol, SystemSnapshot,
};

use crate::context_menu::{
    detect_row_secondary_click, menu_anchor_below_button, open_context_menu, ContextMenuTarget,
    PortMenuData,
};
use crate::theme::{
    blend, empty_state, human_purpose_and_title, more_actions_button, paint_selection_rail,
    static_scroll_source, truncate_ellipsis, RadarPalette,
};
use crate::{RadarUiState, ViewMode};

const PORT_STRIP_HEIGHT: f32 = 54.0;
const PORT_HEADER_HEIGHT: f32 = 30.0;
const PORT_GRID_CARD_HEIGHT: f32 = 142.0;

struct PortListCols {
    port_x: f32,
    port_w: f32,
    app_x: f32,
    app_w: f32,
    bind_x: Option<f32>,
    bind_w: f32,
    origin_x: Option<f32>,
    origin_w: f32,
    mem_x: Option<f32>,
    mem_w: f32,
    actions_x: f32,
    actions_w: f32,
}

impl PortListCols {
    fn compute(inner: Rect) -> Self {
        let gap = 12.0;
        let actions_w = 32.0;
        let actions_x = inner.right() - actions_w;

        let (mem_x, mem_w, right_of_origin) = if inner.width() >= 360.0 {
            let mw = 88.0;
            let mx = actions_x - gap - mw;
            (Some(mx), mw, mx)
        } else {
            (None, 0.0, actions_x)
        };

        let (origin_x, origin_w, right_of_bind) = if inner.width() >= 760.0 {
            let ow = 104.0;
            let ox = right_of_origin - gap - ow;
            (Some(ox), ow, ox)
        } else {
            (None, 0.0, right_of_origin)
        };

        let (bind_x, bind_w, right_of_app) = if inner.width() >= 480.0 {
            let bw = if inner.width() >= 580.0 { 164.0 } else { 120.0 };
            let bx = right_of_bind - gap - bw;
            (Some(bx), bw, bx)
        } else {
            (None, 0.0, right_of_bind)
        };

        let port_x = inner.left();
        let port_w = if inner.width() >= 340.0 { 84.0 } else { 68.0 };
        let app_x = port_x + port_w + gap;
        let app_w = (right_of_app - gap - app_x).max(40.0);

        Self {
            port_x,
            port_w,
            app_x,
            app_w,
            bind_x,
            bind_w,
            origin_x,
            origin_w,
            mem_x,
            mem_w,
            actions_x,
            actions_w,
        }
    }
}

/// Quick filter selection on the **Ports** tab (controlled from the left sidebar).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PortQuickFilter {
    #[default]
    All,
    Tcp,
    Udp,
    Windows,
    Wsl,
}

impl PortQuickFilter {
    pub(crate) fn matches(self, proc: &ProcessInfo, binding: &PortBinding) -> bool {
        match self {
            PortQuickFilter::All => true,
            PortQuickFilter::Tcp => binding.protocol == Protocol::Tcp,
            PortQuickFilter::Udp => binding.protocol == Protocol::Udp,
            PortQuickFilter::Windows => proc.origin.is_windows(),
            PortQuickFilter::Wsl => proc.origin.is_wsl(),
        }
    }
}

/// Counts displayed in the left sidebar when the Ports tab is active.
#[derive(Debug, Clone, Copy, Default)]
pub struct PortChipCounts {
    pub all: usize,
    pub tcp: usize,
    pub udp: usize,
    pub windows: usize,
    pub wsl: usize,
}

/// Sort column for the **Ports** tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PortSortKey {
    #[default]
    Port,
    Bind,
    Process,
    Origin,
    Pid,
    Memory,
}

impl PortSortKey {
    pub fn default_descending(self) -> bool {
        matches!(self, PortSortKey::Memory)
    }
}

/// Filter and sort all listening `(process, port)` bindings across Windows and WSL.
pub fn compute_visible_ports<'a>(
    snapshot: &'a SystemSnapshot,
    state: &RadarUiState,
) -> Vec<(&'a ProcessInfo, &'a PortBinding)> {
    compute_visible_ports_with_filter(snapshot, state, PortQuickFilter::All)
}

/// Filter and sort listening `(process, port)` bindings applying an active [`PortQuickFilter`].
pub fn compute_visible_ports_with_filter<'a>(
    snapshot: &'a SystemSnapshot,
    state: &RadarUiState,
    quick_filter: PortQuickFilter,
) -> Vec<(&'a ProcessInfo, &'a PortBinding)> {
    let all_procs = snapshot.all_processes();
    compute_visible_ports_from_refs(&all_procs, state, quick_filter)
}

/// Zero-clone port filtering/sorting directly over a borrowed `&ProcessInfo` slice.
pub(crate) fn compute_visible_ports_from_refs<'a>(
    all_procs: &[&'a ProcessInfo],
    state: &RadarUiState,
    quick_filter: PortQuickFilter,
) -> Vec<(&'a ProcessInfo, &'a PortBinding)> {
    let tokens: Vec<String> = state
        .filter
        .query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect();

    let mut rows: Vec<(&'a ProcessInfo, &'a PortBinding)> = Vec::new();
    for &proc in all_procs {
        if proc.ports.is_empty() {
            continue;
        }
        if !state.filter.show_system && is_system_noise(proc) {
            continue;
        }
        for binding in &proc.ports {
            if !quick_filter.matches(proc, binding) {
                continue;
            }
            if !tokens.is_empty() && !tokens.iter().all(|tok| matches_port_token(tok, proc, binding)) {
                continue;
            }
            rows.push((proc, binding));
        }
    }

    let desc = state.port_sort_descending;
    rows.sort_by(|(pa, ba), (pb, bb)| {
        let ord = match state.port_sort {
            PortSortKey::Port => ba
                .port
                .cmp(&bb.port)
                .then_with(|| ba.protocol.cmp(&bb.protocol)),
            PortSortKey::Bind => ba
                .protocol
                .cmp(&bb.protocol)
                .then_with(|| ba.local_addr.cmp(&bb.local_addr))
                .then_with(|| ba.port.cmp(&bb.port)),
            PortSortKey::Process => {
                let (ta, _) = human_purpose_and_title(pa);
                let (tb, _) = human_purpose_and_title(pb);
                ta.to_ascii_lowercase().cmp(&tb.to_ascii_lowercase())
            }
            PortSortKey::Origin => pa.origin.cmp(&pb.origin),
            PortSortKey::Pid => pa.pid.cmp(&pb.pid),
            PortSortKey::Memory => pa.memory_bytes.cmp(&pb.memory_bytes),
        };
        let ordered = if desc { ord.reverse() } else { ord };
        ordered
            .then_with(|| ba.port.cmp(&bb.port))
            .then_with(|| ba.protocol.cmp(&bb.protocol))
            .then_with(|| pa.pid.cmp(&pb.pid))
    });

    rows
}

/// Ordered deduplicated owning [`ProcessIdentity`] list for keyboard `↑`/`↓` navigation on Ports tab.
pub fn visible_port_identities(
    snapshot: &SystemSnapshot,
    state: &RadarUiState,
) -> Vec<ProcessIdentity> {
    let mut seen = Vec::new();
    for (proc, _) in compute_visible_ports_with_filter(snapshot, state, state.port_quick_filter) {
        let id = proc.identity();
        if !seen.iter().any(|existing: &ProcessIdentity| {
            existing.origin == id.origin && existing.pid == id.pid
        }) {
            seen.push(id);
        }
    }
    seen
}

pub(crate) fn compute_port_chip_counts(
    base_rows: &[(&ProcessInfo, &PortBinding)],
) -> PortChipCounts {
    let mut counts = PortChipCounts {
        all: base_rows.len(),
        ..Default::default()
    };
    for &(proc, binding) in base_rows {
        match binding.protocol {
            Protocol::Tcp => counts.tcp += 1,
            Protocol::Udp => counts.udp += 1,
        }
        if proc.origin.is_windows() {
            counts.windows += 1;
        } else {
            counts.wsl += 1;
        }
    }
    counts
}

fn matches_port_token(tok: &str, proc: &ProcessInfo, binding: &PortBinding) -> bool {
    if let Some(port_part) = tok.strip_prefix(':') {
        if !port_part.is_empty() {
            return binding.port.to_string().starts_with(port_part);
        }
    }
    if let Some(pid_part) = tok.strip_prefix("pid:") {
        if !pid_part.is_empty() {
            return proc.pid.to_string().starts_with(pid_part);
        }
    }
    if let Some(distro_part) = tok.strip_prefix("wsl:") {
        return match &proc.origin {
            ProcessOrigin::Wsl(d) => {
                distro_part.is_empty() || fuzzy_score(distro_part, d).is_some()
            }
            ProcessOrigin::Windows => false,
        };
    }

    if binding.port.to_string().starts_with(tok)
        || binding.protocol.to_string() == tok
        || binding.local_addr.to_ascii_lowercase().contains(tok)
        || proc.pid.to_string().starts_with(tok)
    {
        return true;
    }

    let (friendly_title, purpose) = human_purpose_and_title(proc);
    fuzzy_score(tok, &friendly_title).is_some()
        || fuzzy_score(tok, &purpose).is_some()
        || fuzzy_score(tok, proc.display_title()).is_some()
        || fuzzy_score(tok, &proc.dev.badge).is_some()
        || fuzzy_score(tok, &proc.name).is_some()
        || proc
            .dev
            .short_cwd
            .as_deref()
            .is_some_and(|c| fuzzy_score(tok, c).is_some())
        || proc
            .cwd
            .as_deref()
            .is_some_and(|c| fuzzy_score(tok, c).is_some())
        || fuzzy_score(tok, proc.origin.label()).is_some()
        || (proc.origin.is_wsl() && tok == "wsl")
}

/// Deduplicated visual card merging dual-stack IPv4+IPv6 sockets bound by the same process/port.
struct PortEndpointCard<'a> {
    proc: &'a ProcessInfo,
    protocol: Protocol,
    port: u16,
    local_addrs: Vec<&'a str>,
    is_wildcard: bool,
    is_loopback: bool,
}

impl<'a> PortEndpointCard<'a> {
    fn from_binding(proc: &'a ProcessInfo, binding: &'a PortBinding) -> Self {
        Self {
            proc,
            protocol: binding.protocol,
            port: binding.port,
            local_addrs: vec![binding.local_addr.as_str()],
            is_wildcard: binding.is_wildcard(),
            is_loopback: binding.is_loopback(),
        }
    }

    fn merge(&mut self, binding: &'a PortBinding) {
        if !self.local_addrs.contains(&binding.local_addr.as_str()) {
            self.local_addrs.push(binding.local_addr.as_str());
        }
        self.is_wildcard |= binding.is_wildcard();
        self.is_loopback &= binding.is_loopback();
    }

    fn display_bind_summary(&self) -> String {
        if self.local_addrs.len() <= 1 {
            format!("{}:{}", self.local_addrs[0], self.port)
        } else {
            format!("{} :{}", self.local_addrs.join(" / "), self.port)
        }
    }
}

fn coalesce_port_cards<'a>(
    rows: &[(&'a ProcessInfo, &'a PortBinding)],
) -> Vec<PortEndpointCard<'a>> {
    let mut cards: Vec<PortEndpointCard<'a>> = Vec::with_capacity(rows.len());
    let mut slot_by_key: HashMap<(&'a ProcessOrigin, u32, Protocol, u16), usize> =
        HashMap::with_capacity(rows.len());

    for &(proc, binding) in rows {
        let key = (&proc.origin, proc.pid, binding.protocol, binding.port);
        if let Some(&idx) = slot_by_key.get(&key) {
            cards[idx].merge(binding);
        } else {
            slot_by_key.insert(key, cards.len());
            cards.push(PortEndpointCard::from_binding(proc, binding));
        }
    }
    cards
}

/// Render the **Ports** view as spacious endpoint cards.
#[allow(dead_code)]
pub fn show_ports_tab(
    ui: &mut Ui,
    state: &mut RadarUiState,
    snapshot: &SystemSnapshot,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let quick_filter = state.port_quick_filter;
    let rows = compute_visible_ports_with_filter(snapshot, state, quick_filter);
    show_ports_tab_with_rows(ui, state, &rows, full_tree, actions, p);
}

/// Render the **Ports** view using pre-filtered/cached `(ProcessInfo, PortBinding)` pairs.
pub(crate) fn show_ports_tab_with_rows(
    ui: &mut Ui,
    state: &mut RadarUiState,
    rows: &[(&ProcessInfo, &PortBinding)],
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let quick_filter = state.port_quick_filter;
    if rows.is_empty() {
        let subtitle = if !state.filter.query.is_empty() {
            format!(
                "没有匹配 \"{}\" 的监听端口。按 Esc 清空搜索。",
                state.filter.query
            )
        } else if quick_filter != PortQuickFilter::All {
            if quick_filter == PortQuickFilter::Udp && !state.filter.show_system {
                "暂无开发类 UDP 端口。可在左侧栏开启「显示系统进程」或切换回「全部端口」。"
                    .into()
            } else {
                "当前筛选条件下没有监听端口，请在左侧栏选择「全部端口」。".into()
            }
        } else {
            "当前未检测到活跃的 TCP / UDP 监听端口。".into()
        };
        empty_state(ui, "暂无监听端口", &subtitle, p);
        return;
    }

    let cards = coalesce_port_cards(rows);
    let mut next_selected: Option<ProcessIdentity> = None;

    if state.view_mode == ViewMode::Cards {
        ScrollArea::vertical()
            .id_salt("radar_ports_grid_scroll")
            .animated(false)
            .scroll_source(static_scroll_source())
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(Margin::symmetric(22, 16))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 10.0;
                        render_ports_section_header(ui, cards.len(), state, p);

                        let avail_w = ui.available_width();
                        let gap = 12.0_f32;
                        let cols = if avail_w >= 900.0 {
                            3
                        } else if avail_w >= 520.0 {
                            2
                        } else {
                            1
                        };
                        let card_w = if cols == 1 {
                            avail_w.max(160.0)
                        } else {
                            ((avail_w - gap * (cols - 1) as f32) / cols as f32)
                                .floor()
                                .max(220.0)
                        };

                        let mut global_idx = 0usize;
                        for chunk in cards.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for card in chunk {
                                    render_port_grid_card(
                                        ui,
                                        global_idx,
                                        card,
                                        card_w,
                                        state,
                                        full_tree,
                                        actions,
                                        p,
                                        &mut next_selected,
                                    );
                                    global_idx += 1;
                                }
                            });
                        }
                    });
            });
    } else {
        ScrollArea::vertical()
            .id_salt("radar_ports_cards_scroll")
            .animated(false)
            .scroll_source(static_scroll_source())
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(Margin::symmetric(22, 16))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;

                        render_ports_section_header(ui, cards.len(), state, p);

                        egui::Frame::NONE
                            .fill(p.bg_elevated)
                            .stroke(Stroke::new(1.0_f32, p.border_subtle))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(1))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 0.0;

                                render_ports_table_header(ui, state, p);
                                let header_sep_w = ui.available_width().max(0.0);
                                let (header_sep_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(header_sep_w, 1.0),
                                    Sense::hover(),
                                );
                                if ui.is_rect_visible(header_sep_rect) {
                                    ui.painter().line_segment(
                                        [
                                            Pos2::new(
                                                header_sep_rect.left(),
                                                header_sep_rect.center().y,
                                            ),
                                            Pos2::new(
                                                header_sep_rect.right(),
                                                header_sep_rect.center().y,
                                            ),
                                        ],
                                        Stroke::new(1.0_f32, p.row_separator),
                                    );
                                }

                                let total = cards.len();
                                for (idx, card) in cards.iter().enumerate() {
                                    render_port_strip_row(
                                        ui,
                                        idx,
                                        idx + 1 == total,
                                        card,
                                        state,
                                        full_tree,
                                        actions,
                                        p,
                                        &mut next_selected,
                                    );
                                    if idx + 1 < total {
                                        let sep_w = ui.available_width().max(0.0);
                                        let (sep_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(sep_w, 1.0),
                                            Sense::hover(),
                                        );
                                        if ui.is_rect_visible(sep_rect) {
                                            ui.painter().line_segment(
                                                [
                                                    Pos2::new(
                                                        sep_rect.left() + 14.0,
                                                        sep_rect.center().y,
                                                    ),
                                                    Pos2::new(
                                                        sep_rect.right() - 14.0,
                                                        sep_rect.center().y,
                                                    ),
                                                ],
                                                Stroke::new(1.0_f32, p.row_separator),
                                            );
                                        }
                                    }
                                }
                            });
                    });
            });
    }

    if let Some(id) = next_selected {
        state.selected = Some(id);
    }
}

fn render_ports_section_header(
    ui: &mut Ui,
    count: usize,
    state: &mut RadarUiState,
    p: &RadarPalette,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            RichText::new("监听端口")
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

        if !state.is_sidebar_open() && state.port_quick_filter != PortQuickFilter::All {
            let (filter_label, accent) = match state.port_quick_filter {
                PortQuickFilter::All => unreachable!(),
                PortQuickFilter::Tcp => ("仅 TCP", p.accent_sky),
                PortQuickFilter::Udp => ("仅 UDP", p.accent_indigo),
                PortQuickFilter::Windows => ("仅 Windows", p.accent_sky),
                PortQuickFilter::Wsl => ("仅 WSL2", p.teal),
            };
            if render_active_filter_chip(ui, filter_label, accent, p).clicked() {
                state.port_quick_filter = PortQuickFilter::All;
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            #[cfg(test)]
            ui.data_mut(|d| {
                d.insert_temp(Id::new("radar_ports_test_action_right"), ui.max_rect().right());
            });
            ui.spacing_mut().item_spacing.x = 4.0;
            for (label, key) in [
                ("内存", PortSortKey::Memory),
                ("应用", PortSortKey::Process),
                ("端口", PortSortKey::Port),
            ] {
                let active = state.port_sort == key;
                let fg = if active { p.text_primary } else { p.text_muted };
                let g = ui
                    .painter()
                    .layout_no_wrap(label.into(), FontId::new(12.0, FontFamily::Proportional), fg);
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(g.size().x + 14.0, 22.0), Sense::click());
                if ui.is_rect_visible(rect) {
                    if active {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(5), p.surface_raised);
                    } else if resp.hovered() {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(5), p.bg_row_hover);
                    }
                    ui.painter().galley(rect.center() - g.size() * 0.5, g, fg);
                }
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    state.toggle_port_sort(key);
                }
            }
        });
    });
}

fn render_active_filter_chip(
    ui: &mut Ui,
    label: &str,
    accent: Color32,
    p: &RadarPalette,
) -> Response {
    let (bg, border, fg) = p.pill_colors(accent);
    let text = format!("{label}  ×");
    let font = FontId::new(11.5, FontFamily::Proportional);
    let g = ui.painter().layout_no_wrap(text.clone(), font.clone(), fg);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new((g.size().x + 14.0).ceil(), 22.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let fill = if hovered { blend(bg, accent, 0.18) } else { bg };
        let stroke = if hovered {
            Stroke::new(1.0_f32, border)
        } else {
            Stroke::NONE
        };
        ui.painter()
            .rect(rect, CornerRadius::same(5), fill, stroke, StrokeKind::Inside);
        ui.painter().galley(rect.center() - g.size() * 0.5, g, fg);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("点击重置为全部端口")
}

fn render_ports_table_header(ui: &mut Ui, state: &mut RadarUiState, p: &RadarPalette) {
    let avail_w = ui.available_width().max(0.0);
    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, PORT_HEADER_HEIGHT), Sense::hover());

    if ui.is_rect_visible(header_rect) {
        ui.painter().rect_filled(
            header_rect,
            CornerRadius {
                nw: 9,
                ne: 9,
                sw: 0,
                se: 0,
            },
            p.bg_row_stripe,
        );
    }

    let inner = Rect::from_min_max(
        Pos2::new(header_rect.left() + 14.0, header_rect.top()),
        Pos2::new(header_rect.right() - 14.0, header_rect.bottom()),
    );
    let cols = PortListCols::compute(inner);

    let col_rect = |x: f32, w: f32| {
        Rect::from_min_max(
            Pos2::new(x, inner.top()),
            Pos2::new(x + w, inner.bottom()),
        )
    };

    render_port_header_cell(
        ui,
        col_rect(cols.port_x, cols.port_w),
        "端口",
        PortSortKey::Port,
        Align::LEFT,
        state,
        p,
    );
    render_port_header_cell(
        ui,
        col_rect(cols.app_x, cols.app_w),
        "应用 / 进程",
        PortSortKey::Process,
        Align::LEFT,
        state,
        p,
    );
    if let Some(bind_x) = cols.bind_x {
        render_port_header_cell(
            ui,
            col_rect(bind_x, cols.bind_w),
            "监听地址",
            PortSortKey::Bind,
            Align::LEFT,
            state,
            p,
        );
    }
    if let Some(origin_x) = cols.origin_x {
        render_port_header_cell(
            ui,
            col_rect(origin_x, cols.origin_w),
            "来源",
            PortSortKey::Origin,
            Align::LEFT,
            state,
            p,
        );
    }
    if let Some(mem_x) = cols.mem_x {
        render_port_header_cell(
            ui,
            col_rect(mem_x, cols.mem_w),
            "内存",
            PortSortKey::Memory,
            Align::RIGHT,
            state,
            p,
        );
    }
}

fn render_port_header_cell(
    ui: &mut Ui,
    rect: Rect,
    label: &str,
    key: PortSortKey,
    align: Align,
    state: &mut RadarUiState,
    p: &RadarPalette,
) {
    let active = state.port_sort == key;
    let cy = rect.center().y;
    let label_font = FontId::new(11.5, FontFamily::Proportional);
    let measure = ui
        .painter()
        .layout_no_wrap(label.to_string(), label_font.clone(), p.text_muted);
    let arrow_pad = if active { 14.0 } else { 6.0 };

    let hit_rect = match align {
        Align::Max => {
            let left = (rect.right() - measure.size().x - arrow_pad).max(rect.left());
            Rect::from_min_max(Pos2::new(left, rect.top()), Pos2::new(rect.right(), rect.bottom()))
        }
        Align::Center => {
            let total = measure.size().x + if active { 12.0 } else { 0.0 };
            let cx = rect.center().x;
            Rect::from_min_max(
                Pos2::new((cx - total * 0.5 - 6.0).max(rect.left()), rect.top()),
                Pos2::new((cx + total * 0.5 + 6.0).min(rect.right()), rect.bottom()),
            )
        }
        Align::Min => {
            let right = (rect.left() + measure.size().x + arrow_pad).min(rect.right());
            Rect::from_min_max(Pos2::new(rect.left(), rect.top()), Pos2::new(right, rect.bottom()))
        }
    };

    let resp = ui
        .interact(hit_rect, ui.id().with(("port_col_hdr", label)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let base_color = if active || hovered {
            p.text_primary
        } else {
            p.text_muted
        };
        let g = ui
            .painter()
            .layout_no_wrap(label.to_string(), label_font, base_color);
        let gw = g.size().x;
        let text_x = match align {
            Align::Max => rect.right() - gw,
            Align::Center => rect.center().x - gw * 0.5,
            Align::Min => rect.left(),
        };
        ui.painter()
            .galley(Pos2::new(text_x, cy - g.size().y * 0.5), g, base_color);

        if active {
            let arrow_cx = match align {
                Align::Max => (text_x - 8.0).max(rect.left() + 4.0),
                Align::Center | Align::Min => (text_x + gw + 8.0).min(rect.right() - 4.0),
            };
            let pts = if state.port_sort_descending {
                vec![
                    Pos2::new(arrow_cx - 3.0, cy - 1.5),
                    Pos2::new(arrow_cx + 3.0, cy - 1.5),
                    Pos2::new(arrow_cx, cy + 2.3),
                ]
            } else {
                vec![
                    Pos2::new(arrow_cx - 3.0, cy + 1.8),
                    Pos2::new(arrow_cx + 3.0, cy + 1.8),
                    Pos2::new(arrow_cx, cy - 2.0),
                ]
            };
            ui.painter()
                .add(egui::Shape::convex_polygon(pts, p.accent_sky, Stroke::NONE));
        }
    }

    if resp.clicked() {
        state.toggle_port_sort(key);
    }
}

fn port_scope_text(card: &PortEndpointCard<'_>) -> (&'static str, bool) {
    match (card.protocol, card.is_wildcard, card.is_loopback) {
        (Protocol::Tcp, true, _) => ("TCP · 局域网可见", true),
        (Protocol::Tcp, false, true) => ("TCP · 仅本机", false),
        (Protocol::Tcp, false, false) => ("TCP · 指定网卡", false),
        (Protocol::Udp, true, _) => ("UDP · 局域网可见", true),
        (Protocol::Udp, false, true) => ("UDP · 仅本机", false),
        (Protocol::Udp, false, false) => ("UDP · 指定网卡", false),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_port_strip_row(
    ui: &mut Ui,
    idx: usize,
    is_last: bool,
    card: &PortEndpointCard<'_>,
    state: &mut RadarUiState,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
    next_selected: &mut Option<ProcessIdentity>,
) {
    let proc = card.proc;
    let port_label = format!(":{}", card.port);
    let is_selected = state
        .selected
        .as_ref()
        .is_some_and(|s| s.matches_process(proc));
    let desc_count = full_tree.descendant_count(&proc.origin, proc.pid);

    let avail_w = ui.available_width();
    let (strip_rect, strip_resp) =
        ui.allocate_exact_size(Vec2::new(avail_w, PORT_STRIP_HEIGHT), Sense::click());

    if state.scroll_to_selected && is_selected {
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
            sw: if is_last { 9 } else { 0 },
            se: if is_last { 9 } else { 0 },
        };
        if is_selected {
            ui.painter().rect_filled(strip_rect, cr, p.bg_row_selected);
            paint_selection_rail(ui, strip_rect, p);
        } else if is_hovered {
            ui.painter().rect_filled(strip_rect, cr, p.bg_row_hover);
        }
    }

    if let Some(pos) = detect_row_secondary_click(ui, strip_rect, state) {
        let menu_data = PortMenuData::from_port_proc(
            proc,
            card.port,
            card.protocol,
            card.display_bind_summary(),
            desc_count,
        );
        *next_selected = Some(proc.identity());
        open_context_menu(state, ui.ctx(), pos, ContextMenuTarget::Port(menu_data));
    }

    let menu_open_here = state.context_menu.as_ref().is_some_and(|m| {
        matches!(
            &m.target,
            ContextMenuTarget::Port(d)
                if d.identity.origin == proc.origin && d.identity.pid == proc.pid && d.port == card.port
        )
    });

    let inner = Rect::from_min_max(
        Pos2::new(strip_rect.left() + 14.0, strip_rect.top()),
        Pos2::new(strip_rect.right() - 14.0, strip_rect.bottom()),
    );
    let cols = PortListCols::compute(inner);
    let mut action_clicked = false;

    let line1_h = 20.0_f32;
    let line_gap = 2.0_f32;
    let line2_h = 17.0_f32;
    let stack_top = inner.center().y - (line1_h + line_gap + line2_h) * 0.5;
    let line1_top = stack_top;
    let line1_bot = stack_top + line1_h;
    let line2_top = line1_bot + line_gap;
    let line2_bot = line2_top + line2_h;

    // 1. Port column (clean borderless monospace :port)
    let port_rect = Rect::from_min_max(
        Pos2::new(cols.port_x, inner.top()),
        Pos2::new(cols.port_x + cols.port_w, inner.bottom()),
    );
    let mut port_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(port_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    port_ui.shrink_clip_rect(port_rect);
    let port_resp = inline_port_cell(&mut port_ui, &port_label, 14.2, card.port, p);
    #[cfg(test)]
    if idx == 0 {
        port_ui.data_mut(|d| {
            d.insert_temp(Id::new("radar_ports_test_tile_rect"), port_resp.rect);
        });
    }
    if port_resp.clicked() {
        actions.push(ActionRequest::CopyText {
            text: format!("localhost:{}", card.port),
        });
        action_clicked = true;
    }

    // 2. App / Process column (two aligned lines)
    let (friendly_title, purpose) = human_purpose_and_title(proc);
    let app_line1_rect = Rect::from_min_max(
        Pos2::new(cols.app_x, line1_top),
        Pos2::new(cols.app_x + cols.app_w, line1_bot),
    );
    let mut app_l1_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(app_line1_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    app_l1_ui.shrink_clip_rect(app_line1_rect);
    app_l1_ui.spacing_mut().item_spacing.x = 6.0;

    let title_color = if is_system_noise(proc) && !is_selected {
        p.text_secondary
    } else {
        p.text_primary
    };
    if cols.origin_x.is_none() {
        let (origin_text, origin_color) = match &proc.origin {
            ProcessOrigin::Windows => ("Windows".to_string(), p.text_muted),
            ProcessOrigin::Wsl(distro) => {
                (format!("WSL · {}", truncate_ellipsis(distro, 16)), p.teal)
            }
        };
        let dot_g = app_l1_ui.painter().layout_no_wrap(
            "·".into(),
            FontId::new(11.8, FontFamily::Proportional),
            p.text_muted,
        );
        let orig_g = app_l1_ui.painter().layout_no_wrap(
            origin_text.clone(),
            FontId::new(11.8, FontFamily::Proportional),
            origin_color,
        );
        let suffix_w = dot_g.size().x + orig_g.size().x + 12.0;
        let title_max_w = (app_line1_rect.width() - suffix_w).max(60.0);
        let title_g = app_l1_ui.painter().layout_no_wrap(
            friendly_title.clone(),
            FontId::new(14.5, FontFamily::Proportional),
            title_color,
        );
        if title_g.size().x > title_max_w {
            app_l1_ui.allocate_ui_with_layout(
                Vec2::new(title_max_w, line1_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&friendly_title)
                                .size(14.5)
                                .strong()
                                .color(title_color),
                        )
                        .truncate()
                        .selectable(false),
                    );
                },
            );
        } else {
            app_l1_ui.add(
                egui::Label::new(
                    RichText::new(&friendly_title)
                        .size(14.5)
                        .strong()
                        .color(title_color),
                )
                .selectable(false),
            );
        }
        app_l1_ui.label(RichText::new("·").size(11.8).color(p.text_muted));
        app_l1_ui.label(RichText::new(origin_text).size(11.8).color(origin_color));
    } else {
        app_l1_ui.add(
            egui::Label::new(
                RichText::new(&friendly_title)
                    .size(14.5)
                    .strong()
                    .color(title_color),
            )
            .truncate()
            .selectable(false),
        );
    }

    let app_line2_rect = Rect::from_min_max(
        Pos2::new(cols.app_x, line2_top),
        Pos2::new(cols.app_x + cols.app_w, line2_bot),
    );
    let mut app_l2_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(app_line2_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    app_l2_ui.shrink_clip_rect(app_line2_rect);
    app_l2_ui.spacing_mut().item_spacing.x = 6.0;

    if let Some(short) = proc.dev.short_cwd.as_deref() {
        let short_disp = truncate_ellipsis(short, 28);
        let purpose_g = app_l2_ui.painter().layout_no_wrap(
            purpose.clone(),
            FontId::new(12.2, FontFamily::Proportional),
            p.text_secondary,
        );
        let cwd_g = app_l2_ui.painter().layout_no_wrap(
            short_disp.clone(),
            FontId::new(11.8, FontFamily::Monospace),
            p.text_muted,
        );
        let needed_with_cwd = purpose_g.size().x + cwd_g.size().x + 20.0;
        if needed_with_cwd <= app_line2_rect.width() {
            app_l2_ui.add(
                egui::Label::new(
                    RichText::new(&purpose)
                        .size(12.2)
                        .color(p.text_secondary),
                )
                .selectable(false),
            );
            app_l2_ui.label(RichText::new("·").size(11.8).color(p.text_muted));
            app_l2_ui.add(
                egui::Label::new(
                    RichText::new(short_disp)
                        .monospace()
                        .size(11.8)
                        .color(p.text_muted),
                )
                .truncate()
                .selectable(false),
            );
        } else if app_line2_rect.width() >= 210.0 {
            let purpose_budget = (app_line2_rect.width() * 0.54).max(80.0);
            app_l2_ui.allocate_ui_with_layout(
                Vec2::new(purpose_budget.min(purpose_g.size().x + 2.0), line2_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&purpose)
                                .size(12.2)
                                .color(p.text_secondary),
                        )
                        .truncate()
                        .selectable(false),
                    );
                },
            );
            app_l2_ui.label(RichText::new("·").size(11.8).color(p.text_muted));
            app_l2_ui.add(
                egui::Label::new(
                    RichText::new(short_disp)
                        .monospace()
                        .size(11.8)
                        .color(p.text_muted),
                )
                .truncate()
                .selectable(false),
            );
        } else {
            app_l2_ui.add(
                egui::Label::new(
                    RichText::new(&purpose)
                        .size(12.2)
                        .color(p.text_secondary),
                )
                .truncate()
                .selectable(false),
            );
        }
    } else {
        app_l2_ui.add(
            egui::Label::new(
                RichText::new(&purpose)
                    .size(12.2)
                    .color(p.text_secondary),
            )
            .truncate()
            .selectable(false),
        );
    }

    // 3. Bind address column (two aligned lines matching App column baselines)
    if let Some(bind_x) = cols.bind_x {
        let bind_summary = card.display_bind_summary();
        let bind_color = if card.is_wildcard {
            p.amber
        } else {
            p.text_secondary
        };
        let bind_line1_rect = Rect::from_min_max(
            Pos2::new(bind_x, line1_top),
            Pos2::new(bind_x + cols.bind_w, line1_bot),
        );
        let mut bind_l1_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bind_line1_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        bind_l1_ui.shrink_clip_rect(bind_line1_rect);
        bind_l1_ui
            .add(
                egui::Label::new(
                    RichText::new(&bind_summary)
                        .monospace()
                        .size(12.2)
                        .color(bind_color),
                )
                .truncate()
                .selectable(false),
            )
            .on_hover_text(&bind_summary);

        let (scope_text, scope_warn) = port_scope_text(card);
        let scope_color = if scope_warn { p.amber } else { p.text_muted };
        let bind_line2_rect = Rect::from_min_max(
            Pos2::new(bind_x, line2_top),
            Pos2::new(bind_x + cols.bind_w, line2_bot),
        );
        let mut bind_l2_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bind_line2_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        bind_l2_ui.shrink_clip_rect(bind_line2_rect);
        bind_l2_ui.add(
            egui::Label::new(RichText::new(scope_text).size(11.5).color(scope_color))
                .truncate()
                .selectable(false),
        );
    }

    // 4. Origin column (centered, shown when inner.width() >= 760.0)
    if let Some(origin_x) = cols.origin_x {
        let origin_rect = Rect::from_min_max(
            Pos2::new(origin_x, inner.top()),
            Pos2::new(origin_x + cols.origin_w, inner.bottom()),
        );
        let (origin_label, origin_color) = match &proc.origin {
            ProcessOrigin::Windows => ("Windows".to_string(), p.text_muted),
            ProcessOrigin::Wsl(distro) => (format!("WSL · {distro}"), p.teal),
        };
        let mut origin_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(origin_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        origin_ui.shrink_clip_rect(origin_rect);
        let g = origin_ui.painter().layout_no_wrap(
            origin_label.clone(),
            FontId::new(11.8, FontFamily::Proportional),
            origin_color,
        );
        if g.size().x <= origin_rect.width() {
            let pad = (origin_rect.width() - g.size().x) * 0.5;
            if pad > 0.0 {
                origin_ui.add_space(pad);
            }
            origin_ui.add(
                egui::Label::new(RichText::new(&origin_label).size(11.8).color(origin_color))
                    .selectable(false),
            );
        } else {
            origin_ui
                .add(
                    egui::Label::new(RichText::new(&origin_label).size(11.8).color(origin_color))
                        .truncate()
                        .selectable(false),
                )
                .on_hover_text(&origin_label);
        }
    }

    // 5. Memory column (right-aligned monospace RAM)
    if let Some(mem_x) = cols.mem_x {
        let mem_rect = Rect::from_min_max(
            Pos2::new(mem_x, inner.top()),
            Pos2::new(mem_x + cols.mem_w, inner.bottom()),
        );
        let mut mem_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(mem_rect)
                .layout(Layout::right_to_left(Align::Center)),
        );
        mem_ui.shrink_clip_rect(mem_rect);
        mem_ui.label(
            RichText::new(format_bytes(proc.memory_bytes))
                .monospace()
                .size(13.0)
                .color(p.memory_color(proc.memory_bytes)),
        );
    }

    // 6. Actions column (centered `⋯`)
    let actions_rect = Rect::from_min_max(
        Pos2::new(cols.actions_x, inner.top()),
        Pos2::new(cols.actions_x + cols.actions_w, inner.bottom()),
    );
    let mut actions_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(actions_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    actions_ui.shrink_clip_rect(actions_rect);
    actions_ui.add_space(((cols.actions_w - 26.0) * 0.5).max(0.0));
    let more_resp = more_actions_button(&mut actions_ui, is_hovered || is_selected, menu_open_here, p);
    #[cfg(test)]
    if idx == 0 {
        actions_ui.data_mut(|d| {
            d.insert_temp(
                Id::new("radar_ports_test_more_btn_right"),
                more_resp.rect.right(),
            );
        });
    }
    #[cfg(not(test))]
    let _ = idx;
    if more_resp.clicked() {
        let menu_data = PortMenuData::from_port_proc(
            proc,
            card.port,
            card.protocol,
            card.display_bind_summary(),
            desc_count,
        );
        *next_selected = Some(proc.identity());
        open_context_menu(
            state,
            ui.ctx(),
            menu_anchor_below_button(more_resp.rect),
            ContextMenuTarget::Port(menu_data),
        );
        action_clicked = true;
    }

    if strip_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        && !action_clicked
    {
        *next_selected = Some(proc.identity());
    }
}

#[allow(clippy::too_many_arguments)]
fn render_port_grid_card(
    ui: &mut Ui,
    idx: usize,
    card: &PortEndpointCard<'_>,
    card_w: f32,
    state: &mut RadarUiState,
    full_tree: &ProcessTree,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
    next_selected: &mut Option<ProcessIdentity>,
) {
    let proc = card.proc;
    let port_label = format!(":{}", card.port);
    let is_selected = state
        .selected
        .as_ref()
        .is_some_and(|s| s.matches_process(proc));
    let desc_count = full_tree.descendant_count(&proc.origin, proc.pid);

    let (card_rect, card_resp) =
        ui.allocate_exact_size(Vec2::new(card_w, PORT_GRID_CARD_HEIGHT), Sense::click());

    if state.scroll_to_selected && is_selected {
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
        let fill = if is_selected {
            p.bg_row_selected
        } else if is_hovered {
            p.bg_row_hover
        } else {
            p.bg_elevated
        };
        let border = if is_selected {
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
        if is_selected {
            paint_selection_rail(ui, card_rect, p);
        }
    }

    if let Some(pos) = detect_row_secondary_click(ui, card_rect, state) {
        let menu_data = PortMenuData::from_port_proc(
            proc,
            card.port,
            card.protocol,
            card.display_bind_summary(),
            desc_count,
        );
        *next_selected = Some(proc.identity());
        open_context_menu(state, ui.ctx(), pos, ContextMenuTarget::Port(menu_data));
    }

    let menu_open_here = state.context_menu.as_ref().is_some_and(|m| {
        matches!(
            &m.target,
            ContextMenuTarget::Port(d)
                if d.identity.origin == proc.origin && d.identity.pid == proc.pid && d.port == card.port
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
    card_ui.spacing_mut().item_spacing.y = 0.0;

    let mut action_clicked = false;

    // Row 1: :PORT + quiet protocol/scope on left, [⋯] on right
    card_ui.allocate_ui_with_layout(
        Vec2::new(inner.width(), 32.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let more_resp = more_actions_button(ui, is_hovered || is_selected, menu_open_here, p);
            #[cfg(test)]
            if idx == 0 {
                ui.data_mut(|d| {
                    d.insert_temp(
                        Id::new("radar_ports_test_more_btn_right"),
                        more_resp.rect.right(),
                    );
                });
            }
            if more_resp.clicked() {
                let menu_data = PortMenuData::from_port_proc(
                    proc,
                    card.port,
                    card.protocol,
                    card.display_bind_summary(),
                    desc_count,
                );
                *next_selected = Some(proc.identity());
                open_context_menu(
                    state,
                    ui.ctx(),
                    menu_anchor_below_button(more_resp.rect),
                    ContextMenuTarget::Port(menu_data),
                );
                action_clicked = true;
            }

            let left_w = ui.available_width().max(110.0);
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let port_resp = inline_port_cell(ui, &port_label, 15.0, card.port, p);
                    #[cfg(test)]
                    if idx == 0 {
                        ui.data_mut(|d| {
                            d.insert_temp(Id::new("radar_ports_test_tile_rect"), port_resp.rect);
                        });
                    }
                    if port_resp.clicked() {
                        actions.push(ActionRequest::CopyText {
                            text: format!("localhost:{}", card.port),
                        });
                        action_clicked = true;
                    }
                    let (scope_text, scope_warn) = port_scope_text(card);
                    ui.add(
                        egui::Label::new(
                            RichText::new(scope_text)
                                .size(12.0)
                                .color(if scope_warn { p.amber } else { p.text_muted }),
                        )
                        .truncate()
                        .selectable(false),
                    );
                },
            );
            #[cfg(not(test))]
            let _ = idx;
        },
    );

    card_ui.add_space(8.0);

    // Row 2: Friendly app title + purpose
    let (friendly_title, purpose) = human_purpose_and_title(proc);
    card_ui.add(
        egui::Label::new(
            RichText::new(friendly_title)
                .size(14.5)
                .strong()
                .color(if is_system_noise(proc) && !is_selected {
                    p.text_secondary
                } else {
                    p.text_primary
                }),
        )
        .truncate()
        .selectable(false),
    );
    card_ui.add_space(2.0);
    card_ui.add(
        egui::Label::new(
            RichText::new(purpose)
                .size(12.2)
                .color(p.text_secondary),
        )
        .truncate()
        .selectable(false),
    );

    card_ui.add_space(8.0);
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

    // Row 3: Bind summary / quiet WSL text on left + Memory on right
    card_ui.allocate_ui_with_layout(
        Vec2::new(inner.width(), 22.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                RichText::new(format_bytes(proc.memory_bytes))
                    .monospace()
                    .size(12.2)
                    .color(p.memory_color(proc.memory_bytes)),
            );

            let left_w = ui.available_width().max(60.0);
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 22.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let bind_summary = card.display_bind_summary();
                    let bind_disp = truncate_ellipsis(&bind_summary, 22);
                    let bind_color = if card.is_wildcard {
                        p.amber
                    } else {
                        p.text_muted
                    };
                    let bind_g = ui.painter().layout_no_wrap(
                        bind_disp.clone(),
                        FontId::new(11.8, FontFamily::Monospace),
                        bind_color,
                    );
                    let wsl_reserve = if proc.origin.is_wsl() { 40.0 } else { 0.0 };
                    let bind_max_w = (ui.available_width() - wsl_reserve).max(48.0);
                    let bind_alloc_w = (bind_g.size().x + 2.0).min(bind_max_w);
                    ui.allocate_ui_with_layout(
                        Vec2::new(bind_alloc_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(bind_disp)
                                        .monospace()
                                        .size(11.8)
                                        .color(bind_color),
                                )
                                .truncate()
                                .selectable(false),
                            )
                            .on_hover_text(&bind_summary);
                        },
                    );
                    if let ProcessOrigin::Wsl(distro) = &proc.origin {
                        ui.label(RichText::new("·").size(11.8).color(p.text_muted));
                        ui.label(RichText::new("WSL").size(11.8).color(p.teal))
                            .on_hover_text(format!("WSL2 · {distro}"));
                    }
                },
            );
        },
    );

    if card_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        && !action_clicked
    {
        *next_selected = Some(proc.identity());
    }
}

fn inline_port_cell(
    ui: &mut Ui,
    port_label: &str,
    font_size: f32,
    port: u16,
    p: &RadarPalette,
) -> Response {
    let color = p.emerald;
    let font = FontId::new(font_size, FontFamily::Monospace);
    let galley = ui
        .painter()
        .layout_no_wrap(port_label.to_string(), font.clone(), color);
    let desired = Vec2::new(galley.size().x.ceil(), (font_size + 10.0).ceil());
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        if hovered {
            let hover_fill = blend(
                p.bg_elevated,
                color,
                if p.dark_mode { 0.16 } else { 0.11 },
            );
            ui.painter().rect_filled(
                rect.expand2(Vec2::new(5.0, 0.0)),
                CornerRadius::same(5),
                hover_fill,
            );
        }
        let fg = if hovered {
            blend(
                color,
                if p.dark_mode {
                    Color32::WHITE
                } else {
                    Color32::BLACK
                },
                0.16,
            )
        } else {
            color
        };
        let draw_g = if hovered {
            ui.painter()
                .layout_no_wrap(port_label.to_string(), font, fg)
        } else {
            galley
        };
        ui.painter().galley(
            Pos2::new(rect.left(), rect.center().y - draw_g.size().y * 0.5),
            draw_g,
            fg,
        );
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("点击复制 localhost:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use radar_core::DemoDataProvider;

    #[test]
    fn port_quick_filters_partition_tcp_udp_windows_and_wsl() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let mut state = RadarUiState::new();
        state.set_show_system(true);

        let all = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::All);
        let tcp = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::Tcp);
        let udp = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::Udp);
        let win = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::Windows);
        let wsl = compute_visible_ports_with_filter(&snap, &state, PortQuickFilter::Wsl);

        assert!(!all.is_empty());
        assert!(!tcp.is_empty());
        assert!(!udp.is_empty(), "demo system snapshot includes UDP :5353");
        assert_eq!(tcp.len() + udp.len(), all.len());
        assert!(tcp.iter().all(|(_, b)| b.protocol == Protocol::Tcp));
        assert!(udp.iter().all(|(_, b)| b.protocol == Protocol::Udp));

        assert!(!win.is_empty());
        assert!(!wsl.is_empty());
        assert_eq!(win.len() + wsl.len(), all.len());
        assert!(win.iter().all(|(p, _)| p.origin.is_windows()));
        assert!(wsl.iter().all(|(p, _)| p.origin.is_wsl()));
    }

    #[test]
    fn ports_table_fits_inside_central_panel_with_inspector_open_at_1240x780() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.set_tab(crate::UiTab::Ports);
        state.select_first_visible(&snap);

        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));
        let mut central_rect = Rect::NOTHING;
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

        let action_right = ctx
            .data(|d| d.get_temp::<f32>(Id::new("radar_ports_test_action_right")))
            .expect("ACTION header rendered");
        let more_btn_right = ctx
            .data(|d| d.get_temp::<f32>(Id::new("radar_ports_test_more_btn_right")))
            .expect("More button rendered");

        assert!(
            action_right <= central_rect.right() - 6.0,
            "Header clipped against Inspector: action_right={action_right:.1}, central_right={:.1}",
            central_rect.right()
        );
        assert!(
            more_btn_right <= central_rect.right() - 6.0,
            "[...] button clipped against Inspector: more_btn_right={more_btn_right:.1}, central_right={:.1}",
            central_rect.right()
        );
    }

    #[test]
    fn ports_card_grid_renders_cleanly_at_1280x820() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let ctx = egui::Context::default();
        let mut state = RadarUiState::new();
        state.set_tab(crate::UiTab::Ports);
        state.set_view_mode(ViewMode::Cards);

        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0));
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
    fn port_list_cols_never_overlap_across_widths() {
        for w in [240.0_f32, 282.0, 380.0, 480.0, 620.0, 820.0] {
            let inner = Rect::from_min_size(Pos2::new(20.0, 0.0), Vec2::new(w, 54.0));
            let cols = PortListCols::compute(inner);
            let mut spans = vec![
                (cols.port_x, cols.port_x + cols.port_w),
                (cols.app_x, cols.app_x + cols.app_w),
            ];
            if let Some(bx) = cols.bind_x {
                spans.push((bx, bx + cols.bind_w));
            }
            if let Some(ox) = cols.origin_x {
                spans.push((ox, ox + cols.origin_w));
            }
            if let Some(mx) = cols.mem_x {
                spans.push((mx, mx + cols.mem_w));
            }
            spans.push((cols.actions_x, cols.actions_x + cols.actions_w));

            for pair in spans.windows(2) {
                assert!(
                    pair[0].1 <= pair[1].0 + 0.01,
                    "port col overlap at {w}: {:?} vs {:?}",
                    pair[0],
                    pair[1]
                );
            }
            assert!(spans[0].0 >= inner.left() - 0.01);
            assert!(spans.last().unwrap().1 <= inner.right() + 0.01);
        }
    }
}
