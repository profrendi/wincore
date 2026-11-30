//! Tema gelap modern + komponen (gaya v0.3, dirapikan).
use eframe::egui::{
    self, Color32, Pos2, Response, RichText, Rounding, Sense, Shape, Stroke, Ui, Vec2,
};
use std::collections::VecDeque;

pub const BG_MAIN: Color32 = Color32::from_rgb(15, 19, 27);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(19, 24, 35);
pub const BG_CARD: Color32 = Color32::from_rgb(24, 30, 44);
pub const BORDER: Color32 = Color32::from_rgb(42, 52, 74);
pub const CYAN: Color32 = Color32::from_rgb(56, 189, 248);
pub const PURPLE: Color32 = Color32::from_rgb(168, 85, 247);
pub const GREEN: Color32 = Color32::from_rgb(34, 197, 94);
pub const GREEN_BG: Color32 = Color32::from_rgb(20, 62, 42);
pub const RED: Color32 = Color32::from_rgb(248, 113, 113);
pub const RED_BG: Color32 = Color32::from_rgb(68, 28, 36);
pub const AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const AMBER_BG: Color32 = Color32::from_rgb(66, 48, 18);
pub const MUTED: Color32 = Color32::from_rgb(148, 163, 184);
pub const TEXT: Color32 = Color32::from_rgb(226, 232, 240);

fn stroke(w: f32, c: Color32) -> Stroke {
    Stroke::new(w, c)
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.window_fill = BG_MAIN;
    v.panel_fill = BG_MAIN;
    v.faint_bg_color = Color32::from_rgb(21, 27, 40);
    v.extreme_bg_color = Color32::from_rgb(11, 14, 21);
    v.widgets.noninteractive.bg_fill = BG_CARD;
    v.widgets.noninteractive.bg_stroke = stroke(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = stroke(1.0, TEXT);
    v.widgets.noninteractive.rounding = Rounding::same(8.0);
    v.widgets.inactive.bg_fill = Color32::from_rgb(31, 41, 60);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(31, 41, 60);
    v.widgets.inactive.bg_stroke = stroke(1.0, Color32::from_rgb(51, 65, 92));
    v.widgets.inactive.fg_stroke = stroke(1.0, TEXT);
    v.widgets.inactive.rounding = Rounding::same(6.0);
    v.widgets.hovered.bg_fill = Color32::from_rgb(42, 56, 82);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(42, 56, 82);
    v.widgets.hovered.bg_stroke = stroke(1.0, CYAN);
    v.widgets.hovered.fg_stroke = stroke(1.0, Color32::WHITE);
    v.widgets.hovered.rounding = Rounding::same(6.0);
    v.widgets.active.bg_fill = Color32::from_rgb(28, 78, 118);
    v.widgets.active.bg_stroke = stroke(1.0, CYAN);
    v.widgets.active.fg_stroke = stroke(1.0, Color32::WHITE);
    v.widgets.active.rounding = Rounding::same(6.0);
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 55);
    v.selection.stroke = stroke(1.0, CYAN);
    ctx.set_visuals(v);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 7.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.interaction.selectable_labels = false;
    ctx.set_style(style);
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::none()
        .fill(BG_CARD)
        .stroke(stroke(1.0, BORDER))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::same(14.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::none()
        .fill(bg)
        .stroke(stroke(1.0, fg.linear_multiply(0.55)))
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::symmetric(8.0, 2.5))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(fg));
        });
}

pub fn badge(ui: &mut Ui, on: bool, on_label: &str, off_label: &str) {
    if on {
        pill(ui, &format!("● {}", on_label), GREEN, GREEN_BG);
    } else {
        pill(ui, &format!("○ {}", off_label), RED, RED_BG);
    }
}

pub fn warn(ui: &mut Ui, label: &str) {
    pill(ui, &format!("▲ {}", label), AMBER, AMBER_BG);
}

pub fn admin_lock(ui: &mut Ui) {
    pill(ui, "🔒 Butuh Admin", AMBER, AMBER_BG);
}

pub fn toggle_switch(ui: &mut Ui, on: &mut bool, enabled: bool) -> Response {
    let size = Vec2::new(42.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(
        size,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if enabled && resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool(resp.id, *on);
        let r = rect.height() * 0.5;
        let mut bg = if *on {
            GREEN
        } else {
            Color32::from_rgb(55, 65, 85)
        };
        if !enabled {
            bg = bg.linear_multiply(0.4);
        }
        ui.painter().rect_filled(rect, Rounding::same(r), bg);
        let x = egui::lerp((rect.left() + r)..=(rect.right() - r), t);
        ui.painter()
            .circle_filled(Pos2::new(x, rect.center().y), r - 3.0, Color32::WHITE);
    }
    resp
}

/// Baris fitur: judul + deskripsi + status + saklar. `enabled`=false -> terkunci (mis. butuh Admin).
pub fn toggle_row(ui: &mut Ui, title: &str, desc: &str, value: &mut bool, enabled: bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 190.0).max(200.0);
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.label(RichText::new(title).strong().size(13.5).color(TEXT));
            ui.add(egui::Label::new(RichText::new(desc).size(11.5).color(MUTED)).wrap());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, value, enabled).changed() {
                changed = true;
            }
            ui.add_space(6.0);
            if enabled {
                badge(ui, *value, "AKTIF", "NONAKTIF");
            } else {
                admin_lock(ui);
            }
        });
    });
    changed
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(20.0)
            .strong()
            .color(Color32::WHITE),
    );
}

pub fn section(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).strong().size(14.5).color(TEXT));
}

pub fn muted(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(11.5).color(MUTED)).wrap());
}

pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).strong()).fill(Color32::from_rgb(20, 83, 128)))
}

pub fn danger_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(Color32::WHITE))
            .fill(Color32::from_rgb(153, 27, 27)),
    )
}

/// Grafik area bergerak 60 detik.
pub fn graph(
    ui: &mut Ui,
    title: &str,
    value: &str,
    sub: &str,
    hist: &VecDeque<f32>,
    color: Color32,
    h: f32,
) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong().size(12.5).color(color));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(value)
                        .strong()
                        .size(15.0)
                        .color(Color32::WHITE),
                );
            });
        });
        ui.label(RichText::new(sub).size(11.0).color(MUTED));
        let w = ui.available_width().max(120.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::same(6.0), Color32::from_rgb(12, 16, 24));
        let grid = Color32::from_rgba_unmultiplied(100, 116, 139, 38);
        for i in 1..4 {
            let y = rect.top() + rect.height() * i as f32 / 4.0;
            p.line_segment(
                [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                stroke(1.0, grid),
            );
        }
        let n = hist.len();
        if n >= 2 {
            let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 48);
            let pts: Vec<Pos2> = hist
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let x = rect.left() + rect.width() * i as f32 / (n - 1) as f32;
                    let y =
                        rect.bottom() - (v.clamp(0.0, 100.0) / 100.0) * (rect.height() - 4.0) - 2.0;
                    Pos2::new(x, y)
                })
                .collect();
            for w in pts.windows(2) {
                let b = rect.bottom() - 1.0;
                p.add(Shape::convex_polygon(
                    vec![w[0], w[1], Pos2::new(w[1].x, b), Pos2::new(w[0].x, b)],
                    fill,
                    Stroke::NONE,
                ));
            }
            p.add(Shape::line(pts, stroke(1.8, color)));
        }
        p.rect_stroke(rect, Rounding::same(6.0), stroke(1.0, BORDER));
    });
}

pub fn fmt_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
}
