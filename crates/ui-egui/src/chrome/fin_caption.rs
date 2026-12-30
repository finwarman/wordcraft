//! ClassicKit caption geometry with OS close and resize handling left to the host.
use craft::ui::runtime::windows::{WindowAction, WindowHost};
use egui::{Color32, FontId, Rect, Sense, Stroke, Ui, UiBuilder, Vec2, pos2, vec2};

use crate::WordApp;
use crate::fin_theme::{color, palette};
use crate::theme_shared as shared;

const FULL_SEARCH_WIDTH: f32 = 240.0;
const TITLE_MIN_WIDTH: f32 = 80.0;
const TEXT_GAP: f32 = 8.0;

#[derive(Clone, Copy)]
enum CaptionGlyph {
    Close,
    Maximize,
    Restore,
    Minimize,
    Profile,
}

pub(super) fn show(ui: &mut Ui, app: &mut WordApp) {
    // A fixed-height caption needs no interactive widgets during the shell's measuring runs.
    if ui.is_sizing_pass() {
        ui.allocate_exact_size(vec2(ui.available_width(), shared::CAPTION_HEIGHT), Sense::hover());
        return;
    }
    let title = caption_title(app);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), shared::CAPTION_HEIGHT), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, title.as_str()));
    ui.scope_builder(UiBuilder::new().id_salt("classic_caption").max_rect(rect).accessibility_parent(response.id), |ui| paint(ui, app, rect));
}

fn paint(ui: &mut Ui, app: &mut WordApp, rect: Rect) {
    let Some(p) = palette(app.ui.theme) else { return };
    caption(ui.painter(), rect, p);
    let control = shared::CONTROL_HEIGHT;
    let gap = 2.0;
    let right = rect.right() - gap;
    let maximized = ui.ctx().input(|i| i.viewport().maximized == Some(true));
    let integrated = matches!(WindowHost::of(ui.ctx()).frame(), craft::ui::shell::Frame::Integrated(_));
    if integrated {
        for (index, name, glyph, action) in [
            (0, tl!("Close"), CaptionGlyph::Close, WindowAction::Close),
            (
                1,
                if maximized { tl!("Restore") } else { tl!("Maximize") },
                if maximized { CaptionGlyph::Restore } else { CaptionGlyph::Maximize },
                WindowAction::ToggleMaximize,
            ),
            (2, tl!("Minimize"), CaptionGlyph::Minimize, WindowAction::Minimize),
        ] {
            let at =
                Rect::from_min_size(pos2(right - control - index as f32 * (control + gap), rect.center().y - control / 2.0), Vec2::splat(control));
            if caption_button(ui, at, name, glyph, p) {
                let ctx = ui.ctx().clone();
                let _ = WindowHost::of(&ctx).act(ctx.viewport_id(), action);
            }
        }
    }
    let controls_start = if integrated { right - 3.0 * (control + gap) } else { right };
    let move_rect = Rect::from_min_max(rect.min, pos2(controls_start, rect.bottom()));
    let response = ui.interact(move_rect, ui.scope_id().with("classic_caption_move"), Sense::click_and_drag());
    if response.double_clicked() {
        let ctx = ui.ctx().clone();
        let _ = WindowHost::of(&ctx).act(ctx.viewport_id(), WindowAction::ToggleMaximize);
    }
    let title = caption_title(app);
    let profile = Rect::from_min_size(pos2(controls_start - control - gap, rect.center().y - control / 2.0), Vec2::splat(control));
    let mut leading = Rect::from_min_size(rect.min, vec2(5.0, rect.height()));
    if !app.ui.backstage {
        let leading_room = Rect::from_min_max(rect.min + vec2(5.0, 0.0), pos2(profile.left() - TEXT_GAP, rect.bottom()));
        ui.scope_builder(UiBuilder::new().id_salt("classic_caption_leading").max_rect(leading_room), |ui| {
            ui.horizontal_centered(|ui| {
                leading = super::title_bar::classic_leading(app, ui).unwrap_or(leading);
            });
        });
    }
    if caption_button(ui, profile, tl!("User profile"), CaptionGlyph::Profile, p) {
        let _ = app.run("ui.backstage", serde_json::json!({"value":true,"page":"options","pane":"general"}));
    }
    let mut title_end = profile.left() - TEXT_GAP;
    let mut search_rect = Rect::NOTHING;
    let available = title_end - leading.right() - TEXT_GAP;
    let compact_width = control + gap;
    if available >= compact_width {
        let compact = available < FULL_SEARCH_WIDTH + TITLE_MIN_WIDTH + TEXT_GAP;
        let width = if compact { compact_width } else { FULL_SEARCH_WIDTH };
        let search = Rect::from_min_max(pos2(title_end - width, rect.top()), pos2(title_end, rect.bottom()));
        search_rect = search;
        ui.scope_builder(UiBuilder::new().id_salt("classic_caption_search").max_rect(search), |ui| {
            ui.horizontal_centered(|ui| {
                super::search::show(app, ui, compact);
            });
        });
        title_end = search.left() - TEXT_GAP;
    }
    let free = Rect::from_min_max(
        pos2(leading.right() + TEXT_GAP, rect.top()),
        pos2(title_end.min(rect.left() + rect.width() * shared::CAPTION_GRADIENT_MIDDLE / 100.0), rect.bottom()),
    );
    if free.width() > TITLE_MIN_WIDTH {
        let label = egui::RichText::new(title).font(FontId::proportional(12.0)).color(color(p.title_ink));
        let out = ui
            .push_id("classic_caption_title", |ui| ui.put(free, egui::Button::new(label).frame(false).truncate().sense(Sense::click_and_drag())))
            .inner;
        if out.double_clicked() {
            let ctx = ui.ctx().clone();
            let _ = WindowHost::of(&ctx).act(ctx.viewport_id(), WindowAction::ToggleMaximize);
        } else if out.clicked() && app.has_document() {
            let _ = app.run("file.rename", serde_json::json!({}));
        }
        out.on_hover_text(tl!("Rename Document"));
    }
    if integrated {
        native_drag(ui, move_rect, &[leading, search_rect, profile]);
    }
}

fn caption_button(ui: &mut Ui, rect: Rect, name: &str, glyph: CaptionGlyph, p: shared::Palette) -> bool {
    let key = match glyph {
        CaptionGlyph::Close => "caption_close",
        CaptionGlyph::Maximize | CaptionGlyph::Restore => "caption_zoom",
        CaptionGlyph::Minimize => "caption_minimize",
        CaptionGlyph::Profile => "caption_profile",
    };
    let response = ui.push_id(key, |ui| ui.put(rect, egui::Button::new("").fill(color(p.face)).corner_radius(0.0).stroke(Stroke::NONE))).inner;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let pressed = response.is_pointer_button_down_on();
    let (light, dark) = if pressed { (p.dark, p.light) } else { (p.light, p.dark) };
    let painter = ui.painter();
    painter.line_segment([rect.left_bottom(), rect.left_top()], Stroke::new(1.0, color(light)));
    painter.line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0, color(light)));
    painter.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, color(dark)));
    painter.line_segment([rect.right_bottom(), rect.left_bottom()], Stroke::new(1.0, color(dark)));
    let c = rect.center() + if pressed { Vec2::splat(1.0) } else { Vec2::ZERO };
    let stroke = Stroke::new(1.5, color(p.ink));
    match glyph {
        CaptionGlyph::Close => {
            painter.line_segment([c - vec2(4.0, 4.0), c + vec2(4.0, 4.0)], stroke);
            painter.line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], stroke);
        }
        CaptionGlyph::Maximize => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(9.0, 9.0)), 0.0, stroke, egui::StrokeKind::Inside);
        }
        CaptionGlyph::Restore => {
            painter.rect_stroke(Rect::from_center_size(c + vec2(1.5, -1.5), vec2(7.0, 7.0)), 0.0, stroke, egui::StrokeKind::Inside);
            painter.rect_filled(Rect::from_center_size(c + vec2(-1.5, 1.5), vec2(7.0, 7.0)), 0.0, color(p.face));
            painter.rect_stroke(Rect::from_center_size(c + vec2(-1.5, 1.5), vec2(7.0, 7.0)), 0.0, stroke, egui::StrokeKind::Inside);
        }
        CaptionGlyph::Profile => {
            painter.circle_filled(c - vec2(0.0, 3.0), 3.0, color(p.ink));
            painter.rect_filled(Rect::from_center_size(c + vec2(0.0, 4.0), vec2(10.0, 5.0)), 2.0, color(p.ink));
        }
        CaptionGlyph::Minimize => {
            painter.line_segment([c + vec2(-4.5, 3.0), c + vec2(4.5, 3.0)], Stroke::new(2.0, color(p.ink)));
        }
    }
    if response.has_focus() {
        painter.rect_stroke(rect.shrink(3.0), 0.0, Stroke::new(1.0, color(p.focus)), egui::StrokeKind::Inside);
    }
    let clicked = response.clicked();
    response.on_hover_text(name);
    clicked
}

fn caption(painter: &egui::Painter, rect: Rect, p: shared::Palette) {
    let split = rect.left() + rect.width() * shared::CAPTION_GRADIENT_START / 100.0;
    let middle = rect.left() + rect.width() * shared::CAPTION_GRADIENT_MIDDLE / 100.0;
    let start = color(p.navy);
    let end = color(p.blue);
    let mid = start.lerp_to_gamma(end, p.caption_blend / 100.0);
    painter.rect_filled(Rect::from_min_max(rect.min, pos2(split, rect.bottom())), 0.0, start);
    for (left, right, a, b) in [(split, middle, start, mid), (middle, rect.right(), mid, end)] {
        let mut mesh = egui::Mesh::default();
        for (at, ink) in [(pos2(left, rect.top()), a), (pos2(right, rect.top()), b), (pos2(right, rect.bottom()), b), (pos2(left, rect.bottom()), a)]
        {
            mesh.colored_vertex(at, ink);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
    }
    let tiles = (rect.width() / shared::CAPTION_GLITTER_PERIOD).ceil().clamp(0.0, 128.0) as usize;
    let mut mesh = egui::Mesh::default();
    for [x, y, w, h, alpha] in shared::CAPTION_GLITTER {
        let y = if *y < shared::CAPTION_HEIGHT / 2.0 { *y } else { rect.height() - shared::CAPTION_HEIGHT + y };
        let ink = Color32::from_white_alpha((shared::CAPTION_GLITTER_OPACITY * alpha * 255.0 / 10000.0).round() as u8);
        for tile in 0..tiles {
            let at = rect.min + vec2(tile as f32 * shared::CAPTION_GLITTER_PERIOD + x, y);
            mesh.add_colored_rect(Rect::from_min_size(at, vec2(*w, *h)), ink);
        }
    }
    painter.with_clip_rect(painter.clip_rect().intersect(rect)).add(egui::Shape::mesh(mesh));
}

fn caption_title(app: &WordApp) -> String {
    if app.has_document() {
        let state = if app.session.dirty {
            tl!("Edited")
        } else if app.session.path.is_some() {
            tl!("Saved")
        } else {
            tl!("Not saved")
        };
        format!("{} - {state}", app.title_stem())
    } else {
        "WordCraft".into()
    }
}

fn native_drag(ui: &Ui, band: Rect, excluded: &[Rect]) {
    let ctx = ui.ctx();
    let (down, dragging, origin) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.is_decidedly_dragging(), i.pointer.press_origin()));
    let id = ui.scope_id().with("classic_native_drag");
    if !down {
        ctx.data_mut(|data| data.insert_temp(id, false));
        return;
    }
    let sent = ctx.data(|data| data.get_temp::<bool>(id).unwrap_or(false));
    if sent || !dragging || !origin.is_some_and(|p| band.contains(p) && !excluded.iter().any(|r| r.contains(p))) {
        return;
    }
    let _ = WindowHost::of(ctx).act(ctx.viewport_id(), WindowAction::StartMove);
    ctx.data_mut(|data| data.insert_temp(id, true));
}
