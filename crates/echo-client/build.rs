//! Bettet unter Windows das App-Icon in die exe ein. GPUI laedt das
//! Fenster- und Taskleisten-Icon aus der Ressource mit der Nummer 1; genau
//! diese Nummer vergibt `winresource` fuer `set_icon`.

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../../assets/brand/echo.ico");
    // Das Build-Skript laeuft auf dem Rechner, der baut; nur dort gibt es
    // `winresource`. Ein Cross-Build nach Windows bleibt ohne Icon.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_icon()?;
    }
    Ok(())
}

#[cfg(windows)]
fn embed_icon() -> std::io::Result<()> {
    winresource::WindowsResource::new()
        .set_icon("../../assets/brand/echo.ico")
        .compile()
}
