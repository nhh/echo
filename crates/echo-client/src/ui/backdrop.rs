//! Der getoente Hintergrund des Inhalts (echo-366). GPUI kennt nur lineare
//! Verlaeufe, also entsteht das Bild auf der CPU: im Hintergrund, nur wenn
//! sich Farbe oder Groesse aendern. Bis es fertig ist, steht das alte Bild
//! oder eine einfarbige Flaeche da.

use std::sync::Arc;

use gpui_kit::{
    Context, IntoElement, ObjectFit, ParentElement as _, Render, RenderImage, Styled as _,
    StyledImage as _, Window, canvas, div, img, prelude::FluentBuilder as _, rgb,
};

use crate::accent::{self, Accent};

/// Groessere Flaechen bekommen ein gestrecktes Bild; auf weichen Flecken
/// sieht man das nicht, im Speicher schon.
const MAX_SIDE: u32 = 1600;
/// In solchen Schritten waechst das Bild mit dem Fenster, damit ein Ziehen
/// am Rand nicht bei jedem Pixel neu rechnet.
const SIDE_STEP: u32 = 64;

/// Wovon das Bild abhaengt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Wanted {
    accent: Accent,
    width: u32,
    height: u32,
}

struct Painted {
    of: Wanted,
    image: Arc<RenderImage>,
}

#[derive(Default)]
pub(super) struct Backdrop {
    accent: Option<Accent>,
    painted: Option<Painted>,
    /// Es rechnet schon jemand; er sieht danach selbst nach, ob sich der
    /// Wunsch geaendert hat.
    painting: bool,
    size: (u32, u32),
}

impl Backdrop {
    pub(super) fn set_accent(&mut self, accent: Option<Accent>, cx: &mut Context<Self>) {
        self.accent = accent;
        if accent.is_none() {
            self.show(None, cx);
        }
        self.paint(cx);
    }

    fn set_size(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        self.size = image_size(width, height);
        self.paint(cx);
    }

    fn wanted(&self) -> Option<Wanted> {
        let (width, height) = self.size;
        let accent = self.accent?;
        (width > 0 && height > 0).then_some(Wanted {
            accent,
            width,
            height,
        })
    }

    fn paint(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = self.wanted() else {
            return;
        };
        if self.painting || self.painted.as_ref().is_some_and(|p| p.of == wanted) {
            return;
        }
        self.painting = true;
        let work = cx.background_executor().spawn(async move { image(wanted) });
        cx.spawn(async move |this, cx| {
            let image = work.await;
            // Ohne Ansicht braucht auch niemand mehr das Bild.
            let _ = this.update(cx, |this, cx| {
                this.painting = false;
                if this.accent.is_some() {
                    this.show(image.map(|image| Painted { of: wanted, image }), cx);
                }
                this.paint(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Tauscht das Bild; das alte muss auch aus dem Speicher der Grafik.
    fn show(&mut self, painted: Option<Painted>, cx: &mut Context<Self>) {
        if let Some(old) = std::mem::replace(&mut self.painted, painted) {
            cx.drop_image(old.image, None);
        }
    }
}

impl Render for Backdrop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let (width, height) = (bounds.size.width.into(), bounds.size.height.into());
                this.update(cx, |this, cx| this.set_size(width, height, cx));
            },
            |_, (), _, _| {},
        );
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .when_some(self.accent, |area, accent| {
                let [r, g, b] = accent::flat(accent);
                area.bg(rgb(u32::from_be_bytes([0, r, g, b])))
                    .child(measure.absolute().size_full())
            })
            .children(self.painted.as_ref().map(|painted| {
                img(Arc::clone(&painted.image))
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill)
            }))
    }
}

fn image(wanted: Wanted) -> Option<Arc<RenderImage>> {
    let Wanted {
        accent,
        width,
        height,
    } = wanted;
    let pixels = accent::gradient(accent, width, height);
    let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// Die Groesse des Bildes fuer eine Flaeche: in Schritten, hoechstens
/// `MAX_SIDE` an der laengeren Seite.
// Begrenzt auf `MAX_SIDE` und nie negativ; so klein ist f32 genau.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn image_size(width: f32, height: f32) -> (u32, u32) {
    let scale = (MAX_SIDE as f32 / width.max(height).max(1.0)).min(1.0);
    let side = |length: f32| ((length * scale).ceil() as u32).next_multiple_of(SIDE_STEP);
    (side(width), side(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_image_follows_the_area_in_steps_up_to_a_limit() {
        assert_eq!(image_size(0.0, 0.0), (0, 0));
        assert_eq!(image_size(920.0, 674.0), (960, 704));
        assert_eq!(image_size(921.0, 675.0), image_size(920.0, 674.0));
        let (width, height) = image_size(3840.0, 2160.0);
        assert!(width <= MAX_SIDE && height < width, "{width}x{height}");
    }

    #[test]
    fn an_image_has_the_wanted_size() {
        let wanted = Wanted {
            accent: accent::QUICK[0],
            width: 64,
            height: 128,
        };
        let size = image(wanted).unwrap().size(0);
        assert_eq!((size.width.0, size.height.0), (64, 128));
    }
}
