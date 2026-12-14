//! Die Fensterstile von Windows fuer Leiste, Panel und Tray. Jede Funktion
//! ist ein Aufruf ans System; was sie bewirken soll, rechnet der Client.

use std::cell::RefCell;
use std::collections::VecDeque;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    SetWindowSubclass, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GWL_EXSTYLE, GWL_STYLE, GetCursorPos, GetWindowLongPtrW, GetWindowRect, HWND_NOTOPMOST,
    HWND_TOPMOST, IDI_APPLICATION, IsIconic, IsWindowVisible, IsZoomed, LoadIconW, MA_NOACTIVATE,
    MF_SEPARATOR, MF_STRING, RegisterClassW, SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WM_APP, WM_DPICHANGED, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_RBUTTONUP, WNDCLASSW, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_THICKFRAME,
    WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

use super::{NativeWindow, SavedFrame, TrayEvent, TrayMenu};
use crate::DeviceError;
use crate::video::Rect;

fn os(error: impl std::fmt::Display) -> DeviceError {
    DeviceError::os(crate::OsContext::Window, error)
}

fn hwnd(window: NativeWindow) -> HWND {
    HWND(window.0 as *mut std::ffi::c_void)
}

/// Die Stilbits als die Zahl, die `SetWindowLongPtrW` nimmt. Sie liegen
/// alle unter 2^31 und passen daher immer.
#[allow(clippy::cast_possible_wrap)]
fn bits(value: u32) -> isize {
    value as isize
}

/// Macht aus einem GPUI-Popup die Leiste: ohne Rahmen (GPUI gibt Popups
/// einen unsichtbaren, der 8 px uebersteht und den durchsichtigen Teil
/// grau ueberzieht, echo-270), ohne Taskleiste, immer oben, ohne Fokus,
/// Klicks gehen durch. Dann auf `bounds`.
#[allow(unsafe_code)]
pub fn make_overlay(window: NativeWindow, bounds: Rect) -> Result<(), DeviceError> {
    let h = hwnd(window);
    let ex = WS_EX_LAYERED.0
        | WS_EX_TRANSPARENT.0
        | WS_EX_NOACTIVATE.0
        | WS_EX_TOOLWINDOW.0
        | WS_EX_TOPMOST.0;
    // SAFETY: `h` ist ein Fenster dieses Threads, das GPUI gerade geoeffnet
    // hat; Stile setzen ist fuer jedes gueltige Fenster erlaubt.
    unsafe {
        let old = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, old | bits(ex));
        SetWindowLongPtrW(h, GWL_STYLE, bits(WS_POPUP.0 | WS_VISIBLE.0));
        // GPUI antwortet auf WM_MOUSEACTIVATE immer mit MA_ACTIVATE und
        // hebelt damit WS_EX_NOACTIVATE aus: ein Klick auf den
        // Stummschalter naehme dem Spiel den Fokus.
        if !SetWindowSubclass(h, Some(no_activate), OVERLAY_SUBCLASS, 0).as_bool() {
            return Err(os("overlay without focus"));
        }
    }
    position(h, Some(HWND_TOPMOST), bounds, SWP_FRAMECHANGED)
}

/// Kennung der eigenen Fensterprozedur unter der von GPUI.
const OVERLAY_SUBCLASS: usize = 1;

#[allow(unsafe_code)]
extern "system" fn no_activate(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_MOUSEACTIVATE {
        #[allow(clippy::cast_possible_wrap)] // MA_NOACTIVATE ist 3
        return LRESULT(MA_NOACTIVATE as isize);
    }
    // SAFETY: Alles andere geht unveraendert an GPUI weiter.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// Legt die Leiste neu an die Kante (andere Hoehe, anderer Bildschirm)
/// und wieder ganz nach oben: Vollbildspiele schieben sich sonst darueber.
pub fn place_overlay(window: NativeWindow, bounds: Rect) -> Result<(), DeviceError> {
    position(
        hwnd(window),
        Some(HWND_TOPMOST),
        bounds,
        windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0),
    )
}

/// Klicks durchlassen oder annehmen. Nur ueber Griff und Stummschalter
/// nimmt die Leiste sie an; `HTTRANSPARENT` reicht nicht, das gilt nur
/// innerhalb eines Prozesses.
#[allow(unsafe_code)]
pub fn set_click_through(window: NativeWindow, through: bool) -> Result<(), DeviceError> {
    let h = hwnd(window);
    // SAFETY: wie in `make_overlay`; nur ein Bit des Stils aendert sich.
    unsafe {
        let old = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let new = if through {
            old | bits(WS_EX_TRANSPARENT.0)
        } else {
            old & !bits(WS_EX_TRANSPARENT.0)
        };
        if new != old {
            SetWindowLongPtrW(h, GWL_EXSTYLE, new);
        }
    }
    Ok(())
}

/// Wo das Fenster wirklich liegt, in Bildschirmpixeln. Windows aendert
/// Groesse und Lage selbst, wenn ein Fenster auf einen Bildschirm mit
/// anderer Skalierung kommt.
#[allow(unsafe_code)]
#[must_use]
pub fn window_bounds(window: NativeWindow) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: `rect` lebt ueber den Aufruf; Windows schreibt nur hinein.
    unsafe { GetWindowRect(hwnd(window), &raw mut rect) }.ok()?;
    Some(Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    })
}

/// Wo der Mauszeiger steht, in Bildschirmpixeln.
#[allow(unsafe_code)]
#[must_use]
pub fn cursor_position() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    // SAFETY: `point` lebt ueber den Aufruf; Windows schreibt nur hinein.
    unsafe { GetCursorPos(&raw mut point) }.ok()?;
    Some((point.x, point.y))
}

/// Das Hauptfenster wird Panel: ohne Titel und Rahmen, aus der Taskleiste,
/// immer oben, auf `bounds`, vorne mit Fokus. Liefert, wie es vorher war.
#[allow(unsafe_code)]
pub fn make_panel(window: NativeWindow, bounds: Rect) -> Result<SavedFrame, DeviceError> {
    let h = hwnd(window);
    let mut rect = RECT::default();
    // SAFETY: `h` ist das Hauptfenster dieses Threads, `rect` lebt ueber
    // die Aufrufe; die Stile werden nur gelesen und dann neu gesetzt.
    let saved = unsafe {
        // Maximiert traegt das Fenster WS_MAXIMIZE und das Rechteck des
        // ganzen Bildschirms; so zurueckgestellt zeichnete GPUI nichts mehr
        // und Klicks gingen durch. Darum erst auf normale Groesse.
        let maximized = IsZoomed(h).as_bool();
        if maximized {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        GetWindowRect(h, &raw mut rect).map_err(os)?;
        let saved = SavedFrame {
            style: GetWindowLongPtrW(h, GWL_STYLE),
            ex_style: GetWindowLongPtrW(h, GWL_EXSTYLE),
            bounds: Rect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            },
            maximized,
        };
        let style = saved.style & !bits(WS_CAPTION.0 | WS_THICKFRAME.0);
        let ex = (saved.ex_style & !bits(WS_EX_APPWINDOW.0)) | bits(WS_EX_TOOLWINDOW.0);
        SetWindowLongPtrW(h, GWL_STYLE, style);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
        saved
    };
    position(
        h,
        Some(HWND_TOPMOST),
        bounds,
        SWP_FRAMECHANGED | SWP_SHOWWINDOW,
    )?;
    announce_dpi(h, bounds);
    bring_to_front(window);
    Ok(saved)
}

/// Das Panel wird wieder das Fenster von vorher.
#[allow(unsafe_code)]
pub fn restore_frame(window: NativeWindow, saved: &SavedFrame) -> Result<(), DeviceError> {
    let h = hwnd(window);
    // SAFETY: Die Stile kommen aus `make_panel` fuer dasselbe Fenster.
    unsafe {
        SetWindowLongPtrW(h, GWL_STYLE, saved.style);
        SetWindowLongPtrW(h, GWL_EXSTYLE, saved.ex_style);
    }
    position(h, Some(HWND_NOTOPMOST), saved.bounds, SWP_FRAMECHANGED)?;
    announce_dpi(h, saved.bounds);
    // Nur sichtbar: SW_MAXIMIZE zeigt das Fenster, und auf dem Weg ins
    // Tray soll es versteckt bleiben.
    // SAFETY: `h` ist das Hauptfenster dieses Threads.
    unsafe {
        if saved.maximized && IsWindowVisible(h).as_bool() {
            let _ = ShowWindow(h, SW_MAXIMIZE);
        }
    }
    Ok(())
}

/// Sagt dem Fenster die Skalierung des Bildschirms, auf dem es jetzt
/// liegt. Windows meldet einen Wechsel nur sichtbaren Fenstern; das
/// Hauptfenster wird aber versteckt verschoben, und GPUI zeichnete danach
/// mit der alten Skalierung (400 px Panel, 320 px Inhalt).
#[allow(unsafe_code)]
fn announce_dpi(h: HWND, bounds: Rect) {
    // Ein Pixel schmaler: GPUI rechnet die neue Skalierung erst beim
    // naechsten WM_SIZE ein, und das kommt nur bei anderer Groesse. Die
    // echte Groesse stellt `position` danach her.
    let rect = RECT {
        left: bounds.left,
        top: bounds.top,
        right: bounds.right - 1,
        bottom: bounds.bottom,
    };
    // SAFETY: `rect` lebt ueber den synchronen `SendMessageW`, in dem GPUI
    // ihn liest; `h` ist ein Fenster dieses Threads; `dpi` und `unused`
    // leben ueber den Aufruf.
    // Der Bildschirm am Ziel, nicht der des Fensters: versteckt meldet
    // `GetDpiForWindow` noch den alten.
    unsafe {
        let monitor = MonitorFromRect(&raw const rect, MONITOR_DEFAULTTONEAREST);
        let (mut dpi, mut unused) = (0u32, 0u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut unused).is_err()
            || dpi == 0
        {
            return;
        }
        let both = (dpi & 0xFFFF) | ((dpi & 0xFFFF) << 16);
        SendMessageW(
            h,
            WM_DPICHANGED,
            Some(WPARAM(both as usize)),
            Some(LPARAM((&raw const rect) as isize)),
        );
    }
    // Scheitert nur ohne Fenster; dann gibt es nichts anzukuendigen.
    let _ = position(h, None, bounds, SWP_NOZORDER);
}

/// Kurz ein Pixel schmaler, dann zurueck: GPUI uebernimmt Groesse und
/// Skalierung nur aus einem WM_SIZE, und das kommt nur bei anderer Groesse.
fn nudge_size(h: HWND, bounds: Rect) -> Result<(), DeviceError> {
    let narrower = Rect {
        right: bounds.right - 1,
        ..bounds
    };
    position(h, None, narrower, SWP_NOZORDER)?;
    position(h, None, bounds, SWP_NOZORDER)
}

/// Zeigen ohne Fokus oder verstecken (auch aus der Taskleiste).
#[allow(unsafe_code)]
pub fn show(window: NativeWindow, visible: bool) {
    let command = if visible { SW_SHOWNOACTIVATE } else { SW_HIDE };
    // SAFETY: `ShowWindow` ist fuer jedes gueltige Fenster erlaubt; der
    // Rueckgabewert sagt nur, ob es vorher sichtbar war.
    let _ = unsafe { ShowWindow(hwnd(window), command) };
}

/// Laesst ein gerade wieder gezeigtes Fenster neu zeichnen (echo-303).
/// `restore_frame` hat das Fenster schon versteckt angestossen, aber ein
/// WM_SIZE am versteckten Fenster zeichnet nicht; darum noch einmal, wenn
/// es sichtbar ist. Muss ausserhalb eines GPUI-Updates laufen, sonst
/// verwirft GPUI das synchrone WM_SIZE (die App ist dann ausgeliehen).
#[allow(unsafe_code)]
pub fn repaint(window: NativeWindow) -> Result<(), DeviceError> {
    let h = hwnd(window);
    let mut rect = RECT::default();
    // SAFETY: `h` ist ein Fenster dieses Threads, `rect` lebt ueber
    // `GetWindowRect`; `IsZoomed` liest nur den Zustand des Fensters.
    let (found, zoomed) = unsafe {
        (
            GetWindowRect(h, &raw mut rect).is_ok(),
            IsZoomed(h).as_bool(),
        )
    };
    if !found || zoomed {
        // Maximiert setzt Windows die Groesse ohnehin neu.
        return Ok(());
    }
    nudge_size(
        h,
        Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
    )
}

/// Maximiert ein sichtbares Fenster, etwa nach dem Abdocken aus dem
/// eingeklappten Zustand, wo `restore_frame` es versteckt nicht durfte.
#[allow(unsafe_code)]
pub fn maximize(window: NativeWindow) {
    // SAFETY: `ShowWindow` ist fuer jedes gueltige Fenster erlaubt; der
    // Rueckgabewert sagt nur, ob es vorher sichtbar war.
    let _ = unsafe { ShowWindow(hwnd(window), SW_MAXIMIZE) };
}

/// Nach vorne und in den Fokus, auch aus der Taskleiste heraus.
#[allow(unsafe_code)]
pub fn bring_to_front(window: NativeWindow) {
    let h = hwnd(window);
    // SAFETY: wie in `show`. Ob Windows den Fokus hergibt, entscheidet es
    // selbst; scheitert es, blinkt das Fenster in der Taskleiste.
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

#[allow(unsafe_code)]
fn position(
    h: HWND,
    after: Option<HWND>,
    bounds: Rect,
    flags: windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS,
) -> Result<(), DeviceError> {
    let (w, ht) = (
        i32::try_from(bounds.width()).unwrap_or(i32::MAX),
        i32::try_from(bounds.height()).unwrap_or(i32::MAX),
    );
    // SAFETY: `h` ist ein gueltiges Fenster dieses Threads.
    unsafe {
        SetWindowPos(
            h,
            after,
            bounds.left,
            bounds.top,
            w,
            ht,
            flags | SWP_NOACTIVATE,
        )
    }
    .map_err(os)
}

/// Die Nachricht, mit der das Tray-Symbol meldet.
const TRAY_MESSAGE: u32 = WM_APP + 1;
const MENU_UNDOCK: usize = 1;
const MENU_QUIT: usize = 2;
const TRAY_ID: u32 = 1;

thread_local! {
    /// Was im Tray geklickt wurde; die Fensterprozedur laeuft auf dem
    /// Thread, der das Fenster angelegt hat, und `poll` auch.
    static EVENTS: RefCell<VecDeque<TrayEvent>> = const { RefCell::new(VecDeque::new()) };
    /// Die Eintraege des Menues als nullterminiertes UTF-16, gesetzt von
    /// `Tray::new` in der Sprache des Nutzers.
    static MENU: RefCell<(Vec<u16>, Vec<u16>)> = const { RefCell::new((Vec::new(), Vec::new())) };
}

/// Das Symbol im Tray mit Menue "Leiste loesen" und "Beenden". Gehoert dem
/// UI-Thread: dessen Nachrichtenschleife (die von GPUI) stellt die Klicks
/// zu. Weg mit dem Wert.
#[derive(Debug)]
pub struct Tray {
    window: HWND,
}

impl Tray {
    #[allow(unsafe_code)]
    pub fn new(tooltip: &str, menu: &TrayMenu) -> Result<Self, DeviceError> {
        MENU.with(|labels| *labels.borrow_mut() = (wide(&menu.undock), wide(&menu.quit)));
        // SAFETY: Klasse und Fenster werden mit statischen Namen und der
        // Prozedur unten angelegt; das Fenster bleibt unsichtbar und lebt,
        // bis `Drop` es zerstoert. `data` lebt ueber `Shell_NotifyIconW`.
        unsafe {
            let instance = GetModuleHandleW(None).map_err(os)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(tray_proc),
                hInstance: instance.into(),
                lpszClassName: w!("echo-tray"),
                ..WNDCLASSW::default()
            };
            // Beim zweiten Tray gibt es die Klasse schon; das ist kein Fehler.
            RegisterClassW(&raw const class);
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("echo-tray"),
                w!("echo"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(os)?;
            let mut data = notify_data(window);
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = TRAY_MESSAGE;
            data.hIcon = LoadIconW(None, IDI_APPLICATION).map_err(os)?;
            for (slot, unit) in data.szTip.iter_mut().zip(tooltip.encode_utf16().take(127)) {
                *slot = unit;
            }
            if !Shell_NotifyIconW(NIM_ADD, &raw const data).as_bool() {
                let _ = DestroyWindow(window);
                return Err(os("tray icon"));
            }
            Ok(Self { window })
        }
    }

    /// Der naechste Klick seit dem letzten Aufruf.
    #[must_use]
    pub fn poll(&self) -> Option<TrayEvent> {
        EVENTS.with(|events| events.borrow_mut().pop_front())
    }
}

impl Drop for Tray {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        let data = notify_data(self.window);
        // SAFETY: Symbol und Fenster stammen aus `Tray::new` und werden
        // genau einmal entfernt.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &raw const data);
            let _ = DestroyWindow(self.window);
        }
    }
}

/// Nullterminiert fuer die Menue-API.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn notify_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: u32::try_from(size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
        hWnd: window,
        uID: TRAY_ID,
        ..NOTIFYICONDATAW::default()
    }
}

#[allow(unsafe_code)]
extern "system" fn tray_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == TRAY_MESSAGE {
        // Bei NOTIFYICON_VERSION 0 steht die Maus-Nachricht in lparam.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mouse = lparam.0 as u32;
        let event = match mouse {
            WM_LBUTTONUP => Some(TrayEvent::Open),
            WM_RBUTTONUP => menu(window),
            _ => None,
        };
        if let Some(event) = event {
            EVENTS.with(|events| events.borrow_mut().push_back(event));
        }
        return LRESULT(0);
    }
    // SAFETY: Alles andere geht unveraendert an Windows zurueck.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Das Menue am Tray-Symbol; liefert, was gewaehlt wurde.
#[allow(unsafe_code)]
fn menu(window: HWND) -> Option<TrayEvent> {
    let mut point = POINT::default();
    // SAFETY: Das Menue lebt nur in diesem Block und wird zerstoert;
    // `SetForegroundWindow` vorher ist noetig, damit es bei einem Klick
    // daneben zugeht (Dokumentation von TrackPopupMenu).
    unsafe {
        GetCursorPos(&raw mut point).ok()?;
        let menu = CreatePopupMenu().ok()?;
        let (undock, quit) = MENU.with(|labels| labels.borrow().clone());
        let _ = AppendMenuW(menu, MF_STRING, MENU_UNDOCK, PCWSTR(undock.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, PCWSTR(quit.as_ptr()));
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            window,
            None,
        );
        let _ = DestroyMenu(menu);
        #[allow(clippy::cast_sign_loss)]
        match chosen.0 as usize {
            MENU_UNDOCK => Some(TrayEvent::Undock),
            MENU_QUIT => Some(TrayEvent::Quit),
            _ => None,
        }
    }
}
