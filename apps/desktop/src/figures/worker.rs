use resvg::{tiny_skia, usvg};
use std::io::{Read, Write};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};
use vault::{Figure, FigureKind};

const LIMIT: usize = 16 * 1024;
const MAX_PIXELS: usize = 4 * 1024 * 1024;

fn draw(kind: FigureKind, source: &str, light: bool) -> Option<Vec<u8>> {
    if source.is_empty() || source.len() > LIMIT || source.contains('\0') {
        return None;
    }
    let mut opt = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let diagram = kind == FigureKind::Mermaid;
    let dark_flow = diagram
        && !light
        && matches!(
            source.split_whitespace().next(),
            Some("flowchart" | "graph")
        );
    let svg = if diagram {
        if source.contains("%%{") || source.starts_with("---") || source.lines().count() > 256 {
            return None;
        }
        let mut db = usvg::fontdb::Database::new();
        if let Some(dir) = std::env::var_os("WINDIR") {
            for name in ["segoeui.ttf", "segoeuib.ttf", "arial.ttf"] {
                let _ = db.load_font_file(std::path::PathBuf::from(&dir).join("Fonts").join(name));
            }
        }
        if db.is_empty() {
            db.load_system_fonts()
        }
        let face = if cfg!(windows) {
            "Segoe UI"
        } else {
            "DejaVu Sans"
        };
        db.set_sans_serif_family(face);
        opt.font_family = face.into();
        opt.fontdb = std::sync::Arc::new(db);
        let config = oxmaid::RenderOptions {
            max_text_size: LIMIT,
            max_edges: 128,
            font_family: face.to_string(),
            theme: if dark_flow {
                oxmaid::Theme {
                    node_fill: "#383249".into(),
                    node_stroke: "#b39beb".into(),
                    line: "#cac2dd".into(),
                    text: "#f1edf9".into(),
                    edge_label_background: "#2e2a38".into(),
                    cluster_fill: "#282632".into(),
                    cluster_stroke: "#8f82b2".into(),
                }
            } else {
                Default::default()
            },
            ..Default::default()
        };
        let raw = format!("---\nconfig:\n  look: classic\n  htmlLabels: false\n---\n{source}");
        oxmaid::render_with(&raw, &config).ok()?
    } else {
        use latex_rust::{Color, Dim, MathFont, SvgOptions, latex_to_svg};
        if source.len() > 4096 {
            return None;
        }
        let font = MathFont::stix_two_math().ok()?;
        let display = kind == FigureKind::Display;
        let config = SvgOptions {
            display,
            font_size_pt: Dim::from_i64(if display { 16 } else { 13 }),
            color: if light {
                Color::rgb(34, 32, 40)
            } else {
                Color::rgb(239, 236, 245)
            },
        };
        latex_to_svg(source, &font, &config).ok()?
    };
    if svg.len() > 4 * 1024 * 1024 || svg.contains("<foreignObject") {
        return None;
    }
    let tree = usvg::Tree::from_str(&svg, &opt).ok()?;
    let size = tree.size();
    let (w, h) = (
        (size.width() * 2.).ceil() as u32,
        (size.height() * 2.).ceil() as u32,
    );
    if w > 8192 || h > 8192 || w as usize * h as usize > MAX_PIXELS {
        return None;
    }
    let mut pixels = tiny_skia::Pixmap::new(w, h)?;
    if diagram && !dark_flow {
        pixels.fill(tiny_skia::Color::WHITE)
    }
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(2., 2.),
        &mut pixels.as_mut(),
    );
    let mut bytes = Vec::with_capacity(w as usize * h as usize * 4 + 8);
    bytes.extend(w.to_le_bytes());
    bytes.extend(h.to_le_bytes());
    let mut ink = 0;
    for p in pixels.data_mut().as_chunks_mut::<4>().0 {
        if p[3] > 0 && (!diagram || p[0] < 230 || p[1] < 230 || p[2] < 230) {
            ink += 1
        }
        gpui::swap_rgba_pa_to_bgra(p);
    }
    if ink == 0 {
        return None;
    }
    bytes.extend_from_slice(pixels.data());
    Some(bytes)
}

fn serve() -> Option<()> {
    let mut input = Vec::new();
    std::io::stdin()
        .take((LIMIT + 3) as u64)
        .read_to_end(&mut input)
        .ok()?;
    let kind = match input.first()? {
        0 => FigureKind::Inline,
        1 => FigureKind::Display,
        2 => FigureKind::Mermaid,
        _ => return None,
    };
    let frame = draw(
        kind,
        std::str::from_utf8(input.get(2..)?).ok()?,
        input[1] != 0,
    )?;
    std::io::stdout().write_all(&frame).ok()
}
pub(crate) fn worker() -> ExitCode {
    if serve().is_some() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

// A malformed diagram must not stall the window or take down the editor.
// No paths or vault metadata are passed to the renderer.
pub(super) fn raster(figure: &Figure, light: bool) -> Option<image::RgbaImage> {
    #[cfg(not(test))]
    let exe = std::env::current_exe().ok()?;
    #[cfg(test)]
    let exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/release")
        .join(format!("CheKakObs{}", std::env::consts::EXE_SUFFIX))
        .canonicalize()
        .ok()?;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .arg("--figure-stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    let kind = match figure.kind {
        FigureKind::Inline => 0,
        FigureKind::Display => 1,
        FigureKind::Mermaid => 2,
    };
    let bytes = std::thread::scope(|scope| {
        let io = scope.spawn(move || {
            input.write_all(&[kind, u8::from(light)]).ok()?;
            input.write_all(figure.source.as_bytes()).ok()?;
            drop(input);
            let mut data = Vec::new();
            output
                .take((MAX_PIXELS * 4 + 9) as u64)
                .read_to_end(&mut data)
                .ok()?;
            Some(data)
        });
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return None,
                Ok(None) if start.elapsed() < Duration::from_secs(4) => {
                    std::thread::sleep(Duration::from_millis(8))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        io.join().ok()?
    })?;
    let w = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
    let h = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
    if w > 8192 || h > 8192 || bytes.len() != 8 + w as usize * h as usize * 4 {
        return None;
    }
    image::RgbaImage::from_raw(w, h, bytes[8..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn figures_render_svg_and_reject_bad_inputs() {
        for (kind, text) in [
            (FigureKind::Inline, "x^2+y^2"),
            (FigureKind::Display, r"\frac{1}{\sqrt{2}}"),
            (FigureKind::Mermaid, "flowchart LR\nA[Старт] --> B[Готово]"),
            (FigureKind::Mermaid, "sequenceDiagram\nAlice->>Bob: Hello"),
        ] {
            for light in [true, false] {
                let b = draw(kind, text, light).unwrap_or_else(|| panic!("no image {text}"));
                assert!(b.len() > 256);
            }
        }
        assert!(draw(FigureKind::Display, r"\frac{", false).is_none());
        assert!(
            draw(
                FigureKind::Mermaid,
                "%%{init: {}}%%\ngraph TD\nA-->B",
                false
            )
            .is_none()
        );
        assert!(draw(FigureKind::Inline, &"a".repeat(4097), false).is_none());
    }
}
