//! Sprache und Musik im Kanal, ohne Geraet: Codec, Postfach und
//! Jitter-Puffer je Sprecher, Mixer fuer Sprache und Musik, Sprechanzeige
//! und die Pipelines fuer Aufnahme und Wiedergabe, die ein Geraete-Layer
//! antreibt.
//!
//! ```text
//! Aufnahme:   Geraet -> CapturePipeline -> CaptureHost (Session)
//! Wiedergabe: Session -> VoiceReceiver -> VoiceInput/MusicInput
//!             ==Ringpuffer==> VoiceMixer/MusicMixer -> PlaybackPipeline -> Geraet
//! ```
//!
//! Die Netz-Seiten (`VoiceInput`, `MusicInput`) duerfen allokieren; die
//! Render-Seiten und die Pipelines nicht (CLAUDE.md 4).

mod capture;
mod codec;
mod cues;
mod inbox;
mod jitter;
mod mixer;
mod music;
mod playback;
mod receive;
mod sources;
mod talking;

pub use capture::{CaptureControls, CaptureEvents, CaptureHost, CapturePipeline, CaptureSettings};
pub use codec::{
    CodecError, FRAME_MS, FRAME_SAMPLES, FrameDecoder, FrameEncoder, MAX_PACKET_BYTES,
    MUSIC_BITRATE, MUSIC_CHANNELS, MUSIC_FRAME_VALUES, Opus, StreamKind, VOICE_BITRATE, VoiceCodec,
};
pub use cues::{Cue, CuePlayer, CueTrigger, cue_player};
pub use jitter::{JitterBuffer, Step};
pub use mixer::{MAX_SPEAKERS, VoiceInput, VoiceMixer, voice_mixer};
pub use music::{
    AHEAD_OF_PICTURE_MS, MAX_MUSIC_SOURCES, MusicInput, MusicMixer, PREBUFFER, PictureClock,
    music_mixer,
};
pub use playback::{PlaybackControls, PlaybackPipeline};
pub use receive::VoiceReceiver;
pub use sources::AtomicF32;
pub use talking::TalkingTracker;
