use super::Vars;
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

pub(super) fn resolve(key: &str, vars: &Vars, dark: bool) -> Result<u32> {
    let expanded = expanded(key, vars)?;
    let color = parse(expanded.trim(), 0, dark).or_else(|error| {
        if key == "--callout-color" || super::callouts::allowed(key) {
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
    let v = if let Some(p) = text.trim().strip_suffix('%') {
        number(p)? / 100.
    } else {
        number(text)? / scale
    };
    Ok(v.clamp(0., 1.))
}

fn channels(body: &str, hsl: bool) -> Result<Color> {
    let (parts, alpha) = if body.contains(',') {
        let mut items: Vec<_> = body.split(',').map(str::trim).collect();
        let a = if items.len() == 4 { items.pop() } else { None };
        (items, a)
    } else {
        let (values, a) = body
            .split_once('/')
            .map_or((body, None), |(v, a)| (v, Some(a)));
        (values.split_ascii_whitespace().collect(), a)
    };
    let [x, y, z] = parts.as_slice() else {
        return Err(INVALID);
    };
    let a = alpha.map(|s| channel(s, 1.)).transpose()?.unwrap_or(1.);
    if !hsl {
        return Ok([channel(x, 255.)?, channel(y, 255.)?, channel(z, 255.)?, a]);
    }
    let degrees = if let Some(t) = x.strip_suffix("turn") {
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

fn stop(text: &str, depth: usize, dark: bool) -> Result<(Color, Option<f64>)> {
    let text = text.trim();
    if let Some(weighted) = text.strip_suffix('%') {
        let (color, p) = weighted.rsplit_once(char::is_whitespace).ok_or(INVALID)?;
        let w = number(p)? / 100.;
        if !(0. ..=1.).contains(&w) {
            return Err(INVALID);
        }
        Ok((parse(color.trim(), depth, dark)?, Some(w)))
    } else {
        Ok((parse(text, depth, dark)?, None))
    }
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

fn mix(body: &str, depth: usize, dark: bool) -> Result<Color> {
    let (space, stops) = split(body, ',').ok_or(INVALID)?;
    let (space, direction) = interpolation(space)?;
    let (first, second) = split(stops, ',').ok_or(INVALID)?;
    let (a, p) = stop(first, depth, dark)?;
    let (b, q) = stop(second, depth, dark)?;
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

pub(super) fn literal(text: &str, dark: bool) -> Option<u32> {
    let color = parse(text, 0, dark).ok()?;
    Some(u32::from_be_bytes(
        color.map(|c| (c.clamp(0., 1.) * 255.).round() as u8),
    ))
}

fn parse(text: &str, depth: usize, dark: bool) -> Result<Color> {
    if depth > 16 {
        return Err(LIMIT);
    }
    if !text.is_ascii() {
        return Err(INVALID);
    }
    if let Some((name, body)) = text.split_once('(') {
        let body = body.strip_suffix(')').ok_or(INVALID)?;
        return match name.to_ascii_lowercase().as_str() {
            "rgb" | "rgba" => channels(body, false),
            "hsl" | "hsla" => channels(body, true),
            "color-mix" => mix(body, depth + 1, dark),
            "light-dark" => {
                let (day, night) = split(body, ',').ok_or(INVALID)?;
                // Both arguments must be valid colors even if only one is used.
                let a = parse(day.trim(), depth + 1, dark)?;
                let b = parse(night.trim(), depth + 1, dark)?;
                Ok(if dark { b } else { a })
            }
            "oklab" | "oklch" | "lab" | "lch" | "hwb" | "color" => {
                srgb(color::parse_color(text).map_err(|_| INVALID)?)
            }
            _ => Err(INVALID),
        };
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
