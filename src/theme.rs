use egui::{Color32, CornerRadius, Stroke, Visuals};

pub const BG_DARK: Color32 = Color32::from_rgb(12, 14, 20);
pub const PANEL_DARK: Color32 = Color32::from_rgb(20, 24, 34);
pub const CARD_DARK: Color32 = Color32::from_rgb(27, 32, 46);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(45, 53, 74);
pub const ACCENT_PURPLE: Color32 = Color32::from_rgb(124, 92, 255);
pub const ACCENT_TEAL: Color32 = Color32::from_rgb(24, 196, 154);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 160, 184);

pub fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = PANEL_DARK;
    visuals.window_fill = BG_DARK;
    visuals.extreme_bg_color = BG_DARK;
    visuals.widgets.noninteractive.bg_fill = CARD_DARK;
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);
    visuals.widgets.inactive.bg_fill = CARD_DARK;
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 45, 64);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.bg_fill = ACCENT_PURPLE;
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.selection.bg_fill = ACCENT_PURPLE.linear_multiply(0.35);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    ctx.set_visuals(visuals);
}
