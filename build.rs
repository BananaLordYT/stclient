// Embeds the STClient logo as the Windows .exe icon (also when cross-compiling from Linux with
// mingw's windres). Does nothing for other targets.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Building on Windows with mingw: windres cannot handle spaces in paths ("STClient Development").
        // Build scripts run in the package folder, so use paths relative to it.
        let var = |n: &str| std::env::var(n).unwrap_or_default();
        let rel = std::path::Path::new(&var("OUT_DIR")).strip_prefix(var("CARGO_MANIFEST_DIR")).ok().map(|p| p.to_string_lossy().into_owned())
            .filter(|_| cfg!(windows) && var("CARGO_CFG_TARGET_ENV") == "gnu");
        if rel.is_some() { std::env::set_var("CARGO_MANIFEST_DIR", "."); }
        let mut res = winresource::WindowsResource::new();
        if let Some(rel) = &rel { res.set_toolkit_path(".").set_output_directory(rel); }
        res.set_icon("assets/icon.ico");
        if let Err(e) = res.compile() { println!("cargo:warning=could not embed the icon: {e}"); }
    }
}
