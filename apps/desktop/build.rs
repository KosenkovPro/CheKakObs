#[path = "../windows_version.rs"]
mod windows_version;

use resvg::{tiny_skia, usvg};
use std::{fs, path::Path};

fn raster(tree: &usvg::Tree, size: u32) -> Vec<u8> {
    let mut image = tiny_skia::Pixmap::new(size, size).unwrap();
    let scale = size as f32 / tree.size().width();
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut image.as_mut(),
    );
    image.encode_png().expect("encode application icon")
}

fn windows_icon(tree: &usvg::Tree, out: &Path) {
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut payload = Vec::new();
    for size in sizes {
        let png = raster(tree, size);
        let offset = 6 + 16 * sizes.len() + payload.len();
        // ICO represents a 256-pixel dimension as zero.
        ico.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        payload.extend(png);
    }
    ico.extend(payload);
    fs::write(out.join("CheKakObs.ico"), ico).unwrap();
    windows_version::embed(out, "CheKakObs", "CheKakObs Desktop", true);
    windows_version::embed(out, "ckobs", "CheKakObs Command Line", false);
}

fn main() {
    println!("cargo:rerun-if-changed=app-icon.svg");
    let tree =
        usvg::Tree::from_data(include_bytes!("app-icon.svg"), &usvg::Options::default()).unwrap();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    match std::env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "windows" => windows_icon(&tree, &out),
        "macos" => {
            let folder = out.join("CheKakObs.iconset");
            fs::create_dir_all(&folder).unwrap();
            for size in [16, 32, 128, 256, 512] {
                for (suffix, scale) in [("", 1), ("@2x", 2)] {
                    let file = format!("icon_{size}x{size}{suffix}.png");
                    fs::write(folder.join(file), raster(&tree, size * scale)).unwrap();
                }
            }
        }
        _ => {}
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!(
        "cargo:rustc-env=CK_BUILD_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
}
