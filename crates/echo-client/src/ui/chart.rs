//! Verlaeufe der letzten Minute als Linien oder Balken (echo-368). Die
//! Diagramme von gpui-kit kennen je Diagramm nur eine Linie und gleiche
//! Abstaende; hier liegen Empfangen und Gesendet auf einer Achse, und eine
//! Messung steht dort, wo sie zeitlich hingehoert.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Bounds, Hsla, InteractiveElement as _, IntoElement, MouseMoveEvent,
    ParentElement as _, PathBuilder, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, fill, point, prelude::FluentBuilder as _, px, relative, size,
};
use rust_i18n::t;

use super::typography::Typography as _;
use crate::app_status::number_label;
use crate::link_quality::{HISTORY, Point};

/// Platz fuer die Zahlen links.
const AXIS_W: f32 = 34.0;
const AXIS_GAP: f32 = 6.0;
/// Zeilenhoehe der Zahlen; halb davon stehen sie ueber ihrer Linie.
const LABEL_H: f32 = 16.0;
const GRID_W: f32 = 1.0;
const LINE_W: f32 = 2.0;
const REFERENCE_W: f32 = 1.5;
const REFERENCE_DASH: [f32; 2] = [5.0, 4.0];
const MARKER: f32 = 8.0;
/// Abstand zwischen zwei Balken und ihre Rundung oben.
const BAR_GAP: f32 = 3.0;
const BAR_RADIUS: f32 = 3.0;
/// Abstand des Hinweises zum Fadenkreuz.
const TIP_GAP: f32 = 10.0;
/// Fehlen laenger Messungen, bricht die Linie ab, statt zu raten.
const MAX_GAP: Duration = Duration::from_secs(4);

pub(super) enum Marks {
    Lines(Vec<(Vec<Point>, Hsla)>),
    /// Prozent je Abschnitt, der aelteste zuerst.
    Bars(Vec<f64>, Hsla),
}

/// Worauf der Zeiger steht: Ort von links (0 bis 1), Hoehe der Marken und
/// der Text dazu.
pub(super) struct Hover {
    pub(super) at: f32,
    pub(super) values: Vec<(f64, Hsla)>,
    pub(super) lines: Vec<SharedString>,
}

pub(super) struct Chart {
    pub(super) id: &'static str,
    pub(super) marks: Marks,
    /// Oberes Ende der Achse; unten steht 0.
    pub(super) max: f64,
    pub(super) height: f32,
    /// Eine gestrichelte Linie mit Beschriftung.
    pub(super) reference: Option<(f64, SharedString)>,
    pub(super) hover: Option<Hover>,
}

/// Wo etwas auf der Zeitachse liegt, 0 links bis 1 rechts.
pub(super) fn position(age: Duration) -> f32 {
    1.0 - (age.as_secs_f32() / HISTORY.as_secs_f32()).min(1.0)
}

/// Ein rundes Ende der Achse, mindestens `least`; auch die Haelfte ist rund.
pub(super) fn axis_max(values: impl Iterator<Item = f64>, least: f64) -> f64 {
    const ROUND: [f64; 4] = [1.0, 2.0, 4.0, 10.0];
    let top = values.fold(least, f64::max);
    let step = 10f64.powf(top.log10().floor());
    ROUND
        .into_iter()
        .map(|round| round * step)
        .find(|end| *end >= top)
        .unwrap_or(top)
}

/// Der Punkt, der `at` am naechsten liegt.
pub(super) fn nearest(points: &[Point], at: f32) -> Option<Point> {
    points.iter().copied().min_by(|a, b| {
        let distance = |p: &Point| (position(p.age) - at).abs();
        distance(a).total_cmp(&distance(b))
    })
}

/// Der Balken unter `at`.
pub(super) fn bar_at(count: usize, at: f32) -> Option<usize> {
    (0..count).find(|i| at < share(i + 1, count))
}

/// `part` von `whole` als Anteil; beides sind kleine Anzahlen.
#[allow(clippy::cast_precision_loss)]
pub(super) fn share(part: usize, whole: usize) -> f32 {
    part as f32 / whole as f32
}

/// Zeichnet `chart`; `on_hover` bekommt den Ort des Zeigers oder `None`,
/// wenn er geht.
pub(super) fn render(
    chart: Chart,
    on_hover: impl Fn(Option<f32>, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let Chart {
        id,
        marks,
        max,
        height,
        reference,
        hover,
    } = chart;
    let on_hover = Rc::new(on_hover);
    let area = Rc::new(Cell::new(Bounds::default()));
    let tip = hover
        .as_ref()
        .map(|hover| tip(hover, cx).into_any_element());
    let reference_label = reference.as_ref().map(|(value, label)| {
        div()
            .absolute()
            .left(px(AXIS_GAP))
            .top(relative(1.0 - height_of(*value, max)))
            .meta(cx)
            .child(label.clone())
    });
    let paint = Paint {
        marks,
        max,
        reference: reference.map(|(value, _)| value),
        hover,
        grid: cx.theme().border,
        muted: cx.theme().muted_foreground,
        surface: cx.theme().background,
    };
    let (measured, moved, left) = (Rc::clone(&area), Rc::clone(&on_hover), on_hover);
    let plot = div()
        .id(id)
        .relative()
        .flex_1()
        .h(px(height))
        .child(
            canvas(
                move |bounds, _, _| measured.set(bounds),
                move |bounds, (), window, _| paint.paint(bounds, window),
            )
            .absolute()
            .size_full(),
        )
        .children(reference_label)
        .children(tip)
        .on_mouse_move(move |event: &MouseMoveEvent, _, cx| {
            let bounds = area.get();
            if bounds.size.width > px(0.0) {
                let at = (event.position.x - bounds.left()) / bounds.size.width;
                moved(Some(at.clamp(0.0, 1.0)), cx);
            }
        })
        .on_hover(move |inside, _, cx| {
            if !inside {
                left(None, cx);
            }
        });
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .gap(px(AXIS_GAP))
                .child(value_axis(max, height, cx))
                .child(plot),
        )
        .child(time_axis(cx))
        .into_any_element()
}

fn value_axis(max: f64, height: f32, cx: &App) -> impl IntoElement {
    let label = |value: f64| {
        div()
            .absolute()
            .right_0()
            .h(px(LABEL_H))
            .line_height(px(LABEL_H))
            .top(px(height * (1.0 - height_of(value, max)) - LABEL_H / 2.0))
            .child(number_label(value))
    };
    div()
        .relative()
        .flex_none()
        .w(px(AXIS_W))
        .h(px(height))
        .meta(cx)
        .child(label(max))
        .child(label(max / 2.0))
        .child(label(0.0))
}

fn time_axis(cx: &App) -> impl IntoElement {
    let ago = |seconds: u64| t!("ui_connection.ago", s = seconds).into_owned();
    h_flex()
        .pl(px(AXIS_W + AXIS_GAP))
        .meta(cx)
        // Gleich breite Drittel: die Mitte steht auch bei ungleich langen
        // Texten genau auf der halben Zeit.
        .child(div().flex_1().child(ago(HISTORY.as_secs())))
        .child(
            div()
                .flex_1()
                .text_center()
                .child(ago(HISTORY.as_secs() / 2)),
        )
        .child(
            div()
                .flex_1()
                .text_right()
                .child(t!("ui_connection.now").into_owned()),
        )
}

/// Der Hinweis steht auf der Seite mit mehr Platz.
fn tip(hover: &Hover, cx: &App) -> impl IntoElement {
    let right_half = hover.at > 0.5;
    v_flex()
        .absolute()
        .top_1()
        .map(|tip| {
            if right_half {
                tip.right(relative(1.0 - hover.at)).mr(px(TIP_GAP))
            } else {
                tip.left(relative(hover.at)).ml(px(TIP_GAP))
            }
        })
        .px_2()
        .py_1()
        .rounded_md()
        .bg(cx.theme().foreground)
        .text_color(cx.theme().background)
        .text_xs()
        .children(
            hover
                .lines
                .iter()
                .map(|line| div().whitespace_nowrap().child(line.clone())),
        )
}

/// Hoehe eines Werts als Anteil der Flaeche.
// Bildschirmmasse; mehr als f32 kann ohnehin niemand sehen.
#[allow(clippy::cast_possible_truncation)]
fn height_of(value: f64, max: f64) -> f32 {
    if max <= 0.0 {
        return 0.0;
    }
    (value / max).clamp(0.0, 1.0) as f32
}

/// Alles, was auf die Flaeche gemalt wird.
struct Paint {
    marks: Marks,
    max: f64,
    reference: Option<f64>,
    hover: Option<Hover>,
    grid: Hsla,
    muted: Hsla,
    surface: Hsla,
}

impl Paint {
    fn paint(&self, area: Bounds<Pixels>, window: &mut Window) {
        for value in [0.0, self.max / 2.0, self.max] {
            let y = self.y(value, area);
            window.paint_quad(fill(
                Bounds::new(point(area.left(), y), size(area.size.width, px(GRID_W))),
                self.grid,
            ));
        }
        if let Some(value) = self.reference {
            let y = self.y(value, area);
            let mut line = PathBuilder::stroke(px(REFERENCE_W)).dash_array(&REFERENCE_DASH.map(px));
            line.move_to(point(area.left(), y));
            line.line_to(point(area.right(), y));
            paint_line(line, self.muted, window);
        }
        match &self.marks {
            Marks::Lines(lines) => {
                for (points, color) in lines {
                    self.line(points, *color, area, window);
                }
            }
            Marks::Bars(values, color) => self.bars(values, *color, area, window),
        }
        if let Some(hover) = &self.hover {
            self.crosshair(hover, area, window);
        }
    }

    fn y(&self, value: f64, area: Bounds<Pixels>) -> Pixels {
        area.bottom() - area.size.height * height_of(value, self.max)
    }

    fn line(&self, points: &[Point], color: Hsla, area: Bounds<Pixels>, window: &mut Window) {
        let mut line = PathBuilder::stroke(px(LINE_W));
        let mut before: Option<Duration> = None;
        for p in points {
            let to = point(
                area.left() + area.size.width * position(p.age),
                self.y(p.value, area),
            );
            if before.is_some_and(|age| age.saturating_sub(p.age) <= MAX_GAP) {
                line.line_to(to);
            } else {
                line.move_to(to);
            }
            before = Some(p.age);
        }
        paint_line(line, color, window);
    }

    fn bars(&self, values: &[f64], color: Hsla, area: Bounds<Pixels>, window: &mut Window) {
        let width = area.size.width * share(1, values.len());
        for (i, value) in values.iter().enumerate().filter(|(_, v)| **v > 0.0) {
            let left = area.left() + area.size.width * share(i, values.len());
            let top = self.y(*value, area);
            let bar = Bounds::new(
                point(left + px(BAR_GAP / 2.0), top),
                size(width - px(BAR_GAP), area.bottom() - top),
            );
            let mut quad = fill(bar, color);
            quad.corner_radii.top_left = px(BAR_RADIUS);
            quad.corner_radii.top_right = px(BAR_RADIUS);
            window.paint_quad(quad);
        }
    }

    fn crosshair(&self, hover: &Hover, area: Bounds<Pixels>, window: &mut Window) {
        let x = area.left() + area.size.width * hover.at;
        window.paint_quad(fill(
            Bounds::new(point(x, area.top()), size(px(GRID_W), area.size.height)),
            self.muted,
        ));
        for (value, color) in &hover.values {
            let center = point(x, self.y(*value, area));
            // Ein Ring in der Farbe der Flaeche loest den Punkt von der Linie.
            for (side, color) in [(MARKER + 2.0 * LINE_W, self.surface), (MARKER, *color)] {
                let dot = Bounds::centered_at(center, size(px(side), px(side)));
                window.paint_quad(fill(dot, color).corner_radii(px(side / 2.0)));
            }
        }
    }
}

fn paint_line(line: PathBuilder, color: Hsla, window: &mut Window) {
    // Eine Linie ohne Laenge (erste Messung) hat keinen Pfad.
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
}

/// Farbe und Name einer Linie.
pub(super) fn legend(entries: &[(SharedString, Hsla)], cx: &App) -> impl IntoElement {
    const SWATCH_W: f32 = 12.0;
    const SWATCH_H: f32 = 3.0;
    h_flex()
        .gap_3()
        .meta(cx)
        .children(entries.iter().map(|(label, color)| {
            h_flex()
                .gap_1p5()
                .child(
                    div()
                        .w(px(SWATCH_W))
                        .h(px(SWATCH_H))
                        .rounded_full()
                        .bg(*color),
                )
                .child(label.clone())
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(age: u64, value: f64) -> Point {
        Point {
            age: Duration::from_secs(age),
            value,
        }
    }

    #[test]
    fn the_axis_ends_on_a_round_number_above_the_values() {
        for (top, least, end) in [
            (24.0, 100.0, 100.0),
            (101.0, 100.0, 200.0),
            (230.0, 100.0, 400.0),
            (450.0, 100.0, 1000.0),
            (0.0, 2.0, 2.0),
            (3.1, 2.0, 4.0),
        ] {
            let max = axis_max([top].into_iter(), least);
            assert!((max - end).abs() < 1e-9, "{top}: {max}");
        }
    }

    #[test]
    fn time_runs_from_left_to_right() {
        assert!(position(Duration::ZERO) > 0.999);
        assert!((position(HISTORY / 2) - 0.5).abs() < 1e-6);
        assert!(position(HISTORY * 2) < 1e-6);
    }

    #[test]
    fn the_pointer_finds_the_nearest_mark() {
        let points = [at(60, 1.0), at(30, 2.0), at(0, 3.0)];
        assert_eq!(nearest(&points, 0.45), Some(points[1]));
        assert_eq!(nearest(&points, 1.0), Some(points[2]));
        assert_eq!(nearest(&[], 0.5), None);
        assert_eq!(bar_at(12, 0.0), Some(0));
        assert_eq!(bar_at(12, 0.99), Some(11));
        assert_eq!(bar_at(0, 0.5), None);
    }

    #[test]
    fn heights_stay_inside_the_area() {
        assert!((height_of(50.0, 100.0) - 0.5).abs() < 1e-6);
        assert!((height_of(500.0, 100.0) - 1.0).abs() < 1e-6);
        assert!(height_of(1.0, 0.0).abs() < 1e-6);
    }
}
