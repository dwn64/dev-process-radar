//! `egui` UI library for **Dev Process Radar** (Raycast / OrbStack inspired UX).
//!
//! Pure presentation layer: consumes [`SystemSnapshot`]s and emits [`ActionRequest`]s without
//! directly invoking OS APIs, so it runs identically on Windows and Linux (`--demo` mode).

use radar_core::{
    filter_processes, format_bytes, ActionOutcome, ActionRequest, FilterOptions, ProcessIdentity,
    SystemSnapshot,
};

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

/// Transient status notification displayed in the UI footer/toast bar.
#[derive(Debug, Clone)]
pub struct ToastNotice {
    pub ok: bool,
    pub message: String,
}

/// Stateful controller for the `egui` interface.
///
/// Phase 2 (`radar-ui`) will flesh out the full Raycast/OrbStack visual design:
/// command-palette search bar, port pill badges, expandable process tree, detail drawer,
/// keyboard navigation (`↑`/`↓`, `Enter`, `Delete`, `Ctrl+K`), WSL & container cards,
/// and kill confirmation popovers.
#[derive(Debug, Default)]
pub struct RadarUiState {
    pub active_tab: UiTab,
    pub view_mode: ViewMode,
    pub filter: FilterOptions,
    pub selected: Option<ProcessIdentity>,
    pub last_toast: Option<ToastNotice>,
}

impl RadarUiState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply custom typography, spacing, and dark developer theme to an `egui::Context`.
    pub fn apply_theme(ctx: &egui::Context) {
        // TODO(phase2-ui): Configure custom dark theme palette, rounded cards, and crisp spacing.
        ctx.set_visuals(egui::Visuals::dark());
    }

    /// Record the outcome of an executed [`ActionRequest`] as a transient toast.
    pub fn push_outcome(&mut self, outcome: ActionOutcome) {
        self.last_toast = Some(ToastNotice {
            ok: outcome.ok,
            message: outcome.message,
        });
    }

    /// Render one frame of Dev Process Radar and return any user-triggered [`ActionRequest`]s.
    pub fn show(&mut self, ctx: &egui::Context, snapshot: &SystemSnapshot) -> Vec<ActionRequest> {
        let mut actions = Vec::new();
        let all_procs: Vec<_> = snapshot.all_processes().into_iter().cloned().collect();
        let filtered = filter_processes(&all_procs, &self.filter);

        egui::TopBottomPanel::top("radar_top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Dev Process Radar");
                if snapshot.is_demo {
                    ui.label("[DEMO]");
                }
                ui.separator();
                ui.text_edit_singleline(&mut self.filter.query);
                ui.checkbox(&mut self.filter.show_system, "Show System");
                ui.checkbox(&mut self.filter.only_with_ports, "Ports Only");
                if ui.button("Refresh").clicked() {
                    actions.push(ActionRequest::RefreshNow);
                }
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.label(format!(
                "Showing {} processes (stub UI — Phase 2 will replace with full Raycast/OrbStack layout)",
                filtered.len()
            ));
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                for item in filtered {
                    let p = item.process;
                    ui.horizontal(|ui| {
                        ui.strong(format!("[{}]", p.dev.badge));
                        ui.label(p.display_title());
                        if !p.ports.is_empty() {
                            ui.label(p.listening_ports_summary());
                        }
                        ui.label(format!("PID {}", p.pid));
                        ui.label(format_bytes(p.memory_bytes));
                    });
                }
            });
        });

        actions
    }
}
