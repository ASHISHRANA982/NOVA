use egui::{
    vec2, Align2, Button, Color32, CursorIcon, FontId, Rect, Response, RichText, Rounding, Sense,
    Stroke, Ui,
};

use crate::fsops::DriveInfo;
use crate::theme::*;
use crate::util;

pub fn nav_button(ui: &mut Ui, icon: &str, label: &str, active: bool, collapsed: bool) -> Response {
    let p = pal(ui.visuals().dark_mode);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let bg = if active {
        accent().linear_multiply(0.22)
    } else if resp.hovered() {
        p.card_hi
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active { accent() } else { p.text };
    let pt = ui.painter();
    pt.rect_filled(rect, Rounding::same(round()), bg);
    if active {
        pt.rect_filled(egui::Rect::from_min_size(rect.left_top() + vec2(0.0, 8.0), vec2(4.0, rect.height() - 16.0)), Rounding::same(2.0), accent());
    }
    pt.text(
        rect.left_center() + vec2(16.0, 0.0),
        Align2::LEFT_CENTER,
        icon,
        FontId::proportional(17.0),
        fg,
    );
    if !collapsed {
        pt.text(
            rect.left_center() + vec2(46.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(15.0),
            fg,
        );
    }
    resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label)
}

pub fn place_item(ui: &mut Ui, icon: &str, label: &str, active: bool) -> Response {
    let p = pal(ui.visuals().dark_mode);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    if active || resp.hovered() {
        ui.painter().rect_filled(
            rect,
            Rounding::same(8.0),
            if active { accent().linear_multiply(0.22) } else { p.card_hi },
        );
    }
    ui.painter().text(
        rect.left_center() + vec2(10.0, 0.0),
        Align2::LEFT_CENTER,
        icon,
        FontId::proportional(14.0),
        p.dim,
    );
    ui.painter().text(
        rect.left_center() + vec2(34.0, 0.0),
        Align2::LEFT_CENTER,
        util::truncate_middle(label, 22),
        FontId::proportional(13.5),
        p.text,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn small_title(ui: &mut Ui, text: &str) {
    let p = pal(ui.visuals().dark_mode);
    ui.add_space(6.0);
    ui.label(RichText::new(text.to_uppercase()).size(11.0).color(p.dim).strong());
}

pub fn drive_card(ui: &mut Ui, d: &DriveInfo, width: f32) -> Response {
    let p = pal(ui.visuals().dark_mode);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 88.0), Sense::click());
    let pt = ui.painter();
    pt.rect_filled(
        rect,
        Rounding::same(12.0),
        if resp.hovered() { p.card_hi } else { p.card },
    );
    pt.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, p.border));
    pt.text(
        rect.left_top() + vec2(16.0, 14.0),
        Align2::LEFT_TOP,
        "💾",
        FontId::proportional(26.0),
        BLUE,
    );
    pt.text(
        rect.left_top() + vec2(58.0, 14.0),
        Align2::LEFT_TOP,
        d.display(),
        FontId::proportional(14.5),
        p.text,
    );
    pt.text(
        rect.left_top() + vec2(58.0, 34.0),
        Align2::LEFT_TOP,
        &d.fs,
        FontId::proportional(11.0),
        p.dim,
    );
    let bar = Rect::from_min_size(rect.left_top() + vec2(16.0, 58.0), vec2(width - 32.0, 7.0));
    pt.rect_filled(bar, Rounding::same(4.0), p.border);
    let fill = Rect::from_min_size(bar.min, vec2(bar.width() * d.pct(), bar.height()));
    pt.rect_filled(fill, Rounding::same(4.0), usage_color(d.pct()));
    pt.text(
        rect.left_top() + vec2(16.0, 69.0),
        Align2::LEFT_TOP,
        format!("{} free of {}", util::human_size(d.free), util::human_size(d.total)),
        FontId::proportional(11.5),
        p.dim,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn folder_card(ui: &mut Ui, icon: &str, label: &str, width: f32) -> Response {
    let p = pal(ui.visuals().dark_mode);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 52.0), Sense::click());
    let pt = ui.painter();
    pt.rect_filled(
        rect,
        Rounding::same(10.0),
        if resp.hovered() { p.card_hi } else { p.card },
    );
    pt.rect_stroke(rect, Rounding::same(10.0), Stroke::new(1.0_f32, p.border));
    pt.text(
        rect.left_center() + vec2(16.0, 0.0),
        Align2::LEFT_CENTER,
        icon,
        FontId::proportional(20.0),
        ORANGE,
    );
    pt.text(
        rect.left_center() + vec2(50.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        p.text,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn stat_card(
    ui: &mut Ui,
    width: f32,
    icon: &str,
    title: &str,
    value: &str,
    sub: &str,
    color: Color32,
) {
    let p = pal(ui.visuals().dark_mode);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 78.0), Sense::hover());
    let pt = ui.painter();
    pt.rect_filled(rect, Rounding::same(12.0), p.card);
    pt.rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, p.border));
    let ib = Rect::from_min_size(rect.left_top() + vec2(14.0, 17.0), vec2(44.0, 44.0));
    pt.rect_filled(ib, Rounding::same(10.0), color.linear_multiply(0.18));
    pt.text(ib.center(), Align2::CENTER_CENTER, icon, FontId::proportional(20.0), color);
    pt.text(
        rect.left_top() + vec2(70.0, 12.0),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(12.0),
        p.dim,
    );
    pt.text(
        rect.left_top() + vec2(70.0, 28.0),
        Align2::LEFT_TOP,
        value,
        FontId::proportional(20.0),
        p.text,
    );
    pt.text(
        rect.left_top() + vec2(70.0, 55.0),
        Align2::LEFT_TOP,
        sub,
        FontId::proportional(11.0),
        p.dim,
    );
}

pub fn chip(ui: &mut Ui, text: &str, active: bool) -> Response {
    let p = pal(ui.visuals().dark_mode);
    ui.add(
        Button::new(RichText::new(text).size(13.0).color(if active { accent() } else { p.text }))
            .rounding(Rounding::same(14.0))
            .fill(if active { accent().linear_multiply(0.18) } else { Color32::TRANSPARENT })
            .stroke(Stroke::new(1.0_f32, if active { accent() } else { p.border })),
    )
}

pub fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled(
        enabled,
        Button::new(RichText::new(text).color(Color32::WHITE).strong())
            .fill(accent())
            .rounding(Rounding::same(10.0))
            .min_size(vec2(0.0, 32.0)),
    )
}

pub fn flat_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled(enabled, Button::new(text).frame(false))
}

/// Right/down chevron drawn with lines (no font glyph needed).
pub fn chevron(painter: &egui::Painter, rect: egui::Rect, open: bool, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.22;
    let pts = if open {
        vec![egui::pos2(c.x - s * 1.4, c.y - s * 0.7), egui::pos2(c.x, c.y + s * 0.8), egui::pos2(c.x + s * 1.4, c.y - s * 0.7)]
    } else {
        vec![egui::pos2(c.x - s * 0.7, c.y - s * 1.4), egui::pos2(c.x + s * 0.8, c.y), egui::pos2(c.x - s * 0.7, c.y + s * 1.4)]
    };
    painter.add(egui::Shape::line(pts, Stroke::new(1.8_f32, color)));
}

/// Small filled triangle (sort direction).
pub fn tri(painter: &egui::Painter, rect: egui::Rect, up: bool, color: Color32) {
    let c = rect.center();
    let s = 4.0;
    let pts = if up {
        vec![egui::pos2(c.x - s, c.y + s * 0.6), egui::pos2(c.x + s, c.y + s * 0.6), egui::pos2(c.x, c.y - s * 0.8)]
    } else {
        vec![egui::pos2(c.x - s, c.y - s * 0.6), egui::pos2(c.x + s, c.y - s * 0.6), egui::pos2(c.x, c.y + s * 0.8)]
    };
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}
