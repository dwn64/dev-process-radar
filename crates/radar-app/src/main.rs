#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

//! `eframe` desktop entrypoint for **Dev Process Radar**.
//!
//! Phase 2 (`radar-app`) will add:
//! - Background collector polling thread communicating over channels (`crossbeam-channel`).
//! - Windows system tray icon (`tray-icon`) and global toggle hotkey (`global-hotkey`, e.g. `Ctrl+Alt+P`).
//! - Hide-to-tray behavior and clean single-instance lifecycle.

use radar_core::{
    ActionExecutor, ActionOutcome, ActionRequest, DemoDataProvider, ProcessCollector,
    ProcessOrigin, SystemSnapshot, WslManager,
};
use radar_ui::RadarUiState;
use radar_win::{WindowsActionExecutor, WindowsCollector};
use radar_wsl_host::{NativeWslManager, WslConfig};

enum Backend {
    Demo(DemoDataProvider),
    Native {
        collector: WindowsCollector,
        wsl: NativeWslManager,
        executor: WindowsActionExecutor,
    },
}

struct RadarApp {
    ui_state: RadarUiState,
    backend: Backend,
    snapshot: SystemSnapshot,
}

impl RadarApp {
    fn new(cc: &eframe::CreationContext<'_>, demo_mode: bool) -> Self {
        RadarUiState::apply_theme(&cc.egui_ctx);

        let mut backend = if demo_mode || !cfg!(windows) {
            Backend::Demo(DemoDataProvider::new())
        } else {
            Backend::Native {
                collector: WindowsCollector::new(),
                wsl: NativeWslManager::new(WslConfig::default()),
                executor: WindowsActionExecutor::new(),
            }
        };

        let snapshot = Self::collect_now(&mut backend);

        Self {
            ui_state: RadarUiState::new(),
            backend,
            snapshot,
        }
    }

    fn collect_now(backend: &mut Backend) -> SystemSnapshot {
        match backend {
            Backend::Demo(demo) => demo.collect_system_snapshot(),
            Backend::Native { collector, wsl, .. } => match collector.collect_host() {
                Ok(host) => {
                    let (wsl_status, wsl_distros) = wsl.poll(&host.processes);
                    SystemSnapshot::from_parts(host, wsl_status, wsl_distros, false)
                }
                Err(err) => SystemSnapshot {
                    warnings: vec![err.to_string()],
                    ..Default::default()
                },
            },
        }
    }

    fn dispatch(&mut self, req: ActionRequest) {
        if matches!(req, ActionRequest::RefreshNow) {
            self.snapshot = Self::collect_now(&mut self.backend);
            return;
        }

        let result = match &mut self.backend {
            Backend::Demo(demo) => demo.execute_action(&req),
            Backend::Native { executor, wsl, .. } => match req {
                ActionRequest::KillProcess {
                    target,
                    mode,
                    scope,
                } => match &target.origin {
                    ProcessOrigin::Windows => {
                        executor.kill_host_process(&target, &self.snapshot.host_processes, mode, scope)
                    }
                    ProcessOrigin::Wsl(distro) => {
                        wsl.kill_wsl_process(distro, target.pid, target.start_time_ticks, mode, scope)
                    }
                },
                ActionRequest::ContainerAction {
                    distro,
                    runtime,
                    container_id,
                    action,
                } => wsl.container_action(&distro, runtime, &container_id, action),
                ActionRequest::OpenFolder { path, origin } => executor.open_folder(&path, &origin),
                ActionRequest::CopyText { text } => Ok(ActionOutcome::success(
                    format!("Copied {} chars", text.len()),
                    vec![],
                )),
                ActionRequest::RefreshNow => Ok(ActionOutcome::success("Refreshed", vec![])),
            },
        };

        match result {
            Ok(outcome) => {
                self.ui_state.push_outcome(outcome);
                self.snapshot = Self::collect_now(&mut self.backend);
            }
            Err(err) => {
                self.ui_state
                    .push_outcome(ActionOutcome::failure(err.to_string()));
            }
        }
    }
}

impl eframe::App for RadarApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let actions = self.ui_state.show(ctx, &self.snapshot);
        for action in actions {
            self.dispatch(action);
        }
    }
}

fn main() -> eframe::Result<()> {
    let demo_mode = std::env::args().any(|a| a == "--demo");
    let options = eframe::NativeOptions::default();

    eframe::run_native(
        "Dev Process Radar",
        options,
        Box::new(move |cc| Ok(Box::new(RadarApp::new(cc, demo_mode)))),
    )
}
