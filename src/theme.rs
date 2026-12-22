use egui::{Color32, Context, Rounding, Stroke, Visuals};

pub const ACCENT: Color32 = Color32::from_rgb(16, 185, 129);
pub const BLUE: Color32 = Color32::from_rgb(59, 130, 246);
pub const PURPLE: Color32 = Color32::from_rgb(139, 92, 246);
pub const ORANGE: Color32 = Color32::from_rgb(245, 158, 11);
pub const RED: Color32 = Color32::from_rgb(239, 68, 68);

pub const PALETTE: [Color32; 10] = [
    Color32::from_rgb(59, 130, 246),
    Color32::from_rgb(139, 92, 246),
    Color32::from_rgb(236, 72, 153),
    Color32::from_rgb(245, 158, 11),
    Color32::from_rgb(16, 185, 129),
    Color32::from_rgb(239, 68, 68),
    Color32::from_rgb(14, 165, 233),
    Color32::from_rgb(168, 85, 247),
    Color32::from_rgb(234, 179, 8),
    Color32::from_rgb(20, 184, 166),
];

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hi: Color32,
    pub border: Color32,
    pub dim: Color32,
    pub text: Color32,
}

pub fn pal(dark: bool) -> Pal {
    if dark {
        Pal {
            bg: Color32::from_rgb(13, 15, 21),
            panel: Color32::from_rgb(19, 22, 31),
            card: Color32::from_rgb(25, 29, 40),
            card_hi: Color32::from_rgb(36, 41, 56),
            border: Color32::from_rgb(45, 51, 68),
            dim: Color32::from_rgb(140, 148, 168),
            text: Color32::from_rgb(230, 233, 240),
        }
    } else {
        Pal {
            bg: Color32::from_rgb(243, 245, 249),
            panel: Color32::from_rgb(255, 255, 255),
            card: Color32::from_rgb(255, 255, 255),
            card_hi: Color32::from_rgb(232, 236, 244),
            border: Color32::from_rgb(214, 219, 230),
            dim: Color32::from_rgb(105, 113, 133),
            text: Color32::from_rgb(25, 29, 40),
        }
    }
}

pub fn usage_color(pct: f32) -> Color32 {
    if pct > 0.9 {
        RED
    } else if pct > 0.75 {
        ORANGE
    } else {
        ACCENT
    }
}

pub fn apply(ctx: &Context, dark: bool) {
    let p = pal(dark);
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.card;
    v.faint_bg_color = if dark {
        Color32::from_rgb(21, 25, 35)
    } else {
        Color32::from_rgb(247, 249, 252)
    };
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_rounding = Rounding::same(12.0);
    v.menu_rounding = Rounding::same(10.0);
    v.selection.bg_fill = ACCENT.linear_multiply(0.30);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = BLUE;
    let r = Rounding::same(8.0);
    v.widgets.noninteractive.rounding = r;
    v.widgets.inactive.rounding = r;
    v.widgets.hovered.rounding = r;
    v.widgets.active.rounding = r;
    v.widgets.open.rounding = r;
    v.widgets.inactive.weak_bg_fill = p.card_hi;
    v.widgets.inactive.bg_fill = p.card_hi;
    v.widgets.hovered.weak_bg_fill = if dark {
        Color32::from_rgb(48, 55, 74)
    } else {
        Color32::from_rgb(220, 226, 238)
    };
    ctx.set_visuals(v);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    style.spacing.interact_size = egui::vec2(40.0, 34.0);
    style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
    style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
    style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::proportional(24.0));
    style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    style.spacing.scroll.bar_width = 8.0;
    ctx.set_style(style);
}

pub fn card_frame(dark: bool) -> egui::Frame {
    let p = pal(dark);
    egui::Frame::none()
        .fill(p.card)
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::same(14.0))
        .stroke(Stroke::new(1.0, p.border))
}
