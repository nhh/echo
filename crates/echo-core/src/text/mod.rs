//! Texte, wie die Oberflaeche sie zeigt, ohne die Oberflaeche zu kennen:
//! Groessen und Raten, Tagestrenner, Dateiarten und -zeiten, Links im Chat,
//! verdeckte Eingaben und der Zeilenumbruch. Alles reine Funktionen;
//! Zeiten kommen schon in Ortszeit herein, Breiten misst der Aufrufer.

mod byte_sizes;
mod chat_days;
mod file_kinds;
mod file_times;
mod links;
mod masked_text;
mod text_wrap;

pub use byte_sizes::{format_bytes, format_progress, format_rate};
pub use chat_days::{DayLabel, day_label};
pub use file_kinds::{FileKind, file_tag};
pub use file_times::{FileTime, file_time};
pub use links::{LinkSpan, find_links};
pub use masked_text::{MASK, apply_mask, mask_of};
pub use text_wrap::{TextLine, TextMeasure, wrap_lines};
