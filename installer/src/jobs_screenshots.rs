use super::*;
use winit::platform::windows::EventLoopBuilderExtWindows;

fn jobs_fixture(ctx: &egui::Context, data_dir: PathBuf, state: &str) -> Installer {
    let mode = LaunchMode::Controls {
        target: MonitorTarget::Installation(data_dir.clone()),
        start_hidden: false,
        start_server: false,
    };
    let settings = startup_setting(&mode);
    let mut installer = Installer::new(ctx, mode);
    installer.startup_setting = settings;
    let controls = installer.controls.as_mut().unwrap();
    controls.next_load = Instant::now() + Duration::from_secs(60);
    controls.bridge_online = state != "error";
    controls.queue = Some(QueueView::screenshot_fixture(state));
    installer.installed = Some(Installed {
        app_dir: data_dir.join("app"),
        token_path: data_dir.join("unused"),
        pause_flag: data_dir.join("gaming-mode"),
        data_dir,
        attach_only: false,
        mcp_url: String::new(),
        start_command: String::new(),
        warnings: Vec::new(),
    });
    installer
}

struct Capture {
    draw: Box<dyn FnMut(&mut Ui)>,
    output: PathBuf,
    capture_after: Option<Instant>,
}

impl eframe::App for Capture {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        (self.draw)(ui);
        let ctx = ui.ctx();
        if let Some(screenshot) = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        }) {
            image::save_buffer(
                &self.output,
                screenshot.as_raw(),
                screenshot.width() as u32,
                screenshot.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if self
            .capture_after
            .is_some_and(|after| Instant::now() >= after)
        {
            self.capture_after = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        ctx.request_repaint();
    }
}

#[test]
#[ignore = "launch through tools/capture-jobs.ps1 on a private Windows desktop"]
fn capture_jobs_client_area() {
    let Some(output) = std::env::var_os("RENDER_BRIDGE_JOBS_CAPTURE") else {
        return;
    };
    let output = PathBuf::from(output);
    let name = output.file_stem().unwrap().to_str().unwrap();
    let mut parts = name.split('-');
    let preference = match parts.next() {
        Some("dark") => egui::ThemePreference::Dark,
        Some("light") => egui::ThemePreference::Light,
        _ => panic!("Choose dark or light"),
    };
    let size = match parts.next() {
        Some("compact") => Vec2::new(480.0, 365.0),
        Some("large") => Vec2::new(1000.0, 680.0),
        _ => panic!("Choose compact or large"),
    };
    let state = parts.next().unwrap().to_owned();
    let data = tempfile::tempdir().unwrap();
    let data_dir = data.path().to_path_buf();
    theme::save(Some(&data_dir), preference).unwrap();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_active(false)
            .with_resizable(true),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        vsync: false,
        ..Default::default()
    };
    eframe::run_native(
        "Render Bridge Jobs fixture",
        options,
        Box::new(move |creation| {
            let mut installer = jobs_fixture(&creation.egui_ctx, data_dir, &state);
            Ok(Box::new(Capture {
                draw: Box::new(move |ui| installer.controls_screen(ui.ctx())),
                output,
                capture_after: Some(Instant::now() + Duration::from_millis(250)),
            }))
        }),
    )
    .unwrap();
}

fn draw_screen(
    screen: &str,
    preference: egui::ThemePreference,
    ctx: &egui::Context,
    data_dir: PathBuf,
) -> Box<dyn FnMut(&mut Ui)> {
    let state = match screen {
        "jobs-compact" => "running",
        "jobs-large" => "running-wide",
        "jobs-error" => "error",
        _ => "empty",
    };
    let mut app = jobs_fixture(ctx, data_dir.clone(), state);
    app.appearance = preference;
    let installed = app.installed.as_mut().unwrap();
    installed.mcp_url = "http://127.0.0.1:8189/mcp".into();
    let render: fn(&mut Installer, &mut Ui) = match screen {
        "jobs-compact" | "jobs-large" | "jobs-empty" | "jobs-error" => {
            |app: &mut Installer, ui: &mut Ui| app.controls_screen(ui.ctx())
        }
        "jobs-details" | "jobs-stop" => {
            app.queue_dialog = Some(QueueDialog {
                queue: QueueView::screenshot_fixture("running"),
                action: if screen == "jobs-stop" {
                    QueueAction::StopBridge
                } else {
                    QueueAction::Inspect
                },
                attached: None,
            });
            |app: &mut Installer, ui: &mut Ui| app.desktop_ui(ui)
        }
        "models" | "models-empty" | "pipelines" | "nodes" | "nodes-empty" | "connect"
        | "connect-error" => {
            app.workspace_tab = match screen {
                "models" => {
                    let backend = "http://127.0.0.1:8188";
                    app.model_manager = model_ui::ModelManager::review_fixture(backend, &data_dir);
                    app.controls.as_mut().unwrap().backend_url = Some(backend.into());
                    WorkspaceTab::Models
                }
                "models-empty" => WorkspaceTab::Models,
                "pipelines" => WorkspaceTab::Pipelines,
                "nodes" => {
                    let backend = "http://127.0.0.1:8188";
                    app.nodes = node_view::NodePanel::review_fixture(backend);
                    app.controls.as_mut().unwrap().backend_url = Some(backend.into());
                    WorkspaceTab::Nodes
                }
                "nodes-empty" => WorkspaceTab::Nodes,
                "connect-error" => {
                    app.installed = None;
                    WorkspaceTab::Connect
                }
                _ => WorkspaceTab::Connect,
            };
            |app: &mut Installer, ui: &mut Ui| app.controls_screen(ui.ctx())
        }
        "quit" | "quit-unknown" | "quit-download" | "quit-pausing" | "quit-finishing"
        | "quit-notice" => {
            app.quit = quit::Quit::review_fixture(screen);
            |app: &mut Installer, ui: &mut Ui| app.desktop_ui(ui)
        }
        "first-run" | "setup-python" | "setup-comfy" | "setup-models" | "setup-install"
        | "setup-connect" => {
            app.controls = None;
            app.installed = None;
            app.installation_dir = Some(PathBuf::from(r"C:\Apps\Render Bridge fixture"));
            app.settings.comfy_root = r"C:\Apps\ComfyUI fixture".into();
            app.step = match screen {
                "setup-comfy" => Step::Comfy,
                "setup-models" => Step::Models,
                "setup-install" => Step::Install,
                "setup-connect" => Step::Connect,
                _ => Step::Prerequisites,
            };
            app.python_install_offer = screen == "setup-python";
            app.python = Some(PythonReadiness::Ready {
                executable: PathBuf::from(r"C:\Apps\Python\python.exe"),
                version: "3.13.0".into(),
            });
            |app: &mut Installer, ui: &mut Ui| app.desktop_ui(ui)
        }
        "workflow-add" | "workflow-test" => {
            let test = screen == "workflow-test";
            let mut panel = workflow_ui::WorkflowPanel::default();
            return Box::new(move |ui| {
                egui::CentralPanel::default().show(ui.ctx(), |ui| panel.review_dialog(ui, test));
            });
        }
        "first-render" => |app: &mut Installer, ui: &mut Ui| {
            egui::CentralPanel::default().show(ui.ctx(), |ui| {
                app.first_render
                    .show_current(ui, app.installed.as_ref().unwrap(), true);
            });
        },
        "settings" => {
            return Box::new(move |ui| {
                app.startup_setting.as_mut().unwrap().window_contents(
                    ui.ctx(),
                    &mut app.appearance,
                    Some(&data_dir),
                    app.installed.as_ref(),
                );
            });
        }
        "confirm" => return Box::new(|ui| confirmation::review_fixture(ui.ctx())),
        "uninstall" | "uninstall-error" | "uninstall-removing" | "uninstall-done" => {
            let mut dialog = uninstall_ui::UninstallDialog::review_fixture(screen);
            return Box::new(move |ui| {
                egui::CentralPanel::default().show(ui.ctx(), |_| {});
                dialog.show(ui.ctx());
            });
        }
        "update" | "update-error" | "update-current" | "update-checking" | "update-downloading"
        | "update-cancelling" => {
            app.update = update_ui::UpdateDialog::review_fixture(screen);
            |app: &mut Installer, ui: &mut Ui| app.controls_screen(ui.ctx())
        }
        "update-apply" => return Box::new(|ui| update_ui::review_apply(ui.ctx())),
        "update-complete" => {
            app.update_completion = Some(update_ui::Completion {
                start_entry: true,
                monitor_removed: true,
                download_removed: true,
                cleanup_warning: None,
            });
            |app: &mut Installer, ui: &mut Ui| app.desktop_ui(ui)
        }
        _ => panic!("unknown screen: {screen}"),
    };
    Box::new(move |ui| render(&mut app, ui))
}

#[path = "responsive_review.rs"]
mod responsive_review;

#[test]
#[ignore = "launch through tools/capture-screens.ps1 on a private Windows desktop"]
fn capture_screen_client_area() {
    let output = PathBuf::from(std::env::var_os("RENDER_BRIDGE_SCREEN_CAPTURE").unwrap());
    let (mode, screen) = output
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap()
        .split_once('-')
        .unwrap();
    let preference = match mode {
        "dark" => egui::ThemePreference::Dark,
        "light" => egui::ThemePreference::Light,
        _ => panic!("choose dark or light"),
    };
    let size = match screen {
        "settings" => settings_window_size(None),
        "confirm" => egui::vec2(520.0, 410.0),
        "first-run" => egui::vec2(920.0, 740.0),
        "first-render" => egui::vec2(520.0, 240.0),
        "nodes" => egui::vec2(1000.0, 740.0),
        "update-apply" => egui::vec2(500.0, 270.0),
        "quit" | "update" | "update-complete" => egui::vec2(520.0, 410.0),
        _ => egui::vec2(1000.0, 680.0),
    };
    let screen = screen.to_owned();
    let directory = tempfile::tempdir().unwrap();
    let data_dir = directory.path().to_path_buf();
    theme::save(Some(&data_dir), preference).unwrap();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_active(false),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        vsync: false,
        ..Default::default()
    };
    eframe::run_native(
        "Render Bridge screen fixture",
        options,
        Box::new(move |creation| {
            let draw = draw_screen(&screen, preference, &creation.egui_ctx, data_dir);
            Ok(Box::new(Capture {
                draw,
                output,
                capture_after: Some(Instant::now() + Duration::from_millis(250)),
            }))
        }),
    )
    .unwrap();
}

#[test]
fn footer_keeps_both_gpu_controls_visible_at_intermediate_widths() {
    let data = tempfile::tempdir().unwrap();
    for width in [MONITOR_MIN_SIZE.x, 660.0, 748.0, 770.0, 1000.0] {
        let ctx = egui::Context::default();
        let mut app = jobs_fixture(&ctx, data.path().into(), "running");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 365.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        // The top and bottom panels reserve their measured heights on the next frame.
        let _ = ctx.run_ui(input.clone(), |ui| app.controls_screen(ui.ctx()));
        let output = ctx.run_ui(input, |ui| app.controls_screen(ui.ctx()));
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.job.text.as_str(),
                    text.visual_bounding_rect(),
                    shape.clip_rect,
                )),
                _ => None,
            })
            .collect();
        for label in ["Local LLM Mode · Off", "Gaming Mode · Off"] {
            assert!(
                labels.iter().any(|(text, bounds, clip)| {
                    *text == label && clip.contains_rect(*bounds) && screen.contains_rect(*bounds)
                }),
                "{label} clipped at {width} points. Painted labels {labels:?}"
            );
        }
    }
}
