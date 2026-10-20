//! Abspielen auf `vello_cpu`: `--shot`, Tests und Rueckfall ohne GPU.
//! Rendert mehrfaedig, wenn der Rechner mehrere Kerne hat.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use kurbo::{Affine, BezPath, Rect};
use peniko::{Fill, FontData, WeakBlob};
/// Ein gerendertes Bild (vormultipliziertes RGBA8).
pub use vello_cpu::Pixmap;
use vello_cpu::{ImageSource, PaintType, RenderContext, RenderSettings, Resources};

use super::draw_list::{Brush, Cmd, DrawList, ImageBrush, PlacedGlyph, Shape, shape_path};
use super::{Color, Image};
use crate::units::f32_of;

/// Fehler beim Schreiben eines Bildes.
#[derive(Debug, thiserror::Error)]
pub enum ShotError {
    #[error("PNG nicht kodierbar: {0}")]
    Encode(#[from] png::EncodingError),
    #[error("Datei nicht schreibbar: {0}")]
    Io(#[from] std::io::Error),
}

type ImageCache = HashMap<u64, (vello_common::paint::ImageId, WeakBlob<u8>)>;

/// Ein CPU-Renderer mit seinen dauerhaften Ressourcen (Glyphen-Cache,
/// registrierte Bilder). Einer je Ausgabe, zwischen Frames wiederverwenden.
pub struct CpuRenderer {
    ctx: Option<RenderContext>,
    resources: Resources,
    images: ImageCache,
    path: BezPath,
    glyphs: Vec<vello_cpu::Glyph>,
    threads: Option<u16>,
}

impl std::fmt::Debug for CpuRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CpuRenderer")
            .field("images", &self.images.len())
            .field("threads", &self.threads)
            .finish_non_exhaustive()
    }
}

impl Default for CpuRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuRenderer {
    /// Mit so vielen Faeden, wie vello_cpu fuer richtig haelt.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ctx: None,
            resources: Resources::new(),
            images: HashMap::new(),
            path: BezPath::new(),
            glyphs: Vec::new(),
            threads: None,
        }
    }

    /// Mit fester Zahl von Hilfsfaeden (0 = alles im aufrufenden Faden).
    #[must_use]
    pub fn with_threads(threads: u16) -> Self {
        Self {
            threads: Some(threads),
            ..Self::new()
        }
    }

    /// Wie viele Bilder gerade registriert sind (Tests, Messung).
    #[must_use]
    pub fn cached_images(&self) -> usize {
        self.images.len()
    }

    /// Rendert die Liste in ein neues Pixmap. `root` steht vor allen
    /// Befehlen (etwa `Affine::scale(dpi)`), `background` fuellt zuerst.
    pub fn render(
        &mut self,
        list: &DrawList,
        width: u16,
        height: u16,
        root: Affine,
        background: Color,
    ) -> Pixmap {
        let mut pixmap = Pixmap::new(width.max(1), height.max(1));
        self.render_into(list, root, background, &mut pixmap);
        pixmap
    }

    /// Rendert in ein vorhandenes Pixmap (dessen Groesse gilt).
    pub fn render_into(
        &mut self,
        list: &DrawList,
        root: Affine,
        background: Color,
        target: &mut Pixmap,
    ) {
        let (w, h) = (target.width(), target.height());
        let ctx = match &mut self.ctx {
            Some(ctx) if ctx.width() == w && ctx.height() == h => {
                ctx.reset();
                ctx
            }
            slot => {
                let mut settings = RenderSettings::default();
                if let Some(n) = self.threads {
                    settings.num_threads = n;
                }
                slot.insert(RenderContext::new_with(w, h, settings))
            }
        };
        if background.components[3] > 0.0 {
            ctx.set_transform(Affine::IDENTITY);
            ctx.set_paint(background);
            ctx.fill_rect(&Rect::new(0.0, 0.0, f64::from(w), f64::from(h)));
        }
        let mut replay = Replay {
            ctx,
            resources: &mut self.resources,
            images: &mut self.images,
            path: &mut self.path,
            glyphs: &mut self.glyphs,
        };
        replay.list(list, root);
        ctx.flush();
        ctx.render(target.as_mut(), &mut self.resources);
        self.prune_images();
    }

    /// Bilder, die niemand mehr haelt, aus dem Renderer entfernen.
    fn prune_images(&mut self) {
        let resources = &mut self.resources;
        self.images.retain(|_, (id, weak)| {
            let alive = weak.upgrade().is_some();
            if !alive {
                resources.destroy_image(*id);
            }
            alive
        });
    }
}

struct Replay<'a> {
    ctx: &'a mut RenderContext,
    resources: &'a mut Resources,
    images: &'a mut ImageCache,
    path: &'a mut BezPath,
    glyphs: &'a mut Vec<vello_cpu::Glyph>,
}

impl Replay<'_> {
    fn list(&mut self, list: &DrawList, base: Affine) {
        for cmd in list.commands() {
            match cmd {
                Cmd::Fill {
                    shape,
                    brush,
                    rule,
                    transform,
                } => {
                    self.prepare(base * *transform, brush);
                    self.ctx.set_fill_rule(*rule);
                    if let Shape::Rect(r) = shape {
                        self.ctx.fill_rect(r);
                    } else {
                        shape_path(list, shape, self.path);
                        self.ctx.fill_path(self.path);
                    }
                }
                Cmd::Stroke {
                    shape,
                    stroke,
                    brush,
                    transform,
                } => {
                    self.prepare(base * *transform, brush);
                    self.ctx.set_stroke(list.stroke_style(*stroke));
                    if let Shape::Rect(r) = shape {
                        self.ctx.stroke_rect(r);
                    } else {
                        shape_path(list, shape, self.path);
                        self.ctx.stroke_path(self.path);
                    }
                }
                Cmd::Image { brush, transform } => self.draw_image(brush, base * *transform),
                Cmd::BlurredRect {
                    rect,
                    radius,
                    std_dev,
                    color,
                    transform,
                } => {
                    self.ctx.set_transform(base * *transform);
                    self.ctx.set_paint(*color);
                    self.ctx.set_paint_transform(Affine::IDENTITY);
                    self.ctx.fill_blurred_rounded_rect(
                        rect,
                        f32_of(*radius),
                        f32_of(*std_dev),
                        false,
                    );
                }
                Cmd::Glyphs {
                    font,
                    size,
                    brush,
                    glyphs,
                    transform,
                } => {
                    self.prepare(base * *transform, brush);
                    self.draw_glyphs(font, *size, list.glyphs(glyphs.clone()));
                }
                Cmd::PushLayer {
                    clip,
                    alpha,
                    transform,
                } => {
                    self.ctx.set_transform(base * *transform);
                    shape_path(list, clip, self.path);
                    self.ctx.set_fill_rule(Fill::NonZero);
                    let alpha = (*alpha < 1.0).then_some(*alpha);
                    self.ctx
                        .push_layer(Some(&*self.path), None, alpha, None, None);
                }
                Cmd::PopLayer => self.ctx.pop_layer(),
            }
        }
    }

    fn draw_image(&mut self, brush: &ImageBrush, transform: Affine) {
        self.ctx.set_transform(transform);
        let paint = self.image(brush);
        self.ctx.set_paint(paint);
        self.ctx.set_paint_transform(Affine::IDENTITY);
        self.ctx.set_fill_rule(Fill::NonZero);
        let img = &brush.image;
        self.ctx.fill_rect(&Rect::new(
            0.0,
            0.0,
            f64::from(img.width()),
            f64::from(img.height()),
        ));
    }

    fn draw_glyphs(&mut self, font: &FontData, size: f32, glyphs: &[PlacedGlyph]) {
        self.ctx.set_fill_rule(Fill::NonZero);
        self.glyphs.clear();
        self.glyphs.extend(glyphs.iter().map(|g| vello_cpu::Glyph {
            id: g.id,
            x: g.x,
            y: g.y,
        }));
        self.ctx
            .glyph_run(self.resources, font)
            .font_size(size)
            .hint(true)
            .fill_glyphs(self.glyphs.iter().copied());
    }

    fn prepare(&mut self, transform: Affine, brush: &Brush) {
        self.ctx.set_transform(transform);
        let paint = self.paint(brush);
        self.ctx.set_paint(paint);
        self.ctx.set_paint_transform(Affine::IDENTITY);
    }

    fn paint(&mut self, brush: &Brush) -> PaintType {
        match brush {
            Brush::Solid(c) => PaintType::Solid(*c),
            Brush::Gradient(g) => PaintType::Gradient(g.clone()),
            Brush::Image(img) => self.image(img),
        }
    }

    fn image(&mut self, brush: &ImageBrush) -> PaintType {
        let id = self.register(&brush.image);
        PaintType::Image(vello_cpu::Image {
            image: ImageSource::opaque_id(id),
            sampler: brush.sampler,
        })
    }

    fn register(&mut self, image: &Image) -> vello_common::paint::ImageId {
        if let Some((id, _)) = self.images.get(&image.id()) {
            return *id;
        }
        let pixels = image
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| vello_cpu::color::PremulRgba8 {
                r: p[0],
                g: p[1],
                b: p[2],
                a: p[3],
            })
            .collect();
        // Image::check begrenzt beide Seiten auf u16.
        let w = u16::try_from(image.width()).unwrap_or(u16::MAX);
        let h = u16::try_from(image.height()).unwrap_or(u16::MAX);
        let pixmap = Pixmap::from_parts(pixels, w, h);
        let id = self.resources.register_image(Arc::new(pixmap));
        self.images
            .insert(image.id(), (id, image.data().data.downgrade()));
        id
    }
}

/// Rendert eine Liste einmalig ohne Skalierung (eigener Renderer).
#[must_use]
pub fn render(list: &DrawList, width: u16, height: u16, background: Color) -> Pixmap {
    CpuRenderer::new().render(list, width, height, Affine::IDENTITY, background)
}

/// Ein Pixel als gerades RGBA8 (nicht vormultipliziert).
#[must_use]
pub fn pixel(pixmap: &Pixmap, x: u16, y: u16) -> [u8; 4] {
    let p = pixmap.sample(x, y);
    unpremultiply([p.r, p.g, p.b, p.a])
}

fn unpremultiply(p: [u8; 4]) -> [u8; 4] {
    let a = u16::from(p[3]);
    if a == 0 || a == 255 {
        return p;
    }
    let f = |c: u8| u8::try_from(((u16::from(c) * 255 + a / 2) / a).min(255)).unwrap_or(u8::MAX);
    [f(p[0]), f(p[1]), f(p[2]), p[3]]
}

/// Das Pixmap als gerades RGBA8, Zeile fuer Zeile.
#[must_use]
pub fn to_rgba8(pixmap: &Pixmap) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixmap.data().len() * 4);
    for p in pixmap.data() {
        rgba.extend_from_slice(&unpremultiply([p.r, p.g, p.b, p.a]));
    }
    rgba
}

/// Kodiert ein Pixmap als PNG (gerades RGBA8).
pub fn encode_png(pixmap: &Pixmap) -> Result<Vec<u8>, ShotError> {
    let rgba = to_rgba8(pixmap);
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(
            &mut out,
            u32::from(pixmap.width()),
            u32::from(pixmap.height()),
        );
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&rgba)?;
    }
    Ok(out)
}

/// Schreibt ein Pixmap als PNG-Datei.
pub fn write_png(path: &Path, pixmap: &Pixmap) -> Result<(), ShotError> {
    std::fs::write(path, encode_png(pixmap)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use kurbo::{Circle, RoundedRect, Stroke};
    use peniko::Gradient;

    use super::*;
    use crate::gfx::rgb;

    const RED: Color = rgb(0xFF_0000);
    const BLUE: Color = rgb(0x00_00FF);

    fn draw(list: &DrawList, w: u16, h: u16) -> Pixmap {
        CpuRenderer::with_threads(0).render(list, w, h, Affine::IDENTITY, Color::WHITE)
    }

    #[test]
    fn fills_rects_over_the_background() {
        let mut s = DrawList::new();
        s.fill(&Rect::new(2.0, 2.0, 6.0, 6.0), RED);
        let p = draw(&s, 8, 8);
        assert_eq!(pixel(&p, 3, 3), [255, 0, 0, 255]);
        assert_eq!(pixel(&p, 0, 0), [255, 255, 255, 255]);
        let clear = CpuRenderer::new().render(&s, 8, 8, Affine::IDENTITY, Color::TRANSPARENT);
        assert_eq!(pixel(&clear, 7, 7), [0, 0, 0, 0]);
    }

    #[test]
    fn root_transform_scales_for_hidpi() {
        let mut s = DrawList::new();
        s.fill(&Rect::new(0.0, 0.0, 2.0, 2.0), RED);
        let p = CpuRenderer::new().render(&s, 8, 8, Affine::scale(2.0), Color::WHITE);
        assert_eq!(pixel(&p, 3, 3), [255, 0, 0, 255]);
        assert_eq!(pixel(&p, 5, 5), [255, 255, 255, 255]);
    }

    #[test]
    fn strokes_shapes_gradients_layers_and_images() {
        let mut s = DrawList::new();
        s.stroke(&Rect::new(1.0, 1.0, 9.0, 9.0), &Stroke::new(2.0), BLUE);
        s.fill(&Circle::new((5.0, 15.0), 3.0), RED);
        s.stroke(
            &RoundedRect::new(11.0, 11.0, 19.0, 19.0, 2.0),
            &Stroke::new(1.0),
            BLUE,
        );
        let g = Gradient::new_linear((20.0, 0.0), (40.0, 0.0)).with_stops([RED, BLUE]);
        s.fill(&Rect::new(20.0, 0.0, 40.0, 4.0), g);
        // Clip schneidet die rechte Haelfte ab, Deckkraft halbiert.
        s.push_layer(&Rect::new(20.0, 10.0, 25.0, 20.0), 0.5);
        s.fill(&Rect::new(20.0, 10.0, 30.0, 20.0), BLUE);
        s.pop_layer();
        let img = Image::from_rgba8(1, 1, vec![0, 255, 0, 255]).unwrap();
        s.draw_image(&img, Rect::new(30.0, 30.0, 34.0, 34.0), 1.0);
        s.blurred_rect(Rect::new(2.0, 30.0, 12.0, 38.0), 2.0, 1.0, Color::BLACK);
        let mut r = CpuRenderer::with_threads(0);
        let p = r.render(&s, 40, 40, Affine::IDENTITY, Color::WHITE);
        assert_eq!(pixel(&p, 1, 5), [0, 0, 255, 255]);
        assert_eq!(pixel(&p, 5, 5), [255, 255, 255, 255]);
        assert_eq!(pixel(&p, 5, 15), [255, 0, 0, 255]);
        let left = pixel(&p, 21, 1);
        assert!(left[0] > 200 && left[2] < 60, "{left:?}");
        let half = pixel(&p, 22, 15);
        assert!(half[2] == 255 && half[0] > 100 && half[0] < 150, "{half:?}");
        assert_eq!(pixel(&p, 27, 15), [255, 255, 255, 255]);
        assert_eq!(pixel(&p, 32, 32), [0, 255, 0, 255]);
        assert!(pixel(&p, 7, 34)[0] < 100, "Schatten fehlt");
        assert_eq!(r.cached_images(), 1);
        drop(s);
        drop(img);
        r.render(&DrawList::new(), 40, 40, Affine::IDENTITY, Color::WHITE);
        assert_eq!(r.cached_images(), 0, "verwaiste Bilder werden entfernt");
    }

    #[test]
    fn text_puts_ink_on_the_page() {
        let mut text = crate::text::TextSystem::new();
        let run = text.shape(crate::text::FontId::REGULAR, "Äpfel über Öl");
        let mut s = DrawList::new();
        s.draw_text(&run, kurbo::Point::new(2.0, 20.0), 16.0, Color::BLACK);
        let p = draw(&s, 120, 28);
        let dark = to_rgba8(&p)
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] < 128)
            .count();
        assert!(dark > 50, "nur {dark} dunkle Pixel");
    }

    #[test]
    fn writes_png_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shot.png");
        let p = render(&DrawList::new(), 3, 2, RED);
        write_png(&path, &p).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"\x89PNG"));
        assert!(write_png(&dir.path().join("fehlt").join("x.png"), &p).is_err());
        assert_eq!(unpremultiply([64, 0, 0, 128]), [128, 0, 0, 128]);
        assert!(format!("{:?}", CpuRenderer::default()).contains("CpuRenderer"));
    }
}
