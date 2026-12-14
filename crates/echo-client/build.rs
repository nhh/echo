//! Bettet unter Windows das App-Icon in die exe ein. GPUI laedt das
//! Fenster- und Taskleisten-Icon aus der Ressource mit der Nummer 1; genau
//! diese Nummer vergibt `winresource` fuer `set_icon`.
//!
//! Das Build-Skript laeuft auf dem Rechner, der baut; nur unter Windows gibt
//! es `winresource`. Anderswo kann nichts scheitern, deshalb hat `main` dort
//! kein `Result` (clippy: `unnecessary_wraps`).

const ICON: &str = "../../assets/brand/echo.ico";

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed={ICON}");
    // Ein Cross-Build von Windows nach Linux bekommt kein Icon.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(ICON)
            .compile()?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    println!("cargo:rerun-if-changed={ICON}");
}
