use super::*;
use std::io::Write;

const SCREENS: &[(&str, Vec2, Vec2, &[&str])] = &[
    (
        "jobs-compact",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Local LLM Mode · Off", "Gaming Mode · Off"],
    ),
    (
        "jobs-large",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Local LLM Mode · Off", "Gaming Mode · Off"],
    ),
    (
        "jobs-empty",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Local LLM Mode · Off", "Gaming Mode · Off"],
    ),
    (
        "jobs-error",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Local LLM Mode · Off", "Gaming Mode · Off"],
    ),
    (
        "jobs-details",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Close"],
    ),
    (
        "jobs-stop",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Keep running", "Stop server anyway"],
    ),
    (
        "models",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Model library", "Refresh"],
    ),
    (
        "models-empty",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Model library"],
    ),
    (
        "pipelines",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Built-in pipelines", "+ Add pipeline"],
    ),
    (
        "workflow-add",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Cancel", "Add to library"],
    ),
    (
        "workflow-test",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Cancel", "Queue test"],
    ),
    (
        "nodes",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Inventory", "Manage packs", "Recheck"],
    ),
    (
        "nodes-empty",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Inventory", "Manage packs"],
    ),
    (
        "connect",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Connect an agent", "This computer", "Another device"],
    ),
    (
        "connect-error",
        MONITOR_MIN_SIZE,
        Vec2::new(1000.0, 680.0),
        &["Installation unavailable"],
    ),
    (
        "settings",
        SETTINGS_MIN_SIZE,
        Vec2::new(660.0, 560.0),
        &[
            "Appearance",
            "Startup",
            "Storage",
            "Server",
            "Advanced",
            "Diagnostics",
            "Done",
        ],
    ),
    (
        "quit",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &[
            "Keep running",
            "Finish jobs, then quit",
            "Stop jobs and quit",
        ],
    ),
    (
        "quit-unknown",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Keep running", "Check again", "Quit anyway"],
    ),
    (
        "quit-download",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Keep downloading", "Pause and quit"],
    ),
    (
        "quit-pausing",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Pausing the download…"],
    ),
    (
        "quit-finishing",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Don't quit", "Stop jobs and quit now"],
    ),
    (
        "quit-notice",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Servers started outside Render Bridge keep running."],
    ),
    (
        "confirm",
        Vec2::new(340.0, 330.0),
        Vec2::new(520.0, 410.0),
        &["Don't allow", "Allow download"],
    ),
    (
        "uninstall",
        Vec2::new(340.0, 330.0),
        Vec2::new(460.0, 400.0),
        &["Cancel", "Uninstall"],
    ),
    (
        "uninstall-error",
        Vec2::new(340.0, 330.0),
        Vec2::new(460.0, 400.0),
        &["Done"],
    ),
    (
        "uninstall-removing",
        Vec2::new(340.0, 330.0),
        Vec2::new(460.0, 400.0),
        &["Removing the selected installation…"],
    ),
    (
        "uninstall-done",
        Vec2::new(340.0, 330.0),
        Vec2::new(460.0, 400.0),
        &["Done"],
    ),
    (
        "first-run",
        Vec2::new(720.0, 520.0),
        Vec2::new(920.0, 650.0),
        &["Continue to ComfyUI"],
    ),
    (
        "setup-python",
        Vec2::new(720.0, 520.0),
        Vec2::new(920.0, 650.0),
        &["Cancel", "Request administrator approval"],
    ),
    (
        "setup-comfy",
        Vec2::new(720.0, 520.0),
        Vec2::new(920.0, 650.0),
        &["Back", "Check ComfyUI"],
    ),
    (
        "setup-models",
        Vec2::new(720.0, 520.0),
        Vec2::new(920.0, 650.0),
        &["Back", "Continue to install"],
    ),
    (
        "setup-install",
        Vec2::new(720.0, 520.0),
        Vec2::new(920.0, 650.0),
        &["Back", "Install Render Bridge"],
    ),
    (
        "setup-connect",
        Vec2::new(720.0, 520.0),
        Vec2::new(920.0, 650.0),
        &["Close", "Start & Verify"],
    ),
    (
        "first-render",
        Vec2::new(340.0, 210.0),
        Vec2::new(520.0, 240.0),
        &["Copy first render test"],
    ),
    (
        "update",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Install unsigned build", "Open GitHub download", "Close"],
    ),
    (
        "update-error",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Check again", "Close"],
    ),
    (
        "update-current",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Render Bridge is up to date", "Close"],
    ),
    (
        "update-checking",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Checking for updates…", "Close"],
    ),
    (
        "update-downloading",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Downloading and verifying the installer…", "Cancel"],
    ),
    (
        "update-cancelling",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Waiting for the transfer to stop…", "Cancel"],
    ),
    (
        "update-apply",
        update_ui::APPLY_MIN_SIZE,
        Vec2::new(500.0, 270.0),
        &["Preparing the Render Bridge runtime…", "Cancel"],
    ),
    (
        "update-complete",
        MONITOR_MIN_SIZE,
        Vec2::new(480.0, 365.0),
        &["Open Render Bridge"],
    ),
];

#[derive(Clone, Copy)]
struct Case {
    screen: &'static str,
    size_name: &'static str,
    points: Vec2,
    labels: &'static [&'static str],
}

fn cases(scale: f32) -> impl Iterator<Item = Case> {
    SCREENS
        .iter()
        .flat_map(move |&(screen, minimum, default, labels)| {
            [
                ("minimum", minimum),
                ("narrow", Vec2::new(minimum.x, default.y + 230.0)),
                ("short", Vec2::new((default.x * 1.5).max(840.0), minimum.y)),
                ("default", default),
                ("4k", Vec2::new(3840.0, 2160.0) / scale),
                ("ultrawide", Vec2::new(3440.0, 1440.0) / scale),
            ]
            .map(|(size_name, points)| Case {
                screen,
                size_name,
                points,
                labels,
            })
        })
}

fn text_rects<'a>(
    shape: &'a egui::Shape,
    clip: egui::Rect,
    out: &mut Vec<(&'a str, egui::Rect, egui::Rect)>,
) {
    match shape {
        egui::Shape::Text(text) => {
            out.push((&text.galley.job.text, text.visual_bounding_rect(), clip))
        }
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                text_rects(shape, clip, out);
            }
        }
        _ => {}
    }
}

fn geometry_problems(case: Case, screen: egui::Rect, output: &egui::FullOutput) -> Vec<String> {
    let mut text = Vec::new();
    for shape in &output.shapes {
        text_rects(&shape.shape, shape.clip_rect.intersect(screen), &mut text);
    }
    let mut problems = Vec::new();
    let mut anchors = Vec::new();
    for &label in case.labels {
        if let Some(&(_, rect, _)) = text
            .iter()
            .rev()
            .find(|(shown, rect, clip)| *shown == label && clip.expand(1.5).contains_rect(*rect))
        {
            anchors.push((label, rect));
        } else {
            problems.push(format!("{label:?} is missing or clipped"));
        }
    }
    for (index, &(label, rect)) in anchors.iter().enumerate() {
        for &(other, other_rect) in &anchors[..index] {
            let overlap = rect.shrink(1.0).intersect(other_rect.shrink(1.0));
            if overlap.is_positive() {
                problems.push(format!("{label:?} overlaps {other:?}"));
            }
        }
    }
    problems
}

#[test]
fn required_labels_fit_and_do_not_overlap_across_sizes() {
    let data = tempfile::tempdir().unwrap();
    let mut problems = Vec::new();
    for theme in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
        theme::save(Some(data.path()), theme).unwrap();
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut previous_screen = "";
            let mut ctx = egui::Context::default();
            for case in cases(scale) {
                if previous_screen != case.screen {
                    ctx = egui::Context::default();
                    ui_scale::install(&ctx, egui::Vec2::ZERO);
                    previous_screen = case.screen;
                }
                let mut draw = draw_screen(case.screen, theme, &ctx, data.path().into());
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, case.points)),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                for pass in 0..3 {
                    let output = ctx.run_ui(input.clone(), |ui| draw(ui));
                    if pass == 2 {
                        let expected = ui_scale::auto_pixels_per_point(case.points * scale, scale);
                        assert_eq!(output.pixels_per_point, expected);
                        for detail in geometry_problems(case, ctx.content_rect(), &output) {
                            problems.push(format!(
                                "{} {} {theme:?} at {scale}: {detail}",
                                case.screen, case.size_name
                            ));
                        }
                    }
                }
            }
        }
    }
    problems.sort();
    problems.dedup();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn wide_workspaces_use_columns_and_keep_forms_centered() {
    let data = tempfile::tempdir().unwrap();
    let preference = egui::ThemePreference::Dark;
    theme::save(Some(data.path()), preference).unwrap();
    for pixels in [Vec2::new(3840.0, 2160.0), Vec2::new(3440.0, 1440.0)] {
        let scale = ui_scale::auto_pixels_per_point(pixels, 1.0);
        let size = pixels / scale;
        let visible_text = |view| {
            let ctx = egui::Context::default();
            ui_scale::install(&ctx, egui::Vec2::ZERO);
            let mut draw = draw_screen(view, preference, &ctx, data.path().into());
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, pixels)),
                ..Default::default()
            };
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(1.0);
            for _ in 0..2 {
                let _ = ctx.run_ui(input.clone(), |ui| draw(ui));
            }
            let output = ctx.run_ui(input, |ui| draw(ui));
            let mut text = Vec::new();
            for shape in &output.shapes {
                text_rects(
                    &shape.shape,
                    shape.clip_rect.intersect(ctx.content_rect()),
                    &mut text,
                );
            }
            text.into_iter()
                .filter(|(_, rect, clip)| clip.expand(1.5).contains_rect(*rect))
                .map(|(label, rect, _)| (label.to_owned(), rect))
                .collect::<Vec<_>>()
        };
        let queue = visible_text("jobs-large");
        let jobs: Vec<_> = queue
            .iter()
            .filter(|(label, _)| label == "Queued")
            .collect();
        assert_eq!(jobs.len(), 12, "{pixels:?} queue");
        assert!(jobs[0].1.right() + 200.0 < jobs[1].1.left());
        assert!((jobs[0].1.top() - jobs[1].1.top()).abs() < 2.0);

        let models = visible_text("models");
        let files: Vec<_> = models
            .iter()
            .filter(|(label, _)| label.starts_with("example-image-"))
            .collect();
        assert!(
            files.len() >= 16,
            "{pixels:?} model list shows {} files",
            files.len()
        );
        assert!(files[1].1.left() - files[0].1.left() > 300.0);
        assert!((files[0].1.top() - files[1].1.top()).abs() < 2.0);

        let pipeline = visible_text("pipelines");
        let node = |title| pipeline.iter().find(|(label, _)| label == title).unwrap().1;
        assert!((node("Save video").left() - node("Character").left()) * scale > 1100.0);
        assert!((node("Driving clip").top() - node("Character").top()) * scale > 200.0);

        for (view, title) in [
            ("connect", "Connect an agent"),
            ("settings", "Appearance"),
            ("first-run", "Prerequisites"),
            ("confirm", "Allow download"),
            ("update-apply", "Cancel"),
        ] {
            let visible = visible_text(view);
            assert!(
                visible.iter().any(|(label, rect)| {
                    label == title && (rect.center().x - size.x * 0.5).abs() < 580.0
                }),
                "{view} did not keep {title:?} in the middle of the window"
            );
        }
    }
}

#[test]
fn switching_workspaces_keeps_user_resized_windows() {
    let data = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let mut app = jobs_fixture(&ctx, data.path().into(), "running");
    let mut switch = |width, height, tab| {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, height));
        let mut input = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.inner_rect = Some(rect);
        viewport.monitor_size = Some(Vec2::new(3840.0, 2160.0));
        let output = ctx.run_ui(input, |ui| app.select_workspace(ui.ctx(), tab));
        output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .unwrap()
            .commands
            .iter()
            .find_map(|command| {
                if let egui::ViewportCommand::InnerSize(size) = command {
                    Some(*size)
                } else {
                    None
                }
            })
    };
    assert_eq!(switch(3840.0, 2160.0, WorkspaceTab::Models), None);
    assert_eq!(switch(3840.0, 2160.0, WorkspaceTab::Jobs), None);
    assert_eq!(
        switch(480.0, 365.0, WorkspaceTab::Models),
        Some(Vec2::new(1000.0, 680.0))
    );
    assert_eq!(
        switch(1000.0, 680.0, WorkspaceTab::Jobs),
        Some(Vec2::new(480.0, 365.0))
    );
    assert_eq!(
        switch(480.0, 365.0, WorkspaceTab::Models),
        Some(Vec2::new(1000.0, 680.0))
    );
    assert_eq!(switch(3440.0, 1440.0, WorkspaceTab::Jobs), None);
}

#[test]
fn settings_navigation_fits_on_both_sides_of_the_height_breakpoint() {
    let data = tempfile::tempdir().unwrap();
    let preference = egui::ThemePreference::Light;
    theme::save(Some(data.path()), preference).unwrap();
    let settings = cases(1.0).find(|case| case.screen == "settings").unwrap();
    for height in [SETTINGS_RAIL_MIN_HEIGHT - 1.0, SETTINGS_RAIL_MIN_HEIGHT] {
        let ctx = egui::Context::default();
        let mut draw = draw_screen("settings", preference, &ctx, data.path().into());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(660.0, height));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let _ = ctx.run_ui(input.clone(), |ui| draw(ui));
        let output = ctx.run_ui(input, |ui| draw(ui));
        let problems = geometry_problems(settings, screen, &output);
        assert!(
            problems.is_empty(),
            "At {height} points: {}",
            problems.join(", ")
        );
    }
}

#[test]
fn minimum_dialogs_scroll_to_the_last_detail_without_losing_actions() {
    let data = tempfile::tempdir().unwrap();
    let preference = egui::ThemePreference::Light;
    theme::save(Some(data.path()), preference).unwrap();
    for (screen, detail) in [
        (
            "confirm",
            "This download uses disk space on the render computer.",
        ),
        (
            "uninstall",
            "Your models, outputs, workflows, credentials, and ComfyUI folders will stay.",
        ),
    ] {
        let case = cases(1.25)
            .find(|case| case.screen == screen && case.size_name == "minimum")
            .unwrap();
        let ctx = egui::Context::default();
        let mut draw = draw_screen(screen, preference, &ctx, data.path().into());
        let screen_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, case.points);
        let mut input = egui::RawInput {
            screen_rect: Some(screen_rect),
            ..Default::default()
        };
        for index in 0..16 {
            input.time = Some(f64::from(index) * 0.1);
            if index == 3 {
                input.events = vec![
                    egui::Event::PointerMoved(egui::pos2(case.points.x / 2.0, 132.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -1200.0),
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                    },
                ];
            }
            let output = ctx.run_ui(input.clone(), |ui| draw(ui));
            input.events.clear();
            if index == 15 {
                assert!(
                    geometry_problems(case, screen_rect, &output).is_empty(),
                    "{screen} lost an action while scrolling"
                );
                let mut text = Vec::new();
                for shape in &output.shapes {
                    text_rects(
                        &shape.shape,
                        shape.clip_rect.intersect(screen_rect),
                        &mut text,
                    );
                }
                assert!(
                    text.into_iter().any(|(label, rect, clip)| label == detail
                        && clip.expand(1.5).contains_rect(rect)),
                    "{screen} did not scroll to its final detail"
                );
            }
        }
    }
}

struct MatrixCapture {
    cases: std::vec::IntoIter<Case>,
    current: Option<Case>,
    draw: Option<Box<dyn FnMut(&mut Ui)>>,
    resized: Option<Instant>,
    requested: bool,
    directory: PathBuf,
    preference: egui::ThemePreference,
    scale: f32,
    native_scale: f32,
    output: PathBuf,
    manifest: std::fs::File,
    full_size: bool,
}

impl eframe::App for MatrixCapture {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        self.native_scale = input.viewport().native_pixels_per_point.unwrap_or(1.0);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint_after(Duration::from_millis(16));
        if self.current.is_none() {
            self.current = self.cases.next();
            let Some(case) = self.current else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            };
            ctx.memory_mut(|memory| memory.reset_areas());
            self.draw = Some(draw_screen(
                case.screen,
                self.preference,
                &ctx,
                self.directory.clone(),
            ));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                case.points * self.scale / self.native_scale,
            ));
            self.resized = Some(Instant::now());
            self.requested = false;
            return;
        }
        let case = self.current.unwrap();
        if let Some(screenshot) = ctx.input(|input| {
            input.events.iter().find_map(|event| {
                if let egui::Event::Screenshot { image, .. } = event {
                    Some(image.clone())
                } else {
                    None
                }
            })
        }) {
            let (width, height) = (screenshot.width() as u32, screenshot.height() as u32);
            let name = format!("{}-{}.png", case.screen, case.size_name);
            let path = self.output.join(&name);
            if self.full_size {
                image::save_buffer(
                    &path,
                    screenshot.as_raw(),
                    width,
                    height,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            } else {
                let factor = (420.0 / width as f32).min(250.0 / height as f32).min(1.0);
                let preview_width = (width as f32 * factor).round().max(1.0) as u32;
                let preview_height = (height as f32 * factor).round().max(1.0) as u32;
                let rgba = screenshot.as_raw();
                image::RgbaImage::from_fn(preview_width, preview_height, |x, y| {
                    let source_x = x * width / preview_width;
                    let source_y = y * height / preview_height;
                    let offset = ((source_y * width + source_x) * 4) as usize;
                    image::Rgba(rgba[offset..offset + 4].try_into().unwrap())
                })
                .save(path)
                .unwrap();
            }
            writeln!(
                self.manifest,
                "{},{},{},{},{},{},{},{}",
                case.screen,
                case.size_name,
                self.scale,
                (case.points.x * self.scale).round(),
                (case.points.y * self.scale).round(),
                width,
                height,
                ctx.pixels_per_point(),
            )
            .unwrap();
            self.current = None;
            return;
        }
        self.draw.as_mut().unwrap()(ui);
        let elapsed = self.resized.unwrap().elapsed();
        let actual = ctx.content_rect().size() * ctx.pixels_per_point();
        if !self.requested
            && elapsed >= Duration::from_millis(75)
            && ((actual - case.points * self.scale).abs().max_elem() < 2.0
                || elapsed >= Duration::from_millis(500))
        {
            self.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
    }
}

#[test]
#[ignore = "launch through tools/capture-responsive.ps1 on a private Windows desktop"]
fn capture_responsive_matrix() {
    let output = PathBuf::from(std::env::var_os("RB_RESPONSIVE_OUTPUT").unwrap());
    let scale = std::env::var("RB_RESPONSIVE_SCALE")
        .unwrap()
        .parse::<f32>()
        .unwrap()
        / 100.0;
    let preference = match std::env::var("RB_RESPONSIVE_THEME").unwrap().as_str() {
        "dark" => egui::ThemePreference::Dark,
        "light" => egui::ThemePreference::Light,
        _ => panic!("Choose dark or light."),
    };
    let screens = std::env::var("RB_RESPONSIVE_SCREENS").unwrap_or_default();
    let sizes = std::env::var("RB_RESPONSIVE_SIZES").unwrap_or_default();
    let mut cases = cases(scale)
        .filter(|case| {
            (screens.is_empty() || screens.split(',').any(|value| value == case.screen))
                && (sizes.is_empty() || sizes.split(',').any(|value| value == case.size_name))
        })
        .collect::<Vec<_>>();
    assert!(!cases.is_empty());
    let full_size = std::env::var_os("RB_RESPONSIVE_FULL_SIZE").is_some();
    let data = tempfile::tempdir().unwrap();
    let directory = data.path().to_path_buf();
    theme::save(Some(&directory), preference).unwrap();
    let manifest_path = output.join("sizes.csv");
    let manifest = if std::env::var_os("RB_RESPONSIVE_RESUME").is_some() && manifest_path.is_file()
    {
        let rows = std::fs::read_to_string(&manifest_path).unwrap();
        assert!(
            rows.ends_with('\n'),
            "The previous capture manifest ended mid-row."
        );
        let mut lines = rows.lines();
        let mut retained = vec![lines.next().expect("Capture manifest has a header.")];
        for row in lines {
            let fields: Vec<_> = row.split(',').collect();
            assert_eq!(fields.len(), 8, "Invalid capture manifest row.");
            let index = cases
                .iter()
                .position(|case| case.screen == fields[0] && case.size_name == fields[1]);
            if let Some(index) = index {
                let case = cases[index];
                let expected = case.points * scale;
                let values = [
                    scale.to_string(),
                    expected.x.round().to_string(),
                    expected.y.round().to_string(),
                ];
                let image = output.join(format!("{}-{}.png", case.screen, case.size_name));
                if fields[2..5] != values || !image.is_file() {
                    continue;
                }
                cases.remove(index);
            }
            retained.push(row);
        }
        if cases.is_empty() {
            return;
        }
        std::fs::write(&manifest_path, retained.join("\n") + "\n").unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&manifest_path)
            .unwrap()
    } else {
        let mut file = std::fs::File::create_new(manifest_path).unwrap();
        writeln!(
            file,
            "screen,size,scale,expected_width,expected_height,width,height,effective_scale"
        )
        .unwrap();
        file
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([480.0, 365.0])
            .with_active(false)
            .with_clamp_size_to_monitor_size(false),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        vsync: false,
        ..Default::default()
    };
    eframe::run_native(
        "Render Bridge resize fixture",
        options,
        Box::new(move |creation| {
            let mut window_scale = ui_scale::WindowScale::new(egui::Vec2::ZERO);
            window_scale.simulated_system_scale = Some(scale);
            creation.egui_ctx.add_plugin(window_scale);
            theme::configure_for(&creation.egui_ctx, preference, Some(&directory));
            for theme in [egui::Theme::Dark, egui::Theme::Light] {
                creation
                    .egui_ctx
                    .style_mut_of(theme, |style| style.animation_time = 0.0);
            }
            Ok(Box::new(MatrixCapture {
                cases: cases.into_iter(),
                current: None,
                draw: None,
                resized: None,
                requested: false,
                directory,
                preference,
                scale,
                native_scale: 1.0,
                output,
                manifest,
                full_size,
            }))
        }),
    )
    .unwrap();
}
