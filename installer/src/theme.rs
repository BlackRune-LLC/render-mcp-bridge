use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Color32, Stroke, Theme, ThemePreference};
use serde::{Deserialize, Serialize};

use crate::setup;
use crate::{
    CAUTION, CREAM, ERROR, GREEN, INK, LIME, LINE, MARK_SHADE, MUTED, RAIL, RAIL_ACTIVE, RAIL_TEXT,
    SURFACE, VIOLET,
};

const PREFERENCE_FILE: &str = "appearance-theme";
const PLUGIN_FILE: &str = "appearance-palette.json";
const MAX_PLUGIN_BYTES: u64 = 16 * 1024;
const PLUGIN_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ColorRole {
    Background,
    Surface,
    Rail,
    Selection,
    RailText,
    Text,
    Muted,
    Border,
    Accent,
    Primary,
    Success,
    Warning,
    Error,
    Destructive,
    Logo,
}

impl ColorRole {
    pub(crate) const ALL: [Self; 15] = [
        Self::Background,
        Self::Surface,
        Self::Rail,
        Self::Selection,
        Self::RailText,
        Self::Text,
        Self::Muted,
        Self::Border,
        Self::Accent,
        Self::Primary,
        Self::Success,
        Self::Warning,
        Self::Error,
        Self::Destructive,
        Self::Logo,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Background => "Background",
            Self::Surface => "Panels and fields",
            Self::Rail => "Navigation",
            Self::Selection => "Selection",
            Self::RailText => "Navigation text",
            Self::Text => "Text",
            Self::Muted => "Secondary text",
            Self::Border => "Borders",
            Self::Accent => "Links and outlines",
            Self::Primary => "Primary actions",
            Self::Success => "Success",
            Self::Warning => "Warning",
            Self::Error => "Error text",
            Self::Destructive => "Destructive actions",
            Self::Logo => "Logo accent",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(try_from = "String", into = "String")]
struct HexColor([u8; 3]);

impl TryFrom<String> for HexColor {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let invalid = "Expected a color in #RRGGBB format.";
        let hex = value.strip_prefix('#').ok_or(invalid)?;
        if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid);
        }
        let number = u32::from_str_radix(hex, 16).map_err(|_| invalid)?;
        let [_, red, green, blue] = number.to_be_bytes();
        Ok(Self([red, green, blue]))
    }
}

impl From<HexColor> for String {
    fn from(color: HexColor) -> Self {
        let [r, g, b] = color.0;
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ThemePlugin {
    version: u32,
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    dark: BTreeMap<ColorRole, HexColor>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    light: BTreeMap<ColorRole, HexColor>,
}

impl Default for ThemePlugin {
    fn default() -> Self {
        Self {
            version: PLUGIN_VERSION,
            name: "Custom".into(),
            dark: BTreeMap::new(),
            light: BTreeMap::new(),
        }
    }
}

impl ThemePlugin {
    fn validate(&self) -> Result<(), String> {
        if self.version != PLUGIN_VERSION {
            return Err("This theme uses an unsupported format version.".into());
        }
        if self.name.trim().is_empty()
            || self.name.chars().count() > 64
            || self.name.chars().any(char::is_control)
        {
            return Err("Enter a theme name of 1 to 64 characters.".into());
        }
        Ok(())
    }

    pub(crate) fn set_color(&mut self, theme: Theme, role: ColorRole, rgb: [u8; 3]) {
        match theme {
            Theme::Dark => &mut self.dark,
            Theme::Light => &mut self.light,
        }
        .insert(role, HexColor(rgb));
    }

    pub(crate) fn color(&self, theme: Theme, role: ColorRole) -> Color32 {
        let colors = match theme {
            Theme::Dark => &self.dark,
            Theme::Light => &self.light,
        };
        match colors.get(&role).copied() {
            Some(HexColor([r, g, b])) => Color32::from_rgb(r, g, b),
            None => default_color(theme, role),
        }
    }
}

fn preference_directory(data_dir: Option<&Path>) -> Result<PathBuf, String> {
    match data_dir {
        Some(directory) if directory.is_absolute() => Ok(directory.to_path_buf()),
        Some(_) => Err("The Render Bridge data directory must be an absolute path.".into()),
        None => setup::data_dir(),
    }
}

pub fn load(data_dir: Option<&Path>) -> ThemePreference {
    let saved = preference_directory(data_dir)
        .ok()
        .and_then(|directory| fs::read_to_string(directory.join(PREFERENCE_FILE)).ok());
    match saved.as_deref().map(str::trim) {
        Some("light") => ThemePreference::Light,
        Some("system") => ThemePreference::System,
        _ => ThemePreference::Dark,
    }
}

pub fn save(data_dir: Option<&Path>, preference: ThemePreference) -> Result<(), String> {
    let directory = preference_directory(data_dir)?;
    let content = match preference {
        ThemePreference::Dark => b"dark\n".as_slice(),
        ThemePreference::Light => b"light\n",
        ThemePreference::System => b"system\n",
    };
    setup::create_private_dir(&directory)
        .and_then(|()| setup::atomic_write(&directory.join(PREFERENCE_FILE), content))
        .map_err(|_| {
            "Could not save the appearance preference. Check the data folder permissions.".into()
        })
}

fn read_plugin(path: &Path) -> Result<Option<ThemePlugin>, String> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Could not read the theme file.".into()),
    };
    if !metadata.is_file() || metadata.len() > MAX_PLUGIN_BYTES {
        return Err("Choose a regular JSON theme file of 16 KB or less.".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_PLUGIN_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| "Could not read the theme file.")?;
    if bytes.len() as u64 > MAX_PLUGIN_BYTES {
        return Err("Choose a JSON theme file of 16 KB or less.".into());
    }
    let plugin: ThemePlugin = serde_json::from_slice(&bytes)
        .map_err(|_| "Invalid theme JSON. Check the schema and #RRGGBB colors.")?;
    plugin.validate()?;
    Ok(Some(plugin))
}

pub(crate) fn load_plugin(data_dir: Option<&Path>) -> Result<Option<ThemePlugin>, String> {
    read_plugin(&preference_directory(data_dir)?.join(PLUGIN_FILE))
}

pub(crate) fn write_plugin(path: &Path, plugin: &ThemePlugin) -> Result<(), String> {
    plugin.validate()?;
    let mut bytes =
        serde_json::to_vec_pretty(plugin).map_err(|_| "Could not encode the theme file.")?;
    bytes.push(b'\n');
    setup::atomic_write(path, &bytes).map_err(|_| "Could not save the theme file.".into())
}

pub(crate) fn save_plugin(data_dir: Option<&Path>, plugin: &ThemePlugin) -> Result<(), String> {
    let directory = preference_directory(data_dir)?;
    setup::create_private_dir(&directory)
        .map_err(|_| "Could not open the Render Bridge data folder.")?;
    write_plugin(&directory.join(PLUGIN_FILE), plugin)
}

pub(crate) fn import_plugin(data_dir: Option<&Path>, path: &Path) -> Result<ThemePlugin, String> {
    let plugin = read_plugin(path)?.ok_or("The selected theme file is unavailable.")?;
    save_plugin(data_dir, &plugin)?;
    Ok(plugin)
}

pub(crate) fn reset_plugin(data_dir: Option<&Path>) -> Result<(), String> {
    match fs::remove_file(preference_directory(data_dir)?.join(PLUGIN_FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Could not reset the theme. Check the data folder permissions.".into()),
    }
}

#[cfg(test)]
fn configure(ctx: &egui::Context, preference: ThemePreference) {
    configure_with(ctx, preference, None);
}

pub fn configure_for(ctx: &egui::Context, preference: ThemePreference, data_dir: Option<&Path>) {
    configure_with(ctx, preference, load_plugin(data_dir).ok().flatten());
}

fn configure_with(ctx: &egui::Context, preference: ThemePreference, plugin: Option<ThemePlugin>) {
    ctx.options_mut(|options| options.fallback_theme = Theme::Dark);
    ctx.set_theme(preference);
    install_typefaces(ctx);
    apply_plugin(ctx, plugin);
}

fn title_family() -> egui::FontFamily {
    egui::FontFamily::Name("render-bridge-bold".into())
}

pub(crate) fn display_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, title_family())
}

pub(crate) fn strong(text: impl Into<String>, size: f32) -> egui::RichText {
    egui::RichText::new(text).font(display_font(size)).strong()
}

pub(crate) fn heading(ui: &mut egui::Ui, text: impl Into<String>, size: f32) -> egui::Response {
    ui.add(egui::Label::new(strong(text, size)).wrap())
}

fn install_typefaces(ctx: &egui::Context) {
    let id = egui::Id::new("render-bridge-typefaces");
    if ctx.data(|data| data.get_temp::<bool>(id)).unwrap_or(false) {
        return;
    }
    let mut fonts = egui::FontDefinitions::default();
    let mut body = fonts.families[&egui::FontFamily::Proportional].clone();
    let mut bold = body.clone();
    if let Some((regular_path, bold_path)) = system_faces() {
        for (name, path, family) in [
            ("render-bridge-body", regular_path, &mut body),
            ("render-bridge-display", bold_path, &mut bold),
        ] {
            if let Some(bytes) = read_platform_face(&path) {
                fonts
                    .font_data
                    .insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
                family.insert(0, name.into());
            }
        }
    }
    fonts.families.insert(egui::FontFamily::Proportional, body);
    fonts.families.insert(title_family(), bold);
    ctx.set_fonts(fonts);
    ctx.data_mut(|data| data.insert_temp(id, true));
}

fn read_platform_face(path: &Path) -> Option<Vec<u8>> {
    const MAX_FONT_BYTES: u64 = 8 * 1024 * 1024;
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FONT_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_FONT_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FONT_BYTES || ab_glyph::FontRef::try_from_slice(&bytes).is_err() {
        return None;
    }
    Some(bytes)
}

#[cfg(windows)]
fn system_faces() -> Option<(PathBuf, PathBuf)> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;

    let mut buffer = [0u16; 260];
    // The API writes at most the number of elements in the slice.
    let length = unsafe { GetWindowsDirectoryW(Some(&mut buffer)) } as usize;
    if length == 0 || length >= buffer.len() {
        return None;
    }
    let directory = PathBuf::from(OsString::from_wide(&buffer[..length])).join("Fonts");
    Some((
        directory.join("segoeui.ttf"),
        directory.join("segoeuib.ttf"),
    ))
}

#[cfg(not(windows))]
fn system_faces() -> Option<(PathBuf, PathBuf)> {
    let (directory, body, bold) = if cfg!(target_os = "macos") {
        (
            "/System/Library/Fonts/Supplemental",
            "Arial.ttf",
            "Arial Bold.ttf",
        )
    } else {
        (
            "/usr/share/fonts/truetype/dejavu",
            "DejaVuSans.ttf",
            "DejaVuSans-Bold.ttf",
        )
    };
    let directory = Path::new(directory);
    Some((directory.join(body), directory.join(bold)))
}

pub(crate) fn apply_plugin(ctx: &egui::Context, plugin: Option<ThemePlugin>) {
    let key = egui::Id::new(PLUGIN_FILE);
    let plugin = plugin.map(Arc::new);
    ctx.data_mut(|data| match &plugin {
        Some(plugin) => {
            data.insert_temp(key, Arc::clone(plugin));
        }
        None => data.remove::<Arc<ThemePlugin>>(key),
    });
    for theme in [Theme::Light, Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            let color = |role| resolve_color(theme, role, plugin.as_deref());
            style.spacing.item_spacing = egui::vec2(9.0, 9.0);
            style.text_styles.insert(
                egui::TextStyle::Heading,
                egui::FontId::new(21.0, title_family()),
            );
            style
                .text_styles
                .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
            style.text_styles.insert(
                egui::TextStyle::Button,
                egui::FontId::new(14.0, title_family()),
            );
            style.spacing.button_padding = egui::vec2(13.0, 8.0);
            style.visuals.override_text_color = Some(color(ColorRole::Text));
            style.visuals.weak_text_color = Some(color(ColorRole::Muted));
            style.visuals.hyperlink_color = color(ColorRole::Accent);
            style.visuals.panel_fill = color(ColorRole::Background);
            style.visuals.window_fill = color(ColorRole::Surface);
            style.visuals.window_stroke = Stroke::new(1.0_f32, color(ColorRole::Border));
            style.visuals.extreme_bg_color = color(ColorRole::Surface);
            style.visuals.faint_bg_color = color(ColorRole::Rail);
            style.visuals.warn_fg_color = color(ColorRole::Warning);
            style.visuals.error_fg_color = color(ColorRole::Error);
            style.visuals.selection.bg_fill = color(ColorRole::Selection);
            style.visuals.selection.stroke =
                Stroke::new(1.0_f32, on_fill(color(ColorRole::Selection)));
            let widgets = &mut style.visuals.widgets;
            for state in [
                &mut widgets.noninteractive,
                &mut widgets.inactive,
                &mut widgets.open,
            ] {
                state.bg_stroke = Stroke::new(1.0_f32, color(ColorRole::Border));
                state.bg_fill = color(ColorRole::Surface);
                state.weak_bg_fill = color(ColorRole::Surface);
            }
            style.visuals.widgets.hovered.bg_stroke =
                Stroke::new(1.0_f32, color(ColorRole::Accent));
            style.visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, color(ColorRole::Accent));
            for state in [
                &mut style.visuals.widgets.hovered,
                &mut style.visuals.widgets.active,
            ] {
                state.bg_fill = color(ColorRole::Selection);
                state.weak_bg_fill = color(ColorRole::Selection);
            }
            for state in [
                &mut style.visuals.widgets.inactive,
                &mut style.visuals.widgets.hovered,
                &mut style.visuals.widgets.active,
                &mut style.visuals.widgets.open,
            ] {
                state.corner_radius = egui::CornerRadius::same(12);
            }
        });
    }
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

pub fn color(ctx: &egui::Context, role: Color32) -> Color32 {
    let semantic = match role {
        RAIL => ColorRole::Rail,
        RAIL_ACTIVE => ColorRole::Selection,
        RAIL_TEXT => ColorRole::RailText,
        CREAM => ColorRole::Background,
        SURFACE => ColorRole::Surface,
        INK => ColorRole::Text,
        LINE => ColorRole::Border,
        MUTED => ColorRole::Muted,
        VIOLET => ColorRole::Accent,
        LIME => ColorRole::Primary,
        MARK_SHADE => ColorRole::Logo,
        GREEN => ColorRole::Success,
        CAUTION => ColorRole::Warning,
        ERROR => ColorRole::Error,
        _ => return role,
    };
    current_color(ctx, semantic)
}

pub fn destructive_fill(ctx: &egui::Context) -> Color32 {
    current_color(ctx, ColorRole::Destructive)
}

pub fn primary_ink(ctx: &egui::Context) -> Color32 {
    let theme = ctx.theme();
    let fill = color(ctx, LIME);
    if fill != default_color(theme, ColorRole::Primary) {
        return on_fill(fill);
    }
    match theme {
        Theme::Dark => Color32::from_rgb(0x1c, 0x12, 0x00),
        Theme::Light => Color32::WHITE,
    }
}

pub fn on_fill(fill: Color32) -> Color32 {
    let [r, g, b, _] = fill.to_srgba_unmultiplied();
    let linear = |channel: u8| {
        let value = f32::from(channel) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    if luminance >= 0.179 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

fn current_color(ctx: &egui::Context, role: ColorRole) -> Color32 {
    let plugin = ctx.data(|data| data.get_temp::<Arc<ThemePlugin>>(egui::Id::new(PLUGIN_FILE)));
    resolve_color(ctx.theme(), role, plugin.as_deref())
}

fn resolve_color(theme: Theme, role: ColorRole, plugin: Option<&ThemePlugin>) -> Color32 {
    match plugin {
        Some(plugin) => plugin.color(theme, role),
        None => default_color(theme, role),
    }
}

fn default_color(theme: Theme, role: ColorRole) -> Color32 {
    use ColorRole::*;
    let (dark, light): (u32, u32) = match role {
        Background => (0x1b1e23, 0xeceff3),
        Surface => (0x2a2f37, 0xffffff),
        Rail => (0x22262d, 0xdde1e7),
        Selection => (0x54411d, 0xf6e2b8),
        RailText => (0xd3d6dc, 0x2f343c),
        Text => (0xf7f8fa, 0x1a1d21),
        Muted => (0xbcc1cb, 0x4a515c),
        Border => (0x5a626f, 0xb4bbc6),
        Accent | Logo => (0xffcb6b, 0x8a4f00),
        Primary => (0xf0a62c, 0xa35f00),
        Success => (0x7fdc9b, 0x17743a),
        Warning => (0xffd98a, 0x8a5a00),
        Error | Destructive => (0xff8f85, 0xb3261e),
    };
    let rgb = match theme {
        Theme::Dark => dark,
        Theme::Light => light,
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_platform_fonts_fall_back_to_the_default_faces() {
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), b"not a typeface").unwrap();
        assert!(read_platform_face(file.path()).is_none());
        file.as_file().set_len(8 * 1024 * 1024 + 1).unwrap();
        assert!(read_platform_face(file.path()).is_none());
    }

    #[test]
    fn defaults_match_the_approved_palettes() {
        for (mode, colors) in [
            (
                ThemePreference::Dark,
                [
                    0x1b1e23, 0x2a2f37, 0x22262d, 0x54411d, 0xd3d6dc, 0xf7f8fa, 0xbcc1cb, 0x5a626f,
                    0xffcb6b, 0xf0a62c, 0x7fdc9b, 0xffd98a, 0xff8f85,
                ],
            ),
            (
                ThemePreference::Light,
                [
                    0xeceff3, 0xffffff, 0xdde1e7, 0xf6e2b8, 0x2f343c, 0x1a1d21, 0x4a515c, 0xb4bbc6,
                    0x8a4f00, 0xa35f00, 0x17743a, 0x8a5a00, 0xb3261e,
                ],
            ),
        ] {
            let ctx = egui::Context::default();
            configure(&ctx, mode);
            for (role, rgb) in ColorRole::ALL.into_iter().zip(colors) {
                let [_, r, g, b] = u32::to_be_bytes(rgb);
                assert_eq!(
                    current_color(&ctx, role),
                    Color32::from_rgb(r, g, b),
                    "{mode:?} {role:?}"
                );
            }
        }
    }

    #[test]
    fn built_in_screen_text_meets_normal_text_contrast() {
        fn luminance(color: Color32) -> f64 {
            let linear = |channel| {
                let value = f64::from(channel) / 255.0;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
        }

        for (preference, expected_primary_ink) in [
            (ThemePreference::Dark, Color32::from_rgb(28, 18, 0)),
            (ThemePreference::Light, Color32::WHITE),
        ] {
            let ctx = egui::Context::default();
            configure(&ctx, preference);
            assert_eq!(primary_ink(&ctx), expected_primary_ink);
            let panel = color(&ctx, SURFACE);
            let background = color(&ctx, CREAM);
            let rail = color(&ctx, RAIL);
            let selection = color(&ctx, RAIL_ACTIVE);
            let action = color(&ctx, LIME);
            let destructive = destructive_fill(&ctx);
            let visuals = &ctx.global_style().visuals;
            let mut pairs = Vec::new();
            for (name, role) in [
                ("body", INK),
                ("help", MUTED),
                ("link", VIOLET),
                ("success", GREEN),
                ("warning", CAUTION),
                ("error", ERROR),
            ] {
                pairs.push((name, color(&ctx, role), panel));
                pairs.push((name, color(&ctx, role), background));
            }
            pairs.extend([
                ("navigation", color(&ctx, RAIL_TEXT), rail),
                ("selected control", color(&ctx, INK), selection),
                ("hint", visuals.weak_text_color(), visuals.extreme_bg_color),
                (
                    "muted stripe",
                    visuals.weak_text_color(),
                    visuals.faint_bg_color,
                ),
                ("panel field", visuals.text_color(), visuals.window_fill),
                ("primary action", primary_ink(&ctx), action),
                ("destructive action", on_fill(destructive), destructive),
            ]);
            for (name, text, fill) in pairs {
                let (text, fill) = (luminance(text), luminance(fill));
                let contrast = (text.max(fill) + 0.05) / (text.min(fill) + 0.05);
                assert!(
                    contrast >= 4.5,
                    "{preference:?} {name} contrast {contrast:.2}:1"
                );
            }
        }
    }

    #[test]
    fn local_plugin_persists_both_modes_and_reset_keeps_other_settings() {
        let fixture = tempfile::tempdir().unwrap();
        let data_dir = fixture.path().join("install");
        let other = fixture.path().join("other");
        let source = fixture.path().join("plugin.json");
        let mut plugin = ThemePlugin::default();
        plugin.set_color(Theme::Dark, ColorRole::Primary, [190, 110, 21]);
        plugin.set_color(Theme::Light, ColorRole::Background, [220, 242, 230]);
        write_plugin(&source, &plugin).unwrap();
        let active = import_plugin(Some(&data_dir), &source).unwrap();
        save(Some(&data_dir), ThemePreference::System).unwrap();

        assert_eq!(active, plugin);
        assert_eq!(load_plugin(Some(&data_dir)).unwrap(), Some(plugin));
        assert_eq!(load_plugin(Some(&other)).unwrap(), None);

        let ctx = egui::Context::default();
        configure_for(&ctx, load(Some(&data_dir)), Some(&data_dir));
        for (mode, role, expected) in [
            (Theme::Light, CREAM, Color32::from_rgb(220, 242, 230)),
            (Theme::Dark, LIME, Color32::from_rgb(190, 110, 21)),
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    system_theme: Some(mode),
                    ..Default::default()
                },
                |ctx| assert_eq!(color(ctx, role), expected),
            );
        }

        reset_plugin(Some(&data_dir)).unwrap();
        assert_eq!(load_plugin(Some(&data_dir)).unwrap(), None);
        assert_eq!(load(Some(&data_dir)), ThemePreference::System);
    }

    #[test]
    fn invalid_theme_imports_preserve_the_active_plugin() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("plugin.json");
        let installed_plugin = ThemePlugin::default();
        save_plugin(Some(fixture.path()), &installed_plugin).unwrap();
        for bad in [
            r#"{"version":2,"name":"test"}"#,
            r#"{"version":1,"name":"test","run":"unknown"}"#,
            r##"{"version":1,"name":"test","dark":{"primary":"#ff003344"}}"##,
            r##"{"version":1,"name":"test","dark":{"unknown":"#ff0033"}}"##,
        ] {
            fs::write(&source, bad).unwrap();
            assert!(import_plugin(Some(fixture.path()), &source).is_err());
            assert_eq!(
                load_plugin(Some(fixture.path())).unwrap(),
                Some(installed_plugin.clone())
            );
        }
        fs::write(&source, vec![b' '; MAX_PLUGIN_BYTES as usize + 1]).unwrap();
        assert!(import_plugin(Some(fixture.path()), &source).is_err());
    }

    #[test]
    fn filled_action_text_stays_legible_on_dark_and_bright_palettes() {
        assert_eq!(on_fill(Color32::from_rgb(0, 24, 23)), Color32::WHITE);
        assert_eq!(on_fill(Color32::from_rgb(200, 210, 250)), Color32::BLACK);
    }

    #[test]
    fn saves_each_theme_without_touching_the_installation_settings() {
        let fixture = tempfile::tempdir().unwrap();
        let data = fixture.path().join("selected-installation");
        let other = fixture.path().join("other-installation");
        std::fs::create_dir(&data).unwrap();
        let settings = data.join("settings.json");
        std::fs::write(&settings, b"fixture setup").unwrap();

        assert_eq!(load(Some(&data)), egui::ThemePreference::Dark);
        for preference in [
            egui::ThemePreference::Light,
            egui::ThemePreference::System,
            egui::ThemePreference::Dark,
        ] {
            save(Some(&data), preference).unwrap();
            assert_eq!(load(Some(&data)), preference);
            assert_eq!(load(Some(&other)), egui::ThemePreference::Dark);
            assert_eq!(std::fs::read(&settings).unwrap(), b"fixture setup");
        }
        std::fs::write(data.join(PREFERENCE_FILE), b"unknown").unwrap();
        assert_eq!(load(Some(&data)), egui::ThemePreference::Dark);
    }

    #[test]
    fn fixed_preference_takes_precedence_over_system_appearance() {
        let ctx = egui::Context::default();
        for (preference, system, selected) in [
            (egui::ThemePreference::Dark, Theme::Light, Theme::Dark),
            (egui::ThemePreference::Light, Theme::Dark, Theme::Light),
        ] {
            configure(&ctx, preference);
            let input = egui::RawInput {
                system_theme: Some(system),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| assert_eq!(ctx.theme(), selected));
        }
    }

    #[test]
    fn follows_system_theme_without_making_the_window_background_translucent() {
        let ctx = egui::Context::default();
        configure(&ctx, ThemePreference::System);
        assert_eq!(ctx.theme(), Theme::Dark);
        for theme in [Theme::Dark, Theme::Light] {
            let input = egui::RawInput {
                system_theme: Some(theme),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                assert_eq!(ctx.theme(), theme);
                assert_eq!(
                    color(ctx, CREAM),
                    default_color(theme, ColorRole::Background)
                );
                assert_eq!(color(ctx, CREAM).a(), 255);
                assert_eq!(color(ctx, SURFACE).a(), 255);
            });
        }
    }
}
