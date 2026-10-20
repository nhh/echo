//! Abspielen auf `vello::Scene` (GPU ueber wgpu). Geraet, Oberflaeche und
//! `vello::Renderer` legt der Client an, der das Fenster besitzt; hier
//! wird nur kodiert. Dadurch braucht dieses Modul zum Testen keine GPU.

use kurbo::Affine;
use peniko::{BlendMode, Fill, ImageBrush};

pub use vello;

use super::draw_list::{Brush, Cmd, DrawList, Shape};

/// Ruft `$body` mit der konkreten kurbo-Form auf; vello will den Typ.
macro_rules! with_shape {
    ($list:expr, $shape:expr, |$s:ident| $body:expr) => {
        match $shape {
            Shape::Rect($s) => $body,
            Shape::RoundedRect($s) => $body,
            Shape::Circle($s) => $body,
            Shape::Line($s) => $body,
            Shape::Path(a, b) => {
                let $s = &$list.path_elements(*a, *b);
                $body
            }
        }
    };
}

/// Haengt die Liste an `target` an; `root` gilt vor allen Befehlen
/// (etwa die DPI-Skalierung).
pub fn encode(list: &DrawList, target: &mut vello::Scene, root: Affine) {
    for cmd in list.commands() {
        match cmd {
            Cmd::Fill {
                shape,
                brush,
                rule,
                transform,
            } => {
                let brush = convert(brush);
                with_shape!(list, shape, |s| target.fill(
                    *rule,
                    root * *transform,
                    &brush,
                    None,
                    s
                ));
            }
            Cmd::Stroke {
                shape,
                stroke,
                brush,
                transform,
            } => {
                let brush = convert(brush);
                let style = list.stroke_style(*stroke);
                with_shape!(list, shape, |s| target.stroke(
                    &style,
                    root * *transform,
                    &brush,
                    None,
                    s
                ));
            }
            Cmd::Image { brush, transform } => {
                let img = ImageBrush {
                    image: brush.image.data().clone(),
                    sampler: brush.sampler,
                };
                target.draw_image(&img, root * *transform);
            }
            Cmd::BlurredRect {
                rect,
                radius,
                std_dev,
                color,
                transform,
            } => target.draw_blurred_rounded_rect(
                root * *transform,
                *rect,
                *color,
                *radius,
                *std_dev,
            ),
            Cmd::Glyphs {
                font,
                size,
                brush,
                glyphs,
                transform,
            } => {
                let brush = convert(brush);
                target
                    .draw_glyphs(font)
                    .font_size(*size)
                    .hint(true)
                    .transform(root * *transform)
                    .brush(&brush)
                    .draw(
                        Fill::NonZero,
                        list.glyphs(glyphs.clone()).iter().map(|g| vello::Glyph {
                            id: g.id,
                            x: g.x,
                            y: g.y,
                        }),
                    );
            }
            Cmd::PushLayer {
                clip,
                alpha,
                transform,
            } => {
                let t = root * *transform;
                if *alpha >= 1.0 {
                    with_shape!(list, clip, |s| target.push_clip_layer(Fill::NonZero, t, s));
                } else {
                    with_shape!(list, clip, |s| target.push_layer(
                        Fill::NonZero,
                        BlendMode::default(),
                        *alpha,
                        t,
                        s
                    ));
                }
            }
            Cmd::PopLayer => target.pop_layer(),
        }
    }
}

/// Unser Pinsel (Bild als [`super::Image`]) als vello-Pinsel.
fn convert(brush: &Brush) -> peniko::Brush {
    match brush {
        Brush::Solid(c) => peniko::Brush::Solid(*c),
        Brush::Gradient(g) => peniko::Brush::Gradient(g.clone()),
        Brush::Image(i) => peniko::Brush::Image(ImageBrush {
            image: i.image.data().clone(),
            sampler: i.sampler,
        }),
    }
}

#[cfg(test)]
mod tests {
    use kurbo::{BezPath, Circle, Point, Rect, Stroke};
    use peniko::Gradient;

    use super::*;
    use crate::gfx::{Color, Image};
    use crate::text::{FontId, TextSystem};

    #[test]
    fn encodes_every_command() {
        let mut s = DrawList::new();
        let img = Image::from_rgba8(1, 1, vec![1, 2, 3, 255]).unwrap();
        s.fill(&Rect::new(0.0, 0.0, 1.0, 1.0), Color::BLACK);
        s.fill(
            &Circle::new((1.0, 1.0), 1.0),
            Gradient::new_linear((0.0, 0.0), (1.0, 0.0)),
        );
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((3.0, 3.0));
        s.stroke(&p, &Stroke::new(1.0), Color::WHITE);
        s.fill(&Rect::new(0.0, 0.0, 1.0, 1.0), Brush::Image(img.brush()));
        s.draw_image(&img, Rect::new(0.0, 0.0, 4.0, 4.0), 0.5);
        s.blurred_rect(Rect::new(0.0, 0.0, 4.0, 4.0), 2.0, 1.0, Color::BLACK);
        let mut text = TextSystem::new();
        s.draw_text(
            &text.shape(FontId::REGULAR, "Hä"),
            Point::new(0.0, 10.0),
            12.0,
            Color::BLACK,
        );
        s.push_clip(&Rect::new(0.0, 0.0, 2.0, 2.0));
        s.pop_layer();
        s.push_layer(&p, 0.5);
        s.pop_layer();
        let mut target = vello::Scene::new();
        encode(&s, &mut target, Affine::scale(2.0));
        assert!(!target.encoding().is_empty());
        assert!(target.encoding().n_paths >= 6);
    }
}
