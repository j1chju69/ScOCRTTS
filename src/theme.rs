// =========================================================================
// 테마, 컬러 팔레트, 앱 아이콘/로고, 선명한 컬러 벡터 아이콘 유틸리티
// =========================================================================

use eframe::egui;

pub fn load_app_icon() -> Option<egui::IconData> {
    let icon_bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(icon_bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

pub fn load_app_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let icon_bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(icon_bytes).ok()?.into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture("scocrtts_brand_logo", color_image, egui::TextureOptions::LINEAR))
}

#[derive(Clone, Copy)]
pub struct ThemePalette {
    pub card_fill: egui::Color32,
    pub card_stroke: egui::Color32,
    pub footer_fill: egui::Color32,
    pub menu_fill: egui::Color32,
    pub status_fill: egui::Color32,

    pub brand_cyan: egui::Color32,
    pub brand_aqua: egui::Color32,
    pub brand_indigo: egui::Color32,
    pub brand_gold: egui::Color32,
    pub brand_text: egui::Color32,

    pub btn_open_bg: egui::Color32,
    pub btn_open_border: egui::Color32,
    pub btn_capture_bg: egui::Color32,
    pub btn_capture_border: egui::Color32,
    pub btn_play_bg: egui::Color32,
    pub btn_play_border: egui::Color32,
    pub btn_pause_bg: egui::Color32,
    pub btn_pause_border: egui::Color32,
    pub btn_cursor_bg: egui::Color32,
    pub btn_cursor_border: egui::Color32,
    pub btn_select_bg: egui::Color32,
    pub btn_select_border: egui::Color32,
    pub btn_stop_bg: egui::Color32,
    pub btn_stop_border: egui::Color32,

    pub badge_dict_bg: egui::Color32,
    pub badge_dict_fg: egui::Color32,
    pub badge_ver_bg: egui::Color32,
    pub badge_ver_fg: egui::Color32,

    pub font_btn_bg: egui::Color32,
    pub font_btn_border: egui::Color32,
    pub font_btn_fg: egui::Color32,

    pub accent_bar_top: egui::Color32,
    pub accent_bar_bottom: egui::Color32,
    pub progress_playing: egui::Color32,
    pub progress_paused: egui::Color32,
    pub progress_idle: egui::Color32,
    pub status_idle_dot: egui::Color32,
    pub status_ok_dot: egui::Color32,
    pub status_warn_dot: egui::Color32,
    pub status_busy_dot: egui::Color32,
}

impl ThemePalette {
    pub fn for_mode(dark_mode: bool) -> Self {
        if dark_mode {
            Self {
                card_fill: egui::Color32::from_rgb(21, 30, 49),
                card_stroke: egui::Color32::from_rgb(56, 82, 126),
                footer_fill: egui::Color32::from_rgb(13, 21, 38),
                menu_fill: egui::Color32::from_rgb(15, 23, 42),
                status_fill: egui::Color32::from_rgb(16, 25, 44),

                brand_cyan: egui::Color32::from_rgb(56, 189, 248),
                brand_aqua: egui::Color32::from_rgb(45, 212, 191),
                brand_indigo: egui::Color32::from_rgb(129, 140, 248),
                brand_gold: egui::Color32::from_rgb(251, 191, 36),
                brand_text: egui::Color32::from_rgb(241, 245, 249),

                btn_open_bg: egui::Color32::from_rgb(67, 56, 202),
                btn_open_border: egui::Color32::from_rgb(129, 140, 248),
                btn_capture_bg: egui::Color32::from_rgb(2, 132, 199),
                btn_capture_border: egui::Color32::from_rgb(56, 189, 248),
                btn_play_bg: egui::Color32::from_rgb(5, 150, 105),
                btn_play_border: egui::Color32::from_rgb(52, 211, 153),
                btn_pause_bg: egui::Color32::from_rgb(217, 119, 6),
                btn_pause_border: egui::Color32::from_rgb(251, 191, 36),
                btn_cursor_bg: egui::Color32::from_rgb(124, 58, 237),
                btn_cursor_border: egui::Color32::from_rgb(196, 181, 253),
                btn_select_bg: egui::Color32::from_rgb(13, 148, 136),
                btn_select_border: egui::Color32::from_rgb(94, 234, 212),
                btn_stop_bg: egui::Color32::from_rgb(220, 38, 38),
                btn_stop_border: egui::Color32::from_rgb(252, 165, 165),

                badge_dict_bg: egui::Color32::from_rgb(26, 48, 78),
                badge_dict_fg: egui::Color32::from_rgb(125, 211, 252),
                badge_ver_bg: egui::Color32::from_rgb(14, 116, 144),
                badge_ver_fg: egui::Color32::from_rgb(224, 242, 254),

                font_btn_bg: egui::Color32::from_rgb(35, 48, 82),
                font_btn_border: egui::Color32::from_rgb(129, 140, 248),
                font_btn_fg: egui::Color32::from_rgb(224, 231, 255),

                accent_bar_top: egui::Color32::from_rgb(56, 189, 248),
                accent_bar_bottom: egui::Color32::from_rgb(129, 140, 248),
                progress_playing: egui::Color32::from_rgb(16, 185, 129),
                progress_paused: egui::Color32::from_rgb(245, 158, 11),
                progress_idle: egui::Color32::from_rgb(56, 189, 248),
                status_idle_dot: egui::Color32::from_rgb(56, 189, 248),
                status_ok_dot: egui::Color32::from_rgb(52, 211, 153),
                status_warn_dot: egui::Color32::from_rgb(251, 191, 36),
                status_busy_dot: egui::Color32::from_rgb(167, 139, 250),
            }
        } else {
            Self {
                card_fill: egui::Color32::WHITE,
                card_stroke: egui::Color32::from_rgb(186, 208, 238),
                footer_fill: egui::Color32::from_rgb(226, 236, 250),
                menu_fill: egui::Color32::from_rgb(233, 241, 252),
                status_fill: egui::Color32::from_rgb(235, 242, 252),

                brand_cyan: egui::Color32::from_rgb(2, 132, 199),
                brand_aqua: egui::Color32::from_rgb(13, 148, 136),
                brand_indigo: egui::Color32::from_rgb(67, 56, 202),
                brand_gold: egui::Color32::from_rgb(180, 83, 9),
                brand_text: egui::Color32::from_rgb(15, 23, 42),

                btn_open_bg: egui::Color32::from_rgb(79, 70, 229),
                btn_open_border: egui::Color32::from_rgb(129, 140, 248),
                btn_capture_bg: egui::Color32::from_rgb(2, 132, 199),
                btn_capture_border: egui::Color32::from_rgb(56, 189, 248),
                btn_play_bg: egui::Color32::from_rgb(16, 185, 129),
                btn_play_border: egui::Color32::from_rgb(5, 150, 105),
                btn_pause_bg: egui::Color32::from_rgb(245, 158, 11),
                btn_pause_border: egui::Color32::from_rgb(217, 119, 6),
                btn_cursor_bg: egui::Color32::from_rgb(124, 58, 237),
                btn_cursor_border: egui::Color32::from_rgb(167, 139, 250),
                btn_select_bg: egui::Color32::from_rgb(13, 148, 136),
                btn_select_border: egui::Color32::from_rgb(45, 212, 191),
                btn_stop_bg: egui::Color32::from_rgb(225, 29, 72),
                btn_stop_border: egui::Color32::from_rgb(251, 113, 133),

                badge_dict_bg: egui::Color32::from_rgb(219, 234, 254),
                badge_dict_fg: egui::Color32::from_rgb(3, 105, 161),
                badge_ver_bg: egui::Color32::from_rgb(2, 132, 199),
                badge_ver_fg: egui::Color32::WHITE,

                font_btn_bg: egui::Color32::from_rgb(238, 242, 255),
                font_btn_border: egui::Color32::from_rgb(99, 102, 241),
                font_btn_fg: egui::Color32::from_rgb(55, 48, 163),

                accent_bar_top: egui::Color32::from_rgb(2, 132, 199),
                accent_bar_bottom: egui::Color32::from_rgb(79, 70, 229),
                progress_playing: egui::Color32::from_rgb(16, 185, 129),
                progress_paused: egui::Color32::from_rgb(245, 158, 11),
                progress_idle: egui::Color32::from_rgb(14, 165, 233),
                status_idle_dot: egui::Color32::from_rgb(2, 132, 199),
                status_ok_dot: egui::Color32::from_rgb(5, 150, 105),
                status_warn_dot: egui::Color32::from_rgb(217, 119, 6),
                status_busy_dot: egui::Color32::from_rgb(124, 58, 237),
            }
        }
    }
}

/// 앱 아이콘과 어울리는 선명한 모던 다크(미드나잇 네이비-시안) / 라이트(아이스 블루) 테마를 적용합니다.
pub fn apply_modern_theme(ctx: &egui::Context, dark_mode: bool) {
    let visuals = if dark_mode {
        let mut v = egui::Visuals::dark();
        v.panel_fill = egui::Color32::from_rgb(15, 22, 38);
        v.window_fill = egui::Color32::from_rgb(21, 30, 49);
        v.extreme_bg_color = egui::Color32::from_rgb(11, 17, 30);
        v.faint_bg_color = egui::Color32::from_rgb(24, 35, 58);

        v.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(21, 30, 49);
        v.widgets.noninteractive.bg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(50, 72, 110));
        v.widgets.noninteractive.fg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(232, 240, 250));
        v.widgets.noninteractive.rounding = egui::Rounding::same(9.0_f32);

        v.widgets.inactive.bg_fill = egui::Color32::from_rgb(31, 46, 76);
        v.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(31, 46, 76);
        v.widgets.inactive.bg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(62, 92, 138));
        v.widgets.inactive.fg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(235, 244, 255));
        v.widgets.inactive.rounding = egui::Rounding::same(9.0_f32);

        v.widgets.hovered.bg_fill = egui::Color32::from_rgb(42, 65, 106);
        v.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(42, 65, 106);
        v.widgets.hovered.bg_stroke =
            egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(56, 189, 248));
        v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
        v.widgets.hovered.rounding = egui::Rounding::same(9.0_f32);

        v.widgets.active.bg_fill = egui::Color32::from_rgb(2, 132, 199);
        v.widgets.active.weak_bg_fill = egui::Color32::from_rgb(2, 132, 199);
        v.widgets.active.bg_stroke =
            egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(125, 211, 252));
        v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
        v.widgets.active.rounding = egui::Rounding::same(9.0_f32);

        v.selection.bg_fill = egui::Color32::from_rgb(2, 132, 199);
        v.selection.stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(125, 211, 252));
        v.window_rounding = egui::Rounding::same(12.0_f32);
        v.menu_rounding = egui::Rounding::same(9.0_f32);
        v
    } else {
        let mut v = egui::Visuals::light();
        v.panel_fill = egui::Color32::from_rgb(238, 244, 252);
        v.window_fill = egui::Color32::WHITE;
        v.extreme_bg_color = egui::Color32::WHITE;
        v.faint_bg_color = egui::Color32::from_rgb(228, 238, 252);

        v.widgets.noninteractive.bg_fill = egui::Color32::WHITE;
        v.widgets.noninteractive.bg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(186, 208, 238));
        v.widgets.noninteractive.fg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(24, 34, 54));
        v.widgets.noninteractive.rounding = egui::Rounding::same(9.0_f32);

        v.widgets.inactive.bg_fill = egui::Color32::from_rgb(222, 235, 252);
        v.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(222, 235, 252);
        v.widgets.inactive.bg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(165, 194, 232));
        v.widgets.inactive.fg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(20, 32, 52));
        v.widgets.inactive.rounding = egui::Rounding::same(9.0_f32);

        v.widgets.hovered.bg_fill = egui::Color32::from_rgb(199, 223, 252);
        v.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(199, 223, 252);
        v.widgets.hovered.bg_stroke =
            egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(2, 132, 199));
        v.widgets.hovered.fg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(15, 23, 42));
        v.widgets.hovered.rounding = egui::Rounding::same(9.0_f32);

        v.widgets.active.bg_fill = egui::Color32::from_rgb(166, 212, 252);
        v.widgets.active.weak_bg_fill = egui::Color32::from_rgb(166, 212, 252);
        v.widgets.active.bg_stroke =
            egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(2, 132, 199));
        v.widgets.active.fg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(15, 23, 42));
        v.widgets.active.rounding = egui::Rounding::same(9.0_f32);

        v.selection.bg_fill = egui::Color32::from_rgb(2, 132, 199);
        v.selection.stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(3, 105, 161));
        v.window_rounding = egui::Rounding::same(12.0_f32);
        v.menu_rounding = egui::Rounding::same(9.0_f32);
        v
    };

    let mut style = (*ctx.style()).clone();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(11.0, 6.0);
    style.spacing.slider_width = 135.0;
    ctx.set_style(style);
}

pub fn format_with_commas(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 수평 컬러 그라데이션 바(푸터 상단/카드 악센트 라인 등)를 그립니다.
pub fn paint_gradient_h_line(
    painter: &egui::Painter,
    rect: egui::Rect,
    left_color: egui::Color32,
    mid_color: egui::Color32,
    right_color: egui::Color32,
) {
    let segments = 16;
    let seg_w = rect.width() / segments as f32;
    for i in 0..segments {
        let t = (i as f32 + 0.5) / segments as f32;
        let color = if t < 0.5 {
            lerp_color(left_color, mid_color, t * 2.0)
        } else {
            lerp_color(mid_color, right_color, (t - 0.5) * 2.0)
        };
        let r = egui::Rect::from_min_max(
            egui::pos2(rect.left() + i as f32 * seg_w, rect.top()),
            egui::pos2(rect.left() + (i + 1) as f32 * seg_w + 0.5, rect.bottom()),
        );
        painter.rect_filled(r, 0.0_f32, color);
    }
}

pub fn lerp_color(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    egui::Color32::from_rgba_unmultiplied(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()), mix(a.a(), b.a()))
}

// =========================================================================
// 해상도 독립적 컬러 벡터 아이콘 시스템 (이모지 깨짐 없는 선명한 아이콘)
// =========================================================================

pub mod icons {
    use super::lerp_color;
    use eframe::egui;

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum IconKind {
        OpenFolder,
        Capture,
        Play,
        Pause,
        Stop,
        CursorRead,
        SelectRead,
        Speaker,
        Speed,
        Volume,
        BookDict,
        Sun,
        Moon,
        Reset,
    }

    pub fn draw_icon(
        painter: &egui::Painter,
        rect: egui::Rect,
        kind: IconKind,
        primary: egui::Color32,
        accent: egui::Color32,
    ) {
        let c = rect.center();
        let s = rect.width().min(rect.height());
        let stroke = egui::Stroke::new((s * 0.10).max(1.3_f32), primary);
        let accent_stroke = egui::Stroke::new((s * 0.10).max(1.3_f32), accent);
        let p = |fx: f32, fy: f32| egui::pos2(c.x + fx * s, c.y + fy * s);

        match kind {
            IconKind::OpenFolder => {
                // 폴더 탭
                let tab = egui::Rect::from_min_max(p(-0.42, -0.32), p(-0.04, -0.10));
                painter.rect_filled(tab, egui::Rounding::same(1.8_f32), accent);
                // 폴더 본체
                let body = egui::Rect::from_min_max(p(-0.42, -0.18), p(0.42, 0.34));
                painter.rect_filled(body, egui::Rounding::same(2.2_f32), primary);
                // 내부 하이라이트 라인
                painter.line_segment([p(-0.34, -0.02), p(0.34, -0.02)], accent_stroke);
            }
            IconKind::Capture => {
                // 4모서리 뷰파인더 브래킷
                let d = 0.42_f32;
                let k = 0.19_f32;
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    painter.line_segment([p(sx * d, sy * d), p(sx * (d - k), sy * d)], accent_stroke);
                    painter.line_segment([p(sx * d, sy * d), p(sx * d, sy * (d - k))], accent_stroke);
                }
                // 중앙 초점 원
                painter.circle_filled(c, s * 0.15, primary);
            }
            IconKind::Play => {
                painter.add(egui::Shape::convex_polygon(
                    vec![p(-0.24, -0.34), p(0.36, 0.0), p(-0.24, 0.34)],
                    primary,
                    egui::Stroke::NONE,
                ));
            }
            IconKind::Pause => {
                let left = egui::Rect::from_min_max(p(-0.30, -0.34), p(-0.07, 0.34));
                let right = egui::Rect::from_min_max(p(0.07, -0.34), p(0.30, 0.34));
                painter.rect_filled(left, egui::Rounding::same(1.8_f32), primary);
                painter.rect_filled(right, egui::Rounding::same(1.8_f32), primary);
            }
            IconKind::Stop => {
                let box_r = egui::Rect::from_min_max(p(-0.28, -0.28), p(0.28, 0.28));
                painter.rect_filled(box_r, egui::Rounding::same(2.0_f32), primary);
            }
            IconKind::CursorRead => {
                // 텍스트 I-beam 커서 + 재생 삼각형 악센트
                painter.line_segment([p(-0.22, -0.34), p(0.02, -0.34)], stroke);
                painter.line_segment([p(-0.10, -0.34), p(-0.10, 0.34)], stroke);
                painter.line_segment([p(-0.22, 0.34), p(0.02, 0.34)], stroke);
                painter.add(egui::Shape::convex_polygon(
                    vec![p(0.08, -0.20), p(0.40, 0.0), p(0.08, 0.20)],
                    accent,
                    egui::Stroke::NONE,
                ));
            }
            IconKind::SelectRead => {
                // 점선 선택 박스 + 하단 강조 바
                let box_r = egui::Rect::from_min_max(p(-0.38, -0.30), p(0.38, 0.30));
                painter.rect_filled(
                    box_r,
                    egui::Rounding::same(2.0_f32),
                    egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 70),
                );
                painter.rect_stroke(box_r, egui::Rounding::same(2.0_f32), accent_stroke);
                painter.line_segment([p(-0.22, -0.06), p(0.22, -0.06)], stroke);
                painter.line_segment([p(-0.22, 0.12), p(0.08, 0.12)], stroke);
            }
            IconKind::Speaker => {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        p(-0.38, -0.14),
                        p(-0.16, -0.14),
                        p(0.06, -0.34),
                        p(0.06, 0.34),
                        p(-0.16, 0.14),
                        p(-0.38, 0.14),
                    ],
                    primary,
                    egui::Stroke::NONE,
                ));
                draw_arc(painter, p(0.04, 0.0), s * 0.20, -0.9, 0.9, accent_stroke);
                draw_arc(painter, p(0.04, 0.0), s * 0.34, -0.85, 0.85, accent_stroke);
            }
            IconKind::Speed => {
                // 속도계 게이지 호 + 바늘
                draw_arc(painter, p(0.0, 0.14), s * 0.36, -std::f32::consts::PI, 0.0, stroke);
                painter.line_segment([p(0.0, 0.14), p(0.24, -0.16)], accent_stroke);
                painter.circle_filled(p(0.0, 0.14), s * 0.09, accent);
            }
            IconKind::Volume => {
                let bars = [(-0.30_f32, 0.12_f32), (-0.08, 0.24), (0.14, 0.36), (0.34, 0.28)];
                for (i, (bx, bh)) in bars.iter().enumerate() {
                    let r = egui::Rect::from_min_max(p(*bx - 0.06, 0.32 - *bh * 1.4), p(*bx + 0.06, 0.32));
                    let col = if i < 2 { primary } else { accent };
                    painter.rect_filled(r, egui::Rounding::same(1.5_f32), col);
                }
            }
            IconKind::BookDict => {
                let left_p = egui::Rect::from_min_max(p(-0.40, -0.32), p(-0.02, 0.32));
                let right_p = egui::Rect::from_min_max(p(0.02, -0.32), p(0.40, 0.32));
                painter.rect_filled(left_p, egui::Rounding::same(1.8_f32), primary);
                painter.rect_filled(right_p, egui::Rounding::same(1.8_f32), accent);
                painter.line_segment([p(0.0, -0.32), p(0.0, 0.32)], egui::Stroke::new(1.2_f32, egui::Color32::WHITE));
            }
            IconKind::Sun => {
                painter.circle_filled(c, s * 0.20, primary);
                for i in 0..8 {
                    let ang = i as f32 * std::f32::consts::FRAC_PI_4;
                    let dx = ang.cos();
                    let dy = ang.sin();
                    painter.line_segment([p(dx * 0.28, dy * 0.28), p(dx * 0.42, dy * 0.42)], accent_stroke);
                }
            }
            IconKind::Moon => {
                painter.circle_filled(c, s * 0.32, primary);
                painter.circle_filled(p(0.14, -0.10), s * 0.27, accent);
            }
            IconKind::Reset => {
                draw_arc(painter, c, s * 0.30, -2.5, 2.2, stroke);
                painter.add(egui::Shape::convex_polygon(
                    vec![p(-0.38, -0.26), p(-0.14, -0.36), p(-0.20, -0.08)],
                    accent,
                    egui::Stroke::NONE,
                ));
            }
        }
    }

    fn draw_arc(
        painter: &egui::Painter,
        center: egui::Pos2,
        radius: f32,
        start_rad: f32,
        end_rad: f32,
        stroke: egui::Stroke,
    ) {
        let steps = 10;
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let a = start_rad + (end_rad - start_rad) * t;
            pts.push(egui::pos2(center.x + a.cos() * radius, center.y + a.sin() * radius));
        }
        painter.add(egui::Shape::line(pts, stroke));
    }

    pub fn inline_icon(
        ui: &mut egui::Ui,
        size: f32,
        kind: IconKind,
        primary: egui::Color32,
        accent: egui::Color32,
    ) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        draw_icon(ui.painter(), rect, kind, primary, accent);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn color_icon_button(
        ui: &mut egui::Ui,
        kind: IconKind,
        label: &str,
        bg_fill: egui::Color32,
        border_color: egui::Color32,
        text_color: egui::Color32,
        icon_primary: egui::Color32,
        icon_accent: egui::Color32,
        enabled: bool,
    ) -> egui::Response {
        let font_id = egui::FontId::proportional(13.0);
        let galley = ui.painter().layout_no_wrap(label.to_string(), font_id, text_color);
        let icon_sz = 16.0_f32;
        let pad_x = 11.0_f32;
        let gap = 6.0_f32;
        let desired_w = pad_x * 2.0 + icon_sz + gap + galley.size().x;
        let desired_h = 30.0_f32;

        let sense = if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(desired_w, desired_h), sense);

        let (fill, stroke_col, txt_col, ip, ia) = if !enabled {
            let dim_bg = ui.visuals().faint_bg_color;
            let dim_st = ui.visuals().widgets.noninteractive.bg_stroke.color;
            let dim_fg = ui.visuals().weak_text_color();
            (dim_bg, dim_st, dim_fg, dim_fg, dim_fg)
        } else if resp.is_pointer_button_down_on() {
            (
                lerp_color(bg_fill, egui::Color32::BLACK, 0.14),
                border_color,
                text_color,
                icon_primary,
                icon_accent,
            )
        } else if resp.hovered() {
            (
                lerp_color(bg_fill, egui::Color32::WHITE, 0.16),
                lerp_color(border_color, egui::Color32::WHITE, 0.35),
                egui::Color32::WHITE,
                icon_primary,
                icon_accent,
            )
        } else {
            (bg_fill, border_color, text_color, icon_primary, icon_accent)
        };

        if enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let painter = ui.painter();
        painter.rect(
            rect,
            egui::Rounding::same(9.0_f32),
            fill,
            egui::Stroke::new(1.1_f32, stroke_col),
        );
        // 상단 미세한 광택 하이라이트로 입체감 부여
        if enabled {
            let gloss = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 6.0, rect.top() + 1.5),
                egui::pos2(rect.right() - 6.0, rect.top() + 3.0),
            );
            painter.rect_filled(
                gloss,
                egui::Rounding::same(1.0_f32),
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 38),
            );
        }

        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + pad_x + icon_sz * 0.5, rect.center().y),
            egui::vec2(icon_sz, icon_sz),
        );
        draw_icon(painter, icon_rect, kind, ip, ia);

        let text_pos = egui::pos2(
            icon_rect.right() + gap,
            rect.center().y - galley.size().y * 0.5,
        );
        let final_galley = ui.painter().layout_no_wrap(
            label.to_string(),
            egui::FontId::proportional(13.0),
            txt_col,
        );
        painter.galley(text_pos, final_galley, txt_col);

        resp
    }
}
