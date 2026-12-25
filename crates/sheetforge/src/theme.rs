//! SheetForge look: a blue-grey dark theme in the spirit of desktop CAD tools (and SolidCraft).

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Visuals};

pub const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub const PANEL: Color32 = hex(0x272b34);
pub const PANEL_HI: Color32 = hex(0x2f343e);
pub const PANEL_LO: Color32 = hex(0x1c1f26);
pub const BORDER: Color32 = hex(0x3f4552);
pub const TEXT: Color32 = hex(0xdee2e8);
pub const TEXT_DIM: Color32 = hex(0x949ba8);
pub const ACCENT: Color32 = hex(0x3a88ee);
pub const ACCENT_DIM: Color32 = hex(0x2a466e);
pub const BLUE: Color32 = hex(0x5e81ac);
pub const WARN: Color32 = hex(0xecaa46);
pub const ERR: Color32 = hex(0xf06460);
pub const OK: Color32 = hex(0x46be78);
pub const ORANGE: Color32 = hex(0xd08770);
pub const PURPLE: Color32 = hex(0xb48ead);

pub const CANVAS: Color32 = hex(0x2e3440);
pub const GRID_MINOR: Color32 = hex(0x353b46);
pub const GRID_MAJOR: Color32 = hex(0x3d434f);
pub const SHEET: Color32 = hex(0x343b49);
pub const SHEET_EDGE: Color32 = hex(0x66718a);
pub const SELECT: Color32 = hex(0x5c96ff);
pub const HOVER: Color32 = hex(0xe5e9f0);

/// Outlines of boxes and fields.
pub const EDGE: Color32 = hex(0x4a5262);
/// Behind what the pointer is on.
pub const HOVER_BG: Color32 = hex(0x363d4a);
/// The main button of a card.
pub const PRIMARY: Color32 = hex(0x3275cd);

// The Sketch tab (SolidCraft's values): greens for its tools, and the lines on the drawing.
pub const SK_FILL: Color32 = hex(0x118742);
pub const SK_LINE: Color32 = hex(0x128d45);
pub const SK_INK: Color32 = hex(0x46be78);
pub const SK_SOFT: Color32 = hex(0x1f3b2b);
/// A sketch line that can still move, and one that can't.
pub const SK_FREE: Color32 = hex(0x5c96ff);
pub const SK_FIXED: Color32 = hex(0xe8eaee);
pub const SK_CONSTRUCTION: Color32 = hex(0xa75d00);
pub const SK_DIM: Color32 = hex(0xaea2c7);
pub const SK_DRIVEN: Color32 = hex(0x897f9c);
pub const SK_GLYPH: Color32 = hex(0xc88278);
pub const SK_GLYPH_BG: Color32 = hex(0x2c323c);

pub const CUT_OUTER: Color32 = hex(0xd08770);
pub const CUT_HOLE: Color32 = hex(0xebcb8b);
pub const CUT_OPEN: Color32 = hex(0xb48ead);
pub const RAPID: Color32 = hex(0x5c6880);
pub const LEAD: Color32 = hex(0x8fbcbb);
pub const PIERCE: Color32 = hex(0xbf616a);

pub fn apply(ctx: &egui::Context) {
    let mut v = Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = PANEL_LO;
    v.faint_bg_color = PANEL_HI;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT_DIM;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(6);
    v.warn_fg_color = WARN;
    v.error_fg_color = ERR;
    let r = CornerRadius::same(5);
    v.window_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) };
    v.popup_shadow = v.window_shadow;
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.weak_bg_fill = PANEL;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.noninteractive.corner_radius = r;
    // Boxes to tick, slider rails and scroll handles: lighter than any panel, so an empty box shows.
    v.widgets.inactive.bg_fill = hex(0x4c576a);
    v.widgets.inactive.weak_bg_fill = PANEL_HI;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.corner_radius = r;
    v.widgets.hovered.bg_fill = HOVER_BG;
    v.widgets.hovered.weak_bg_fill = hex(0x3a4150);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, EDGE);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, hex(0xeceff4));
    v.widgets.hovered.corner_radius = r;
    v.widgets.active.bg_fill = ACCENT_DIM;
    v.widgets.active.weak_bg_fill = ACCENT_DIM;
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    v.widgets.active.fg_stroke = Stroke::new(2.0, hex(0xffffff));
    v.widgets.active.corner_radius = r;
    v.widgets.open.bg_fill = PANEL_HI;
    v.widgets.open.weak_bg_fill = PANEL_HI;
    v.widgets.open.corner_radius = r;
    // Dark regardless of the OS theme (Windows/KDE light mode would otherwise switch styles).
    ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v.clone());
    ctx.set_visuals_of(egui::Theme::Light, v);

    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 5.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.interact_size.y = 22.0;
        // Drop-down lists: room for every machine without scrolling (nothing says they scroll).
        s.spacing.combo_height = 360.0;
        s.spacing.window_margin = egui::Margin::same(10);
        s.text_styles = [
            (TextStyle::Heading, FontId::new(16.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
    });
}

pub fn layer_color(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

pub fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(text.to_uppercase()).small().strong().color(TEXT_DIM));
}

/// Add system fonts with wide symbol coverage as fallbacks (arrows, ⚠, ✔ …).
pub fn install_fallback_fonts(ctx: &egui::Context) {
    let candidates = [
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
        "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
        "C:\\Windows\\Fonts\\seguisym.ttf",
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/System/Library/Fonts/Apple Symbols.ttf",
    ];
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes, fam) in [
        ("plex", &include_bytes!("../assets/fonts/IBMPlexSans-Variable.ttf")[..], FontFamily::Proportional),
        ("plex-mono", &include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf")[..], FontFamily::Monospace),
    ] {
        fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_static(bytes)));
        fonts.families.entry(fam).or_default().insert(0, name.into());
    }
    // The web build can't read the device's fonts: use the bundled DejaVu Sans for symbols.
    #[cfg(target_arch = "wasm32")]
    {
        let name = "bundled-dejavu".to_string();
        fonts.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_static(sheetforge_core::text::BUNDLED_FONTS[0])));
        for fam in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(list) = fonts.families.get_mut(&fam) {
                list.push(name.clone());
            }
        }
    }
    for (i, path) in candidates.iter().enumerate() {
        if let Ok(bytes) = std::fs::read(path) {
            let name = format!("fallback{i}");
            fonts.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                if let Some(list) = fonts.families.get_mut(&fam) {
                    list.push(name.clone());
                }
            }
        }
    }
    ctx.set_fonts(fonts);
}
