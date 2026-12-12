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
    installer: Installer,
    output: PathBuf,
    frames: usize,
}

impl eframe::App for Capture {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx();
        self.installer.controls_screen(ctx);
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

        self.frames += 1;
        if self.frames == 3 {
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
            Ok(Box::new(Capture {
                installer: jobs_fixture(&creation.egui_ctx, data_dir, &state),
                output,
                frames: 0,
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
