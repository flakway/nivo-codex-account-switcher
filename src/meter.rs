use crate::store::State;

pub fn value(s: &State) -> Option<u64> {
    if !s.tray_percent {
        return None;
    }
    s.active()?.quota(s.five_tray).0.map(|q| q.left.min(100))
}

pub fn period(lang: usize, short: bool) -> &'static str {
    if short {
        ["5 ч", "5 h", "5 ore", "5 小时"][lang]
    } else {
        ["7 дн.", "7 days", "7 giorni", "7 天"][lang]
    }
}
pub fn tooltip(s: &State) -> String {
    let Some(p) = s.active() else {
        return "Nivo".into();
    };
    let name: String = p
        .title()
        .chars()
        .filter(|c| !c.is_control())
        .take(36)
        .collect();
    let mut label = format!("Nivo · {name}");
    if s.tray_percent
        && let Some(data) = &p.data
    {
        for (window, short) in [(data.short, true), (data.week, false)] {
            if let Some(q) = window {
                label.push_str(&format!(
                    "\n{}   {}%   {}",
                    period(s.lang, short),
                    q.left,
                    crate::view::date(Some(q))
                ));
            }
        }
    }
    label
}
// Rasterize only when the displayed value or warning state changes.
pub fn pixels(value: u64, low: bool) -> Vec<u8> {
    use ab_glyph::{Font, FontArc, PxScale, point};
    static FONT: std::sync::OnceLock<FontArc> = std::sync::OnceLock::new();
    let font = FONT.get_or_init(|| {
        std::fs::read(r"C:\Windows\Fonts\segoeuib.ttf")
            .ok()
            .and_then(|b| FontArc::try_from_vec(b).ok())
            .unwrap_or_else(|| FontArc::try_from_slice(epaint_default_fonts::HACK_REGULAR).unwrap())
    });
    let mut image = crate::logo_size(32);
    let bg = [
        if low { 255 } else { 165 },
        if low { 194 } else { 218 },
        if low { 118 } else { 240 },
    ];
    for pixel in image.chunks_exact_mut(4) {
        pixel[..3].copy_from_slice(&bg);
    }
    let n = value.min(100);
    let label = n.to_string();
    let mut glyphs = Vec::new();
    let mut total = 0;
    for ch in label.chars() {
        let scale = PxScale {
            x: match label.len() {
                3 => 16.,
                2 => 23.,
                _ => 28.,
            },
            y: 32.,
        };
        if let Some(g) = font.outline_glyph(
            font.glyph_id(ch)
                .with_scale_and_position(scale, point(0., 0.)),
        ) {
            total += g.px_bounds().width() as i32 + 1;
            glyphs.push(g);
        }
    }
    let mut left = (33 - total) / 2;
    for g in glyphs {
        let bounds = g.px_bounds();
        let top = (32 - bounds.height() as i32) / 2;
        g.draw(|x, y, a| {
            let (x, y) = (left + x as i32, top + y as i32);
            if (0..32).contains(&x) && (0..32).contains(&y) {
                let i = ((y * 32 + x) * 4) as usize;
                for (j, ink) in [9., 37., 50.].into_iter().enumerate() {
                    image[i + j] = (bg[j] as f32 * (1. - a) + ink * a) as u8;
                }
            }
        });
        left += bounds.width() as i32 + 1;
    }
    image
}
#[test]
fn tray_tracks_available_interval_and_unknown() {
    let mut s = crate::sample();
    assert_eq!(value(&s), None);
    s.tray_percent = true;
    assert_eq!(value(&s), Some(83));
    s.five_tray = true;
    assert_eq!(value(&s), Some(54));
    assert!(tooltip(&s).contains("54%"));
    assert!(tooltip(&s).contains("83%"));
    assert_ne!(pixels(15, true), pixels(15, false));
    s.profiles[0].data.as_mut().unwrap().short = None;
    assert_eq!(value(&s), Some(83));
    s.profiles[0].data = None;
    assert_eq!(value(&s), None);
    for v in 0..=100 {
        assert_eq!(pixels(v, false).len(), 32 * 32 * 4);
    }
    assert_ne!(pixels(0, true), pixels(100, false));
}
#[derive(PartialEq)]
pub struct Items {
    lang: usize,
    active: Option<u64>,
    profiles: Vec<(u64, String)>,
}
impl Items {
    pub fn from_state(s: &State) -> Self {
        Self {
            lang: s.lang,
            active: s.active().map(|p| p.id),
            profiles: s
                .profiles
                .iter()
                .map(|p| {
                    let mut title: String = p
                        .title()
                        .chars()
                        .take(64)
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect();
                    if s.tray_percent
                        && let (Some(q), short) = p.quota(s.five_tray)
                    {
                        title.push_str(&format!("\t{}   {}%", period(s.lang, short), q.left));
                    }
                    (p.id, title.replace('&', "&&"))
                })
                .collect(),
        }
    }
    pub fn menu(&self) -> tray_icon::menu::Menu {
        use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
        let menu = Menu::new();
        let _ = menu.append(&MenuItem::with_id(
            "open",
            ["Открыть Nivo", "Open Nivo", "Apri Nivo", "打开 Nivo"][self.lang],
            true,
            None,
        ));
        if !self.profiles.is_empty() {
            let _ = menu.append(&PredefinedMenuItem::separator());
            for (id, label) in &self.profiles {
                let active = Some(*id) == self.active;
                let key = format!("select-{id}");
                if active {
                    let _ = menu.append(&tray_icon::menu::CheckMenuItem::with_id(
                        key, label, false, true, None,
                    ));
                } else {
                    let _ = menu.append(&MenuItem::with_id(key, label, true, None));
                }
            }
        }
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&MenuItem::with_id(
            "settings",
            ["Настройки", "Settings", "Impostazioni", "设置"][self.lang],
            true,
            None,
        ));
        let _ = menu.append(&MenuItem::with_id(
            "quit",
            ["Выйти", "Exit", "Esci", "退出"][self.lang],
            true,
            None,
        ));
        menu
    }
}
