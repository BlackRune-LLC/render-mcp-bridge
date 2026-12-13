use eframe::egui::{self, Event, Plugin, Vec2, ViewportId};

const MAX_PIXELS_PER_POINT: f32 = 2.25;
const AUTO_CONTENT_SIZE: Vec2 = Vec2::new(1200.0, 660.0);

pub(crate) fn auto_pixels_per_point(client_pixels: Vec2, system_scale: f32) -> f32 {
    let fit = (client_pixels / AUTO_CONTENT_SIZE).min_elem();
    // Sixteenth-point steps avoid rebuilding fonts for each pixel of a live resize.
    ((fit * 16.0).floor() / 16.0).clamp(system_scale, MAX_PIXELS_PER_POINT.max(system_scale))
}

pub(crate) fn install(ctx: &egui::Context, minimum: Vec2) {
    ctx.add_plugin(WindowScale::new(minimum));
}

pub(crate) struct WindowScale {
    root_minimum: Vec2,
    windows: egui::ViewportIdMap<WindowInput>,
    output_ratio: f32,
    #[cfg(test)]
    pub(crate) simulated_system_scale: Option<f32>,
}

#[derive(Default)]
struct WindowInput {
    client_rect_pixels: Option<egui::Rect>,
    system_scale: f32,
    backend_scale: f32,
    pixels_per_point: f32,
    keyboard_scale: Option<f32>,
    max_manual_scale: f32,
    pointer_pixels: Option<Vec2>,
}

impl WindowScale {
    pub(crate) fn new(root_minimum: Vec2) -> Self {
        Self {
            root_minimum,
            windows: Default::default(),
            output_ratio: 1.0,
            #[cfg(test)]
            simulated_system_scale: None,
        }
    }
}

impl Plugin for WindowScale {
    fn debug_name(&self) -> &'static str {
        "Render Bridge window scale"
    }

    fn setup(&mut self, ctx: &egui::Context) {
        // egui's global zoom would resize compact secondary windows along with the root.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
    }

    fn input_hook(&mut self, input: &mut egui::RawInput) {
        let Some(backend_scale) = input.viewport().native_pixels_per_point else {
            return;
        };
        let system_scale = backend_scale;
        #[cfg(test)]
        let system_scale = self.simulated_system_scale.unwrap_or(system_scale);
        self.windows
            .retain(|id, _| input.viewports.contains_key(id));
        let window = self.windows.entry(input.viewport_id).or_default();
        if let Some(rect) = input.screen_rect {
            window.client_rect_pixels = Some(rect * backend_scale);
        }
        let client_pixels = window
            .client_rect_pixels
            .map_or(Vec2::ZERO, |rect| rect.size());
        window.system_scale = system_scale;
        window.backend_scale = backend_scale;
        // The two child windows are Settings and agent confirmation.
        let minimum = if input.viewport_id == ViewportId::ROOT {
            self.root_minimum
        } else {
            Vec2::new(340.0, 330.0)
        };
        window.max_manual_scale = (client_pixels / minimum)
            .min_elem()
            .clamp(system_scale, MAX_PIXELS_PER_POINT.max(system_scale));
        let scale = window.keyboard_scale.map_or_else(
            || auto_pixels_per_point(client_pixels, system_scale),
            |factor| (factor * system_scale).min(window.max_manual_scale),
        );
        let ratio = backend_scale / scale;

        // The shared Context uses the current viewport's input density for drawing and
        // accessibility bounds. Winit still uses system points for native window commands.
        input
            .viewports
            .get_mut(&input.viewport_id)
            .unwrap()
            .native_pixels_per_point = Some(scale);
        input.screen_rect = window.client_rect_pixels.map(|rect| rect * (1.0 / scale));
        let mut pointer_changed = false;
        for event in &mut input.events {
            match event {
                Event::PointerMoved(pos) | Event::PointerButton { pos, .. } => {
                    window.pointer_pixels = Some(pos.to_vec2() * backend_scale);
                    *pos *= ratio;
                    pointer_changed = true;
                }
                Event::PointerGone => {
                    window.pointer_pixels = None;
                    pointer_changed = true;
                }
                Event::Touch { pos, .. } => *pos *= ratio,
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    ..
                } => *delta *= ratio,
                _ => {}
            }
        }
        if scale != window.pixels_per_point
            && !pointer_changed
            && let Some(pixels) = window.pointer_pixels
        {
            input
                .events
                .insert(0, Event::PointerMoved((pixels / scale).to_pos2()));
        }
        window.pixels_per_point = scale;
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        use egui::gui_zoom::kb_shortcuts::*;

        let ctx = ui.ctx();
        let Some(window) = self.windows.get_mut(&ctx.viewport_id()) else {
            self.output_ratio = 1.0;
            return;
        };
        self.output_ratio = window.pixels_per_point / window.backend_scale;
        if ctx.input_mut(|input| input.consume_shortcut(&ZOOM_RESET)) {
            if window.keyboard_scale.take().is_some() {
                ctx.request_repaint();
            }
            return;
        }
        let step = ctx.input_mut(|input| {
            if input.consume_shortcut(&ZOOM_IN) || input.consume_shortcut(&ZOOM_IN_SECONDARY) {
                0.1
            } else if input.consume_shortcut(&ZOOM_OUT) {
                -0.1
            } else {
                0.0
            }
        });
        if step != 0.0 {
            // Keep the existing keyboard zoom-out range for explicit user adjustments.
            let current = window.pixels_per_point / window.system_scale;
            let factor = (current + step).max(0.2);
            let effective = (factor * window.system_scale).min(window.max_manual_scale);
            if (effective - window.pixels_per_point).abs() > 0.001 {
                window.keyboard_scale = Some(factor);
                ctx.request_repaint();
            }
        }
    }

    fn output_hook(&mut self, output: &mut egui::FullOutput) {
        if let Some(ime) = &mut output.platform_output.ime {
            ime.rect = ime.rect * self.output_ratio;
            ime.cursor_rect = ime.cursor_rect * self.output_ratio;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_scale_is_monotonic_capped_and_respects_system_dpi() {
        for system in [1.0, 1.25, 1.5, 2.0, 2.5, 3.0] {
            let mut previous = system;
            for width in 400..=5200 {
                let size = Vec2::new(width as f32, width as f32 * 0.5625);
                let effective = auto_pixels_per_point(size, system);
                assert!(effective >= previous);
                assert!(effective >= system);
                assert!(effective <= MAX_PIXELS_PER_POINT.max(system));
                previous = effective;
            }
        }
        assert_eq!(auto_pixels_per_point(Vec2::new(3840.0, 360.0), 1.0), 1.0);
        assert_eq!(auto_pixels_per_point(Vec2::new(3840.0, 2160.0), 1.0), 2.25);
        assert_eq!(auto_pixels_per_point(Vec2::new(3840.0, 2160.0), 2.0), 2.25);
        assert_eq!(auto_pixels_per_point(Vec2::new(3440.0, 1440.0), 1.0), 2.125);
    }

    #[test]
    fn independent_viewports_keep_pointer_and_layout_in_the_same_units() {
        let mut plugin = WindowScale::new(Vec2::new(408.0, 360.0));
        let child = ViewportId::from_hash_of("settings");
        let mut native = egui::RawInput::default();
        native
            .viewports
            .entry(child)
            .or_default()
            .native_pixels_per_point = Some(1.5);
        native
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(1.0);
        native.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(3840.0, 2160.0),
        ));
        native
            .events
            .push(Event::PointerMoved(egui::pos2(225.0, 450.0)));
        let mut root_input = native.clone();
        plugin.input_hook(&mut root_input);
        assert_eq!(root_input.viewport().native_pixels_per_point, Some(2.25));
        assert_eq!(root_input.screen_rect.unwrap().height(), 960.0);
        assert_eq!(
            root_input.events,
            vec![Event::PointerMoved(egui::pos2(100.0, 200.0))]
        );

        let mut child_input = native.clone();
        child_input.viewport_id = child;
        child_input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(660.0, 560.0),
        ));
        child_input.events.clear();
        plugin.input_hook(&mut child_input);
        assert_eq!(child_input.viewport().native_pixels_per_point, Some(1.5));
        assert_eq!(child_input.screen_rect.unwrap().width(), 660.0);

        native.screen_rect = child_input.screen_rect;
        native.events.clear();
        plugin.input_hook(&mut native);
        assert_eq!(native.viewport().native_pixels_per_point, Some(1.0));
        assert_eq!(
            native.events,
            vec![Event::PointerMoved(egui::pos2(225.0, 450.0))]
        );
    }

    #[test]
    fn keyboard_zoom_preserves_auto_and_adjusts_only_the_active_window() {
        let ctx = egui::Context::default();
        install(&ctx, Vec2::new(408.0, 360.0));
        let root = ViewportId::ROOT;
        let child = ViewportId::from_hash_of("settings");
        let large = Vec2::new(3840.0, 2160.0);
        let compact = Vec2::new(660.0, 560.0);
        let render = |id, size, key| {
            let mut input = egui::RawInput {
                viewport_id: id,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            for id in [root, child] {
                let viewport = input.viewports.entry(id).or_default();
                viewport.native_pixels_per_point = Some(1.0);
                viewport.parent = (id == child).then_some(root);
            }
            if let Some(key) = key {
                let modifiers = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
                input.modifiers = modifiers;
                input.events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                });
            }
            ctx.run_ui(input, |_| {}).pixels_per_point
        };

        assert_eq!(render(root, large, Some(egui::Key::Plus)), 2.25);
        assert_eq!(render(root, Vec2::new(1800.0, 1000.0), None), 1.5);
        assert_eq!(render(child, compact, Some(egui::Key::Plus)), 1.0);
        assert_eq!(render(child, compact, None), 1.1);
        assert_eq!(render(root, large, None), 2.25);
        render(child, compact, Some(egui::Key::Num0));
        assert_eq!(render(child, compact, None), 1.0);
        render(root, compact, Some(egui::Key::Minus));
        assert_eq!(render(root, compact, None), 0.9);
        assert_eq!(render(child, compact, None), 1.0);
        render(root, compact, Some(egui::Key::Num0));
        assert_eq!(render(root, large, None), 2.25);
    }
}
