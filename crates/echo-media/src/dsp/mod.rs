//! Signalverarbeitung ohne Geraet und ohne Netz: Formatwandlung, Pegel,
//! Resampling, Formung des Mikrofons, Sprachaktivierung und
//! Rauschunterdrueckung. Alles rechnet auf Puffern, die der Aufrufer gibt.

mod activity;
mod gate;
mod noise;
mod pcm;
mod shaping;

pub use activity::{HOLD_FRAMES, KEEP_BELOW_OPEN_DB, SPEECH_PROBABILITY, SpeechActivity};
pub use gate::{DEFAULT_ACTIVATION_DB, TransmitMode, VoiceGate};
pub use noise::{CHUNK_SAMPLES, NoiseSuppressor};
pub use pcm::{
    DeviceFormat, LinearResampler, SAMPLE_RATE, SILENCE_DB, SampleFormat, db_to_meter,
    decode_to_float, encode_from_float, float_to_int16, int16_to_float, rms_db, stereo_to_channels,
    to_mono,
};
pub use shaping::{HighPass, Leveler, SOFT_CLIP_KNEE, SpeechWeight, soft_clip};

#[cfg(test)]
pub(crate) use shaping::tests::sine;
