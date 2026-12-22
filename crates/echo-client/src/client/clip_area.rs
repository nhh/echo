//! Das Video aus Chat oder Timeline, das gerade laeuft (echo-386).

use std::sync::Arc;

use super::Client;
use crate::clip::{Clip, ClipCommand, ClipState};
use crate::screen::RenderImage;

impl Client {
    /// Spielt ein Video; ein anderes endet.
    pub fn play_clip(&mut self, clip: Clip) {
        self.clips.open(clip, self.settings.min_loading());
    }

    pub fn stop_clip(&mut self) {
        self.clips.stop();
    }

    /// Welches Video wo laeuft und wie es darum steht.
    #[must_use]
    pub fn clip(&self) -> Option<(&Clip, ClipState)> {
        self.clips.clip().zip(self.clips.state())
    }

    #[must_use]
    pub fn clip_picture(&self) -> Option<Arc<RenderImage>> {
        self.clips.picture()
    }

    pub fn control_clip(&mut self, command: ClipCommand) {
        self.clips.control(command);
    }

    /// Lautstaerke und ob stumm.
    #[must_use]
    pub fn clip_volume(&self) -> (f32, bool) {
        (self.clips.volume(), self.clips.muted())
    }

    pub fn set_clip_volume(&mut self, volume: f32) {
        self.clips.set_volume(volume);
    }

    pub fn set_clip_muted(&mut self, muted: bool) {
        self.clips.set_muted(muted);
    }
}
