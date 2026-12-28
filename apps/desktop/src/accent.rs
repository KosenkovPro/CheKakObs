use super::*;

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub button: u32,
    pub hover: u32,
    pub(super) text: [u32; 2],
    pub(super) selected: [u32; 2],
}

impl Palette {
    pub(super) fn label(self, lang: vault::UiLanguage) -> &'static str {
        lang.text(
            self.name,
            match self.id {
                "blue" => "Blue",
                "green" => "Green",
                "amber" => "Amber",
                "teal" => "Teal",
                "slate" => "Slate",
                "rose" => "Rose",
                "custom" => "Custom",
                _ => "Lilac",
            },
        )
    }
}

// Pairs are light and dark. Keep labels readable independently of the
// solid fill used for white button captions.
pub(super) const PALETTES: [Palette; 7] = [
    Palette {
        id: "",
        name: "Сирень",
        button: 0x7253b3,
        hover: 0x5d409e,
        text: [0x65439c, 0xcab6f7],
        selected: [0xe6dff5, 0x423958],
    },
    Palette {
        id: "blue",
        name: "Синий",
        button: 0x3165b6,
        hover: 0x235098,
        text: [0x1d539f, 0x9ac4ff],
        selected: [0xd9e8ff, 0x2d4262],
    },
    Palette {
        id: "teal",
        name: "Бирюза",
        button: 0x127370,
        hover: 0x0d5859,
        text: [0x006764, 0x7adbd0],
        selected: [0xd1eeeb, 0x254846],
    },
    Palette {
        id: "green",
        name: "Зелёный",
        button: 0x357043,
        hover: 0x275733,
        text: [0x296537, 0x97dba0],
        selected: [0xdcefdc, 0x304939],
    },
    Palette {
        id: "amber",
        name: "Янтарь",
        button: 0x92550f,
        hover: 0x78440c,
        text: [0x824800, 0xf2c17c],
        selected: [0xf8e6ce, 0x51402c],
    },
    Palette {
        id: "rose",
        name: "Роза",
        button: 0xab3e69,
        hover: 0x8e3056,
        text: [0x9e2b59, 0xffaaca],
        selected: [0xf9dfeb, 0x563346],
    },
    Palette {
        id: "slate",
        name: "Графит",
        button: 0x566175,
        hover: 0x424e62,
        text: [0x48566a, 0xc1cad9],
        selected: [0xe0e5ed, 0x394251],
    },
];
pub(super) fn hex(value: &str) -> Option<u32> {
    let digits = value.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

fn mix(a: u32, b: u32, percent: u32) -> u32 {
    let channel = |shift: u32| {
        (((a >> shift) & 255) * (100 - percent) + ((b >> shift) & 255) * percent + 50) / 100
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

pub(super) fn luminance(color: u32) -> f32 {
    let linear = |shift: u32| {
        let v = ((color >> shift) & 255) as f32 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

fn custom(color: u32) -> Palette {
    let white = 0xffffff;
    let shade = |target, light: bool| {
        (0..=20)
            .map(|i| mix(color, target, 5 * i))
            .find(|&c| {
                if light {
                    luminance(c) >= 0.50
                } else {
                    luminance(c) <= 0.115
                }
            })
            .unwrap_or(target)
    };
    let dark = shade(0, false);
    let bright = shade(white, true);
    let button = if luminance(color) <= 0.18 {
        color
    } else {
        dark
    };
    Palette {
        id: "custom",
        name: "Свой цвет",
        button,
        hover: if luminance(button) < 0.02 {
            mix(button, white, 20)
        } else {
            mix(button, 0, 18)
        },
        text: [dark, bright],
        selected: [mix(white, dark, 14), mix(0x19181f, bright, 18)],
    }
}

pub(super) fn palette(a: &vault::Appearance) -> Palette {
    resolve(a, hex(&a.accent))
}
pub(super) fn themed(a: &vault::Appearance) -> Palette {
    resolve(
        a,
        a.theme_colors
            .get(a.light, "--interactive-accent")
            .map(|c| c >> 8)
            .or_else(|| hex(&a.accent)),
    )
}
fn resolve(a: &vault::Appearance, color: Option<u32>) -> Palette {
    if let Some(color) = color {
        // Buttons and labels request the same palette many times per frame.
        thread_local! {static LAST:std::cell::Cell<Option<(u32,Palette)>>=const{std::cell::Cell::new(None)};}
        return LAST.with(|cache| {
            if let Some((id, palette)) = cache.get()
                && id == color
            {
                return palette;
            }
            let palette = custom(color);
            cache.set(Some((color, palette)));
            palette
        });
    }
    PALETTES
        .iter()
        .find(|p| p.id == a.accent)
        .copied()
        .unwrap_or(PALETTES[0])
}
impl Desk {
    pub(super) fn accent(&self) -> Rgba {
        self.css_color(
            "--text-accent",
            themed(&self.appearance).text[usize::from(!self.appearance.light)],
        )
    }
    pub(super) fn selected(&self) -> Rgba {
        self.css_color(
            "--text-selection",
            themed(&self.appearance).selected[usize::from(!self.appearance.light)],
        )
    }
}
