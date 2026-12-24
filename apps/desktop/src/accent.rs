use super::*;

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub button: u32,
    pub hover: u32,
    text: [u32; 2],
    selected: [u32; 2],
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
pub(super) fn palette(a: &vault::Appearance) -> Palette {
    PALETTES
        .iter()
        .find(|p| p.id == a.accent)
        .copied()
        .unwrap_or(PALETTES[0])
}
impl Desk {
    pub(super) fn accent(&self) -> Rgba {
        rgb(palette(&self.appearance).text[usize::from(!self.appearance.light)])
    }
    pub(super) fn selected(&self) -> Rgba {
        rgb(palette(&self.appearance).selected[usize::from(!self.appearance.light)])
    }
}
