use resvg::{tiny_skia, usvg};

fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("la interfaz no compila");

    println!("cargo:rerun-if-changed=lang");
    println!("cargo:rerun-if-changed=assets/logo.svg");
    println!("cargo:rerun-if-changed=assets/logo-alert.svg");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    // Windows exige un .ico dentro del .exe: se genera desde el SVG, que es la única fuente.
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (ico, alert) = (out.join("logo.ico"), out.join("logo-alert.ico"));
    write_ico("assets/logo.svg", &ico);
    write_ico("assets/logo-alert.svg", &alert);
    winresource::WindowsResource::new()
        .set_icon(ico.to_str().unwrap())
        // El de la bandeja cuando la RAM pasa del límite (src/tray.rs).
        .set_icon_with_id(alert.to_str().unwrap(), "2")
        .set_manifest_file("assets/app.manifest")
        .set("ProductName", "RAM Saver")
        .set("FileDescription", "RAM Saver")
        .compile()
        .expect("no se pudieron incrustar los recursos de Windows");
}

fn write_ico(svg: &str, out: &std::path::Path) {
    let svg = std::fs::read(svg).unwrap();
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default(), &Default::default()).unwrap();
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16u32, 24, 32, 48, 64, 256] {
        let mut pix = tiny_skia::Pixmap::new(size, size).unwrap();
        let scale = size as f32 / tree.size().width();
        resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pix.as_mut());
        let rgba = pix.pixels().iter().flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        });
        let image = ico::IconImage::from_rgba_data(size, size, rgba.collect());
        dir.add_entry(ico::IconDirEntry::encode(&image).unwrap());
    }
    dir.write(std::fs::File::create(out).unwrap()).unwrap();
}
