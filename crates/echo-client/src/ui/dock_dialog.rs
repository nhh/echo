//! Der Dialog "Leiste am Bildschirmrand" (echo-271): an oder aus, auf
//! welchem Bildschirm (als Karte in ihrer echten Anordnung) und an welcher
//! Kante. Jede Aenderung gilt sofort; einen Knopf "Uebernehmen" gibt es
//! nicht.

use echo_devices::video::MonitorInfo;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use rust_i18n::t;

use super::ClientView;
use super::layout;
use crate::dock::{Edge, map};

const DIALOG_W: f32 = 460.0;
const MAP_W: f32 = 412.0;
/// Innenabstand des Dialogs links und rechts zusammen (je 24 px in gpui-kit).
const DIALOG_PAD: f32 = 48.0;
const MAP_H: f32 = 140.0;
/// Platz zwischen zwei Bildschirmen in der Karte, damit sie sich abheben.
const MAP_GAP: f32 = 6.0;
const EDGES: [Edge; 2] = [Edge::Left, Edge::Right];

struct DockForm {
    view: Entity<ClientView>,
    monitors: Vec<MonitorInfo>,
}

impl DockForm {
    fn current(&self, cx: &App) -> (bool, Option<String>, Edge) {
        let s = self.view.read(cx).client().settings();
        (s.docked, s.dock_display.clone(), s.dock_edge)
    }

    fn change(
        &mut self,
        docked: bool,
        display: Option<String>,
        edge: Edge,
        cx: &mut Context<Self>,
    ) {
        self.view
            .update(cx, |v, cx| v.set_dock(docked, display, edge, cx));
        cx.notify();
    }

    fn map(&self, chosen: Option<&str>, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let areas = map(&self.monitors, width, MAP_H);
        let primary = self
            .monitors
            .iter()
            .find(|m| m.primary)
            .map(|m| m.id.clone());
        let selected = chosen.map(str::to_owned).or(primary);
        let mut field = div().relative().w(px(width)).h(px(MAP_H));
        for (index, (monitor, area)) in self.monitors.iter().zip(areas).enumerate() {
            let on = selected.as_deref() == Some(monitor.id.as_str());
            let id = monitor.id.clone();
            field = field.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "monitor-{index}"
                    ))))
                    .absolute()
                    .left(px(area.x + MAP_GAP / 2.0))
                    .top(px(area.y + MAP_GAP / 2.0))
                    .w(px(area.w - MAP_GAP))
                    .h(px(area.h - MAP_GAP))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .when(on, gpui_kit::Styled::border_2)
                    .when(!on, gpui_kit::Styled::border_1)
                    .cursor_pointer()
                    .border_color(if on {
                        cx.theme().primary
                    } else {
                        cx.theme().border
                    })
                    .bg(if on {
                        cx.theme().accent
                    } else {
                        cx.theme().secondary
                    })
                    .text_sm()
                    .child(format!("{}", index + 1))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let (docked, _, edge) = this.current(cx);
                            this.change(docked, Some(id.clone()), edge, cx);
                        }),
                    ),
            );
        }
        field
    }
}

impl Render for DockForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (docked, display, edge) = self.current(cx);
        // Schmal wird die Karte so breit wie der Dialog innen.
        let inner = crate::dock::dialog_width(DIALOG_W, f32::from(window.viewport_size().width))
            - DIALOG_PAD;
        let map_w = MAP_W.min(inner);
        let edge_at = EDGES.iter().position(|e| *e == edge);
        Form::new()
            .child(
                Field::new().label_indent(false).child(
                    Switch::new("docked")
                        .label(t!("ui_dock_dialog.docked").into_owned())
                        .checked(docked)
                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                            let (_, display, edge) = this.current(cx);
                            this.change(*on, display, edge, cx);
                        })),
                ),
            )
            .child(
                Field::new()
                    .label(t!("ui_dock_dialog.monitor").into_owned())
                    .child(self.map(display.as_deref(), map_w, cx)),
            )
            .child(
                Field::new()
                    .label(t!("ui_dock_dialog.edge").into_owned())
                    .child(
                        RadioGroup::horizontal("edge")
                            .children(EDGES.map(|e| e.label().into_owned()))
                            .selected_index(edge_at)
                            .on_click(cx.listener(|this, at: &usize, _, cx| {
                                if let Some(edge) = EDGES.get(*at) {
                                    let (docked, display, _) = this.current(cx);
                                    this.change(docked, display, *edge, cx);
                                }
                            })),
                    ),
            )
    }
}

pub(super) fn open(
    view: Entity<ClientView>,
    monitors: Vec<MonitorInfo>,
    window: &mut Window,
    cx: &mut App,
) {
    let closed = view.clone();
    let form = cx.new(|_| DockForm { view, monitors });
    window.open_dialog(cx, move |dialog, window, cx| {
        let (close, done) = (closed.clone(), closed.clone());
        dialog
            .title(t!("ui_dock_dialog.title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(form.clone())
            .on_close(move |_, _, cx| {
                close.update(cx, |v, cx| {
                    v.docking.state.configuring(false);
                    v.sync_dock(cx);
                });
            })
            .footer(
                layout::dialog_footer(cx).child(
                    Button::new("dock-done")
                        .primary()
                        .label(t!("ui_dock_dialog.done").into_owned())
                        .on_click(move |_, window, cx| {
                            done.update(cx, |v, cx| {
                                v.docking.state.configuring(false);
                                v.sync_dock(cx);
                            });
                            window.close_dialog(cx);
                        }),
                ),
            )
    });
}
