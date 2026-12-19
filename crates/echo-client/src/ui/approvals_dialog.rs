//! Freigaben-Dialog fuer Moderatoren (echo-39, wie `ApprovalsDialog.cs`):
//! zeigt anklopfende, freigeschaltete und abgelehnte Schluessel; Entscheidungen
//! lassen sich jederzeit aendern.

use echo_protocol::{ApprovalDto, ApprovalState};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div, px,
};
use rust_i18n::t;
use time::OffsetDateTime;

use super::typography::Typography as _;
use super::{ClientView, layout};

const DIALOG_W: f32 = 680.0;
const LIST_MAX_H: f32 = 360.0;

struct ApprovalsBody {
    owner: Entity<ClientView>,
}

impl Render for ApprovalsBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.owner.read(cx);
        let loading = view.client.approvals_loading();
        let entries = view.client.approvals().map(<[ApprovalDto]>::to_vec);
        let offset = view.client.offset();
        let Some(entries) = entries else {
            return h_flex()
                .py_6()
                .justify_center()
                .gap_2()
                .child(Spinner::new().small())
                .child(div().meta(cx).child(t!("ui_approvals.loading")))
                .into_any_element();
        };
        if entries.is_empty() {
            return div()
                .py_6()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t!("ui_approvals.empty"))
                .into_any_element();
        }
        let mut list = v_flex().gap_2();
        for (idx, entry) in entries.into_iter().enumerate() {
            list = list.child(entry_row(idx, &entry, offset, &self.owner, cx));
        }
        v_flex()
            .gap_2()
            .child(
                div()
                    .max_h(px(LIST_MAX_H))
                    .child(list.overflow_y_scrollbar()),
            )
            .child(div().meta(cx).child(if loading {
                t!("ui_approvals.loading")
            } else {
                t!("ui_approvals.hint")
            }))
            .into_any_element()
    }
}

fn entry_row(
    idx: usize,
    entry: &ApprovalDto,
    offset: time::UtcOffset,
    owner: &Entity<ClientView>,
    cx: &Context<ApprovalsBody>,
) -> impl IntoElement {
    let (badge_label, badge_color) = match entry.state {
        ApprovalState::Pending => (t!("ui_approvals.state_pending"), cx.theme().warning),
        ApprovalState::Allowed => (t!("ui_approvals.state_allowed"), cx.theme().success),
        ApprovalState::Denied => (t!("ui_approvals.state_denied"), cx.theme().danger),
    };
    let when = format_requested(entry.requested, offset);
    let fp_short = short_fingerprint(&entry.fingerprint);
    let allow_owner = owner.clone();
    let deny_owner = owner.clone();
    let allow_fp = entry.fingerprint.clone();
    let deny_fp = entry.fingerprint.clone();
    let allow_disabled = entry.state == ApprovalState::Allowed;
    let deny_disabled = entry.state == ApprovalState::Denied;

    h_flex()
        .id(ElementId::NamedInteger("approval-row".into(), idx as u64))
        .w_full()
        .px_3()
        .py_2()
        .gap_3()
        .items_center()
        .rounded_md()
        .bg(cx.theme().secondary)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_sm()
                                .strong()
                                .truncate()
                                .child(entry.name.clone()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(badge_color.opacity(0.16))
                                .text_xs()
                                .text_color(badge_color)
                                .child(badge_label),
                        ),
                )
                .child(
                    div()
                        .meta(cx)
                        .truncate()
                        .child(format!("{fp_short} · {when}")),
                ),
        )
        .child(
            h_flex()
                .flex_none()
                .gap_1p5()
                .child(
                    Button::new(ElementId::NamedInteger("approval-deny".into(), idx as u64))
                        .danger()
                        .small()
                        .disabled(deny_disabled)
                        .label(t!("ui_approvals.deny"))
                        .on_click(move |_, window, cx| {
                            deny_owner.update(cx, |v, cx| {
                                v.client.decide_approval(&deny_fp, false);
                                v.after_change(window, cx);
                            });
                        }),
                )
                .child(
                    Button::new(ElementId::NamedInteger("approval-allow".into(), idx as u64))
                        .primary()
                        .small()
                        .disabled(allow_disabled)
                        .label(t!("ui_approvals.allow"))
                        .on_click(move |_, window, cx| {
                            allow_owner.update(cx, |v, cx| {
                                v.client.decide_approval(&allow_fp, true);
                                v.after_change(window, cx);
                            });
                        }),
                ),
        )
}

fn short_fingerprint(fp: &str) -> String {
    if fp.chars().count() <= 24 {
        return fp.to_owned();
    }
    let head: String = fp.chars().take(16).collect();
    let tail: String = fp
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

fn format_requested(unix_ms: i64, offset: time::UtcOffset) -> String {
    let nanos = i128::from(unix_ms) * 1_000_000;
    let Ok(dt) = OffsetDateTime::from_unix_timestamp_nanos(nanos) else {
        return String::new();
    };
    let local = dt.to_offset(offset);
    format!(
        "{:02}.{:02}.{:02} {:02}:{:02}",
        local.day(),
        u8::from(local.month()),
        local.year() % 100,
        local.hour(),
        local.minute()
    )
}

/// Oeffnet den Freigaben-Dialog und laedt die aktuelle Liste vom Server.
pub(super) fn open(owner: &Entity<ClientView>, window: &mut Window, cx: &mut App) {
    owner.update(cx, |v, cx| {
        if v.client.connected() && v.client.approvals().is_none() {
            v.client.load_approvals();
            v.after_change(window, cx);
        } else if v.client.connected() {
            v.client.load_approvals();
        }
    });
    let body = cx.new(|_| ApprovalsBody {
        owner: owner.clone(),
    });
    let refresh_owner = owner.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let refresh = refresh_owner.clone();
        dialog
            .title(t!("ui_approvals.title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(body.clone())
            .footer(
                layout::dialog_footer(cx)
                    .child(
                        Button::new("approvals-refresh")
                            .ghost()
                            .icon(IconName::RotateCw)
                            .label(t!("ui_radio.refresh"))
                            .on_click(move |_, window, cx| {
                                refresh.update(cx, |v, cx| {
                                    v.client.load_approvals();
                                    v.after_change(window, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("approvals-close")
                            .primary()
                            .label(t!("ui_approvals.close"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}
