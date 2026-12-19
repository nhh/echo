//! Wie gross und wie oft gesendet wird, wie beim C#-Client (echo-66): eine
//! Stufe legt die hoechste Aufloesung fest, die Bitrate folgt daraus.

use std::time::Duration;

/// Bilder je Sekunde, wenn der Nutzer nichts waehlt.
pub const STANDARD_FPS: u32 = 30;

/// Was zur Wahl steht: 5 fps fuer Dokumente/Code mit minimaler Last, bis
/// 60 fps fuer Spiele. Mehr als 60 schafft der Encoder in Rust bei 1080p
/// nicht (echo-234).
pub const FRAME_RATES: [u32; 4] = [5, 15, 30, 60];

/// Sicherheits-Intervall fuer automatische Keyframes. Neue Zuschauer und
/// Paketverlust loesen ohnehin sofort per `KeyframeRequest` ein Keyframe aus,
/// sodass 10 s periodische Keyframe-Bursts ueber WLAN/LTE drastisch reduzieren.
pub const KEYFRAME_INTERVAL: Duration = Duration::from_secs(10);

const MIN_BITRATE: u64 = 1_500_000;
const MAX_BITRATE: u64 = 12_000_000;
/// Bits je Pixel und Bild mal 100, wie `H264Encoder.SuggestBitrate` in C#.
const BITS_PER_PIXEL_PERCENT: u64 = 12;

/// Eine Bildgroesse in Pixeln.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoSize {
    pub width: u32,
    pub height: u32,
}

/// Die Stufen der Aufloesung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoQuality {
    P480,
    P720,
    #[default]
    P1080,
    /// So gross, wie die Quelle ist.
    Source,
}

impl VideoQuality {
    pub const ALL: [Self; 4] = [Self::P480, Self::P720, Self::P1080, Self::Source];

    /// Kompakte Kennzahl fuer lockfreie `AtomicU8`-Steuerung zwischen Threads.
    #[must_use]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::P480 => 0,
            Self::P720 => 1,
            Self::P1080 => 2,
            Self::Source => 3,
        }
    }

    /// Rueckwandlung aus [`Self::to_u8`]; unbekannte Werte fallen auf den
    /// Standard (`1080p`) zurueck.
    #[must_use]
    pub const fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::P480,
            1 => Self::P720,
            3 => Self::Source,
            _ => Self::P1080,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::P480 => "480p",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
            Self::Source => "Quelle",
        }
    }

    fn bounds(self) -> Option<VideoSize> {
        let size = |width, height| Some(VideoSize { width, height });
        match self {
            Self::P480 => size(854, 480),
            Self::P720 => size(1280, 720),
            Self::P1080 => size(1920, 1080),
            Self::Source => None,
        }
    }

    /// Die Sendegroesse: hoechstens die Flaeche der Stufe, Seitenverhaeltnis
    /// wie die Quelle, nie groesser als sie, gerade Kanten (I420 halbiert
    /// fuer die Farbe).
    #[must_use]
    pub fn fit(self, source: VideoSize) -> VideoSize {
        let scale = self.bounds().map_or(1.0, |b| {
            (f64::from(b.width) / f64::from(source.width.max(1)))
                .min(f64::from(b.height) / f64::from(source.height.max(1)))
                .min(1.0)
        });
        // Abschneiden ist gewollt: die Kante darf nur kleiner werden.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let even = |v: u32| ((f64::from(v) * scale) as u32 & !1).max(2);
        VideoSize {
            width: even(source.width),
            height: even(source.height),
        }
    }
}

/// Die Bitrate fuer Groesse und Rate in Bit je Sekunde.
#[must_use]
pub fn bitrate(size: VideoSize, fps: u32) -> u32 {
    let bits =
        u64::from(size.width) * u64::from(size.height) * u64::from(fps) * BITS_PER_PIXEL_PERCENT
            / 100;
    u32::try_from(bits.clamp(MIN_BITRATE, MAX_BITRATE)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const QHD: VideoSize = VideoSize {
        width: 2560,
        height: 1440,
    };

    #[test]
    fn a_large_screen_shrinks_to_the_step_and_keeps_its_shape() {
        let fit = VideoQuality::P1080.fit(QHD);
        assert_eq!((fit.width, fit.height), (1920, 1080));
        let fit = VideoQuality::P720.fit(VideoSize {
            width: 1920,
            height: 1200,
        });
        assert_eq!((fit.width, fit.height), (1152, 720));
    }

    #[test]
    fn nothing_grows_and_edges_are_even() {
        let small = VideoSize {
            width: 801,
            height: 601,
        };
        assert_eq!(
            VideoQuality::P1080.fit(small),
            VideoSize {
                width: 800,
                height: 600
            }
        );
        assert_eq!(VideoQuality::Source.fit(QHD), QHD);
        let tiny = VideoQuality::P480.fit(VideoSize {
            width: 1,
            height: 1,
        });
        assert_eq!((tiny.width, tiny.height), (2, 2));
    }

    #[test]
    fn the_bitrate_follows_the_size_within_bounds() {
        let p1080 = VideoSize {
            width: 1920,
            height: 1080,
        };
        assert_eq!(bitrate(p1080, 30), 7_464_960);
        assert_eq!(bitrate(p1080, 60), 12_000_000);
        assert_eq!(
            bitrate(
                VideoSize {
                    width: 320,
                    height: 240
                },
                15
            ),
            1_500_000
        );
        assert_eq!(VideoQuality::ALL.map(VideoQuality::label)[3], "Quelle");
        for q in VideoQuality::ALL {
            assert_eq!(VideoQuality::from_u8(q.to_u8()), q);
        }
        assert_eq!(VideoQuality::from_u8(99), VideoQuality::P1080);
        assert_eq!(FRAME_RATES, [5, 15, 30, 60]);
    }
}
