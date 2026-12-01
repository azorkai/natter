//! Colours, type and spacing. natter's own palette: graphite neutrals with a warm amber accent.

use egui::{Color32, FontData, FontDefinitions, FontFamily, RichText};

pub const REGULAR: f32 = 400.0;
pub const MEDIUM: f32 = 500.0;
pub const SEMIBOLD: f32 = 600.0;
pub const BOLD: f32 = 700.0;

pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;

pub const RAIL: f32 = 64.0;
pub const SIDEBAR: f32 = 252.0;
pub const AVATAR: f32 = 36.0;
pub const GUTTER: f32 = 52.0;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub rail: Color32,
    pub sidebar: Color32,
    pub sidebar_ink: Color32,
    pub sidebar_muted: Color32,
    pub sidebar_hover: Color32,
    pub sidebar_selected: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub border: Color32,
    pub hover: Color32,
    pub surface: Color32,
    pub accent: Color32,
    pub accent_ink: Color32,
    pub mention: Color32,
    pub link: Color32,
    pub code_bg: Color32,
    pub code_ink: Color32,
    pub quote_bar: Color32,
    pub mention_bg: Color32,
    pub reaction: Color32,
    pub reaction_mine: Color32,
    pub online: Color32,
    pub danger: Color32,
}

pub const AMBER: Color32 = Color32::from_rgb(0xf2, 0xa5, 0x41);

pub fn dark() -> Palette {
    Palette {
        dark: true,
        bg: Color32::from_rgb(0x17, 0x19, 0x1e),
        rail: Color32::from_rgb(0x0f, 0x11, 0x14),
        sidebar: Color32::from_rgb(0x1c, 0x1f, 0x26),
        sidebar_ink: Color32::from_rgb(0xe9, 0xeb, 0xf0),
        sidebar_muted: Color32::from_rgb(0x95, 0x9b, 0xaa),
        sidebar_hover: Color32::from_rgb(0x27, 0x2b, 0x34),
        sidebar_selected: Color32::from_rgb(0x3a, 0x30, 0x22),
        ink: Color32::from_rgb(0xe6, 0xe8, 0xee),
        muted: Color32::from_rgb(0x96, 0x9c, 0xab),
        faint: Color32::from_rgb(0x5d, 0x63, 0x70),
        border: Color32::from_rgb(0x2a, 0x2e, 0x37),
        hover: Color32::from_rgb(0x1e, 0x21, 0x28),
        surface: Color32::from_rgb(0x22, 0x25, 0x2d),
        accent: AMBER,
        accent_ink: Color32::from_rgb(0x1a, 0x14, 0x0a),
        mention: Color32::from_rgb(0xef, 0x5f, 0x5f),
        link: Color32::from_rgb(0x74, 0xb9, 0xff),
        code_bg: Color32::from_rgb(0x23, 0x27, 0x2f),
        code_ink: Color32::from_rgb(0xf0, 0xb8, 0x86),
        quote_bar: Color32::from_rgb(0x4a, 0x4f, 0x5c),
        mention_bg: Color32::from_rgba_unmultiplied(0xf2, 0xa5, 0x41, 0x2e),
        reaction: Color32::from_rgb(0x23, 0x27, 0x2f),
        reaction_mine: Color32::from_rgba_unmultiplied(0xf2, 0xa5, 0x41, 0x38),
        online: Color32::from_rgb(0x3f, 0xc2, 0x7d),
        danger: Color32::from_rgb(0xef, 0x5f, 0x5f),
    }
}

pub fn light() -> Palette {
    Palette {
        dark: false,
        bg: Color32::from_rgb(0xff, 0xff, 0xff),
        rail: Color32::from_rgb(0x23, 0x26, 0x2d),
        sidebar: Color32::from_rgb(0xf4, 0xf5, 0xf7),
        sidebar_ink: Color32::from_rgb(0x1f, 0x23, 0x2a),
        sidebar_muted: Color32::from_rgb(0x5f, 0x66, 0x74),
        sidebar_hover: Color32::from_rgb(0xe7, 0xe9, 0xed),
        sidebar_selected: Color32::from_rgb(0xfb, 0xe6, 0xc7),
        ink: Color32::from_rgb(0x1d, 0x21, 0x28),
        muted: Color32::from_rgb(0x5e, 0x65, 0x73),
        faint: Color32::from_rgb(0xa3, 0xa8, 0xb3),
        border: Color32::from_rgb(0xe3, 0xe5, 0xea),
        hover: Color32::from_rgb(0xf7, 0xf8, 0xfa),
        surface: Color32::from_rgb(0xf1, 0xf2, 0xf5),
        accent: Color32::from_rgb(0xd0, 0x80, 0x18),
        accent_ink: Color32::WHITE,
        mention: Color32::from_rgb(0xd6, 0x45, 0x45),
        link: Color32::from_rgb(0x1f, 0x6f, 0xd0),
        code_bg: Color32::from_rgb(0xf2, 0xf3, 0xf5),
        code_ink: Color32::from_rgb(0xb0, 0x4a, 0x14),
        quote_bar: Color32::from_rgb(0xd5, 0xd8, 0xde),
        mention_bg: Color32::from_rgba_unmultiplied(0xf2, 0xa5, 0x41, 0x40),
        reaction: Color32::from_rgb(0xf1, 0xf2, 0xf5),
        reaction_mine: Color32::from_rgba_unmultiplied(0xf2, 0xa5, 0x41, 0x40),
        online: Color32::from_rgb(0x2b, 0xa8, 0x63),
        danger: Color32::from_rgb(0xc9, 0x3a, 0x3a),
    }
}

pub fn palette(visuals: &egui::Visuals) -> Palette {
    if visuals.dark_mode {
        dark()
    } else {
        light()
    }
}

/// Fonts and widget styling for both themes.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Inter".into(),
        FontData::from_static(include_bytes!("../../assets/fonts/Inter.ttf")).into(),
    );
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "Inter".into());
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        let pal = palette(&style.visuals);
        style.spacing.item_spacing = egui::vec2(S2, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        style.interaction.selectable_labels = false;
        let v = &mut style.visuals;
        v.panel_fill = pal.bg;
        v.window_fill = pal.bg;
        v.window_stroke = egui::Stroke::new(1.0, pal.border);
        v.window_corner_radius = egui::CornerRadius::same(10);
        v.menu_corner_radius = egui::CornerRadius::same(8);
        v.hyperlink_color = pal.link;
        v.override_text_color = Some(pal.ink);
        v.weak_text_color = Some(pal.muted);
        v.extreme_bg_color = if pal.dark {
            Color32::from_rgb(0x1f, 0x22, 0x29)
        } else {
            Color32::WHITE
        };
        v.faint_bg_color = pal.surface;
        v.selection.bg_fill = pal
            .accent
            .gamma_multiply(if pal.dark { 0.45 } else { 0.30 });
        v.selection.stroke = egui::Stroke::new(1.0, pal.accent);
        v.text_cursor.stroke = egui::Stroke::new(2.0, pal.accent);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = egui::CornerRadius::same(6);
        }
        v.widgets.inactive.weak_bg_fill = pal.surface;
        v.widgets.inactive.bg_fill = pal.surface;
        v.widgets.hovered.weak_bg_fill = pal.hover;
        v.widgets.hovered.bg_fill = pal.hover;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, pal.border);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, pal.border);
        v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, pal.ink);
        v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, pal.ink);
    });
}

pub fn text(s: impl Into<String>, size: f32, weight: f32) -> RichText {
    RichText::new(s).size(size).variation(*b"wght", weight)
}

/// A stable colour per user for initials avatars.
pub fn avatar_color(id: &str) -> Color32 {
    const COLORS: [Color32; 8] = [
        Color32::from_rgb(0xd9, 0x7a, 0x4a),
        Color32::from_rgb(0x4f, 0x8f, 0xd6),
        Color32::from_rgb(0x5a, 0xa8, 0x6e),
        Color32::from_rgb(0xb0, 0x6a, 0xc9),
        Color32::from_rgb(0xc9, 0x5b, 0x7a),
        Color32::from_rgb(0x3f, 0xa3, 0xa3),
        Color32::from_rgb(0xc4, 0x9a, 0x2e),
        Color32::from_rgb(0x6c, 0x78, 0xd8),
    ];
    let h = id
        .bytes()
        .fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    COLORS[(h as usize) % COLORS.len()]
}

pub fn initials(name: &str) -> String {
    let mut parts = name.split_whitespace().filter_map(|w| w.chars().next());
    let a = parts.next().unwrap_or('?');
    match parts.next_back() {
        Some(b) => format!("{}{}", a.to_uppercase(), b.to_uppercase()),
        None => a.to_uppercase().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_and_colors() {
        assert_eq!(initials("Mara Velez"), "MV");
        assert_eq!(initials("jun"), "J");
        assert_eq!(initials("Tomás de la Okoro"), "TO");
        assert_eq!(initials(""), "?");
        assert_eq!(avatar_color("U1"), avatar_color("U1"));
    }
}
