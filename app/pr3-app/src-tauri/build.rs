fn main() {
    // The bundled frontend: Tauri embeds the files it finds there and so notices when
    // one changes, but not when one appears, as ui/main.js does once src/ is compiled.
    println!("cargo:rerun-if-changed=../ui");
    // Android's library, with its segments aligned for 16 KB memory pages, which phones
    // from Android 15 on may use and Google Play requires; NDK 27's linker aligns them for
    // 4 KB, and Android then warns on opening the app that it is not 16 KB-compatible.
    // Here and not in rustflags, which the Tauri CLI sets for Android through the
    // environment.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
    }
    if std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("apple") {
        let source = "src/documents/folders/media.m";
        println!("cargo:rerun-if-changed={source}");
        for framework in [
            "NaturalLanguage",
            "Vision",
            "ImageIO",
            "AVFoundation",
            "CoreMedia",
            "CoreGraphics",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        cc::Build::new()
            .file(source)
            .flag("-fobjc-arc")
            .compile("pr3_media");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        let source = "src/documents/folders/picker.m";
        println!("cargo:rerun-if-changed={source}");
        println!("cargo:rustc-link-lib=framework=UniformTypeIdentifiers");
        cc::Build::new()
            .file(source)
            .flag("-fobjc-arc")
            .compile("pr3_folder_picker");
    }
    // Folders are named in the singular, so Tauri is told where the capabilities are.
    // With the app's own permissions declared, the webview may call only the commands
    // a capability grants (permission/ui.toml); without them, Tauri allows every one.
    println!("cargo:rerun-if-changed=permission");
    let attributes = tauri_build::Attributes::new()
        .capabilities_path_pattern("./capability/**/*")
        .app_manifest(
            tauri_build::AppManifest::new().permissions_path_pattern("./permission/**/*"),
        );
    // Tauri's resource compiler attaches its Common Controls v6 manifest only
    // to binary targets. The library test harness also imports TaskDialogIndirect
    // and Windows fails to load it with v5. Let MSVC embed the dependency in
    // every linked target, keeping Tauri's icon and version resources.
    let attributes = if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' \
             name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
             processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
        attributes.windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest())
    } else {
        attributes
    };
    if let Err(error) = tauri_build::try_build(attributes) {
        panic!("{error:#}");
    }
}
