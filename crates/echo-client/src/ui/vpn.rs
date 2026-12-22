//! Der Knopf fuer das private Netz in der App-Leiste und der Dialog dahinter
//! (echo-393): einschalten, die eigene Adresse und wer sonst da ist.

use std::net::Ipv4Addr;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::typography::Typography as _;
use super::user_avatar::{self, user_avatar};
use super::{ClientView, layout, palette};
use crate::client::{VpnObstacle, VpnPeer};
use crate::vpn::VpnState;

const DIALOG_W: f32 = 460.0;
/// So hoch wird die Liste der anderen, bevor sie rollt.
const PEERS_MAX_H: f32 = 224.0;

/// Der Knopf; nur da, wenn der Server ein privates Netz anbietet.
pub(super) fn button(
    view: &ClientView,
    side: f32,
    icon: f32,
    cx: &mut Context<ClientView>,
) -> Option<AnyElement> {
    view.client.vpn_address()?;
    let state = view.client.vpn_state();
    let color = match state {
        VpnState::Off => cx.theme().muted_foreground,
        VpnState::Starting => cx.theme().warning,
        VpnState::On => cx.theme().success,
    };
    let button = Button::new("vpn")
        .ghost()
        .w(px(side))
        .h(px(side))
        .tooltip(format!("{}: {}", t!("ui_vpn.title"), state_name(state)))
        .accessibility_label(t!("ui_vpn.title"))
        .child(
            Icon::new(IconName::Network)
                .size(px(icon))
                .text_color(color),
        )
        .on_click(cx.listener(|_, _, window, cx| {
            open(cx.entity().downgrade(), window, cx);
        }));
    Some(button.into_any_element())
}

fn state_name(state: VpnState) -> SharedString {
    match state {
        VpnState::Off => t!("ui_vpn.off"),
        VpnState::Starting => t!("ui_vpn.starting"),
        VpnState::On => t!("ui_vpn.on"),
    }
    .into()
}

struct VpnBody {
    /// Schwach: der Dialog haelt die Ansicht nicht am Leben.
    owner: WeakEntity<ClientView>,
}

/// Was der Dialog zeigt, in einem Zug gelesen.
struct Reading {
    state: VpnState,
    obstacle: Option<VpnObstacle>,
    address: Option<Ipv4Addr>,
    peers: Vec<VpnPeer>,
}

impl VpnBody {
    fn new(owner: WeakEntity<ClientView>, cx: &mut Context<Self>) -> Self {
        if let Some(view) = owner.upgrade() {
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
        }
        Self { owner }
    }

    fn reading(&self, cx: &App) -> Option<Reading> {
        let view = self.owner.upgrade()?;
        let client = view.read(cx).client();
        Some(Reading {
            state: client.vpn_state(),
            obstacle: client.vpn_obstacle(),
            address: client.vpn_address(),
            peers: client.vpn_peers(),
        })
    }

    fn switch(&mut self, on: bool, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |view, cx| {
            view.client.switch_vpn(on);
            cx.notify();
        });
    }

    fn switch_row(reading: &Reading, cx: &mut Context<Self>) -> Div {
        let status = h_flex()
            .flex_none()
            .gap_2()
            .meta(cx)
            .when(reading.state == VpnState::Starting, |row| {
                row.child(Spinner::new().small())
            })
            .when(reading.state == VpnState::On, |row| {
                row.text_color(cx.theme().success)
            })
            .child(state_name(reading.state));
        h_flex()
            .justify_between()
            .gap_3()
            .child(
                Switch::new("vpn-switch")
                    .label(t!("ui_vpn.switch").into_owned())
                    .checked(reading.state != VpnState::Off)
                    .disabled(reading.obstacle.is_some())
                    .on_click(cx.listener(|this, on: &bool, _, cx| this.switch(*on, cx))),
            )
            .child(status)
    }
}

/// Was unter dem Schalter steht: warum er nicht geht oder was gleich kommt.
fn hint(reading: &Reading) -> Option<SharedString> {
    let text = match (reading.obstacle, reading.state) {
        (Some(VpnObstacle::Unsupported), _) => t!("ui_vpn.unsupported"),
        (Some(VpnObstacle::Guest), _) => t!("ui_vpn.guest"),
        (None, VpnState::Off | VpnState::Starting) => t!("ui_vpn.rights"),
        (None, VpnState::On) => return None,
    };
    Some(text.into())
}

/// Kopiert eine Adresse; auch auf der Profilkarte.
pub(super) fn copy_button(id: SharedString, address: Ipv4Addr) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(IconName::Copy)
        .tooltip(t!("ui_vpn.copy"))
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(address.to_string()));
        })
}

fn own_address(address: Ipv4Addr, cx: &App) -> Div {
    let (border, fill) = palette::card(cx);
    h_flex()
        .px_3()
        .py_2()
        .gap_3()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(fill)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().meta(cx).child(t!("ui_vpn.own_address")))
                .child(div().font_semibold().child(address.to_string())),
        )
        .child(copy_button("vpn-copy-own".into(), address))
}

fn peers(reading: &Reading, cx: &App) -> Div {
    let rows = reading.peers.iter().map(|peer| {
        h_flex()
            .gap_2()
            .py_1()
            .child(user_avatar(&peer.key, &peer.name, user_avatar::XSMALL, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .truncate()
                    .child(peer.name.clone()),
            )
            .child(div().flex_none().meta(cx).child(peer.address.to_string()))
            .child(copy_button(
                format!("vpn-copy-{}", peer.address).into(),
                peer.address,
            ))
    });
    v_flex()
        .gap_1()
        .child(
            div()
                .meta(cx)
                .font_semibold()
                .child(t!("ui_vpn.peers", count = reading.peers.len())),
        )
        .when(reading.peers.is_empty(), |list| {
            list.child(div().text_sm().child(t!("ui_vpn.nobody")))
        })
        .child(
            v_flex()
                .id("vpn-peers")
                .max_h(px(PEERS_MAX_H))
                .overflow_y_scroll()
                .children(rows),
        )
}

impl Render for VpnBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(reading) = self.reading(cx) else {
            return div();
        };
        v_flex()
            .gap_4()
            .child(div().text_sm().child(t!("ui_vpn.intro")))
            .child(
                v_flex()
                    .gap_1()
                    .child(Self::switch_row(&reading, cx))
                    .children(hint(&reading).map(|text| div().meta(cx).child(text))),
            )
            .children(reading.address.map(|address| own_address(address, cx)))
            .child(peers(&reading, cx))
            .child(
                v_flex()
                    .gap_2()
                    .meta(cx)
                    .child(t!("ui_vpn.privacy"))
                    .child(t!("ui_vpn.firewall")),
            )
    }
}

pub(super) fn open(owner: WeakEntity<ClientView>, window: &mut Window, cx: &mut App) {
    let body = cx.new(|cx| VpnBody::new(owner, cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        dialog
            .title(t!("ui_vpn.title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(body.clone())
            .footer(
                layout::dialog_footer(cx).child(
                    Button::new("vpn-close")
                        .primary()
                        .label(t!("ui_vpn.close"))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}
