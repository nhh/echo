//! Spielt GIFs und animierte WebPs ab, ohne sie ganz in den Speicher zu
//! holen (echo-380). GPUI dekodiert alle Einzelbilder auf einmal: aus 11 MB
//! GIF werden so 1,3 GB. Hier dekodiert ein eigener Thread je Animation
//! immer nur das naechste Bild und wartet, bis es jemand abholt.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{App, EntityId, ImageCacheError, RenderImage, Task};
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder as _, Frames, ImageResult};
use tokio::sync::mpsc;

/// So viele fertige Bilder warten hoechstens; eins mehr haelt der Thread.
const AHEAD: usize = 1;
/// Kuerzere Pausen meinen "so schnell wie frueher ueblich"; Browser machen
/// daraus dasselbe.
const TOO_SHORT: Duration = Duration::from_millis(10);
const USUAL_DELAY: Duration = Duration::from_millis(100);

/// Ein Einzelbild und wie lange es steht.
pub(super) type Step = (Arc<RenderImage>, Duration);
pub(super) type Steps = mpsc::Receiver<Result<Step, ImageCacheError>>;

/// Eine laufende Animation. Sie rueckt nur weiter, wenn ihr Bild gezeichnet
/// wurde: was niemand sieht, kostet keine Rechenzeit.
pub(super) struct Animation {
    current: Option<Result<Arc<RenderImage>, ImageCacheError>>,
    /// Ab wann das naechste Bild dran ist.
    due: Instant,
    /// Fehlt, solange [`Self::waiting`] darauf wartet, und am Ende.
    steps: Option<Steps>,
    waiting: Option<Task<()>>,
    /// Wer neu zeichnen muss, wenn das Bild wechselt.
    watchers: HashSet<EntityId>,
}

impl Animation {
    pub(super) fn open(path: &Path) -> Self {
        Self {
            current: None,
            due: Instant::now(),
            steps: Some(decode(path.to_owned())),
            waiting: None,
            watchers: HashSet::new(),
        }
    }

    /// Das Bild, das jetzt steht; `None`, solange das erste noch fehlt.
    pub(super) fn current(&self) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        self.current.clone()
    }

    pub(super) fn watch(&mut self, view: EntityId) {
        self.watchers.insert(view);
    }

    /// Womit und bis wann auf das naechste Bild zu warten ist; `None`, wenn
    /// das schon jemand tut oder keins mehr kommt.
    pub(super) fn take_steps(&mut self) -> Option<(Steps, Instant)> {
        Some((self.steps.take()?, self.due))
    }

    pub(super) fn wait_with(&mut self, task: Task<()>) {
        self.waiting = Some(task);
    }

    /// Zeigt, was angekommen ist, und gibt das alte Bild auch auf der
    /// Grafikkarte frei.
    pub(super) fn advance(
        &mut self,
        next: Option<Result<Step, ImageCacheError>>,
        steps: Steps,
        cx: &mut App,
    ) {
        self.waiting = None;
        match next {
            Some(Ok((image, delay))) => {
                self.due = (self.due + delay).max(Instant::now());
                self.steps = Some(steps);
                self.free(cx);
                self.current = Some(Ok(image));
            }
            Some(Err(error)) if self.current.is_none() => self.current = Some(Err(error)),
            None if self.current.is_none() => {
                self.current = Some(Err(ImageCacheError::Asset("keine Einzelbilder".into())));
            }
            // Ein einzelnes Bild oder ein kaputtes Ende: das letzte bleibt.
            Some(Err(_)) | None => {}
        }
        for view in self.watchers.drain() {
            cx.notify(view);
        }
    }

    /// Nimmt das gezeigte Bild von der Grafikkarte.
    pub(super) fn free(&mut self, cx: &mut App) {
        if let Some(Ok(image)) = self.current.take() {
            cx.drop_image(image, None);
        }
    }
}

/// Ob die Datei mehr als ein Standbild sein kann; entscheidet die Signatur,
/// der Bildcache speichert ohne Endung.
pub(super) fn is_animated(path: &Path) -> bool {
    /// "RIFF", Laenge, "WEBP", "VP8X", Laenge, dann die Merkmale.
    const WEBP_HEAD: usize = 21;
    const WEBP_ANIMATED: u8 = 0b10;
    let mut head = Vec::with_capacity(WEBP_HEAD);
    let read = File::open(path).and_then(|f| f.take(WEBP_HEAD as u64).read_to_end(&mut head));
    if read.is_err() {
        return false;
    }
    let webp = head.len() == WEBP_HEAD && head.starts_with(b"RIFF") && &head[8..16] == b"WEBPVP8X";
    head.starts_with(b"GIF8") || webp && head[WEBP_HEAD - 1] & WEBP_ANIMATED != 0
}

/// Der Thread endet, sobald niemand mehr zuhoert.
fn decode(path: PathBuf) -> Steps {
    let (sender, receiver) = mpsc::channel(AHEAD);
    // Startet er nicht, ist der Kanal zu und das Bild gilt als kaputt.
    let _ = std::thread::Builder::new()
        .name("echo-animation".into())
        .spawn(move || play(&path, &sender));
    receiver
}

/// Spielt endlos; ein einzelnes Bild nur einmal.
fn play(path: &Path, sender: &mpsc::Sender<Result<Step, ImageCacheError>>) {
    loop {
        let frames = match open(path) {
            Ok(frames) => frames,
            Err(error) => {
                let _ = sender.blocking_send(Err(ImageCacheError::Image(Arc::new(error))));
                return;
            }
        };
        let mut count = 0;
        // Nach einem kaputten Bild kaeme aus dem Dekoder nichts Brauchbares.
        for frame in frames.map_while(Result::ok) {
            count += 1;
            if sender.blocking_send(Ok(step(frame))).is_err() {
                return;
            }
        }
        if count < 2 {
            return;
        }
    }
}

fn open(path: &Path) -> ImageResult<Frames<'static>> {
    let file = || File::open(path).map(BufReader::new);
    if echo_core::is_gif(path) {
        return Ok(GifDecoder::new(file()?)?.into_frames());
    }
    let mut decoder = WebPDecoder::new(file()?)?;
    decoder.set_background_color(image::Rgba([0; 4]))?;
    Ok(decoder.into_frames())
}

fn step(mut frame: image::Frame) -> Step {
    let delay = shown_for(frame.delay().into());
    // GPUI erwartet BGRA.
    for pixel in frame.buffer_mut().pixels_mut() {
        pixel.0.swap(0, 2);
    }
    (Arc::new(RenderImage::new([frame])), delay)
}

fn shown_for(delay: Duration) -> Duration {
    if delay <= TOO_SHORT {
        USUAL_DELAY
    } else {
        delay
    }
}

#[cfg(test)]
mod tests {
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba, RgbaImage};

    use super::*;

    fn gif(dir: &Path, reds: &[u8]) -> PathBuf {
        let path = dir.join(format!("{}", reds.len()));
        let mut encoder = GifEncoder::new(File::create(&path).unwrap());
        for red in reds {
            let picture = RgbaImage::from_pixel(4, 4, Rgba([*red, 0, 0, 255]));
            let delay = Delay::from_numer_denom_ms(50, 1);
            encoder
                .encode_frame(Frame::from_parts(picture, 0, 0, delay))
                .unwrap();
        }
        path
    }

    fn red(steps: &mut Steps) -> u8 {
        let (image, delay) = steps.blocking_recv().unwrap().unwrap();
        assert_eq!((image.frame_count(), delay.as_millis()), (1, 50));
        image.as_bytes(0).unwrap()[2]
    }

    #[test]
    fn an_animation_repeats_with_one_picture_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut steps = decode(gif(dir.path(), &[0, 255]));
        let seen: Vec<u8> = (0..5).map(|_| red(&mut steps)).collect();
        assert_eq!(seen, [0, 255, 0, 255, 0]);
    }

    #[test]
    fn a_single_picture_ends_and_a_broken_one_fails() {
        let dir = tempfile::tempdir().unwrap();
        let mut single = decode(gif(dir.path(), &[255]));
        assert_eq!(red(&mut single), 255);
        assert!(single.blocking_recv().is_none());
        let broken = dir.path().join("kaputt");
        std::fs::write(&broken, b"GIF89a").unwrap();
        assert!(decode(broken).blocking_recv().unwrap().is_err());
    }

    #[test]
    fn only_animated_files_count() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let webp = |flags: u8| [b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".as_slice(), &[flags]].concat();
        assert!(is_animated(&file("a", b"GIF89a")));
        assert!(is_animated(&file("b", &webp(0b10))));
        assert!(!is_animated(&file("c", &webp(0b1_0000))));
        assert!(!is_animated(&file("d", b"\x89PNG\r\n\x1a\n")));
        assert!(!is_animated(&dir.path().join("fehlt")));
    }

    #[test]
    fn hasty_animations_run_at_the_usual_pace() {
        assert_eq!(shown_for(Duration::ZERO), USUAL_DELAY);
        assert_eq!(shown_for(TOO_SHORT * 2), TOO_SHORT * 2);
    }
}
