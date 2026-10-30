//! Der Rahmen um die Oberflaeche: Fenster, GPU, Eingabe des Systems und
//! Zwischenablage. Die App selbst kennt winit nicht.

mod input;
pub mod window;

pub use window::{Waker, WindowError, run};
