fn main() {
    // Tauri embeds a PNG on Unix. Keep a single source icon for all targets.
    println!("cargo:rerun-if-changed=icons/icon.ico");
    let icons = ico::IconDir::read(std::io::Cursor::new(include_bytes!("icons/icon.ico")))
        .expect("read prototype icon");
    let image = icons.entries()[0].decode().expect("decode prototype icon");
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, image.width(), image.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(image.rgba_data()).unwrap();
        writer.finish().unwrap();
    }
    let path = "gen/icon.png";
    if std::fs::read(path).ok().as_ref() != Some(&bytes) {
        std::fs::create_dir_all("gen").unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    tauri_build::build()
}
