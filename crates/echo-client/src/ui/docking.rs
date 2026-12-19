//! Das Andocken in der Ansicht (echo-267): haelt den [`DockState`] und
//! bringt die Fenster in den Zustand, den er verlangt. Die Leiste ist ein
//! eigenes GPUI-Fenster ([`EdgeBar`]), das Panel das umgebaute
//! Hauptfenster, der Tray ein Symbol von `echo_devices::window`. Wird
//! angestossen von Klicks, vom Fokus des Fensters und vom Takt der Pegel.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use echo_devices::video::{MonitorInfo, Rect, find_monitor, list_monitors};
use echo_devices::window::{
    NativeWindow, SavedFrame, Tray, TrayEvent, bring_to_front, cursor_position, make_overlay,
    make_panel, maximize, place_overlay, repaint, restore_frame, set_click_through, show,
    window_bounds,
};
use gpui_kit::{
    AppContext as _, Bounds, Context, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, point, px, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use rust_i18n::t;

use super::ClientView;
use super::edge::EdgeBar;
use crate::dock::{
    BAR_W, DockState, Edge, Hot, Main, bar_bounds, bar_height, hit, ordered, panel_bounds,
};

/// So viele Takte der Pegel (je 50 ms) liegen zwischen zwei Abfragen der
/// Bildschirme und dem erneuten Nach-oben-Legen der Leiste: Vollbildspiele
/// schieben sich sonst darueber.
const REFRESH_TICKS: u32 = 40;
const TRAY_TIP: &str = "echo";

/// Das Menue am Tray-Symbol in der Sprache des Nutzers.
fn tray_menu() -> echo_devices::window::TrayMenu {
    echo_devices::window::TrayMenu {
        undock: t!("ui_docking.tray_undock").into_owned(),
        quit: t!("ui_docking.tray_quit").into_owned(),
    }
}

/// Die Leiste, solange sie steht.
struct Bar {
    handle: WindowHandle<EdgeBar>,
    native: NativeWindow,
    bounds: Rect,
    scale: f32,
    hot: Option<Hot>,
}

/// Alles zum Andocken, was die Ansicht zwischen zwei Bildern behaelt.
#[derive(Default)]
pub(super) struct Docking {
    pub(super) state: DockState,
    /// Das Hauptfenster; ohne (Linux, macOS) gibt es kein Andocken.
    main: Option<NativeWindow>,
    monitors: Vec<MonitorInfo>,
    bar: Option<Bar>,
    /// GPUI oeffnet die Leiste gerade; nicht noch einmal.
    opening: bool,
    /// Wie das Hauptfenster vor dem Panel war.
    panel: Option<SavedFrame>,
    hidden: bool,
    /// War vor dem Panel maximiert, wurde aber versteckt zurueckgestellt.
    maximize_on_show: bool,
    tray: Option<Tray>,
    ticks: u32,
}

impl Docking {
    pub(super) fn new(docked: bool, main: Option<NativeWindow>) -> Self {
        Self {
            state: DockState::new(docked && main.is_some()),
            main,
            ..Self::default()
        }
    }

    /// Ob es auf diesem System ueberhaupt geht.
    pub(super) fn available(&self) -> bool {
        self.main.is_some()
    }

    pub(super) fn monitors(&mut self) -> &[MonitorInfo] {
        if self.monitors.is_empty() {
            self.refresh_monitors();
        }
        &self.monitors
    }

    fn refresh_monitors(&mut self) {
        // Ohne Anzeige (Remotedesktop ohne Sitzung) bleibt die alte Liste.
        if let Ok(found) = list_monitors() {
            self.monitors = ordered(found);
        }
    }
}

/// Der native Handle eines GPUI-Fensters; nur unter Windows.
pub(super) fn native(window: &gpui_kit::Window) -> Option<NativeWindow> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(NativeWindow(handle.hwnd.get())),
        _ => None,
    }
}

impl ClientView {
    /// Bringt Leiste, Panel, Hauptfenster und Tray in den Zustand, den
    /// `docking.state` verlangt.
    pub(super) fn sync_dock(&mut self, cx: &mut Context<Self>) {
        let Some(main) = self.docking.main else {
            return;
        };
        let settings = self.client.settings();
        let edge = settings.dock_edge;
        let display = settings.dock_display.clone();
        let monitor = find_monitor(self.docking.monitors(), display.as_deref()).cloned();
        if let Some(monitor) = &monitor
            && self.docking.state.shows_bar()
        {
            self.show_bar(monitor, edge, cx);
        } else {
            self.close_bar(cx);
        }
        if self.apply_main(main, monitor.as_ref(), edge) {
            // Nach dem Update: darin verwirft GPUI das synchrone WM_SIZE.
            cx.defer(move |_| {
                // Scheitert nur ohne Fenster; dann gibt es nichts zu zeichnen.
                let _ = repaint(main);
            });
        }
        if self.docking.state.shows_tray_icon() {
            if self.docking.tray.is_none() {
                match Tray::new(TRAY_TIP, &tray_menu()) {
                    Ok(tray) => self.docking.tray = Some(tray),
                    Err(error) => self
                        .client
                        .error(&t!("ui_docking.tray"), &crate::texts::device_error(&error)),
                }
            }
        } else {
            self.docking.tray = None;
        }
    }

    /// Liefert, ob das Fenster gerade wieder sichtbar wurde und neu
    /// gezeichnet werden muss (echo-303).
    fn apply_main(
        &mut self,
        main: NativeWindow,
        monitor: Option<&MonitorInfo>,
        edge: Edge,
    ) -> bool {
        let d = &mut self.docking;
        match d.state.main() {
            Main::Panel => {
                if let Some(monitor) = monitor {
                    let want = panel_bounds(monitor, edge, 1.0);
                    if d.panel.is_none() {
                        match make_panel(main, want) {
                            Ok(saved) => d.panel = Some(saved),
                            Err(error) => self.client.error(
                                &t!("ui_docking.panel"),
                                &crate::texts::device_error(&error),
                            ),
                        }
                    } else if window_bounds(main) != Some(want) {
                        // Windows hat es beim Wechsel der Skalierung
                        // verschoben; zurueck an die Kante.
                        let _ = place_overlay(main, want);
                    }
                }
                if d.hidden {
                    show(main, true);
                    bring_to_front(main);
                    d.hidden = false;
                }
            }
            Main::Normal => {
                // Vom Panel zurueck: Groesse und Rahmen wechseln im Klick,
                // GPUI verwirft das WM_SIZE darin; also neu zeichnen.
                let was_panel = d.panel.is_some();
                d.maximize_on_show |= restore(main, &mut d.panel);
                if d.hidden {
                    show(main, true);
                    bring_to_front(main);
                    d.hidden = false;
                    if std::mem::take(&mut d.maximize_on_show) {
                        maximize(main);
                    }
                    // Versteckt verschoben zeichnete GPUI nicht neu: ein
                    // leerer, starrer Rahmen (echo-303).
                    return true;
                }
                d.maximize_on_show = false;
                return was_panel;
            }
            Main::Hidden => {
                // Erst verstecken, dann zurueckstellen: sonst steht das
                // Fenster kurz auf dem alten Bildschirm, und wechselt dabei
                // die Skalierung, bleibt dort ein leerer Rahmen stehen.
                if !d.hidden {
                    show(main, false);
                    d.hidden = true;
                }
                // Versteckt maximiert `restore_frame` nicht; das holt
                // `Main::Normal` nach dem Zeigen nach.
                d.maximize_on_show |= restore(main, &mut d.panel);
            }
        }
        false
    }

    fn show_bar(&mut self, monitor: &MonitorInfo, edge: Edge, cx: &mut Context<Self>) {
        let info = self.client.bar_info(&self.client.snapshot());
        let bounds = bar_bounds(monitor, edge, info.people.len());
        if let Some(bar) = &mut self.docking.bar {
            // Auch wenn Windows das Fenster beim Wechsel der Skalierung
            // selbst verschoben oder vergroessert hat.
            let actual = window_bounds(bar.native);
            if bar.bounds != bounds || actual != Some(bounds) || self.docking.ticks == 0 {
                // Scheitert nur, wenn das Fenster weg ist; dann oeffnet der
                // naechste Takt es neu.
                let _ = place_overlay(bar.native, bounds);
                bar.bounds = bounds;
                bar.scale = monitor.scale;
            }
            let hot = bar.hot;
            // Scheitert, solange die Leiste selbst einen Klick bearbeitet;
            // der naechste Takt holt es nach.
            let _ = bar
                .handle
                .update(cx, |bar, _, cx| bar.set(info, edge, hot, cx));
            return;
        }
        if self.docking.opening {
            return;
        }
        self.docking.opening = true;
        let owner = cx.entity().downgrade();
        let height = bar_height(info.people.len());
        // Gleich auf dem richtigen Bildschirm oeffnen: sonst zeichnet GPUI
        // mit der Skalierung des Hauptbildschirms weiter, und auf einem
        // mit 125 % bleibt neben der Leiste ein Streifen frei.
        let display = display_for(monitor, cx);
        let origin = display
            .as_ref()
            .map_or(point(px(0.0), px(0.0)), |d| d.bounds().origin);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                origin,
                size(px(BAR_W), px(height)),
            ))),
            display_id: display.map(|d| d.id()),
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..WindowOptions::default()
        };
        let opened = Rc::new(Cell::new(None));
        let found = Rc::clone(&opened);
        let task = cx.open_window(options, move |window, cx| {
            found.set(native(window));
            cx.new(|_| EdgeBar::new(owner, info, edge))
        });
        let scale = monitor.scale;
        cx.spawn(async move |this, cx| {
            let handle = task.await;
            // Ist die Ansicht weg, endet die Anwendung ohnehin.
            let _ = this.update(cx, |view, cx| {
                view.bar_opened(handle, opened.get(), bounds, scale, cx);
            });
        })
        .detach();
    }

    fn bar_opened(
        &mut self,
        handle: anyhow::Result<WindowHandle<EdgeBar>>,
        native: Option<NativeWindow>,
        bounds: Rect,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        self.docking.opening = false;
        match (handle, native) {
            (Ok(handle), Some(native)) if self.docking.state.shows_bar() => {
                if let Err(error) = make_overlay(native, bounds) {
                    self.client
                        .error(&t!("ui_docking.bar"), &crate::texts::device_error(&error));
                }
                self.docking.bar = Some(Bar {
                    handle,
                    native,
                    bounds,
                    scale,
                    hot: None,
                });
                self.sync_dock(cx);
            }
            // Inzwischen abgedockt, oder kein Fenster von Windows.
            (Ok(handle), _) => {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            (Err(error), _) => self.client.error(&t!("ui_docking.bar"), &error.to_string()),
        }
    }

    fn close_bar(&mut self, cx: &mut Context<Self>) {
        if let Some(bar) = self.docking.bar.take() {
            // Schon zu ist auch recht.
            let _ = bar.handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    /// Der Takt der Pegel (50 ms): Zeiger ueber der Leiste verfolgen,
    /// Tray abfragen, ab und zu alles neu legen.
    pub(super) fn dock_tick(&mut self, cx: &mut Context<Self>) {
        if self.docking.main.is_none() {
            return;
        }
        while let Some(event) = self.docking.tray.as_ref().and_then(Tray::poll) {
            self.on_tray(event, cx);
        }
        if !(self.docking.state.docked() || self.docking.tray.is_some()) {
            return;
        }
        self.docking.ticks = (self.docking.ticks + 1) % REFRESH_TICKS;
        if self.docking.ticks == 0 {
            self.docking.refresh_monitors();
        }
        self.track_pointer();
        self.sync_dock(cx);
    }

    /// Nur ueber Griff und Stummschalter nimmt die Leiste Klicks an.
    fn track_pointer(&mut self) {
        let Some(bar) = &mut self.docking.bar else {
            return;
        };
        let edge = self.client.settings().dock_edge;
        let people = self.client.bar_info(&self.client.snapshot()).people.len();
        // An der echten Lage messen, nicht an der gewollten.
        let at = window_bounds(bar.native).unwrap_or(bar.bounds);
        #[allow(clippy::cast_precision_loss)] // Bildschirmpixel
        let hot = cursor_position().and_then(|(x, y)| {
            let rx = (x - at.left) as f32 / bar.scale;
            let ry = (y - at.top) as f32 / bar.scale;
            hit(edge, people, rx, ry)
        });
        if hot != bar.hot {
            let _ = set_click_through(bar.native, hot.is_none());
            bar.hot = hot;
        }
    }

    fn on_tray(&mut self, event: TrayEvent, cx: &mut Context<Self>) {
        match event {
            TrayEvent::Open => self.docking.state.open_from_tray(Instant::now()),
            TrayEvent::Undock => self.undock(cx),
            TrayEvent::Quit => {
                self.close_popout(cx);
                cx.quit();
            }
        }
        self.sync_dock(cx);
        cx.notify();
    }

    /// Der Griff der Leiste.
    pub(super) fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        self.docking.state.toggle(Instant::now());
        Self::sync_dock_later(cx);
    }

    /// Nach dem laufenden Ereignis abgleichen: kommt der Klick aus der
    /// Leiste, ist ihr Fenster gerade in Arbeit und laesst sich weder
    /// aendern noch schliessen.
    fn sync_dock_later(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // Ist die Ansicht weg, gibt es nichts abzugleichen.
            let _ = this.update(cx, |view, cx| {
                view.sync_dock(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        self.docking.state.toggle_pin();
        cx.notify();
    }

    /// Der Stummschalter der Leiste.
    pub(super) fn cycle_mute(&mut self, cx: &mut Context<Self>) {
        self.client.cycle_mute();
        Self::sync_dock_later(cx);
    }

    /// Leiste aus, zurueck zum normalen Fenster; gespeichert.
    pub(super) fn undock(&mut self, cx: &mut Context<Self>) {
        let settings = self.client.settings();
        let (display, edge) = (settings.dock_display.clone(), settings.dock_edge);
        self.client.set_dock(false, display, edge);
        self.docking.state.undock();
        // Der Klick kommt aus dem Panel, dessen Fenster gerade in Arbeit ist.
        Self::sync_dock_later(cx);
    }

    /// Aus dem Dialog: an, aus, anderer Bildschirm, andere Kante. Gilt sofort.
    pub(super) fn set_dock(
        &mut self,
        docked: bool,
        display: Option<String>,
        edge: Edge,
        cx: &mut Context<Self>,
    ) {
        let moved = {
            let s = self.client.settings();
            s.dock_display != display || s.dock_edge != edge
        };
        self.client.set_dock(docked, display, edge);
        self.docking.state.dock(docked);
        if moved {
            self.close_bar(cx);
        }
        self.sync_dock(cx);
        cx.notify();
    }

    /// Der Fokus des Hauptfensters hat gewechselt.
    pub(super) fn on_activation(&mut self, active: bool, cx: &mut Context<Self>) {
        if active {
            self.docking.state.focused();
        } else {
            self.docking.state.lost_focus(Instant::now());
            self.sync_dock(cx);
        }
    }

    /// Das X des Fensters: angedockt oder mit eingeschalteter Tray-Option
    /// dorthin, sonst wirklich schliessen.
    pub(super) fn should_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.docking.available() {
            self.close_popout(cx);
            return true;
        }
        let keep_in_tray = self.client.settings().close_to_tray;
        if self.docking.state.on_close(keep_in_tray) {
            self.close_popout(cx);
            return true;
        }
        self.sync_dock(cx);
        if self.docking.tray.is_none() {
            // Ohne Symbol kaeme man nicht zurueck.
            self.docking.state.open_from_tray(Instant::now());
            self.sync_dock(cx);
            self.close_popout(cx);
            return true;
        }
        false
    }
}

/// Das GPUI-Display zu einem Bildschirm von Windows. GPUI gibt die Lage
/// in logischen Pixeln (physisch geteilt durch die Skalierung).
fn display_for(
    monitor: &MonitorInfo,
    cx: &gpui_kit::App,
) -> Option<std::rc::Rc<dyn gpui_kit::PlatformDisplay>> {
    /// Rundung beim Umrechnen; Bildschirme liegen nie so dicht.
    const TOLERANCE: f32 = 2.0;
    #[allow(clippy::cast_precision_loss)] // Bildschirmpixel
    let (x, y) = (monitor.bounds.left as f32, monitor.bounds.top as f32);
    cx.displays().into_iter().find(|d| {
        let o = d.bounds().origin;
        (f32::from(o.x) * monitor.scale - x).abs() < TOLERANCE
            && (f32::from(o.y) * monitor.scale - y).abs() < TOLERANCE
    })
}

/// Liefert, ob das Fenster vor dem Panel maximiert war.
fn restore(main: NativeWindow, panel: &mut Option<SavedFrame>) -> bool {
    panel.take().is_some_and(|saved| {
        // Scheitert nur ohne Fenster; dann gibt es nichts zurueckzustellen.
        let _ = restore_frame(main, &saved);
        saved.maximized
    })
}
