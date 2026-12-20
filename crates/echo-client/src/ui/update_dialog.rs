//! Der Dialog, wenn ein neuerer Server die eigene Version ablehnt
//! (echo-358): Angebot, Fortschritt und Fehler in einem Rahmen. Den Zustand
//! liest er bei jedem Bild aus dem Client, er selbst haelt keinen.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Entity, IntoElement, ParentElement as _, Styled as _, Window, div,
};
use rust_i18n::t;

use super::ClientView;
use super::layout;
use super::typography::Typography as _;
use crate::app_status::VERSION;
use crate::update::{UpdateState, Version, asset_name, release_page};

const UPDATE_W: f32 = 460.0;

pub(super) fn open(to: Version, view: Entity<ClientView>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let state = view.read(cx).client.update_state().clone();
        // Ein anderes, aelteres Update zaehlt hier nicht.
        let state = if state.target() == Some(to) {
            state
        } else {
            UpdateState::Idle
        };
        dialog
            .title(t!("update.title"))
            .w(super::dialog_w(UPDATE_W, window))
            .child(body(to, &state, cx))
            .footer(footer(to, &state, view.clone(), cx))
    });
}

fn body(to: Version, state: &UpdateState, cx: &App) -> AnyElement {
    let intro = div().child(t!("update.offer", server = to.to_string(), own = VERSION));
    let column = v_flex().gap_3().child(intro);
    match state {
        UpdateState::Idle => column
            .child(div().note(cx).child(if asset_name(to).is_some() {
                t!("update.offer_hint")
            } else {
                t!("update.manual_hint")
            }))
            .into_any_element(),
        UpdateState::Downloading { percent, .. } => column
            .child(progress(*percent, &t!("update.downloading"), cx))
            .into_any_element(),
        UpdateState::Verifying { .. } => column
            .child(progress(100.0, &t!("update.verifying"), cx))
            .into_any_element(),
        UpdateState::Ready { .. } => column
            .child(div().note(cx).child(t!("update.restarting")))
            .into_any_element(),
        UpdateState::Failed { reason, .. } => column
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(reason.clone()),
            )
            .into_any_element(),
    }
}

fn progress(percent: f32, label: &str, cx: &App) -> impl IntoElement {
    v_flex()
        .gap_2()
        .child(Progress::new("update-progress").value(percent))
        .child(
            h_flex()
                .justify_between()
                .meta(cx)
                .child(label.to_owned())
                .child(format!("{percent:.0} %")),
        )
}

fn footer(to: Version, state: &UpdateState, view: Entity<ClientView>, cx: &App) -> AnyElement {
    let busy = matches!(
        state,
        UpdateState::Downloading { .. } | UpdateState::Verifying { .. } | UpdateState::Ready { .. }
    );
    let close = Button::new("update-close")
        .label(t!("ui_dialogs.cancel"))
        .disabled(busy)
        .on_click(|_, window, cx| window.close_dialog(cx));
    let action = if asset_name(to).is_some() {
        let label = if matches!(state, UpdateState::Failed { .. }) {
            t!("update.retry")
        } else {
            t!("update.install", version = to.to_string())
        };
        Button::new("update-install")
            .primary()
            .label(label)
            .loading(busy)
            .disabled(busy)
            .on_click(move |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.client.start_update(to);
                    v.after_change(window, cx);
                });
            })
    } else {
        Button::new("update-open-release")
            .primary()
            .label(t!("update.open_release"))
            .on_click(move |_, _, cx| cx.open_url(&release_page(to)))
    };
    layout::dialog_footer(cx)
        .child(close)
        .child(action)
        .into_any_element()
}
