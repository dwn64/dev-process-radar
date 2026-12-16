//! Safety confirmation modal for all destructive process/container actions
//! and floating bottom-right auto-dismissing toast stack.

use std::collections::HashSet;
use std::time::Duration;

use egui::{
    Align, Align2, Area, Color32, CornerRadius, FontFamily, FontId, Id, Key, Layout, Margin,
    Order, Pos2, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use radar_core::{
    is_system_noise, ActionRequest, ContainerActionKind, ContainerRuntime, KillMode, KillScope,
    ProcessIdentity, ProcessInfo, ProcessOrigin, TrustStatus,
};

use crate::header::FOOTER_HEIGHT;
use crate::theme::{badge_pill, blend, hairline, keycap, RadarPalette};
use crate::ToastNotice;

/// Default auto-dismiss duration for transient toast notifications.
pub const TOAST_TTL_SECS: f64 = 4.5;

/// Pending destructive confirmation state (process termination or container stop/restart/kill).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingConfirm {
    Process(PendingKillConfirm),
    Container(PendingContainerConfirm),
}

impl From<PendingKillConfirm> for PendingConfirm {
    fn from(value: PendingKillConfirm) -> Self {
        PendingConfirm::Process(value)
    }
}

impl From<PendingContainerConfirm> for PendingConfirm {
    fn from(value: PendingContainerConfirm) -> Self {
        PendingConfirm::Container(value)
    }
}

impl PendingConfirm {
    pub fn opened_frame(&self) -> u64 {
        match self {
            PendingConfirm::Process(p) => p.opened_frame,
            PendingConfirm::Container(c) => c.opened_frame,
        }
    }

    pub fn focus_confirm(&self) -> bool {
        match self {
            PendingConfirm::Process(p) => p.focus_confirm,
            PendingConfirm::Container(c) => c.focus_confirm,
        }
    }

    pub fn set_focus_confirm(&mut self, focus: bool) {
        match self {
            PendingConfirm::Process(p) => p.focus_confirm = focus,
            PendingConfirm::Container(c) => c.focus_confirm = focus,
        }
    }
}

/// Pending safety confirmation dialog state for terminating one or more processes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingKillConfirm {
    pub target: ProcessIdentity,
    pub extra_targets: Vec<ProcessIdentity>,
    pub display_title: String,
    pub exe_name: String,
    pub trust: TrustStatus,
    pub mode: KillMode,
    pub scope: KillScope,
    pub descendant_count: usize,
    pub is_protected: bool,
    pub is_high_risk: bool,
    pub affected_ports: Vec<String>,
    pub opened_frame: u64,
    pub focus_confirm: bool,
}

impl PendingKillConfirm {
    pub fn from_process(
        proc: &ProcessInfo,
        mode: KillMode,
        scope: KillScope,
        descendant_count: usize,
    ) -> Self {
        let mut ports: Vec<u16> = proc.ports.iter().map(|b| b.port).collect();
        ports.sort_unstable();
        ports.dedup();
        let affected_ports = ports.into_iter().map(|p| format!(":{p}")).collect();
        Self {
            target: proc.identity(),
            extra_targets: Vec::new(),
            display_title: proc.display_title().to_string(),
            exe_name: proc.name.clone(),
            trust: proc.trust,
            mode,
            scope,
            descendant_count,
            is_protected: proc.trust == TrustStatus::Protected || proc.access_denied,
            is_high_risk: is_high_risk_kill(proc),
            affected_ports,
            opened_frame: 0,
            focus_confirm: false,
        }
    }

    pub fn with_display_title(mut self, title: impl Into<String>) -> Self {
        let title = title.into();
        if !title.trim().is_empty() {
            self.display_title = title;
        }
        self
    }

    pub fn with_extra_targets(mut self, extra_targets: Vec<ProcessIdentity>) -> Self {
        self.extra_targets = extra_targets;
        self
    }

    pub fn with_affected_ports(mut self, ports: Vec<String>) -> Self {
        if !ports.is_empty() {
            self.affected_ports = ports;
        }
        self
    }

    pub fn with_opened_frame(mut self, frame: u64) -> Self {
        self.opened_frame = frame;
        self
    }

    pub fn action_summary(&self) -> String {
        let total = self.descendant_count + 1;
        match (self.mode, self.scope) {
            (KillMode::Graceful, KillScope::Single) => "优雅停止（单进程）".into(),
            (KillMode::Force, KillScope::Single) => "强制结束（单进程）".into(),
            (KillMode::Graceful, KillScope::ProcessTree) => {
                if total > 1 {
                    format!("优雅停止进程树（共 {total} 个进程）")
                } else {
                    "优雅停止进程".into()
                }
            }
            (KillMode::Force, KillScope::ProcessTree) => {
                if total > 1 {
                    format!("强制结束进程树（共 {total} 个进程）")
                } else {
                    "强制结束进程树".into()
                }
            }
        }
    }
}

/// Pending safety confirmation dialog state for container lifecycle actions (`Stop`, `Restart`, `Kill`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingContainerConfirm {
    pub distro: String,
    pub runtime: ContainerRuntime,
    pub container_id: String,
    pub short_id: String,
    pub name: String,
    pub image: String,
    pub ports: Vec<String>,
    pub action: ContainerActionKind,
    pub opened_frame: u64,
    pub focus_confirm: bool,
}

impl PendingContainerConfirm {
    pub fn action_summary(&self) -> &'static str {
        match self.action {
            ContainerActionKind::Start => "启动容器",
            ContainerActionKind::Stop => "优雅停止容器",
            ContainerActionKind::Restart => "重启容器",
            ContainerActionKind::Kill => "强制终止容器",
        }
    }
}

/// Returns `true` if terminating `proc` carries elevated OS/system stability risk.
pub fn is_high_risk_kill(proc: &ProcessInfo) -> bool {
    is_system_noise(proc)
        || proc.trust == TrustStatus::Protected
        || proc.access_denied
        || proc.pid <= 4
}

/// Risk-classification helper kept for API/test compatibility; all destructive kills prompt in UI.
pub fn requires_kill_confirmation(proc: &ProcessInfo) -> bool {
    is_high_risk_kill(proc)
}

/// Timestamped entry inside the bottom-right toast stack.
#[derive(Debug, Clone)]
pub struct TimedToast {
    pub id: u64,
    pub notice: ToastNotice,
    pub shown_at_secs: Option<f64>,
}

/// Render the confirmation modal if any destructive process or container action is pending.
pub fn show_kill_confirm_overlay(
    ctx: &egui::Context,
    pending: &mut Option<PendingConfirm>,
    actions: &mut Vec<ActionRequest>,
    p: &RadarPalette,
) {
    let Some(confirm) = pending.clone() else {
        return;
    };

    let current_frame = ctx.cumulative_frame_nr();
    let opened_frame = confirm.opened_frame();
    let can_confirm_now = current_frame > opened_frame;
    let mut focus_confirm = confirm.focus_confirm();

    let mut dismiss = false;
    let mut execute = false;

    // Keyboard navigation inside modal: Cancel is focused safely by default; Tab/Arrows toggle focus;
    // Enter/Space only executes when Confirm is explicitly focused (never on the opening frame).
    let (toggle_focus, activate_focused) = ctx.input_mut(|i| {
        let toggle = i.consume_key(egui::Modifiers::NONE, Key::Tab)
            || i.consume_key(egui::Modifiers::SHIFT, Key::Tab)
            || i.consume_key(egui::Modifiers::NONE, Key::ArrowLeft)
            || i.consume_key(egui::Modifiers::NONE, Key::ArrowRight);
        let activate = i.consume_key(egui::Modifiers::NONE, Key::Enter)
            || i.consume_key(egui::Modifiers::NONE, Key::Space);
        (toggle, activate)
    });
    if toggle_focus {
        focus_confirm = !focus_confirm;
        if let Some(ref mut state) = *pending {
            state.set_focus_confirm(focus_confirm);
        }
    }
    if activate_focused && can_confirm_now {
        if focus_confirm {
            execute = true;
        } else {
            dismiss = true;
        }
    }

    let screen = ctx.content_rect();
    Area::new(Id::new("radar_confirm_scrim"))
        .fixed_pos(screen.min)
        .movable(false)
        .order(Order::Foreground)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_black_alpha(if p.dark_mode { 155 } else { 75 }),
            );
            if resp.clicked() {
                dismiss = true;
            }
        });

    let (title_text, badge_label, origin_label, accent) = match &confirm {
        PendingConfirm::Process(c) => {
            let title = match (c.mode, c.scope) {
                (KillMode::Graceful, KillScope::ProcessTree) if c.descendant_count > 0 => {
                    "确认停止此应用？"
                }
                (KillMode::Graceful, _) => "确认停止此进程？",
                (KillMode::Force, KillScope::ProcessTree) if c.descendant_count > 0 => {
                    "确认强制结束整个进程树？"
                }
                (KillMode::Force, _) => "确认强制结束此进程？",
            };
            let badge = if c.is_protected {
                "受保护"
            } else if c.is_high_risk {
                "系统进程"
            } else if c.mode == KillMode::Force {
                "强制结束"
            } else {
                "优雅停止"
            };
            let acc = if c.is_protected || c.is_high_risk || c.mode == KillMode::Force {
                p.rose
            } else {
                p.amber
            };
            (title, badge.to_string(), c.target.origin.to_string(), acc)
        }
        PendingConfirm::Container(c) => {
            let title = match c.action {
                ContainerActionKind::Stop => "确认停止容器？",
                ContainerActionKind::Restart => "确认重启容器？",
                ContainerActionKind::Kill => "确认强制终止容器？",
                ContainerActionKind::Start => "确认启动容器？",
            };
            let acc = match c.action {
                ContainerActionKind::Restart => p.amber,
                ContainerActionKind::Start => p.emerald,
                ContainerActionKind::Stop | ContainerActionKind::Kill => p.rose,
            };
            (
                title,
                c.runtime.to_string(),
                format!("WSL ({})", c.distro),
                acc,
            )
        }
    };

    Area::new(Id::new("radar_confirm_dialog"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .movable(false)
        .order(Order::Tooltip)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.bg_elevated)
                .stroke(Stroke::new(1.0_f32, p.border_strong))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(24))
                .shadow(ctx.style().visuals.window_shadow)
                .show(ui, |ui| {
                    ui.set_width(464.0);

                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        paint_warning_emblem(ui, accent, p);

                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.label(
                                RichText::new(title_text)
                                    .size(16.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            let sub_w = ui.available_width();
                            ui.allocate_ui_with_layout(
                                Vec2::new(sub_w, 22.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    badge_pill(ui, &badge_label, accent, p, false);
                                    ui.label(
                                        RichText::new(origin_label)
                                            .size(12.5)
                                            .color(p.text_muted),
                                    );
                                },
                            );
                        });
                    });

                    ui.add_space(16.0);

                    egui::Frame::NONE
                        .fill(p.bg_recessed)
                        .stroke(Stroke::new(1.0_f32, p.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());

                            match &confirm {
                                PendingConfirm::Process(c) => {
                                    let row_w = ui.available_width();
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(row_w, 22.0),
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format!("PID {}", c.target.pid))
                                                    .monospace()
                                                    .size(12.5)
                                                    .color(p.text_secondary),
                                            );
                                            let left_w = ui.available_width().max(80.0);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(left_w, 22.0),
                                                Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&c.display_title)
                                                                .strong()
                                                                .size(14.5)
                                                                .color(p.text_primary),
                                                        )
                                                        .truncate(),
                                                    );
                                                },
                                            );
                                        },
                                    );

                                    ui.add_space(5.0);

                                    ui.allocate_ui_with_layout(
                                        Vec2::new(row_w, 22.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.label(
                                                RichText::new(&c.exe_name)
                                                    .monospace()
                                                    .size(12.2)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                RichText::new("·")
                                                    .size(12.0)
                                                    .color(p.text_muted),
                                            );
                                            let (trust_lbl, trust_color) =
                                                if c.target.origin.is_wsl()
                                                    && c.trust == TrustStatus::Unknown
                                                {
                                                    ("WSL / Linux", p.teal)
                                                } else {
                                                    (trust_label(c.trust), p.trust_color(c.trust))
                                                };
                                            badge_pill(ui, trust_lbl, trust_color, p, false);
                                        },
                                    );

                                    if !c.affected_ports.is_empty() {
                                        ui.add_space(8.0);
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(row_w, 22.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                ui.label(
                                                    RichText::new("端口")
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                for port_lbl in c.affected_ports.iter().take(4) {
                                                    badge_pill(ui, port_lbl, p.emerald, p, true);
                                                }
                                                if c.affected_ports.len() > 4 {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "+{}",
                                                            c.affected_ports.len() - 4
                                                        ))
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(p.text_muted),
                                                    );
                                                }
                                            },
                                        );
                                    }

                                    ui.add_space(10.0);
                                    hairline(ui, p.border_subtle);
                                    ui.add_space(10.0);

                                    ui.allocate_ui_with_layout(
                                        Vec2::new(row_w, 22.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            ui.label(
                                                RichText::new("操作")
                                                    .size(12.5)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                RichText::new(c.action_summary())
                                                    .size(13.0)
                                                    .strong()
                                                    .color(accent),
                                            );
                                        },
                                    );
                                }
                                PendingConfirm::Container(c) => {
                                    let row_w = ui.available_width();
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(row_w, 22.0),
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(&c.short_id)
                                                    .monospace()
                                                    .size(12.5)
                                                    .color(p.text_secondary),
                                            );
                                            let left_w = ui.available_width().max(80.0);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(left_w, 22.0),
                                                Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&c.name)
                                                                .strong()
                                                                .size(14.5)
                                                                .color(p.text_primary),
                                                        )
                                                        .truncate(),
                                                    );
                                                },
                                            );
                                        },
                                    );

                                    ui.add_space(5.0);

                                    ui.label(
                                        RichText::new(&c.image)
                                            .monospace()
                                            .size(12.2)
                                            .color(p.text_muted),
                                    );

                                    if !c.ports.is_empty() {
                                        ui.add_space(8.0);
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(row_w, 22.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                ui.label(
                                                    RichText::new("端口")
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                                for port_lbl in c.ports.iter().take(4) {
                                                    badge_pill(ui, port_lbl, p.emerald, p, true);
                                                }
                                                if c.ports.len() > 4 {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "+{}",
                                                            c.ports.len() - 4
                                                        ))
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(p.text_muted),
                                                    );
                                                }
                                            },
                                        );
                                    }

                                    ui.add_space(10.0);
                                    hairline(ui, p.border_subtle);
                                    ui.add_space(10.0);

                                    ui.allocate_ui_with_layout(
                                        Vec2::new(row_w, 22.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            ui.label(
                                                RichText::new("操作")
                                                    .size(12.5)
                                                    .color(p.text_muted),
                                            );
                                            ui.label(
                                                RichText::new(c.action_summary())
                                                    .size(13.0)
                                                    .strong()
                                                    .color(accent),
                                            );
                                        },
                                    );
                                }
                            }
                        });

                    ui.add_space(14.0);

                    let note = match &confirm {
                        PendingConfirm::Process(c) if c.is_protected => {
                            "该进程属于受保护进程 (PPL) 或高权限进程。系统可能会拒绝终止操作，强行中断核心系统服务也可能导致系统不稳定。".to_string()
                        }
                        PendingConfirm::Process(c) if c.is_high_risk => {
                            "这是一个系统进程。终止它可能会导致桌面会话、网络连接或后台系统服务中断。".to_string()
                        }
                        PendingConfirm::Process(c) => {
                            let port_clause = if c.affected_ports.is_empty() {
                                String::new()
                            } else {
                                format!("，并释放端口 {}", c.affected_ports.join("、"))
                            };
                            if c.mode == KillMode::Force {
                                format!("强制结束会立即终止进程而不保存状态{port_clause}。")
                            } else {
                                format!(
                                    "将向 {} 发送礼貌退出信号{port_clause}。",
                                    c.display_title
                                )
                            }
                        }
                        PendingConfirm::Container(c) => match c.action {
                            ContainerActionKind::Restart => format!(
                                "将重启容器 \"{}\"，期间活动连接会短暂中断。",
                                c.name
                            ),
                            ContainerActionKind::Kill => format!(
                                "将立即向容器 \"{}\" 发送 SIGKILL 信号，未保存的状态可能丢失。",
                                c.name
                            ),
                            ContainerActionKind::Start => format!(
                                "将启动 WSL 发行版 \"{}\" 中的容器 \"{}\"。",
                                c.distro, c.name
                            ),
                            ContainerActionKind::Stop => format!(
                                "将停止 WSL 发行版 \"{}\" 中的容器 \"{}\"。",
                                c.distro, c.name
                            ),
                        },
                    };
                    ui.add(
                        egui::Label::new(RichText::new(note).size(13.0).color(p.text_secondary))
                            .wrap(),
                    );

                    ui.add_space(18.0);
                    hairline(ui, p.border_subtle);
                    ui.add_space(14.0);

                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 34.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            keycap(ui, "Esc", p);
                            ui.label(RichText::new("取消").size(12.0).color(p.text_muted));
                            ui.add_space(6.0);
                            keycap(ui, "Tab", p);
                            ui.label(RichText::new("切换").size(12.0).color(p.text_muted));

                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), 34.0),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let confirm_label = match &confirm {
                                        PendingConfirm::Process(c) => match (c.mode, c.scope) {
                                            (KillMode::Graceful, KillScope::ProcessTree)
                                                if c.descendant_count > 0 =>
                                            {
                                                "停止应用"
                                            }
                                            (KillMode::Graceful, _) => "停止进程",
                                            (KillMode::Force, KillScope::ProcessTree)
                                                if c.descendant_count > 0 =>
                                            {
                                                "结束进程树"
                                            }
                                            (KillMode::Force, _) => "强制结束",
                                        },
                                        PendingConfirm::Container(c) => match c.action {
                                            ContainerActionKind::Stop => "停止容器",
                                            ContainerActionKind::Restart => "重启容器",
                                            ContainerActionKind::Kill => "强制结束",
                                            ContainerActionKind::Start => "启动容器",
                                        },
                                    };
                                    if modal_primary_confirm_button(
                                        ui,
                                        confirm_label,
                                        accent,
                                        focus_confirm,
                                        p,
                                    )
                                    .clicked()
                                        && can_confirm_now
                                    {
                                        execute = true;
                                    }
                                    if modal_secondary_button(ui, "取消", !focus_confirm, p)
                                        .clicked()
                                    {
                                        dismiss = true;
                                    }
                                },
                            );
                        },
                    );
                });
        });

    if execute {
        match confirm {
            PendingConfirm::Process(c) => {
                let mut seen: HashSet<(ProcessOrigin, u32)> = HashSet::new();
                for target in std::iter::once(c.target).chain(c.extra_targets) {
                    if seen.insert((target.origin.clone(), target.pid)) {
                        actions.push(ActionRequest::KillProcess {
                            target,
                            mode: c.mode,
                            scope: c.scope,
                        });
                    }
                }
            }
            PendingConfirm::Container(c) => {
                actions.push(ActionRequest::ContainerAction {
                    distro: c.distro,
                    runtime: c.runtime,
                    container_id: c.container_id,
                    action: c.action,
                });
            }
        }
        *pending = None;
    } else if dismiss {
        *pending = None;
    }
}

/// Update auto-dismiss timers and render floating toasts cleanly above the bottom status bar.
pub fn show_toast_stack(
    ctx: &egui::Context,
    toasts: &mut Vec<TimedToast>,
    p: &RadarPalette,
) {
    if toasts.is_empty() {
        return;
    }

    let now = ctx.input(|i| i.time);
    for t in toasts.iter_mut() {
        if t.shown_at_secs.is_none() {
            t.shown_at_secs = Some(now);
        }
    }

    toasts.retain(|t| {
        let start = t.shown_at_secs.unwrap_or(now);
        (now - start) < TOAST_TTL_SECS
    });

    if toasts.is_empty() {
        return;
    }

    let start_idx = toasts.len().saturating_sub(4);
    let min_remaining = toasts[start_idx..]
        .iter()
        .map(|t| (TOAST_TTL_SECS - (now - t.shown_at_secs.unwrap_or(now))).max(0.05))
        .fold(TOAST_TTL_SECS, f64::min);
    ctx.request_repaint_after(Duration::from_secs_f64(min_remaining));

    let mut dismiss_id: Option<u64> = None;
    let bottom_clearance = -(FOOTER_HEIGHT + 12.0);
    Area::new(Id::new("radar_toast_stack"))
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-16.0, bottom_clearance))
        .movable(false)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;

            for toast in &toasts[start_idx..] {
                let accent = if toast.notice.ok { p.emerald } else { p.rose };

                let resp = egui::Frame::NONE
                    .fill(p.bg_elevated)
                    .stroke(Stroke::new(1.0_f32, blend(p.border, accent, 0.40)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 9))
                    .shadow(ctx.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.set_max_width(340.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            paint_toast_icon(ui, toast.notice.ok, accent, p);
                            ui.label(
                                RichText::new(&toast.notice.message)
                                    .size(12.8)
                                    .color(p.text_primary),
                            );
                        });
                    })
                    .response;

                if resp.clicked() {
                    dismiss_id = Some(toast.id);
                }
            }
        });

    if let Some(id) = dismiss_id {
        toasts.retain(|t| t.id != id);
    }
}

fn trust_label(trust: TrustStatus) -> &'static str {
    match trust {
        TrustStatus::MicrosoftSigned => "微软签名",
        TrustStatus::VerifiedVendor => "可信厂商",
        TrustStatus::Unsigned => "未签名",
        TrustStatus::Protected => "系统受保护",
        TrustStatus::Unknown => "未知",
    }
}

fn paint_warning_emblem(ui: &mut Ui, accent: Color32, p: &RadarPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let c = rect.center();
    let fill = blend(p.bg_elevated, accent, if p.dark_mode { 0.16 } else { 0.11 });
    painter.rect(
        rect,
        CornerRadius::same(10),
        fill,
        Stroke::new(1.0_f32, blend(p.bg_elevated, accent, 0.42)),
        StrokeKind::Inside,
    );

    let tri = vec![
        Pos2::new(c.x, c.y - 8.5),
        Pos2::new(c.x + 8.5, c.y + 7.0),
        Pos2::new(c.x - 8.5, c.y + 7.0),
    ];
    painter.add(Shape::closed_line(tri, Stroke::new(1.5_f32, accent)));
    painter.line_segment(
        [Pos2::new(c.x, c.y - 3.5), Pos2::new(c.x, c.y + 1.5)],
        Stroke::new(1.5_f32, accent),
    );
    painter.circle_filled(Pos2::new(c.x, c.y + 4.3), 1.0, accent);
}

fn paint_toast_icon(ui: &mut Ui, ok: bool, accent: Color32, p: &RadarPalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let c = rect.center();
    let disc = blend(p.bg_elevated, accent, if p.dark_mode { 0.18 } else { 0.13 });
    painter.circle_filled(c, 7.5, disc);

    if ok {
        let pts = vec![
            Pos2::new(c.x - 3.0, c.y + 0.2),
            Pos2::new(c.x - 0.8, c.y + 2.5),
            Pos2::new(c.x + 3.3, c.y - 2.3),
        ];
        painter.add(Shape::line(pts, Stroke::new(1.5_f32, accent)));
    } else {
        painter.line_segment(
            [Pos2::new(c.x, c.y - 3.0), Pos2::new(c.x, c.y + 0.8)],
            Stroke::new(1.5_f32, accent),
        );
        painter.circle_filled(Pos2::new(c.x, c.y + 3.0), 1.0, accent);
    }
}

fn modal_secondary_button(
    ui: &mut Ui,
    label: &str,
    focused: bool,
    p: &RadarPalette,
) -> Response {
    let font = FontId::new(13.0, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, p.text_primary);
    let desired = Vec2::new((galley.size().x + 26.0).max(84.0), 34.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if hovered { p.bg_row_hover } else { p.surface_raised };
        let border = if focused {
            p.accent_sky
        } else if hovered {
            p.border_strong
        } else {
            p.border_subtle
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(7),
            fill,
            Stroke::new(if focused { 1.8_f32 } else { 1.0_f32 }, border),
            StrokeKind::Inside,
        );
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, p.text_primary);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn modal_primary_confirm_button(
    ui: &mut Ui,
    label: &str,
    accent: Color32,
    focused: bool,
    p: &RadarPalette,
) -> Response {
    let font = FontId::new(13.0, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::WHITE);
    let desired = Vec2::new((galley.size().x + 28.0).max(106.0), 34.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let fill = if pressed {
            blend(accent, Color32::BLACK, 0.14)
        } else if hovered {
            blend(accent, Color32::WHITE, 0.10)
        } else {
            accent
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), fill);
        if focused {
            ui.painter().rect_stroke(
                rect.expand(2.0),
                CornerRadius::same(8),
                Stroke::new(1.8_f32, p.accent_sky),
                StrokeKind::Outside,
            );
        }
        ui.painter()
            .galley(rect.center() - galley.size() * 0.5, galley, Color32::WHITE);
    }

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, Rect};
    use radar_core::DemoDataProvider;

    #[test]
    fn confirm_modal_and_toast_stack_render_cleanly_above_footer() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let sys_proc = snap
            .all_processes()
            .into_iter()
            .find(|p| is_system_noise(p))
            .expect("demo has system process");

        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));

        for dark_mode in [true, false] {
            let p = RadarPalette::for_mode(dark_mode);
            let mut pending: Option<PendingConfirm> = Some(
                PendingKillConfirm::from_process(
                    sys_proc,
                    KillMode::Force,
                    KillScope::ProcessTree,
                    2,
                )
                .into(),
            );
            let mut toasts = vec![
                TimedToast {
                    id: 1,
                    notice: ToastNotice {
                        ok: true,
                        message: "已优雅终止进程".into(),
                    },
                    shown_at_secs: None,
                },
                TimedToast {
                    id: 2,
                    notice: ToastNotice {
                        ok: false,
                        message: "受保护进程拒绝访问".into(),
                    },
                    shown_at_secs: None,
                },
            ];
            let mut actions = Vec::new();
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                show_kill_confirm_overlay(ctx, &mut pending, &mut actions, &p);
                show_toast_stack(ctx, &mut toasts, &p);
            });
            assert!(pending.is_some());
            assert_eq!(toasts.len(), 2);
            assert!(actions.is_empty());
        }
    }

    #[test]
    fn confirm_modal_defaults_keyboard_enter_to_cancel_unless_switched() {
        let mut demo = DemoDataProvider::new();
        let snap = demo.collect_system_snapshot();
        let dev_proc = snap.find_by_port(3000)[0];
        let p = RadarPalette::for_mode(true);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1240.0, 780.0));

        // 1. Pressing Enter while Cancel is focused safely cancels (zero actions emitted).
        let ctx = egui::Context::default();
        let mut pending: Option<PendingConfirm> = Some(
            PendingKillConfirm::from_process(dev_proc, KillMode::Graceful, KillScope::Single, 0)
                .with_opened_frame(0)
                .into(),
        );
        let mut actions = Vec::new();
        // Warm frame 0 so frame guard (current_frame > opened_frame) advances.
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| show_kill_confirm_overlay(ctx, &mut pending, &mut actions, &p),
        );
        assert!(pending.is_some());

        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| show_kill_confirm_overlay(ctx, &mut pending, &mut actions, &p),
        );
        assert!(pending.is_none(), "Enter on Cancel should dismiss modal");
        assert!(actions.is_empty(), "Enter on Cancel must emit zero kill actions");

        // 2. Switching focus with Tab then pressing Enter confirms cleanly.
        let ctx2 = egui::Context::default();
        let mut pending2: Option<PendingConfirm> = Some(
            PendingKillConfirm::from_process(dev_proc, KillMode::Graceful, KillScope::Single, 0)
                .with_opened_frame(0)
                .into(),
        );
        let mut actions2 = Vec::new();
        let _ = ctx2.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| show_kill_confirm_overlay(ctx, &mut pending2, &mut actions2, &p),
        );
        let _ = ctx2.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    Event::Key {
                        key: Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    },
                    Event::Key {
                        key: Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ctx| show_kill_confirm_overlay(ctx, &mut pending2, &mut actions2, &p),
        );
        assert!(pending2.is_none());
        assert_eq!(actions2.len(), 1);
    }
}
