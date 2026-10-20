//! Schreibt die Galerie aller Widgets als PNG, je Seite in Hell und Dunkel:
//! `cargo run -p echo-ui --example gallery -- [ordner] [skalierung]`.
//! Ohne Angaben landen die Bilder in `target/gallery` mit Faktor 1.

use std::path::PathBuf;

use echo_ui::gallery::{Page, render};
use echo_ui::gfx::cpu::{ShotError, write_png};
use echo_ui::tokens::Theme;

fn main() -> Result<(), ShotError> {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .map_or_else(|| PathBuf::from("target/gallery"), PathBuf::from);
    let scale = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    std::fs::create_dir_all(&dir).map_err(ShotError::Io)?;
    for page in Page::ALL {
        for (theme, mode) in [(Theme::LIGHT, "light"), (Theme::DARK, "dark")] {
            let path = dir.join(format!("{}-{mode}.png", page.name()));
            write_png(&path, &render(page, theme, scale))?;
        }
    }
    Ok(())
}
