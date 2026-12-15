use eframe::egui::*;
use std::f32::consts::{PI, TAU};
use std::hash::Hash;
pub type C = Color32;
/// Product shape roles, customized from the Material 3 shape scale.
pub mod shape {
    pub const ITEM: u8 = 8;
    pub const CARD: u8 = 16;
    pub const MENU: u8 = 16;
    pub const DIALOG: u8 = 28;
}
pub fn color(n: u32) -> C {
    C::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}
pub fn mix(a: C, b: C, f: f32) -> C {
    a.lerp_to_gamma(b, f.clamp(0., 1.))
}
pub fn box_at(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn center(at: Pos2, w: f32, h: f32) -> Rect {
    Rect::from_center_size(at, vec2(w, h))
}
pub fn smooth(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}
pub fn tween(c: &Context, id: impl Hash, target: bool, seconds: f32) -> f32 {
    if seconds <= 0. {
        return if target { 1. } else { 0. };
    }
    smooth(c.animate_bool_with_time(Id::new(id), target, seconds))
}
#[derive(Clone, Copy)]
pub struct Paint {
    pub paper: C,
    pub card: C,
    pub ink: C,
    pub dim: C,
    pub accent: C,
    pub selection: C,
    pub on: C,
    pub rail: C,
    pub container: C,
    pub danger: C,
    pub floating: C,
    pub outline: C,
    pub shadow: C,
    pub speed: f32,
    pub lang: usize,
}
impl Paint {
    pub fn new(dark: f32, weights: [f32; 3], lang: usize, speed: f32) -> Self {
        let palette = |a: [u32; 3]| {
            let [iris, mint, rose] = weights;
            let base = mix(
                color(a[0]),
                color(a[1]),
                mint / (iris + mint).max(f32::EPSILON),
            );
            mix(base, color(a[2]), rose)
        };
        let pair = |a: u32, b: u32| mix(color(a), color(b), dark);
        let accent = mix(
            palette([0x6045b5, 0x006b57, 0x9c335e]),
            palette([0xcbbaff, 0x78dfc1, 0xffb0cd]),
            dark,
        );
        let paper = mix(
            palette([0xf6f5fb, 0xf2f8f6, 0xfbf5f7]),
            palette([0x16141d, 0x101b19, 0x1d1419]),
            dark,
        );
        let card = mix(C::WHITE, palette([0x24222e, 0x1e2b28, 0x2d2128]), dark);
        let ink = pair(0x211e30, 0xf5f2fa);
        let dim = pair(0x605c6d, 0xcac5d3);
        let on = if dark >= 0.5 {
            color(0x201c2b)
        } else {
            C::WHITE
        };
        Self {
            paper,
            card,
            ink,
            dim,
            accent,
            on,
            selection: mix(card, accent, if dark > 0.5 { 0.29 } else { 0.21 }),
            rail: mix(card, accent, 0.10),
            container: mix(
                palette([0xe7e0ff, 0xd1f2e7, 0xffdfea]),
                palette([0x362e54, 0x173f36, 0x4f2a40]),
                dark,
            ),
            danger: pair(0xa41f39, 0xffb2bc),
            floating: mix(card, accent, if dark > 0.5 { 0.12 } else { 0.07 }),
            outline: mix(card, dim, if dark > 0.5 { 0.30 } else { 0.22 }),
            shadow: C::from_black_alpha(if dark > 0.5 { 76 } else { 30 }),
            speed,
            lang,
        }
    }
    pub fn tr(&self, labels: [&'static str; 4]) -> &'static str {
        labels[self.lang]
    }
}
pub fn font(size: f32, bold: bool) -> FontId {
    if bold {
        FontId::new(size, FontFamily::Name("strong".into()))
    } else {
        FontId::proportional(size)
    }
}
pub fn text(p: &Painter, at: Pos2, align: Align2, s: &str, size: f32, ink: C, bold: bool) {
    p.text(at, align, s, font(size, bold), ink);
}
pub fn line(p: &Painter, r: Rect, s: &str, size: f32, ink: C, bold: bool) {
    clipped_line(p, r, s, size, ink, bold);
}
pub fn clipped_line(p: &Painter, r: Rect, s: &str, size: f32, ink: C, bold: bool) -> bool {
    let mut job =
        text::LayoutJob::simple_singleline(s.replace(['\r', '\n'], " "), font(size, bold), ink);
    job.wrap = text::TextWrapping::truncate_at_width(r.width().max(1.));
    let g = p.layout_job(job);
    let cut = g.elided;
    p.galley(r.left_center() - vec2(0., g.size().y * 0.5), g, ink);
    cut
}
pub fn segment(p: &Painter, a: Pos2, b: Pos2, w: f32, ink: C) {
    let axis = (b - a).normalized().rot90() * w * 0.5;
    p.add(Shape::convex_polygon(
        vec![a + axis, b + axis, b - axis, a - axis],
        ink,
        Stroke::NONE,
    ));
    p.circle_filled(a, w * 0.5, ink);
    p.circle_filled(b, w * 0.5, ink);
}
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    Profiles,
    Settings,
    Sun,
    Moon,
    Refresh,
    Plus,
    Check,
    Switch,
    Edit,
    More,
    Trash,
    Close,
    Terminal,
    Desktop,
    Folder,
    Exit,
    Import,
    Back,
    Arrow,
    Motion,
    Tray,
    Palette,
    Globe,
    Clock,
    Bell,
    Grip,
    Up,
    Down,
}
pub fn glyph(p: &Painter, c: Pos2, kind: Glyph, size: f32, ink: C, turn: f32) {
    let s = size / 24.;
    let (sn, cs) = turn.sin_cos();
    let point = |x: f32, y: f32| c + s * vec2(x * cs - y * sn, x * sn + y * cs);
    let seg = |x, y, a, b| segment(p, point(x, y), point(a, b), 1.85 * s, ink);
    let stroke = Stroke::new(1.8 * s, ink);
    let dot = |x, y, r| {
        p.circle_filled(point(x, y), r * s, ink);
    };
    let circle = |x, y, r| {
        p.circle_stroke(point(x, y), r * s, stroke);
    };
    let arc = |x: f32, y: f32, r: f32, start: f32, end: f32| {
        p.add(Shape::line(
            (0..=32)
                .map(|i| {
                    let a = lerp(start..=end, i as f32 / 32.);
                    point(x + r * a.cos(), y + r * a.sin())
                })
                .collect(),
            stroke,
        ));
    };
    let outline = |x, y, w, h| {
        p.rect_stroke(
            center(point(x, y), w * s, h * s),
            3,
            stroke,
            StrokeKind::Middle,
        );
    };
    use Glyph::*;
    match kind {
        Profiles => {
            circle(-3., -4., 3.5);
            arc(-3., 9., 6.5, PI, TAU);
            arc(4., -4., 3.5, -1.2, 1.2);
            arc(4., 9., 6., -1.3, 0.)
        }
        Settings => {
            circle(0., 0., 3.);
            circle(0., 0., 8.);
            for i in 0..8 {
                let a = i as f32 * PI / 4.;
                let (x, y) = a.sin_cos();
                segment(
                    p,
                    point(x * 8., y * 8.),
                    point(x * 9.5, y * 9.5),
                    3.7 * s,
                    ink,
                )
            }
        }
        Sun => {
            circle(0., 0., 5.);
            for i in 0..8 {
                let (x, y) = (i as f32 * PI / 4.).sin_cos();
                seg(x * 8., y * 8., x * 10., y * 10.)
            }
        }
        Moon => {
            arc(0., 0., 9., 0.24, 4.46);
            arc(6.6, -6.6, 9., 1.32, 3.4)
        }
        Refresh => {
            arc(0., 0., 8., 0.35, 5.84);
            seg(7.5, -4., 7.5, -9.);
            seg(7.5, -4., 2.5, -4.)
        }
        Plus => {
            seg(-8., 0., 8., 0.);
            seg(0., -8., 0., 8.)
        }
        Check => {
            seg(-7., 0., -2., 5.);
            seg(-2., 5., 8., -6.)
        }
        Switch => {
            seg(-8., -4., 8., -4.);
            seg(4., -8., 8., -4.);
            seg(-8., 4., 8., 4.);
            seg(-8., 4., -4., 8.)
        }
        Edit => {
            seg(-8., 4., 5., -9.);
            seg(5., -9., 9., -5.);
            seg(9., -5., -4., 8.);
            seg(-4., 8., -9., 9.);
            seg(-9., 9., -8., 4.);
            seg(2., -6., 6., -2.)
        }
        More => {
            for i in [-6., 0., 6.] {
                dot(i, 0., 1.55)
            }
        }
        Trash => {
            seg(-8., -6., 8., -6.);
            seg(-3., -9., 3., -9.);
            seg(-6., -6., -5., 9.);
            seg(6., -6., 5., 9.);
            seg(-5., 9., 5., 9.);
            seg(-2., -2., -2., 5.);
            seg(2., -2., 2., 5.)
        }
        Close => {
            seg(-6., -6., 6., 6.);
            seg(-6., 6., 6., -6.)
        }
        Terminal => {
            seg(-8., -5., -2., 0.);
            seg(-2., 0., -8., 5.);
            seg(1., 6., 8., 6.)
        }
        Desktop => {
            outline(0., -2., 19., 14.);
            seg(0., 6., 0., 9.);
            seg(-4., 9., 4., 9.)
        }
        Folder => {
            outline(0., 1., 19., 14.);
            seg(-8., -7., -7., -9.);
            seg(-7., -9., -2., -9.);
            seg(-2., -9., 1., -6.)
        }
        Exit => {
            arc(0., 1., 8., -1., PI + 1.);
            seg(0., -10., 0., -1.)
        }
        Import => {
            seg(0., -9., 0., 4.);
            seg(-4., 0., 0., 4.);
            seg(4., 0., 0., 4.);
            seg(-8., 4., -8., 9.);
            seg(-8., 9., 8., 9.);
            seg(8., 4., 8., 9.)
        }
        Back | Arrow => {
            let k = if kind == Back { -1. } else { 1. };
            seg(-8., 0., 8., 0.);
            seg(2. * k, -6., 8. * k, 0.);
            seg(2. * k, 6., 8. * k, 0.)
        }
        Motion => {
            circle(3., 0., 6.);
            seg(-9., -4., -6., -4.);
            seg(-11., 0., -7., 0.);
            seg(-9., 4., -6., 4.)
        }
        Tray => {
            outline(0., 0., 19., 16.);
            seg(-9., 3., 9., 3.);
            dot(5., -2., 1.4)
        }
        Palette => {
            circle(0., 0., 9.);
            for (x, y) in [(-4., -2.), (0., -5.), (4., -2.), (-3., 3.)] {
                dot(x, y, 1.45);
            }
        }
        Globe => {
            circle(0., 0., 9.);
            seg(-9., 0., 9., 0.);
            p.add(Shape::ellipse_stroke(c, vec2(4., 9.) * s, stroke));
        }
        Clock => {
            circle(0., 0., 9.);
            seg(0., -5., 0., 0.);
            seg(0., 0., 4., 2.)
        }
        Bell => {
            arc(0., -2., 6., PI, TAU);
            seg(-6., -2., -8., 6.);
            seg(6., -2., 8., 6.);
            seg(-8., 6., 8., 6.);
            seg(-1., 9., 1., 9.)
        }
        Grip => {
            for x in [-2.5, 2.5] {
                for y in [-5., 0., 5.] {
                    dot(x, y, 1.35)
                }
            }
        }
        Up | Down => {
            let k = if kind == Up { -1. } else { 1. };
            seg(-5., -2. * k, 0., 3. * k);
            seg(0., 3. * k, 5., -2. * k)
        }
    }
}
pub fn hot(ui: &mut Ui, r: Rect, id: impl Hash, tip: &str, enabled: bool) -> Response {
    let id = ui.make_persistent_id(id);
    let response = ui.interact(
        r,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let response = if enabled && ui.is_enabled() {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    if !tip.is_empty() {
        response.on_hover_text(tip)
    } else {
        response
    }
}
pub fn focus(p: &Painter, r: Rect, response: &Response, d: Paint) {
    if response.has_focus() {
        p.rect_stroke(
            r.expand(2.),
            (r.height() / 2.) as u8,
            Stroke::new(2_f32, d.accent),
            StrokeKind::Outside,
        );
    }
}
pub fn button(
    ui: &mut Ui,
    d: Paint,
    r: Rect,
    id: impl Hash,
    g: Glyph,
    label: &str,
    tip: &str,
    bg: C,
    fg: C,
    enabled: bool,
) -> bool {
    let resp = hot(ui, r, id, tip, enabled);
    let fg = surface(ui, d, r, &resp, bg, fg, enabled);
    let p = ui.painter();
    let w = if label.is_empty() {
        0.
    } else {
        p.layout_no_wrap(label.into(), font(14., true), fg).size().x + 8.
    };
    let at = r.center() - vec2(w * 0.5, 0.);
    glyph(p, at, g, if label.is_empty() { 21. } else { 19. }, fg, 0.);
    if !label.is_empty() {
        text(
            p,
            at + vec2(17.5, 0.),
            Align2::LEFT_CENTER,
            label,
            14.,
            fg,
            true,
        );
    }
    enabled && resp.clicked()
}

pub fn surface(ui: &Ui, d: Paint, r: Rect, resp: &Response, bg: C, fg: C, enabled: bool) -> C {
    let hover = tween(
        ui.ctx(),
        (resp.id, "hover"),
        resp.hovered() && enabled,
        0.15 * d.speed,
    );
    let press = tween(
        ui.ctx(),
        (resp.id, "press"),
        resp.is_pointer_button_down_on() && enabled,
        0.1 * d.speed,
    );
    let layer = 0.08 * hover + 0.06 * press;
    let bg = if bg == C::TRANSPARENT {
        fg.gamma_multiply(layer)
    } else if enabled {
        mix(bg, fg, layer)
    } else {
        mix(d.paper, d.dim, 0.12)
    };
    let b = r.shrink(press);
    ui.painter()
        .rect_filled(b, (b.height() * 0.5 - press * 6.) as u8, bg);
    focus(ui.painter(), r, resp, d);
    if enabled {
        fg
    } else {
        mix(d.dim, d.paper, 0.22)
    }
}
pub fn pill(
    ui: &mut Ui,
    d: Paint,
    r: Rect,
    id: impl Hash,
    label: &str,
    bg: C,
    fg: C,
    enabled: bool,
) -> bool {
    let resp = hot(ui, r, id, "", enabled);
    let fg = surface(ui, d, r, &resp, bg, fg, enabled);
    text(
        ui.painter(),
        r.center(),
        Align2::CENTER_CENTER,
        label,
        14.,
        fg,
        true,
    );
    enabled && resp.clicked()
}
