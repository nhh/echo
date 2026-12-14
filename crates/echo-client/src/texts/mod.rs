//! Werte aus den Bibliotheken in Worte der Oberflaeche (echo-326). echo-core
//! und echo-devices liefern Faelle und Fehlervarianten; nur hier werden sie
//! zu Text aus `locales/*.yml`.

mod devices;
mod session;
mod time;

pub use devices::{device_error, finding, key_name};
pub use session::{
    command, disconnect_reason, failure, image_failure, notice, request_error, transfer_error,
};
pub use time::{day_label, file_time};
