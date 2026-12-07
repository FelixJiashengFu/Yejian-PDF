//! Build script for the Yejian PDF desktop app.
//!
//! On Windows this embeds `assets/icon.ico` into the compiled executable so
//! File Explorer, the taskbar, and installers show the Yejian PDF icon
//! instead of a generic Rust binary icon. It is a no-op on every other
//! target (macOS sets its app icon through the `.app` bundle instead, see
//! `scripts/package_release.py`).

fn main() {
    #[cfg(target_os = "windows")]
    {
        let version = env!("CARGO_PKG_VERSION");
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/icon.ico")
            .set("ProductName", "Yejian PDF (页间 PDF)")
            .set(
                "FileDescription",
                "Yejian PDF - Native Rust Retina/HiDPI PDF Reader",
            )
            .set("LegalCopyright", "Copyright (c) Felix Jiasheng Fu")
            .set("ProductVersion", version)
            .set("FileVersion", version);

        if let Err(err) = resource.compile() {
            panic!("failed to embed the Yejian PDF Windows icon: {err}");
        }
    }
}
