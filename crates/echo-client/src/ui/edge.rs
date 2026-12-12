//! Die Leiste am Bildschirmrand (echo-270), ein eigenes GPUI-Fenster: oben
//! der Griff "echo", darunter der eigene Kanal und wer darin ist, mit
//! Sprechring und Stummzeichen, unten der Stummschalter. Wer spricht,
//! bekommt zur Bildschirmmitte hin seinen Namen. An der linken Kante ist
//! alles gespiegelt. Zeichnet nur; wo das Fenster liegt und wann es Klicks
//! durchlaesst, entscheidet `ClientView` mit `crate::dock`.

use gpui_kit::assets::IconName;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Render, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};

use super::ClientView;
use crate::dock::{
    AVATAR_SLOT, BUBBLE_SPACE, BUTTON, BarInfo, DIVIDER, Edge, Hot, LABEL_H, MAX_PEOPLE, MuteLevel,
    PAD, Person, RAIL_W, SECTION_GAP, bar_height, overflow, rail_left,
};

/// Die Leiste ist nicht ganz deckend, damit das Spiel durchscheint.
const RAIL_OPACITY: f32 = 0.85;
const DIVIDER_W: f32 = 32.0;
const RING: f32 = 2.0;
/// Durchmesser der Kreise; mit Ring bleibt im Platz je Person Luft.
const AVATAR: f32 = 38.0;
const BADGE: f32 = 16.0;
const BUBBLE_H: f32 = 26.0;
const BUBBLE_GAP: f32 = 10.0;
const DOT: f32 = 8.0;
/// Wo der erste Kreis beginnt: Griff, Kanal und Trenner darueber.
const PEOPLE_TOP: f32 = PAD + BUTTON + SECTION_GAP + LABEL_H + SECTION_GAP + DIVIDER + SECTION_GAP;

/// Was die Leiste zeigt; die Ansicht setzt es bei jeder Aenderung.
#[derive(Debug)]
pub struct EdgeBar {
    info: BarInfo,
    edge: Edge,
    hover: Option<Hot>,
    owner: WeakEntity<ClientView>,
}

impl EdgeBar {
    pub(super) fn new(owner: WeakEntity<ClientView>, info: BarInfo, edge: Edge) -> Self {
        Self {
            info,
            edge,
            hover: None,
            owner,
        }
    }

    /// Ohne Ansicht dahinter, fuer `--shot`: Klicks tun nichts.
    #[must_use]
    pub fn preview(info: BarInfo, edge: Edge) -> Self {
        Self::new(WeakEntity::new_invalid(), info, edge)
    }

    /// Neuer Stand; zeichnet nur, wenn sich etwas geaendert hat.
    pub(super) fn set(
        &mut self,
        info: BarInfo,
        edge: Edge,
        hover: Option<Hot>,
        cx: &mut Context<Self>,
    ) {
        if self.info != info || self.edge != edge || self.hover != hover {
            self.info = info;
            self.edge = edge;
            self.hover = hover;
            cx.notify();
        }
    }

    fn grip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.clone();
        let chevron = match self.edge {
            Edge::Right => IconName::ChevronLeft,
            Edge::Left => IconName::ChevronRight,
        };
        let bg = if self.hover == Some(Hot::Grip) {
            cx.theme().primary_hover
        } else {
            cx.theme().primary
        };
        v_flex()
            .id("grip")
            .size(px(BUTTON))
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_lg()
            .bg(bg)
            .text_color(cx.theme().primary_foreground)
            .child(Icon::new(chevron).xsmall())
            .child(div().text_xs().font_semibold().child("echo"))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                // Die Ansicht kann schon weg sein; dann ist nichts zu tun.
                let _ = owner.update(cx, ClientView::toggle_panel);
            })
    }

    fn mute(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.clone();
        let (icons, danger): (&[IconName], bool) = match self.info.mute {
            MuteLevel::None => (&[IconName::Mic], false),
            MuteLevel::Mic => (&[IconName::MicOff], true),
            MuteLevel::MicAndSpeaker => (&[IconName::MicOff, IconName::HeadphoneOff], true),
            MuteLevel::All => (
                &[IconName::MicOff, IconName::HeadphoneOff, IconName::Moon],
                true,
            ),
        };
        let bg = if self.hover == Some(Hot::Mute) {
            cx.theme().secondary_hover
        } else {
            cx.theme().secondary
        };
        let color = if danger {
            cx.theme().danger
        } else {
            cx.theme().foreground
        };
        h_flex()
            .id("mute")
            .size(px(BUTTON))
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_lg()
            .bg(bg)
            .text_color(color)
            .children(icons.iter().map(|icon| {
                let icon = Icon::new(*icon);
                if icons.len() > 1 { icon.xsmall() } else { icon }
            }))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = owner.update(cx, ClientView::cycle_mute);
            })
    }

    fn label(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .h(px(LABEL_H))
            .w_full()
            .px_1()
            .items_center()
            .text_size(px(10.0))
            .line_height(px(LABEL_H / 2.0))
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_center()
                    .font_semibold()
                    .child(self.info.channel.clone()),
            )
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.info.occupancy.clone()),
            )
    }

    fn divider(cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(DIVIDER_W))
            .h(px(DIVIDER))
            .flex_none()
            .bg(cx.theme().border)
    }

    fn people(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = self
            .info
            .people
            .iter()
            .take(MAX_PEOPLE)
            .map(|p| person(p, self.edge, cx).into_any_element())
            .collect();
        let more = overflow(self.info.people.len());
        if more > 0 {
            out.push(
                div()
                    .h(px(AVATAR_SLOT))
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("+{more}"))
                    .into_any_element(),
            );
        }
        out
    }

    fn bubbles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.info
            .people
            .iter()
            .take(MAX_PEOPLE)
            .enumerate()
            .filter(|(_, p)| p.talking)
            .map(|(row, p)| bubble(row, &p.name, self.edge, cx))
            .collect()
    }
}

fn person(p: &Person, edge: Edge, cx: &mut Context<EdgeBar>) -> impl IntoElement {
    let ring = if p.talking {
        cx.theme().success
    } else {
        gpui_kit::transparent_black()
    };
    // Das Stummzeichen sitzt unten zur Bildschirmkante hin, wo kein Name steht.
    let badge = div()
        .absolute()
        .bottom_0()
        .size(px(BADGE))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(cx.theme().secondary)
        .text_color(cx.theme().danger)
        .child(Icon::new(IconName::MicOff).xsmall());
    let badge = match edge {
        Edge::Right => badge.right_0(),
        Edge::Left => badge.left_0(),
    };
    div().h(px(AVATAR_SLOT)).flex().items_center().child(
        div()
            .relative()
            .rounded_full()
            .border(px(RING))
            .border_color(ring)
            .child(Avatar::new().name(p.name.clone()).with_size(px(AVATAR)))
            .when(p.muted, |d| d.child(badge)),
    )
}

/// Der Name einer sprechenden Person neben der Leiste, zur Mitte hin.
#[allow(clippy::cast_precision_loss)] // hoechstens zehn Zeilen
fn bubble(row: usize, name: &str, edge: Edge, cx: &mut Context<EdgeBar>) -> AnyElement {
    let center = PEOPLE_TOP + row as f32 * AVATAR_SLOT + AVATAR_SLOT / 2.0;
    let pill = h_flex()
        .absolute()
        .top(px(center - BUBBLE_H / 2.0))
        .h(px(BUBBLE_H))
        .max_w(px(BUBBLE_SPACE - BUBBLE_GAP))
        .px_3()
        .gap_1p5()
        .rounded_full()
        .bg(cx.theme().sidebar.opacity(RAIL_OPACITY))
        .border_1()
        .border_color(cx.theme().sidebar_border)
        .text_sm()
        .font_semibold()
        .child(
            div()
                .size(px(DOT))
                .flex_none()
                .rounded_full()
                .bg(cx.theme().success),
        )
        .child(div().min_w_0().truncate().child(name.to_owned()));
    let pill = match edge {
        Edge::Right => pill.right(px(RAIL_W + BUBBLE_GAP)),
        Edge::Left => pill.left(px(RAIL_W + BUBBLE_GAP)),
    };
    pill.into_any_element()
}

impl Render for EdgeBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let people = self.info.people.len();
        let rail = v_flex()
            .absolute()
            .top_0()
            .left(px(rail_left(self.edge)))
            .w(px(RAIL_W))
            .h(px(bar_height(people)))
            .pt(px(PAD))
            .pb(px(PAD))
            .items_center()
            .bg(cx.theme().sidebar.opacity(RAIL_OPACITY))
            .text_color(cx.theme().sidebar_foreground)
            .border_1()
            .border_color(cx.theme().sidebar_border)
            .map(|rail| match self.edge {
                // Nur zur Mitte hin rund; an der Kante liegt der Bildschirmrand.
                Edge::Right => rail.rounded_l_xl().border_r_0(),
                Edge::Left => rail.rounded_r_xl().border_l_0(),
            })
            .child(self.grip(cx))
            .child(div().mt(px(SECTION_GAP)).w_full().child(self.label(cx)))
            .child(div().mt(px(SECTION_GAP)).child(Self::divider(cx)))
            .child(div().h(px(SECTION_GAP)).flex_none())
            .when(people > 0, |rail| {
                rail.children(self.people(cx))
                    .child(Self::divider(cx))
                    .child(div().h(px(SECTION_GAP)).flex_none())
            })
            .child(self.mute(cx));
        div()
            .size_full()
            .relative()
            .font_family(cx.theme().font_family.clone())
            .text_color(cx.theme().sidebar_foreground)
            .child(rail)
            .children(self.bubbles(cx))
    }
}
