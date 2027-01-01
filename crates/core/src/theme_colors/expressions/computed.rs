//! Normalize CSS math before handing channel scaling and color-space
//! conversion to the same decoder used for literal colors.
use super::{Color, Context, INVALID, Result, fields, parse, split, srgb};
use crate::theme_colors::tasks::calculation::{Component, bound_component};
use color::{AlphaColor, ColorSpaceTag, DynamicColor, Srgb};

fn space(name: &str, profile: Option<&str>) -> Result<(ColorSpaceTag, [&'static str; 3])> {
    use ColorSpaceTag::{Hsl, Hwb, Lab, Lch, Oklab, Oklch, XyzD50, XyzD65};
    let tag = match name {
        "rgb" | "rgba" => ColorSpaceTag::Srgb,
        "hsl" | "hsla" => Hsl,
        "hwb" => Hwb,
        "lab" | "lch" | "oklab" | "oklch" => name.parse().map_err(|_| INVALID)?,
        "color" => profile.ok_or(INVALID)?.parse().map_err(|_| INVALID)?,
        _ => return Err(INVALID),
    };
    let keys = match tag {
        Hsl => ["h", "s", "l"],
        Hwb => ["h", "w", "b"],
        Lab | Oklab => ["l", "a", "b"],
        Lch | Oklch => ["l", "c", "h"],
        XyzD50 | XyzD65 => ["x", "y", "z"],
        _ => ["r", "g", "b"],
    };
    Ok((tag, keys))
}

fn render(value: &str, bindings: &[(&str, f64)], hue: bool) -> Result<String> {
    if value.eq_ignore_ascii_case("none") {
        return Ok("none".into());
    }
    match bound_component(value, bindings).ok_or(INVALID)? {
        Component::Number(v) => Ok(v.to_string()),
        Component::Percent(v) if !hue => Ok(format!("{v}%")),
        Component::Degrees(v) if hue => Ok(format!("{v}deg")),
        _ => Err(INVALID),
    }
}

pub(super) fn resolve(
    name: &str,
    body: &str,
    relative: bool,
    depth: usize,
    ctx: Context,
) -> Result<Color> {
    let (main, alpha) = split(body, '/').map_or((body, None), |(main, a)| (main, Some(a.trim())));
    let fields = fields(main, false);
    let mut args = fields.into_iter();
    let source = if relative {
        args.next().ok_or(INVALID)?;
        Some(args.next().ok_or(INVALID)?)
    } else {
        None
    };
    let profile = if name == "color" {
        Some(args.next().ok_or(INVALID)?)
    } else {
        None
    };
    let (tag, keys) = space(name, profile)?;
    if args.len() != 3 {
        return Err(INVALID);
    }
    // Channel names are local to this function. In particular, alpha is
    // independent of Lab's a channel, and rgb() uses 255 where color() uses 1.
    let mut bindings = Vec::new();
    if let Some(origin) = source {
        let rgba = parse(origin, depth + 1, ctx)?;
        let color = DynamicColor::from_alpha_color(AlphaColor::<Srgb>::new(rgba.map(|v| v as f32)));
        let converted = color.convert(tag).components;
        let scale = if matches!(name, "rgb" | "rgba") {
            255.
        } else {
            1.
        };
        for (key, value) in keys.into_iter().zip(converted) {
            bindings.push((key, f64::from(value) * scale));
        }
        bindings.push(("alpha", rgba[3]));
    }
    let mut literal = format!("{name}(");
    if let Some(id) = profile {
        literal.push_str(id);
        literal.push(' ');
    }
    for (field, key) in args.zip(keys) {
        literal.push_str(&render(field, &bindings, key == "h")?);
        literal.push(' ');
    }
    if let Some(a) = alpha.or(source.map(|_| "alpha")) {
        literal.push_str("/ ");
        literal.push_str(&render(a, &bindings, false)?);
    }
    literal.push(')');
    srgb(color::parse_color(&literal).map_err(|_| INVALID)?)
}

#[cfg(test)]
mod tests {
    use super::super::literal;

    #[test]
    fn calculations_preserve_channel_units_and_color_profiles() {
        for (calculated, expected) in [
            (
                "lab(calc(40% + 15%) calc(20 - 5) -10 / calc(1 / 2))",
                "lab(55% 15 -10 / 50%)",
            ),
            ("oklab(min(.7, .8) calc(-.1 / 2) 0)", "oklab(.7 -.05 0)"),
            (
                "lch(50% calc(60 / 2) calc(.5turn - 90deg))",
                "lch(50% 30 90)",
            ),
            (
                "oklch(clamp(10%, 65%, 80%) .1 calc(100grad + 90deg))",
                "oklch(65% .1 180)",
            ),
            ("hwb(calc(120deg * 2) 0% max(10%, 20%))", "hwb(240 0% 20%)"),
            (
                "color(display-p3 calc(.1 * 2) 40% 60% / calc(75% / 3))",
                "color(display-p3 .2 .4 .6 / .25)",
            ),
        ] {
            let rgba = literal(expected, false).unwrap();
            assert_eq!(literal(calculated, false), Some(rgba), "{calculated}");
        }
    }

    #[test]
    fn relative_palette_expands_profile_variables_before_computing_channels() {
        let import = crate::theme_colors::parse(
            "body {
                --base: light-dark(#102030, #405060);
                --text-normal: rgb(from var(--base) b g calc(r + 1));
                --text-selection: rgb(from var(--base) r g b / calc(alpha / 2));
            }",
        )
        .unwrap();
        assert!(import.issues.is_empty());
        assert_eq!(import.colors.light["--text-normal"], 0x302011ff);
        assert_eq!(import.colors.dark["--text-normal"], 0x605041ff);
        assert_eq!(import.colors.light["--text-selection"], 0x10203080);
        assert_eq!(import.colors.dark["--text-selection"], 0x40506080);
    }

    #[test]
    fn relative_colors_bind_local_channels_and_inherit_alpha() {
        let nested = "rgb(from light-dark(#102030, #405060) b g calc(r + 1))";
        assert_eq!(literal(nested, false), Some(0x302011ff));
        assert_eq!(literal(nested, true), Some(0x605041ff));
        assert_eq!(
            literal("rgb(from #ff000080 r 0 0)", false),
            Some(0xff000080)
        );
        assert_eq!(
            literal(
                "color(from rgb(255 0 0 / .5) srgb 0 r b / calc(alpha / 2))",
                false
            ),
            Some(0x00ff0040)
        );
        assert_eq!(
            literal("hsl(from red calc(h + 120) s l)", false),
            Some(0x00ff00ff)
        );
        assert_eq!(literal("oklch(from red l c h)", false), Some(0xff0000ff));
        for invalid in [
            "oklch(calc(10px) .1 20)",
            "oklab(.5 0 calc(10deg))",
            "hwb(calc(10%) 0% 50%)",
            "rgb(from red l g b)",
            "rgb(from blue r g b / calc(alpha / 0))",
            "lab(from red l a b / a1)",
            "color(from red xyz r g b)",
            "color(unknown 0 0 calc(1))",
            "lab(calc(l + 10) 0 0)",
            "oklch(from red l c h other)",
        ] {
            assert!(literal(invalid, false).is_none(), "{invalid}");
        }
    }
}
