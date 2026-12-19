//! Auswahldialog zum Teilen von Programm- oder Systemton als Radio-Stream im
//! Kino-Reiter (echo-218, echo-220).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::typography::Typography as _;
use super::{ClientView, layout};
use crate::radio::{LoopbackTarget, RadioChoice};

const DIALOG_W: f32 = 460.0;
const LIST_MAX_H: f32 = 300.0;
const DOT_SIZE: f32 = 8.0;

struct RadioPicker {
    owner: Entity<ClientView>,
    choices: Vec<RadioChoice>,
}

impl RadioPicker {
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.choices = self.owner.read(cx).client.radio_sources();
        cx.notify();
    }
}

impl Render for RadioPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.choices.is_empty() {
            return div()
                .py_6()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t!("ui_radio.unavailable"))
                .into_any_element();
        }
        let mut list = v_flex().gap_1();
        for (idx, choice) in self.choices.iter().enumerate() {
            let owner = self.owner.clone();
            let picked = choice.clone();
            let icon = match choice.target {
                LoopbackTarget::SystemWithoutEcho => IconName::Volume2,
                LoopbackTarget::Program(_) => IconName::Music,
            };
            list = list.child(
                h_flex()
                    .id(ElementId::NamedInteger("radio-choice".into(), idx as u64))
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().list_hover))
                    .child(
                        Icon::new(icon)
                            .small()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(choice.label.clone()),
                    )
                    .when(choice.playing, |row| {
                        row.child(
                            h_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .size(px(DOT_SIZE))
                                        .rounded_full()
                                        .bg(cx.theme().success),
                                )
                                .child(div().meta(cx).child(t!("ui_radio.playing"))),
                        )
                    })
                    .on_click(move |_, window, cx| {
                        owner.update(cx, |v, cx| {
                            v.client.start_radio(&picked);
                            v.cinema_ui.show_overview(false, window, cx);
                            v.after_change(window, cx);
                        });
                        window.close_dialog(cx);
                    }),
            );
        }
        v_flex()
            .gap_2()
            .child(div().meta(cx).child(t!("ui_radio.picker_hint")))
            .child(
                div()
                    .max_h(px(LIST_MAX_H))
                    .child(list.overflow_y_scrollbar()),
            )
            .into_any_element()
    }
}

/// Oeffnet den Auswahldialog fuer Programm- oder Systemton.
pub(super) fn open(owner: &Entity<ClientView>, window: &mut Window, cx: &mut App) {
    let choices = owner.read(cx).client.radio_sources();
    let picker = cx.new(|_| RadioPicker {
        owner: owner.clone(),
        choices,
    });
    window.open_dialog(cx, move |dialog, window, cx| {
        let refresh = picker.clone();
        dialog
            .title(t!("ui_radio.picker_title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(picker.clone())
            .footer(
                layout::dialog_footer(cx)
                    .child(
                        Button::new("radio-picker-refresh")
                            .ghost()
                            .icon(IconName::RotateCw)
                            .label(t!("ui_radio.refresh"))
                            .on_click(move |_, _, cx| {
                                refresh.update(cx, RadioPicker::reload);
                            }),
                    )
                    .child(
                        Button::new("radio-picker-close")
                            .label(t!("ui_people_dialog.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}
