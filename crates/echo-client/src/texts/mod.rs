//! Werte aus den Bibliotheken in Worte der Oberflaeche (echo-326). echo-core
//! und echo-devices liefern Faelle und Fehlervarianten; nur hier werden sie
//! zu Text aus `locales/*.yml`.

mod devices;
mod time;

pub use devices::{device_error, finding, key_name};
pub use time::{day_label, file_time};
