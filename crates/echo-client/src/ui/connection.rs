//! Der Ping-Punkt in der App-Leiste und der Dialog dahinter mit den Zahlen
//! und Verlaeufen der letzten Minute (echo-368). Gerechnet wird in
//! [`crate::link_quality`].

use std::time::Duration;

use echo_core::LINK_SAMPLE_INTERVAL;
use echo_core::text::format_bytes;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px,
};
use rust_i18n::t;

use super::chart::{self, Chart, Hover, Marks};
use super::typography::Typography as _;
use super::{ClientView, layout, palette};
use crate::app_status::{VERSION, duration_label, number_label, ping_label};
use crate::link_quality::{LOSS_BARS, LOSS_SPAN, Level, MEDIUM_FROM, Point, Report};

const DIALOG_W: f32 = 720.0;
/// Der Punkt in der App-Leiste und kleiner neben seiner Stufe.
const DOT: f32 = 10.0;
const LEVEL_DOT: f32 = 8.0;
const PING_H: f32 = 128.0;
const SMALL_H: f32 = 96.0;
const TILE_PAD: f32 = 12.0;
/// So hoch reichen die Achsen mindestens, damit Ruhe auch ruhig aussieht.
const PING_LEAST: f64 = 100.0;
const RATE_LEAST: f64 = 100.0;
const LOSS_LEAST: f64 = 2.0;
/// Ab hier zaehlt die Datenrate in Mbit/s.
const KBIT_PER_MBIT: f64 = 1000.0;

/// Der Knopf mit dem Punkt; nur zu zeigen, solange man verbunden ist.
pub(super) fn dot_button(view: &ClientView, side: f32, cx: &mut Context<ClientView>) -> AnyElement {
    let owner = cx.entity();
    let color = level_color(view.client.link_level(), cx);
    div()
        // Der Text entsteht erst beim Zeigen; er soll den Ping von jetzt
        // nennen, nicht den vom letzten Zeichnen.
        .id("connection-tooltip")
        .tooltip(move |window, cx| {
            let client = owner.read(cx).client();
            let text = ping_label(&client.server_info(&client.snapshot()));
            Tooltip::new(text).build(window, cx)
        })
        .child(
            Button::new("connection")
                .ghost()
                .w(px(side))
                .h(px(side))
                .accessibility_label(t!("ui_connection.title"))
                .child(dot(DOT, color))
                .on_click(cx.listener(|_, _, window, cx| {
                    let owner = cx.entity().downgrade();
                    open(owner, window, cx);
                })),
        )
        .into_any_element()
}

fn dot(side: f32, color: Hsla) -> Div {
    div().size(px(side)).flex_none().rounded_full().bg(color)
}

/// Ohne Messung gelb: verbunden, aber noch nichts bekannt.
fn level_color(level: Option<Level>, cx: &App) -> Hsla {
    match level {
        Some(Level::Good) => cx.theme().success,
        Some(Level::Medium) | None => cx.theme().warning,
        Some(Level::Bad) => cx.theme().danger,
    }
}

fn level_name(level: Level) -> SharedString {
    match level {
        Level::Good => t!("ui_connection.good"),
        Level::Medium => t!("ui_connection.medium"),
        Level::Bad => t!("ui_connection.bad"),
    }
    .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plot {
    Ping,
    Rate,
    Loss,
}

struct ConnectionBody {
    /// Schwach: der Dialog haelt die Ansicht nicht am Leben.
    owner: WeakEntity<ClientView>,
    /// Ueber welchem Verlauf der Zeiger steht und wo.
    hover: Option<(Plot, f32)>,
}

/// Was der Dialog zeigt, in einem Zug gelesen.
struct Reading {
    report: Report,
    level: Option<Level>,
    ping_ms: u128,
    connected_for: Duration,
}

impl ConnectionBody {
    fn new(owner: WeakEntity<ClientView>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LINK_SAMPLE_INTERVAL).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { owner, hover: None }
    }

    /// `None` ohne Verbindung und vor der ersten Messung.
    fn reading(&self, cx: &App) -> Option<Reading> {
        let owner = self.owner.upgrade()?;
        let client = owner.read(cx).client();
        Some(Reading {
            report: client.link_report()?,
            level: client.link_level(),
            ping_ms: client.server_info(&client.snapshot()).ping_ms()?,
            connected_for: client.connected_for()?,
        })
    }

    fn hover_at(&self, plot: Plot) -> Option<f32> {
        self.hover.filter(|(p, _)| *p == plot).map(|(_, at)| at)
    }

    /// Ein Verlauf mit Ueberschrift.
    fn plot(plot: Plot, title: AnyElement, chart: Chart, cx: &mut Context<Self>) -> Div {
        let this = cx.weak_entity();
        let on_hover = move |at: Option<f32>, cx: &mut App| {
            // Der Dialog kann schon zu sein.
            let _ = this.update(cx, |this, cx| {
                this.hover = at.map(|at| (plot, at));
                cx.notify();
            });
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_3()
            .child(title)
            .child(chart::render(chart, on_hover, cx))
    }

    fn ping_plot(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let color = palette::chart_first();
        let threshold = MEDIUM_FROM.as_secs_f64() * 1000.0;
        let hover = self
            .hover_at(Plot::Ping)
            .and_then(|at| chart::nearest(&report.pings, at))
            .map(|p| Hover {
                at: chart::position(p.age),
                values: vec![(p.value, color)],
                lines: vec![format!("{:.0} ms · {}", p.value, ago(p.age)).into()],
            });
        let chart = Chart {
            id: "ping-chart",
            max: chart::axis_max(values(&report.pings), PING_LEAST),
            marks: Marks::Lines(vec![(report.pings.clone(), color)]),
            height: PING_H,
            reference: Some((
                threshold,
                t!("ui_connection.yellow_from", ms = MEDIUM_FROM.as_millis()).into(),
            )),
            hover,
        };
        let title = title(t!("ui_connection.ping_chart")).into_any_element();
        Self::plot(Plot::Ping, title, chart, cx)
    }

    fn rate_plot(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let (first, second) = (palette::chart_first(), palette::chart_second());
        let top = values(&report.received)
            .chain(values(&report.sent))
            .fold(0.0, f64::max);
        let (unit, per_unit) = if top >= KBIT_PER_MBIT {
            ("Mbit/s", KBIT_PER_MBIT)
        } else {
            ("kbit/s", 1.0)
        };
        let scaled = |points: &[Point]| -> Vec<Point> {
            points
                .iter()
                .map(|p| Point {
                    value: p.value / per_unit,
                    ..*p
                })
                .collect()
        };
        let (received, sent) = (scaled(&report.received), scaled(&report.sent));
        let (down, up) = (t!("ui_connection.received"), t!("ui_connection.sent"));
        let hover = self.hover_at(Plot::Rate).and_then(|at| {
            let (r, s) = (chart::nearest(&received, at)?, chart::nearest(&sent, at)?);
            let line = |name: &str, p: Point| -> SharedString {
                format!("{name} {} {unit}", number_label(p.value)).into()
            };
            Some(Hover {
                at: chart::position(r.age),
                values: vec![(r.value, first), (s.value, second)],
                lines: vec![line(&down, r), line(&up, s), ago(r.age).into()],
            })
        });
        let title = h_flex()
            .justify_between()
            .gap_2()
            .child(title(t!("ui_connection.rate_chart", unit = unit)))
            .child(chart::legend(
                &[(down.clone().into(), first), (up.clone().into(), second)],
                cx,
            ))
            .into_any_element();
        let chart = Chart {
            id: "rate-chart",
            max: chart::axis_max(
                values(&received).chain(values(&sent)),
                if per_unit > 1.0 { 1.0 } else { RATE_LEAST },
            ),
            marks: Marks::Lines(vec![(received, first), (sent, second)]),
            height: SMALL_H,
            reference: None,
            hover,
        };
        Self::plot(Plot::Rate, title, chart, cx)
    }

    fn loss_plot(&self, report: &Report, cx: &mut Context<Self>) -> Div {
        let color = palette::chart_first();
        let hover = self
            .hover_at(Plot::Loss)
            .and_then(|at| chart::bar_at(LOSS_BARS, at))
            .map(|bar| {
                let value = report.losses[bar];
                let newest = LOSS_SPAN * u32::try_from(LOSS_BARS - 1 - bar).unwrap_or_default();
                Hover {
                    at: chart::share(2 * bar + 1, 2 * LOSS_BARS),
                    values: Vec::new(),
                    lines: vec![
                        format!("{} % · {}", number_label(value), ago(newest + LOSS_SPAN)).into(),
                    ],
                }
            });
        let chart = Chart {
            id: "loss-chart",
            max: chart::axis_max(report.losses.iter().copied(), LOSS_LEAST),
            marks: Marks::Bars(report.losses.to_vec(), color),
            height: SMALL_H,
            reference: None,
            hover,
        };
        let title = title(t!("ui_connection.loss_chart", s = LOSS_SPAN.as_secs()));
        Self::plot(Plot::Loss, title.into_any_element(), chart, cx)
    }
}

impl Render for ConnectionBody {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = crate::dock::is_narrow(f32::from(window.viewport_size().width));
        let body = layout::dialog_scroll("connection-body", window).gap_5();
        let Some(reading) = self.reading(cx) else {
            return body.child(div().py_6().note(cx).child(t!("ui_connection.none")));
        };
        let small = if narrow { v_flex() } else { h_flex() }
            .items_stretch()
            .gap_5()
            .child(self.rate_plot(&reading.report, cx))
            .child(self.loss_plot(&reading.report, cx));
        body.child(tiles(&reading, narrow, cx))
            .child(self.ping_plot(&reading.report, cx))
            .child(small)
            .child(details(&reading, narrow, cx))
    }
}

fn values(points: &[Point]) -> impl Iterator<Item = f64> {
    points.iter().map(|p| p.value)
}

fn ago(age: Duration) -> String {
    t!("ui_connection.ago", s = age.as_secs()).into_owned()
}

fn title(text: impl Into<SharedString>) -> Div {
    div().text_sm().strong().child(text.into())
}

/// Die vier wichtigsten Zahlen; schmal zwei je Zeile.
fn tiles(reading: &Reading, narrow: bool, cx: &App) -> AnyElement {
    let [ping, rest @ ..] = headline_numbers(reading);
    let level = reading.level.map(|level| {
        h_flex()
            .gap_1p5()
            .meta(cx)
            .child(dot(LEVEL_DOT, level_color(Some(level), cx)))
            .child(level_name(level))
    });
    let [jitter, loss, since] = rest.map(|number| tile(number, cx));
    let ping = tile(ping, cx).children(level);
    let row = || h_flex().gap_2().items_stretch();
    if narrow {
        v_flex()
            .gap_2()
            .child(row().child(ping).child(jitter))
            .child(row().child(loss).child(since))
            .into_any_element()
    } else {
        row()
            .child(ping)
            .child(jitter)
            .child(loss)
            .child(since)
            .into_any_element()
    }
}

fn tile((label, value): (SharedString, String), cx: &App) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .p(px(TILE_PAD))
        .gap_2()
        .items_end()
        .justify_between()
        .rounded_lg()
        .bg(cx.theme().muted)
        .child(
            v_flex()
                .min_w_0()
                .gap_1()
                .child(div().meta(cx).truncate().child(label))
                .child(div().text_lg().strong().whitespace_nowrap().child(value)),
        )
}

type Number = (SharedString, String);

fn headline_numbers(reading: &Reading) -> [Number; 4] {
    let report = &reading.report;
    [
        (
            t!("ui_connection.ping").into(),
            format!("{} ms", reading.ping_ms),
        ),
        (
            t!("ui_connection.jitter").into(),
            format!("{} ms", report.jitter.as_millis()),
        ),
        (
            t!("ui_connection.loss").into(),
            format!("{} %", number_label(report.loss)),
        ),
        (
            t!("ui_connection.since").into(),
            duration_label(reading.connected_for),
        ),
    ]
}

fn detail_numbers(reading: &Reading) -> [Number; 6] {
    let last = &reading.report.last;
    [
        (
            t!("ui_connection.min_ping").into(),
            format!("{} ms", last.min_ping.as_millis()),
        ),
        (
            t!("ui_connection.lost_packets").into(),
            t!(
                "ui_connection.lost_of",
                lost = last.lost_packets,
                sent = last.sent_packets
            )
            .into_owned(),
        ),
        (
            t!("ui_connection.packet_size").into(),
            format!("{} B", last.mtu),
        ),
        (
            t!("ui_connection.received").into(),
            format_bytes(last.received_bytes),
        ),
        (
            t!("ui_connection.sent").into(),
            format_bytes(last.sent_bytes),
        ),
        (t!("ui_connection.protocol").into(), "QUIC".into()),
    ]
}

/// Der Rest der Zahlen; breit drei Spalten, schmal eine.
fn details(reading: &Reading, narrow: bool, cx: &App) -> impl IntoElement {
    const COLUMNS: usize = 3;
    let columns = if narrow { 1 } else { COLUMNS };
    let numbers = detail_numbers(reading);
    let rows = numbers.chunks(columns).map(|row| {
        h_flex()
            .gap_6()
            .children(row.iter().map(|(label, value)| {
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .justify_between()
                    .child(
                        div()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(label.clone()),
                    )
                    .child(div().flex_none().child(value.clone()))
            }))
            .into_any_element()
    });
    v_flex()
        .pt_3()
        .gap_1p5()
        .text_sm()
        .border_t_1()
        .border_color(cx.theme().border)
        .children(rows)
}

/// Alle Zahlen als Text, etwa fuer eine Fehlermeldung.
fn as_text(reading: &Reading) -> String {
    let numbers = headline_numbers(reading)
        .into_iter()
        .chain(detail_numbers(reading));
    std::iter::once(format!("echo {VERSION}"))
        .chain(numbers.map(|(label, value)| format!("{label}: {value}")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn copy(body: &Entity<ConnectionBody>, cx: &mut App) {
    if let Some(reading) = body.read(cx).reading(cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(as_text(&reading)));
    }
}

pub(super) fn open(owner: WeakEntity<ClientView>, window: &mut Window, cx: &mut App) {
    let body = cx.new(|cx| ConnectionBody::new(owner, cx));
    window.open_dialog(cx, move |dialog, window, cx| {
        let copied = body.clone();
        dialog
            .title(t!("ui_connection.title"))
            .w(super::dialog_w(DIALOG_W, window))
            .child(body.clone())
            .footer(
                layout::dialog_footer(cx)
                    .items_center()
                    .child(div().flex_1().meta(cx).child(format!("echo {VERSION}")))
                    .child(
                        Button::new("connection-copy")
                            .label(t!("ui_connection.copy"))
                            .on_click(move |_, _, cx| copy(&copied, cx)),
                    )
                    .child(
                        Button::new("connection-close")
                            .primary()
                            .label(t!("ui_connection.close"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use echo_core::LinkSample;

    use super::*;

    #[test]
    fn the_copied_text_has_every_number() {
        crate::locale::german_for_tests();
        let sample = LinkSample {
            ping: Duration::from_millis(24),
            min_ping: Duration::from_millis(19),
            sent_packets: 6_982,
            lost_packets: 14,
            sent_bytes: 6_900_000,
            received_bytes: 500,
            mtu: 1_452,
            ..LinkSample::default()
        };
        let reading = Reading {
            report: Report::new(&[sample]).unwrap(),
            level: Some(Level::Good),
            ping_ms: 24,
            connected_for: Duration::from_mins(72),
        };
        let text = as_text(&reading);
        for part in [
            "Ping: 24 ms",
            "Verlust (gesendet): 0,2 %",
            "Verbunden seit: 1 h 12 min",
            "Verlorene Pakete: 14 von 6982",
            "Paketgröße: 1452 B",
            "Protokoll: QUIC",
        ] {
            assert!(text.contains(part), "{part} fehlt in {text}");
        }
    }
}
