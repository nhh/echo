//! Die Fluent-2-Widgets im Immediate Mode. Jedes Widget ist ein kleiner
//! Wert, der in einem Frame gezeichnet wird und dabei die Eingabe des
//! Frames auswertet; Zustand, der Frames ueberdauert (Text, Auswahl,
//! Scrolllage), haelt der Aufrufer in einem `...State`.

pub mod badge;
pub mod button;
pub mod dialog;
pub mod list;
pub mod menu;
pub mod progress;
mod row;
pub mod scroll;
pub mod select;
pub mod slider;
pub mod splitter;
pub mod tabs;
pub mod text_edit;
pub mod text_field;
pub mod toast;
pub mod toggle;
pub mod tooltip;
pub mod tree;

pub use badge::Avatar;
pub use button::{Button, ButtonKind, ButtonSize, IconButton, Tone};
pub use dialog::{Dialog, DialogFrame};
pub use list::{ListItem, ListResult, ListState, ListView};
pub use menu::{MenuItem, MenuResult, MenuState};
pub use scroll::{ScrollArea, ScrollState};
pub use select::{Dropdown, Segmented};
pub use slider::Slider;
pub use splitter::{SplitterState, splitter};
pub use tabs::{Tab, tab_strip};
pub use text_edit::{EditEffect, EditRules, TextState};
pub use text_field::{TextField, TextResponse};
pub use toast::{Intent, Toast, ToastStack};
pub use toggle::{Checkbox, Radio, Switch};
pub use tree::{Tree, TreeNode, TreeResult, TreeState};
