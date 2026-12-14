//! Werte aus den Bibliotheken in Worte der Oberflaeche (echo-326). echo-core
//! und echo-devices liefern Faelle und Fehlervarianten; nur hier werden sie
//! zu Text aus `locales/*.yml`.

mod time;

pub use time::{day_label, file_time};
