use egui::{Color32, Context, Rounding, Stroke, Visuals};

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering::Relaxed};

pub const ACCENTS: [(&str, Color32); 6] = [
    ("Emerald", Color32::from_rgb(16, 185, 129)),
    ("Ocean", Color32::from_rgb(59, 130, 246)),
    ("Violet", Color32::from_rgb(139, 92, 246)),
    ("Sunset", Color32::from_rgb(245, 158, 11)),
    ("Rose", Color32::from_rgb(236, 72, 153)),
    ("Cyan", Color32::from_rgb(6, 182, 212)),
];
static ACCENT_RGB: AtomicU32 = AtomicU32::new(0x10b981);
static BG_STYLE: AtomicU8 = AtomicU8::new(0);
static ROUND: AtomicU8 = AtomicU8::new(12);
static COMPACT: AtomicU8 = AtomicU8::new(0);

pub fn accent() -> Color32 {
    let v = ACCENT_RGB.load(Relaxed);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub fn round() -> f32 {
    ROUND.load(Relaxed) as f32
}
pub fn set_look(accent_idx: u8, bg: u8, round: u8, compact: bool) {
    let c = ACCENTS[(accent_idx as usize).min(ACCENTS.len() - 1)].1;
    ACCENT_RGB.store(((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32, Relaxed);
    BG_STYLE.store(bg, Relaxed);
    ROUND.store(round.clamp(4, 22), Relaxed);
    COMPACT.store(compact as u8, Relaxed);
}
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
    let bg_style = BG_STYLE.load(Relaxed);
    if dark && bg_style == 1 {
        return Pal {
            bg: Color32::from_rgb(15, 23, 42),
            panel: Color32::from_rgb(23, 32, 53),
            card: Color32::from_rgb(30, 41, 66),
            card_hi: Color32::from_rgb(42, 56, 88),
            border: Color32::from_rgb(51, 65, 96),
            dim: Color32::from_rgb(148, 163, 190),
            text: Color32::from_rgb(232, 237, 247),
        };
    }
    if dark && bg_style == 2 {
        return Pal {
            bg: Color32::from_rgb(0, 0, 0),
            panel: Color32::from_rgb(9, 9, 12),
            card: Color32::from_rgb(18, 18, 24),
            card_hi: Color32::from_rgb(32, 32, 42),
            border: Color32::from_rgb(40, 40, 52),
            dim: Color32::from_rgb(130, 134, 150),
            text: Color32::from_rgb(235, 237, 244),
        };
    }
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
        accent()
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
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.window_rounding = Rounding::same(round() + 2.0);
    v.menu_rounding = Rounding::same(round());
    v.window_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(90) };
    v.popup_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 6.0), blur: 18.0, spread: 0.0, color: Color32::from_black_alpha(80) };
    v.selection.bg_fill = accent().linear_multiply(0.30);
    v.selection.stroke = Stroke::new(1.0_f32, accent());
    v.hyperlink_color = BLUE;
    let r = Rounding::same((round() * 0.7).max(4.0));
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
    let compact = COMPACT.load(Relaxed) == 1;
    style.spacing.item_spacing = if compact { egui::vec2(7.0, 5.0) } else { egui::vec2(10.0, 8.0) };
    style.spacing.button_padding = if compact { egui::vec2(10.0, 4.0) } else { egui::vec2(14.0, 7.0) };
    style.spacing.interact_size = if compact { egui::vec2(36.0, 28.0) } else { egui::vec2(40.0, 34.0) };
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
        .rounding(Rounding::same(round()))
        .inner_margin(egui::Margin::same(14.0))
        .stroke(Stroke::new(1.0_f32, p.border))
        .shadow(egui::epaint::Shadow { offset: egui::vec2(0.0, 4.0), blur: 14.0, spread: 0.0, color: Color32::from_black_alpha(if dark { 70 } else { 18 }) })
}
