//! Bonfire's look in iced: warm dark surfaces and an ember accent, like the web UI.

use iced::widget::{button, container};
use iced::{Background, Border, Color, Shadow, Theme, Vector, color};

pub const BG: Color = color!(0x141110);
pub const CARD: Color = color!(0x1e1a18);
pub const CARD_HI: Color = color!(0x28221f);
pub const LINE: Color = color!(0x342c28);
pub const TEXT: Color = color!(0xede6e1);
pub const MUTED: Color = color!(0xa39890);
pub const EMBER: Color = color!(0xf28c28);
pub const GREEN: Color = color!(0x5bbf7a);
pub const AMBER: Color = color!(0xe8b04a);
pub const RED: Color = color!(0xe5534b);
pub const BLUE: Color = color!(0x6aa7e8);

pub fn theme() -> Theme {
    Theme::custom(
        "Bonfire",
        iced::theme::Palette {
            background: BG,
            text: TEXT,
            primary: EMBER,
            success: GREEN,
            warning: AMBER,
            danger: RED,
        },
    )
}

pub fn card(_t: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(CARD)),
        border: Border { color: LINE, width: 1.0, radius: 12.0.into() },
        text_color: Some(TEXT),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// A tinted banner (conflicts in red, news in amber, info in blue).
pub fn banner(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_t| container::Style {
        background: Some(Background::Color(Color { a: 0.14, ..tint })),
        border: Border { color: Color { a: 0.55, ..tint }, width: 1.0, radius: 12.0.into() },
        text_color: Some(TEXT),
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn pill(tint: Color) -> impl Fn(&Theme) -> container::Style {
    move |_t| container::Style {
        background: Some(Background::Color(Color { a: 0.16, ..tint })),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 999.0.into() },
        text_color: Some(tint),
        shadow: Shadow::default(),
        snap: true,
    }
}

fn btn(bg: Color, fg: Color, border: Color, s: button::Status) -> button::Style {
    let (bg, shadow) = match s {
        button::Status::Hovered => (
            lighten(bg, 0.08),
            Shadow { color: Color { a: 0.35, ..Color::BLACK }, offset: Vector::new(0.0, 2.0), blur_radius: 6.0 },
        ),
        button::Status::Pressed => (darken(bg, 0.06), Shadow::default()),
        button::Status::Disabled => (Color { a: bg.a * 0.45, ..bg }, Shadow::default()),
        button::Status::Active => (bg, Shadow::default()),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: if matches!(s, button::Status::Disabled) { Color { a: 0.5, ..fg } } else { fg },
        border: Border { color: border, width: 1.0, radius: 9.0.into() },
        shadow,
        snap: true,
    }
}

pub fn primary(_t: &Theme, s: button::Status) -> button::Style {
    btn(EMBER, color!(0x1a0f06), Color::TRANSPARENT, s)
}

pub fn secondary(_t: &Theme, s: button::Status) -> button::Style {
    btn(CARD_HI, TEXT, LINE, s)
}

pub fn danger(_t: &Theme, s: button::Status) -> button::Style {
    btn(Color { a: 0.18, ..RED }, color!(0xffb3ad), Color { a: 0.5, ..RED }, s)
}

pub fn ghost(_t: &Theme, s: button::Status) -> button::Style {
    let mut st = btn(Color::TRANSPARENT, MUTED, Color::TRANSPARENT, s);
    if matches!(s, button::Status::Hovered) {
        st.background = Some(Background::Color(CARD_HI));
        st.text_color = TEXT;
    }
    st
}

fn lighten(c: Color, by: f32) -> Color {
    Color { r: (c.r + by).min(1.0), g: (c.g + by).min(1.0), b: (c.b + by).min(1.0), a: c.a.max(0.2) }
}

fn darken(c: Color, by: f32) -> Color {
    Color { r: (c.r - by).max(0.0), g: (c.g - by).max(0.0), b: (c.b - by).max(0.0), a: c.a }
}
