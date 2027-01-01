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
        "windows" => {
            windows_icon(&tree, &out);
            let source = "src/web/portable/mf_reader.cpp";
            println!("cargo:rerun-if-changed={source}");
            cc::Build::new()
                .cpp(true)
                .std("c++17")
                .file(source)
                .compile("ck_mf_reader");
            for lib in ["mfuuid", "ole32", "uuid"] {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
        "macos" => {
            let source = "src/web/portable/av_reader.m";
            let web_find = "src/web/visual/child/find.m";
            println!("cargo:rerun-if-changed={source}");
            println!("cargo:rerun-if-changed={web_find}");
            cc::Build::new()
                .file(source)
                .file(web_find)
                .flag("-fobjc-arc")
                .flag("-fblocks")
                .flag("-Wno-deprecated-declarations")
                .compile("ck_av_reader");
            for framework in [
                "Foundation",
                "AppKit",
                "AVFoundation",
                "CoreMedia",
                "CoreVideo",
                "CoreGraphics",
                "AudioToolbox",
            ] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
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
