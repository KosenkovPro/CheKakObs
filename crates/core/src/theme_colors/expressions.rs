mod computed;

use super::Vars;
use super::tasks::calculation::{Component, component};
use color::{AlphaColor, ColorSpaceTag, DynamicColor, HueDirection, Srgb};

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "unsupportedColor";
const LIMIT: &str = "expressionLimit";
type Color = [f64; 4];

pub(super) fn expanded(key: &str, vars: &Vars) -> Result<String> {
    let mut expanded = String::new();
    let mut stack = vec![key];
    expand(&vars[key].1, vars, &mut stack, &mut 128, 0, &mut expanded)?;
    Ok(expanded)
}

#[derive(Clone, Copy)]
struct Context {
    dark: bool,
    current: Option<Color>,
}

// An imported palette has no DOM. Use only declared foregrounds, from
// general to specific. The list is finite and independent of CSS order.
fn foregrounds(key: &str) -> &'static [&'static str] {
    match key {
        "--text-normal" => &[],
        "--tag-background" => &["--tag-color"],
        "--code-background" => &["--code-normal"],
        "--blockquote-border-color" | "--blockquote-background-color" => &["--blockquote-color"],
        "--table-header-background"
        | "--table-header-background-hover"
        | "--table-header-border-color" => &["--table-text-color", "--table-header-color"],
        "--table-background"
        | "--table-border-color"
        | "--table-header-color"
        | "--table-column-alt-background"
        | "--table-row-alt-background"
        | "--table-row-background-hover"
        | "--table-row-alt-background-hover"
        | "--table-selection"
        | "--table-selection-border-color" => &["--table-text-color"],
        "--link-unresolved-decoration-color" => &["--link-color", "--link-unresolved-color"],
        "--link-unresolved-color" => &["--link-color"],
        "--nav-item-background-hover" => &["--nav-item-color", "--nav-item-color-hover"],
        "--nav-item-background-active" => &["--nav-item-color", "--nav-item-color-active"],
        "--nav-item-background-selected" => &["--nav-item-color", "--nav-item-color-selected"],
        "--nav-item-color-hover" | "--nav-item-color-active" | "--nav-item-color-selected" => {
            &["--nav-item-color"]
        }
        "--tab-background-active" => &["--tab-text-color", "--tab-text-color-active"],
        "--tab-text-color-active" => &["--tab-text-color"],
        "--status-bar-background" | "--status-bar-border-color" => &["--status-bar-text-color"],
        super::ACTIVE_GUTTER => &[super::NUMBER, super::ACTIVE_NUMBER],
        super::ACTIVE_NUMBER | super::GUTTER => &[super::NUMBER],
        _ if super::CODE_COLORS.contains(&key) => &["--code-normal"],
        _ => &[],
    }
}

fn context(key: &str, vars: &Vars, dark: bool, value: &str) -> Context {
    let mut ctx = Context {
        dark,
        current: None,
    };
    if !value.to_ascii_lowercase().contains("currentcolor") {
        return ctx;
    }
    let normal = (key != "--text-normal").then_some("--text-normal");
    for parent in std::iter::once(super::ROOT_INK)
        .chain(normal)
        .chain(foregrounds(key).iter().copied())
    {
        if vars.contains_key(parent) {
            ctx.current = expanded(parent, vars)
                .ok()
                .and_then(|v| parse(v.trim(), 0, ctx).ok())
                .filter(|c| super::supports_alpha(parent) || (c[3] * 255.).round() == 255.);
        }
    }
    ctx
}

pub(super) fn resolve(key: &str, vars: &Vars, dark: bool) -> Result<u32> {
    let expanded = expanded(key, vars)?;
    let ctx = context(key, vars, dark, &expanded);
    let color = parse(expanded.trim(), 0, ctx).or_else(|error| {
        if error == INVALID && (key == "--callout-color" || super::callouts::allowed(key)) {
            channels(expanded.trim(), false)
        } else {
            Err(error)
        }
    })?;
    Ok(u32::from_be_bytes(
        color.map(|c| (c.clamp(0., 1.) * 255.).round() as u8),
    ))
}

// Delimiters inside a nested function belong to that function.
pub(super) fn split(s: &str, delimiter: char) -> Option<(&str, &str)> {
    let mut level = 0usize;
    for (i, c) in s.char_indices() {
        if level == 0 && c == delimiter {
            return Some((&s[..i], &s[i + 1..]));
        }
        match c {
            '(' => level += 1,
            ')' => level = level.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

fn expand<'a>(
    mut text: &'a str,
    vars: &'a Vars,
    stack: &mut Vec<&'a str>,
    remaining: &mut usize,
    depth: usize,
    out: &mut String,
) -> Result<()> {
    if depth > 24 || text.len() > 4096 {
        return Err(LIMIT);
    }
    while !text.is_empty() {
        *remaining = remaining.checked_sub(1).ok_or(LIMIT)?;
        if let Some(inner) = text.strip_prefix("var(") {
            let (body, rest) = split(inner, ')').ok_or(INVALID)?;
            let (key, fallback) = split(body, ',').map_or((body, None), |(k, f)| (k, Some(f)));
            let key = key.trim();
            if !key.starts_with("--") || key.len() <= 2 || key.contains(char::is_whitespace) {
                return Err(INVALID);
            }
            if stack.contains(&key) {
                return Err("variableCycle");
            }
            out.push(' ');
            let start = out.len();
            let value = if let Some((_, v)) = vars.get(key) {
                stack.push(key);
                let result = expand(v, vars, stack, remaining, depth + 1, out);
                stack.pop();
                result
            } else {
                Err("missingVariable")
            };
            if let Err(reason) = value {
                if reason == LIMIT {
                    return Err(LIMIT);
                }
                out.truncate(start);
                expand(
                    fallback.ok_or(reason)?,
                    vars,
                    stack,
                    remaining,
                    depth + 1,
                    out,
                )?;
            }
            out.push(' ');
            text = rest;
        } else if let Some(comment) = text.strip_prefix("/*") {
            text = comment.split_once("*/").ok_or(INVALID)?.1;
            out.push(' ');
        } else {
            let end = text
                .find("var(")
                .unwrap_or(text.len())
                .min(text.find("/*").unwrap_or(text.len()));
            out.push_str(&text[..end]);
            text = &text[end..];
        }
        if out.len() > 4096 {
            return Err(LIMIT);
        }
    }
    Ok(())
}

fn number(text: &str) -> Result<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && v.abs() <= 1e12)
        .ok_or(INVALID)
}

fn channel(text: &str, scale: f64) -> Result<f64> {
    let text = text.trim();
    let v = if text.contains('(') {
        match component(text).ok_or(INVALID)? {
            Component::Number(v) => v / scale,
            Component::Percent(v) => v / 100.,
            Component::Degrees(_) => return Err(INVALID),
        }
    } else if let Some(p) = text.strip_suffix('%') {
        number(p)? / 100.
    } else {
        number(text)? / scale
    };
    Ok(v.clamp(0., 1.))
}

// Keep the spaces in calc(), commas in clamp() and slashes in products
// inside the channel. The outer grammar accepts at most four components.
pub(super) fn fields(text: &str, commas: bool) -> Vec<&str> {
    let mut depth = 0usize;
    text.split(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0
            && if commas {
                c == ','
            } else {
                c.is_ascii_whitespace()
            }
    })
    .map(str::trim)
    .filter(|s| commas || !s.is_empty())
    .take(7)
    .collect()
}

fn channels(body: &str, hsl: bool) -> Result<Color> {
    let (parts, alpha) = if split(body, ',').is_some() {
        let mut items = fields(body, true);
        let a = if items.len() == 4 { items.pop() } else { None };
        (items, a)
    } else {
        let (values, a) = split(body, '/').map_or((body, None), |(v, a)| (v, Some(a)));
        (fields(values, false), a)
    };
    let [x, y, z] = parts.as_slice() else {
        return Err(INVALID);
    };
    let a = alpha.map(|s| channel(s, 1.)).transpose()?.unwrap_or(1.);
    if !hsl {
        return Ok([channel(x, 255.)?, channel(y, 255.)?, channel(z, 255.)?, a]);
    }
    let degrees = if x.contains('(') {
        match component(x).ok_or(INVALID)? {
            Component::Number(v) | Component::Degrees(v) => v,
            Component::Percent(_) => return Err(INVALID),
        }
    } else if let Some(t) = x.strip_suffix("turn") {
        number(t)? * 360.
    } else if let Some(g) = x.strip_suffix("grad") {
        number(g)? * 0.9
    } else if let Some(r) = x.strip_suffix("rad") {
        number(r)?.to_degrees()
    } else {
        number(x.strip_suffix("deg").unwrap_or(x))?
    };
    let h = degrees.rem_euclid(360.) / 30.;
    let s = channel(y, 100.)?;
    let l = channel(z, 100.)?;
    let component = |n: f64| {
        let k = (n + h) % 12.;
        l - s * l.min(1. - l) * (k - 3.).min(9. - k).clamp(-1., 1.)
    };
    Ok([component(0.), component(8.), component(4.), a])
}

fn stop(text: &str, depth: usize, ctx: Context) -> Result<(Color, Option<f64>)> {
    let text = text.trim();
    let parts = fields(text, false);
    let [color, weight] = parts.as_slice() else {
        return Ok((parse(text, depth, ctx)?, None));
    };
    let w = if let Some(value) = weight.strip_suffix('%') {
        number(value)? / 100.
    } else if let Some(Component::Percent(value)) = component(weight) {
        value / 100.
    } else {
        return Err(INVALID);
    };
    if !(0. ..=1.).contains(&w) {
        return Err(INVALID);
    }
    Ok((parse(color, depth, ctx)?, Some(w)))
}

// Keep wide-gamut components until the final conversion to the stored
// eight-bit palette. Reject overflow instead of silently turning it black.
fn srgb(value: DynamicColor) -> Result<Color> {
    let mut rgba = value.to_alpha_color::<Srgb>().components.map(f64::from);
    if !rgba.iter().all(|v| v.is_finite()) {
        return Err(INVALID);
    }
    rgba[3] = rgba[3].clamp(0., 1.);
    Ok(rgba)
}

fn interpolation(space: &str) -> Result<(ColorSpaceTag, HueDirection)> {
    let lower = space.to_ascii_lowercase();
    let mut parts = lower.split_ascii_whitespace();
    if parts.next() != Some("in") {
        return Err(INVALID);
    }
    let tag = match parts.next().ok_or(INVALID)? {
        "hsl" => ColorSpaceTag::Hsl,
        "hwb" => ColorSpaceTag::Hwb,
        name => name.parse().map_err(|_| INVALID)?,
    };
    let Some(method) = parts.next() else {
        return Ok((tag, HueDirection::Shorter));
    };
    if !matches!(
        tag,
        ColorSpaceTag::Hsl | ColorSpaceTag::Hwb | ColorSpaceTag::Oklch | ColorSpaceTag::Lch
    ) || parts.next() != Some("hue")
        || parts.next().is_some()
    {
        return Err(INVALID);
    }
    let direction = match method {
        "shorter" => HueDirection::Shorter,
        "longer" => HueDirection::Longer,
        "increasing" => HueDirection::Increasing,
        "decreasing" => HueDirection::Decreasing,
        _ => return Err(INVALID),
    };
    Ok((tag, direction))
}

fn mix(body: &str, depth: usize, ctx: Context) -> Result<Color> {
    let (space, stops) = split(body, ',').ok_or(INVALID)?;
    let (space, direction) = interpolation(space)?;
    let (first, second) = split(stops, ',').ok_or(INVALID)?;
    let (a, p) = stop(first, depth, ctx)?;
    let (b, q) = stop(second, depth, ctx)?;
    let p = p.unwrap_or_else(|| 1. - q.unwrap_or(0.5));
    let q = q.unwrap_or(1. - p);
    if p + q == 0. {
        return Err(INVALID);
    }
    let (x, y) = (p * a[3], q * b[3]);
    if x + y == 0. {
        return Ok([0.; 4]);
    }
    if space != ColorSpaceTag::Srgb {
        let dynamic =
            |v: Color| DynamicColor::from_alpha_color(AlphaColor::<Srgb>::new(v.map(|n| n as f32)));
        let interpolated = dynamic(a)
            .interpolate(dynamic(b), space, direction)
            .eval((q / (p + q)) as f32);
        let mut result = srgb(interpolated)?;
        result[3] = (x + y) / (p + q).max(1.);
        return Ok(result);
    }
    let blend = |i: usize| (x * a[i] + y * b[i]) / (x + y);
    Ok([blend(0), blend(1), blend(2), (x + y) / (p + q).max(1.)])
}

// A capability query checks syntax independently of the final element.
// The probe color is never installed in a palette.
pub(super) fn supported_color(text: &str, dark: bool) -> bool {
    parse(
        text,
        0,
        Context {
            dark,
            current: Some([0., 0., 0., 1.]),
        },
    )
    .is_ok()
}

pub(super) fn literal(text: &str, dark: bool) -> Option<u32> {
    let color = parse(
        text,
        0,
        Context {
            dark,
            current: None,
        },
    )
    .ok()?;
    Some(u32::from_be_bytes(
        color.map(|c| (c.clamp(0., 1.) * 255.).round() as u8),
    ))
}

fn parse(text: &str, depth: usize, ctx: Context) -> Result<Color> {
    if depth > 16 {
        return Err(LIMIT);
    }
    if !text.is_ascii() {
        return Err(INVALID);
    }
    if let Some((name, body)) = text.split_once('(') {
        let body = body.strip_suffix(')').ok_or(INVALID)?;
        let name = name.to_ascii_lowercase();
        let body = body.trim();
        let relative = body
            .get(..4)
            .is_some_and(|s| s.eq_ignore_ascii_case("from"))
            && body[4..].starts_with(char::is_whitespace);
        if relative
            || (body.contains('(')
                && matches!(
                    name.as_str(),
                    "oklab" | "oklch" | "lab" | "lch" | "hwb" | "color"
                ))
        {
            return computed::resolve(&name, body, relative, depth, ctx);
        }
        return match name.as_str() {
            "rgb" | "rgba" => channels(body, false),
            "hsl" | "hsla" => channels(body, true),
            "color-mix" => mix(body, depth + 1, ctx),
            "light-dark" => {
                let (day, night) = split(body, ',').ok_or(INVALID)?;
                // Both arguments must be valid colors even if only one is used.
                let a = parse(day.trim(), depth + 1, ctx)?;
                let b = parse(night.trim(), depth + 1, ctx)?;
                Ok(if ctx.dark { b } else { a })
            }
            "oklab" | "oklch" | "lab" | "lch" | "hwb" | "color" => {
                srgb(color::parse_color(text).map_err(|_| INVALID)?)
            }
            _ => Err(INVALID),
        };
    }
    if text.eq_ignore_ascii_case("currentcolor") {
        return ctx.current.ok_or("missingCurrentColor");
    }
    if text.eq_ignore_ascii_case("transparent") {
        return Ok([0.; 4]);
    }
    if text.len() > 128 {
        return Err(INVALID);
    }
    let c = text.parse::<svgtypes::Color>().map_err(|_| INVALID)?;
    Ok([c.red, c.green, c.blue, c.alpha].map(|v| f64::from(v) / 255.))
}
