//! Fortschritt und Pegel: Fluent `ProgressBar` (bestimmt und laufend),
//! `Chrome.Meter` fuer Pegel und Belegung, dazu der Fluent-Spinner.

use kurbo::{Arc as KArc, BezPath, Point, Rect, Shape as _};

use crate::gfx::Color;

use crate::ui::Ui;

/// Hoehe des Fluent-Fortschrittsbalkens.
pub const BAR_HEIGHT: f64 = 4.0;
/// Ein Durchlauf des laufenden Balkens in Sekunden.
const INDETERMINATE_PERIOD: f64 = 2.0;
/// Anteil der Spur, den der laufende Balken einnimmt.
const INDETERMINATE_SHARE: f64 = 0.3;
/// Ein Umlauf des Spinners in Sekunden.
const SPIN_PERIOD: f64 = 1.5;
/// Kleinster und groesster Bogen des Spinners in Grad.
const SPIN_MIN_SWEEP: f64 = 60.0;
const SPIN_EXTRA_SWEEP: f64 = 200.0;
/// So oft dreht der Spinner je Periode (Grad).
const SPIN_TURN: f64 = 720.0;
/// Strichstaerke als Teil des Durchmessers, mindestens 2 px.
const SPIN_STROKE_SHARE: f64 = 0.1;
const SPIN_STROKE_MIN: f64 = 2.0;
const SPIN_TOLERANCE: f64 = 0.1;

/// Fortschritt `frac` in 0..=1, oder `None` fuer "laeuft, Dauer unbekannt".
pub fn progress_bar(ui: &mut Ui, r: Rect, frac: Option<f64>) {
    let t = ui.theme;
    let bar = Rect::new(
        r.x0,
        r.center().y - BAR_HEIGHT / 2.0,
        r.x1,
        r.center().y + BAR_HEIGHT / 2.0,
    );
    let radius = BAR_HEIGHT / 2.0;
    ui.fill(bar, t.neutral_bg6, radius);
    let Some(done) = frac else {
        // Unbestimmt: ein Stueck wandert immer wieder durch die Spur.
        ui.request_frame();
        let phase = ui.now() % INDETERMINATE_PERIOD / INDETERMINATE_PERIOD;
        let seg = bar.width() * INDETERMINATE_SHARE;
        let x = bar.x0 - seg + (bar.width() + seg) * phase;
        ui.push_clip(bar);
        ui.fill(Rect::new(x, bar.y0, x + seg, bar.y1), t.brand_bg, radius);
        ui.pop_clip();
        return;
    };
    let w = bar.width() * done.clamp(0.0, 1.0);
    if w > 0.0 {
        ui.fill(
            Rect::new(bar.x0, bar.y0, bar.x0 + w, bar.y1),
            t.brand_bg,
            radius,
        );
    }
}

/// Ein Pegel oder eine Belegung (`Chrome.Meter`): Spur in voller Hoehe
/// von `r`, gefuellt bis `frac` in `color`, nie schmaler als rund.
pub fn meter(ui: &mut Ui, r: Rect, frac: f64, color: Color) {
    let radius = r.height() / 2.0;
    let track = ui.theme.neutral_bg6;
    ui.fill(r, track, radius);
    let w = frac.clamp(0.0, 1.0) * r.width();
    if w > 0.0 {
        ui.fill(
            Rect::new(r.x0, r.y0, r.x0 + w.max(radius * 2.0), r.y1),
            color,
            radius,
        );
    }
}

/// Der Fluent-Spinner: ein Bogen, der waechst, schrumpft und kreist.
pub fn spinner(ui: &mut Ui, center: Point, diameter: f64) {
    ui.request_frame();
    let t = ui.theme;
    let width = (diameter * SPIN_STROKE_SHARE).max(SPIN_STROKE_MIN);
    let radius = diameter / 2.0 - width / 2.0;
    ui.circle_stroke(center, radius, t.neutral_bg5, width);
    let p = ui.now() % SPIN_PERIOD / SPIN_PERIOD;
    let sweep = SPIN_MIN_SWEEP + SPIN_EXTRA_SWEEP * (1.0 - (1.0 - 2.0 * p).abs());
    let arc = KArc::new(
        center,
        (radius, radius),
        (p * SPIN_TURN).to_radians(),
        sweep.to_radians(),
        0.0,
    );
    let mut path = BezPath::new();
    path.extend(arc.path_elements(SPIN_TOLERANCE));
    ui.stroke_path(&path, width, t.brand_bg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens as tok;
    use crate::ui::tests::frame;

    #[test]
    fn bars_meters_and_spinners_draw_and_animate() {
        let mut ui = Ui::new();
        frame(&mut ui, 700);
        let r = Rect::new(0.0, 0.0, 200.0, 8.0);
        progress_bar(&mut ui, r, Some(0.0));
        progress_bar(&mut ui, r, Some(0.4));
        assert!(!ui.end_frame().animating, "bestimmt laeuft nichts");
        frame(&mut ui, 900);
        progress_bar(&mut ui, r, None);
        meter(&mut ui, r, 0.01, tok::AVATAR_COLORS[0]);
        meter(&mut ui, r, 0.0, tok::AVATAR_COLORS[0]);
        spinner(&mut ui, Point::new(50.0, 50.0), 24.0);
        let out = ui.end_frame();
        assert!(out.animating);
        assert_eq!(ui.draw.open_layers(), 0);
    }
}
