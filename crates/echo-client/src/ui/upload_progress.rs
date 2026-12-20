//! Wie weit die Bilder einer Nachricht, eines Posts oder eines Kommentars
//! sind (echo-346): Spinner, "Bild 12 von 40", Gescheiterte und ein Balken
//! ueber alle. Steht ueber der jeweiligen Eingabe, solange etwas hochgeht.

use gpui_kit::component::progress::Progress;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, IntoElement, ParentElement as _, Styled as _, div};
use rust_i18n::t;

use super::typography::Typography as _;
use crate::upload_batch::BatchProgress;

/// Zeile und Balken fuer eine Sendung; `id` unterscheidet die Eingaben.
pub(super) fn render(id: &'static str, progress: BatchProgress, cx: &App) -> AnyElement {
    let line = if progress.total == 1 {
        t!("ui_upload.sending_one").into_owned()
    } else {
        t!(
            "ui_upload.sending_many",
            current = progress.current(),
            total = progress.total
        )
        .into_owned()
    };
    let failed = (progress.failed > 0).then(|| {
        div()
            .text_color(cx.theme().danger)
            .child(t!("ui_upload.failed", n = progress.failed).into_owned())
    });
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .gap_2()
                .meta(cx)
                .child(Spinner::new().small())
                .child(div().flex_1().min_w_0().truncate().child(line))
                .children(failed),
        )
        .child(Progress::new(id).value(progress.fraction * 100.0))
        .into_any_element()
}
