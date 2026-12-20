//! Der App-Footer (echo-348): eine Zeile kleiner Schrift unter allem, mit
//! Verbindungspunkt, Ping und laufenden Uebertragungen, rechts die Version.
//! Die Texte kommen fertig aus [`crate::app_status`].

use echo_core::ConnectionState;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    AnyElement, App, Hsla, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};

use super::layout;
use super::typography::Typography as _;
use crate::app_status::{Activity, VERSION, footer_parts};
use crate::client::ServerInfo;

pub(super) fn render(info: &ServerInfo, activity: Activity, narrow: bool, cx: &App) -> AnyElement {
    let mut row = h_flex()
        .h(px(layout::APP_FOOTER_H))
        .flex_none()
        .w_full()
        .px_3()
        .gap_2()
        .items_center()
        .border_t_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().tab_bar)
        .meta(cx)
        .child(
            div()
                .size(px(layout::STATUS_DOT))
                .flex_none()
                .rounded_full()
                .bg(dot_color(info.state, cx)),
        );
    for (i, part) in footer_parts(info, activity, narrow).into_iter().enumerate() {
        if i > 0 {
            row = row.child("·");
        }
        row = row.child(div().flex_none().child(part));
    }
    row.child(div().flex_1())
        .when(!narrow, |row| row.child(format!("echo {VERSION}")))
        .into_any_element()
}

/// Gruen verbunden, gelb beim Verbinden, grau getrennt.
fn dot_color(state: ConnectionState, cx: &App) -> Hsla {
    match state {
        ConnectionState::Connected => cx.theme().success,
        ConnectionState::Connecting => cx.theme().warning,
        ConnectionState::Disconnected => cx.theme().muted_foreground,
    }
}
