//! Der Immediate-Mode-Kontext (wie `UiContext.cs` in skiasilk): haelt
//! Zeichenliste, Eingabe, Zeit, Uebergaenge, ID-Stapel, Fokus und Clips.
//!
//! Ein Widget zeichnet und meldet zurueck, ob es angefasst wurde. Zustand,
//! der ueber den Frame hinaus lebt (Hover-Fortschritt, Fokus), haengt an
//! einer stabilen ID aus Elternkette und Schluessel, nicht an der
//! Zeichenreihenfolge. Was nur der Aufrufer wissen kann (Text eines
//! Feldes, Scroll-Position), liegt in Zustands-Typen beim Aufrufer.

use std::borrow::Cow;
use std::collections::HashMap;
use std::time::Duration;

use kurbo::{
    Affine, BezPath, Cap, Circle, Join, Line, Point, Rect, RoundedRect, Size, Stroke, Vec2,
};

use crate::gfx::{Color, DrawList, fade};
use crate::icons::{self, Icon};
use crate::input::{Cursor, FrameOutput, InputState, Key, Mods};
use crate::text::TextSystem;
use crate::tokens::{self as tok, Style, Theme};
use crate::units::f32_of;

/// Horizontale Ausrichtung von Text an `x`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Eine stabile Kennung fuer Zustand ueber Frames hinweg.
pub type Id = u64;

/// Startwert des FNV-1a-Hashes (Wurzel des ID-Stapels).
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;
/// Mischt Laufnummern, damit sie nicht mit Schluesseln kollidieren.
const SEQ_SALT: u64 = 0x9e37_79b9_7f4a_7c15;

/// Weichheit der zwei Schatten von Fluent `shadow-4` (Standardabweichung).
const SHADOW_AMBIENT_BLUR: f64 = 1.0;
const SHADOW_KEY_BLUR: f64 = 2.0;
/// Versatz des gerichteten Schattens nach unten.
const SHADOW_KEY_OFFSET: f64 = 2.0;

#[derive(Clone, Copy, Default)]
struct Anim {
    value: f32,
    frame: u64,
}

/// Ein vorgemerkter Tooltip, gezeichnet von [`crate::widgets::tooltip::draw`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingTip {
    pub(crate) anchor: Rect,
    pub(crate) text: String,
}

/// Der Kontext einer Oberflaeche. Einer je Fenster, ueber Frames behalten.
// Unabhaengige Merker des Frames (Overlay, Fokus, Enter), kein Zustandsautomat.
#[allow(clippy::struct_excessive_bools)]
pub struct Ui {
    /// Die Zeichenliste des laufenden Frames.
    pub draw: DrawList,
    /// Schriften und Formungs-Cache.
    pub text: TextSystem,
    pub input: InputState,
    pub theme: Theme,
    size: Size,
    now: f64,
    dt: f64,
    frame: u64,
    output: FrameOutput,
    next_wake: f64,
    enter_reserved: bool,
    enter_reserved_next: bool,
    id_stack: Vec<Id>,
    seq: Vec<u64>,
    anim: HashMap<Id, Anim>,
    clip: Vec<Rect>,
    overlay_requested: bool,
    overlay_blocks: bool,
    in_overlay: bool,
    capture: Id,
    focused: Id,
    focus_cur: Vec<Id>,
    focus_prev: Vec<Id>,
    focus_visible: bool,
    tab_consumed: bool,
    icons: HashMap<Icon, BezPath>,
    pub(crate) tip: Option<PendingTip>,
}

impl std::fmt::Debug for Ui {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ui")
            .field("size", &self.size)
            .field("frame", &self.frame)
            .field("focused", &self.focused)
            .finish_non_exhaustive()
    }
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

impl Ui {
    #[must_use]
    pub fn new() -> Self {
        Self::with_text(TextSystem::new())
    }

    /// Mit eigenem Textsystem (etwa mit geladenen Rueckfallschriften).
    #[must_use]
    pub fn with_text(text: TextSystem) -> Self {
        Self {
            draw: DrawList::new(),
            text,
            input: InputState::new(),
            theme: Theme::LIGHT,
            size: Size::ZERO,
            now: 0.0,
            dt: 0.0,
            frame: 0,
            output: FrameOutput::default(),
            next_wake: f64::INFINITY,
            enter_reserved: false,
            enter_reserved_next: false,
            id_stack: Vec::new(),
            seq: Vec::new(),
            anim: HashMap::new(),
            clip: Vec::new(),
            overlay_requested: false,
            overlay_blocks: false,
            in_overlay: false,
            capture: 0,
            focused: 0,
            focus_cur: Vec::new(),
            focus_prev: Vec::new(),
            focus_visible: false,
            tab_consumed: false,
            icons: HashMap::new(),
            tip: None,
        }
    }

    // --- Frame ---------------------------------------------------------------------

    /// Beginnt einen Frame der logischen Groesse `size` zur Zeit `now`
    /// (monoton, etwa seit Programmstart). Die Eingabe muss schon in
    /// [`Self::input`] stehen.
    pub fn begin_frame(&mut self, size: Size, now: Duration) {
        let now = now.as_secs_f64();
        self.dt = if self.frame == 0 {
            0.0
        } else {
            (now - self.now).max(0.0)
        };
        self.now = now;
        self.size = size;
        self.frame += 1;
        self.draw.clear();
        self.output = FrameOutput::default();
        self.next_wake = f64::INFINITY;
        self.enter_reserved = std::mem::take(&mut self.enter_reserved_next);
        self.id_stack.clear();
        self.id_stack.push(FNV_OFFSET);
        self.seq.clear();
        self.seq.push(0);
        self.clip.clear();
        self.clip.push(self.bounds());
        self.tip = None;
        // Die Sperre durch ein Overlay gilt ab dem Frame nach seinem Zeichnen.
        self.overlay_blocks = std::mem::take(&mut self.overlay_requested);
        self.in_overlay = false;
        std::mem::swap(&mut self.focus_cur, &mut self.focus_prev);
        self.focus_cur.clear();
        // Losgelassen oder Fenster verlassen: kein Widget zieht mehr.
        if self.input.focus_lost || !self.input.left_down {
            self.capture = 0;
        }
        if self.input.pressed {
            self.focus_visible = false;
        }
        self.cycle_focus_by_tab();
    }

    /// Tab und Umschalt+Tab gehen reihum durch die Fokusliste des Vorframes.
    fn cycle_focus_by_tab(&mut self) {
        let forward = self.input.key(Key::Tab, Mods::NONE);
        let back = self.input.key(Key::Tab, Mods::SHIFT);
        self.tab_consumed = forward || back;
        let n = self.focus_prev.len();
        if !self.tab_consumed || n == 0 {
            return;
        }
        let i = match self.focus_prev.iter().position(|f| *f == self.focused) {
            None if back => n - 1,
            None => 0,
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
        };
        self.focused = self.focus_prev[i];
        self.focus_visible = true;
        self.request_frame();
    }

    /// Schliesst den Frame: raeumt Uebergaenge nicht gezeichneter Widgets
    /// weg, schliesst offene Clips und liefert, was der Host tun soll.
    pub fn end_frame(&mut self) -> FrameOutput {
        let frame = self.frame;
        self.anim.retain(|_, a| a.frame == frame);
        if self.focused != 0 && !self.focus_cur.contains(&self.focused) {
            self.focused = 0;
        }
        if !self.input.left_down {
            self.capture = 0;
        }
        while self.clip.len() > 1 {
            self.pop_clip();
        }
        self.input.end_frame();
        let mut out = std::mem::take(&mut self.output);
        if self.next_wake.is_finite() {
            out.wake_in = Some(Duration::from_secs_f64(
                (self.next_wake - self.now).max(0.0),
            ));
        }
        out
    }

    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    #[must_use]
    pub fn bounds(&self) -> Rect {
        self.size.to_rect()
    }

    /// Sekunden seit dem Zeitnullpunkt des Hosts.
    #[must_use]
    pub fn now(&self) -> f64 {
        self.now
    }

    /// Sekunden seit dem letzten Frame.
    #[must_use]
    pub fn dt(&self) -> f64 {
        self.dt
    }

    pub fn set_cursor(&mut self, cursor: Cursor) {
        self.output.cursor = cursor;
    }

    /// Text in die Zwischenablage legen (Kopieren).
    pub fn copy(&mut self, text: String) {
        self.output.copied = Some(text);
    }

    /// Sofort einen weiteren Frame zeichnen (Zustand hat sich geaendert).
    pub fn request_frame(&mut self) {
        self.output.animating = true;
    }

    /// Spaetestens zur Zeit `at` (Skala von [`Self::now`]) wieder zeichnen.
    pub fn wake_at(&mut self, at: f64) {
        self.next_wake = self.next_wake.min(at);
    }

    // --- IDs -------------------------------------------------------------------------

    /// FNV-1a ueber einen Schluessel, aufgesetzt auf `seed`.
    #[must_use]
    pub fn hash(seed: Id, key: &str) -> Id {
        key.bytes()
            .fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(FNV_PRIME))
    }

    #[must_use]
    pub fn hash_int(seed: Id, key: u64) -> Id {
        (seed ^ key).wrapping_mul(FNV_PRIME)
    }

    #[must_use]
    pub fn current_id(&self) -> Id {
        self.id_stack.last().copied().unwrap_or(FNV_OFFSET)
    }

    /// Oeffnet einen Container (Screen, Liste, Zeile) mit Schluessel.
    pub fn push_id(&mut self, key: &str) {
        let id = Self::hash(self.current_id(), key);
        self.push_raw_id(id);
    }

    pub fn push_id_int(&mut self, key: u64) {
        let id = Self::hash_int(self.current_id(), key);
        self.push_raw_id(id);
    }

    fn push_raw_id(&mut self, id: Id) {
        self.id_stack.push(id);
        self.seq.push(0);
    }

    /// Schliesst die Klammer von `push_id`; ein ueberzaehliges `pop_id`
    /// wird ignoriert (kein Panic im Frame).
    pub fn pop_id(&mut self) {
        if self.id_stack.len() > 1 {
            self.id_stack.pop();
            self.seq.pop();
        }
    }

    /// ID fuer ein Widget mit Schluessel.
    #[must_use]
    pub fn id(&self, key: &str) -> Id {
        Self::hash(self.current_id(), key)
    }

    /// ID fuer ein Widget ohne Schluessel: Laufnummer im Container, stabil,
    /// solange der Container gleich bleibt.
    pub fn next_id(&mut self) -> Id {
        let n = self.seq.last_mut().map_or(0, |n| {
            *n += 1;
            *n - 1
        });
        Self::hash_int(self.current_id() ^ SEQ_SALT, n)
    }

    // --- Uebergaenge -------------------------------------------------------------------

    /// Fortschritt 0..=1 (mit Fluent-Easing) in Richtung `target`,
    /// `duration` fuer den ganzen Weg.
    pub fn transition(&mut self, id: Id, target: bool, duration: Duration) -> f32 {
        let step = f32_of(self.dt / duration.as_secs_f64().max(f64::EPSILON));
        let frame = self.frame;
        let a = self.anim.entry(id).or_default();
        a.value = if target {
            (a.value + step).min(1.0)
        } else {
            (a.value - step).max(0.0)
        };
        a.frame = frame;
        let moving = a.value > 0.0 && a.value < 1.0;
        let v = a.value;
        if moving {
            self.request_frame();
        }
        ease(v)
    }

    /// Hover-Uebergang (150 ms).
    pub fn hover(&mut self, id: Id, target: bool) -> f32 {
        self.transition(id, target, tok::DURATION_FAST)
    }

    /// Wie [`Self::transition`] fuer einen Teil des Widgets ("focus", "open").
    pub fn transition_part(&mut self, id: Id, part: &str, target: bool, duration: Duration) -> f32 {
        self.transition(Self::hash(id, part), target, duration)
    }

    /// War dieser Teil schon im Vorframe da? Falsch heisst: das Widget ist
    /// in diesem Frame erschienen, und der oeffnende Klick darf es nicht
    /// gleich wieder schliessen.
    #[must_use]
    pub fn seen(&self, id: Id, part: &str) -> bool {
        self.anim
            .get(&Self::hash(id, part))
            .is_some_and(|a| a.frame + 1 == self.frame)
    }

    /// Setzt einen Uebergang beim ersten Erscheinen auf den Zielwert (kein
    /// Einblenden, etwa ein schon angehakter Haken).
    pub fn settle(&mut self, id: Id, part: &str, target: bool) {
        let frame = self.frame;
        self.anim.entry(Self::hash(id, part)).or_insert(Anim {
            value: if target { 1.0 } else { 0.0 },
            frame,
        });
    }

    // --- Treffer -------------------------------------------------------------------------

    #[must_use]
    pub fn clip_rect(&self) -> Rect {
        self.clip.last().copied().unwrap_or(Rect::ZERO)
    }

    /// Steht der Zeiger ueber `r`: im aktuellen Clip, nicht unter einem
    /// Overlay des Vorframes und ohne dass ein anderes Widget zieht?
    #[must_use]
    pub fn hit(&self, r: Rect) -> bool {
        if !self.input.mouse_in_window
            || (self.overlay_blocks && !self.in_overlay)
            || self.capture != 0
        {
            return false;
        }
        let m = self.input.mouse;
        contains(r, m) && contains(self.clip_rect(), m)
    }

    /// Klick (Loslassen) ueber `r`.
    #[must_use]
    pub fn clicked(&self, r: Rect) -> bool {
        self.input.clicked && self.hit(r)
    }

    /// Faengt die Maus: bis zum Loslassen bekommt nur `id` Treffer (Ziehen).
    pub fn capture(&mut self, id: Id) {
        self.capture = id;
    }

    #[must_use]
    pub fn has_capture(&self, id: Id) -> bool {
        self.capture == id
    }

    /// Modale Flaeche: was vorher gezeichnet wurde, bekommt ab dem
    /// naechsten Frame keine Treffer mehr, was danach kommt, schon.
    pub fn begin_overlay(&mut self) {
        self.overlay_requested = true;
        self.in_overlay = true;
    }

    /// Clip auf `r` fuer Treffer und Zeichnen.
    pub fn push_clip(&mut self, r: Rect) {
        let n = self.clip_rect().intersect(r);
        let n = if n.width() < 0.0 || n.height() < 0.0 {
            Rect::ZERO
        } else {
            n
        };
        self.clip.push(n);
        self.draw.push_clip(&r);
    }

    pub fn pop_clip(&mut self) {
        if self.clip.len() > 1 {
            self.clip.pop();
            self.draw.pop_layer();
        }
    }

    // --- Fokus ----------------------------------------------------------------------------

    #[must_use]
    pub fn focused(&self) -> Id {
        self.focused
    }

    /// Fokusring nur nach Tastaturnavigation (Fluent: `:focus-visible`).
    #[must_use]
    pub fn focus_visible(&self) -> bool {
        self.focus_visible
    }

    /// Meldet ein fokussierbares Widget an; Druck darauf fokussiert es.
    /// Liefert, ob es den Fokus hat.
    pub fn focusable(&mut self, id: Id, r: Rect, disabled: bool) -> bool {
        if disabled {
            if self.focused == id {
                self.focused = 0;
            }
            return false;
        }
        self.focus_cur.push(id);
        if self.input.pressed && self.hit(r) {
            self.focused = id;
            self.focus_visible = false;
        }
        self.focused == id
    }

    pub fn set_focus(&mut self, id: Id, visible: bool) {
        self.focused = id;
        self.focus_visible = visible;
        self.request_frame();
    }

    pub fn clear_focus(&mut self) {
        self.focused = 0;
    }

    /// Enter oder Leertaste auf dem fokussierten Widget (wie ein Klick).
    #[must_use]
    pub fn activated(&self, id: Id) -> bool {
        self.focused == id
            && !self.tab_consumed
            && (self.input.pressed_key(Key::Enter) || self.input.pressed_key(Key::Space))
    }

    /// Ein fokussiertes Widget (mehrzeiliges Feld) beansprucht Enter ab dem
    /// naechsten Frame; Dialoge bestaetigen dann nicht mehr damit.
    pub fn reserve_enter(&mut self) {
        self.enter_reserved_next = true;
    }

    /// Enter, sofern es niemand beansprucht.
    #[must_use]
    pub fn enter_pressed(&self) -> bool {
        !self.enter_reserved && self.input.pressed_key(Key::Enter)
    }

    /// Fluent-Fokusring: 2 px `stroke_accessible`, 2 px ausserhalb.
    pub fn focus_ring(&mut self, r: Rect, radius: f64) {
        let rr = r.inflate(tok::FOCUS_OFFSET, tok::FOCUS_OFFSET);
        let col = self.theme.neutral_fg1;
        let radius = if radius <= 0.0 {
            0.0
        } else {
            radius + tok::FOCUS_OFFSET
        };
        self.stroke(rr, col, radius, tok::STROKE_THICK);
    }

    // --- Grundformen -------------------------------------------------------------------------

    pub fn fill(&mut self, r: Rect, col: Color, radius: f64) {
        self.fill_alpha(r, col, radius, 1.0);
    }

    pub fn fill_alpha(&mut self, r: Rect, col: Color, radius: f64, opacity: f32) {
        if col.components[3] <= 0.0 || opacity <= 0.0 || r.width() <= 0.0 || r.height() <= 0.0 {
            return;
        }
        let col = fade(col, opacity);
        if radius <= 0.0 {
            self.draw.fill(&r, col);
        } else {
            self.draw.fill(&rounded(r, radius), col);
        }
    }

    /// Rahmen innen an der Kante: der halbe Strich Einzug macht 1-px-Linien
    /// scharf statt zweier halbtransparenter Zeilen.
    pub fn stroke(&mut self, r: Rect, col: Color, radius: f64, width: f64) {
        self.stroke_alpha(r, col, radius, width, 1.0);
    }

    pub fn stroke_alpha(&mut self, r: Rect, col: Color, radius: f64, width: f64, opacity: f32) {
        if col.components[3] <= 0.0 || opacity <= 0.0 {
            return;
        }
        let col = fade(col, opacity);
        let rr = r.inset(-width / 2.0);
        let style = Stroke::new(width);
        if radius <= 0.0 {
            self.draw.stroke(&rr, &style, col);
        } else {
            self.draw
                .stroke(&rounded(rr, (radius - width / 2.0).max(0.0)), &style, col);
        }
    }

    pub fn line(&mut self, p0: Point, p1: Point, col: Color, width: f64) {
        self.draw.stroke(
            &Line::new(p0, p1),
            &Stroke::new(width).with_caps(Cap::Butt),
            col,
        );
    }

    pub fn circle(&mut self, center: Point, radius: f64, col: Color) {
        self.draw.fill(&Circle::new(center, radius), col);
    }

    pub fn circle_stroke(&mut self, center: Point, radius: f64, col: Color, width: f64) {
        self.draw
            .stroke(&Circle::new(center, radius), &Stroke::new(width), col);
    }

    /// Fluent `shadow-4`: `0 0 2px` plus `0 2px 4px`, fuer schwebende Flaechen.
    pub fn shadow(&mut self, r: Rect, radius: f64) {
        let t = self.theme;
        self.draw
            .blurred_rect(r, radius, SHADOW_AMBIENT_BLUR, t.shadow_ambient);
        self.draw.blurred_rect(
            r + Vec2::new(0.0, SHADOW_KEY_OFFSET),
            radius,
            SHADOW_KEY_BLUR,
            t.shadow_key,
        );
    }

    /// Schwebende Flaeche: Schatten, Grund, feiner Rand.
    pub fn panel(&mut self, r: Rect, radius: f64, opacity: f32) {
        if opacity >= 1.0 {
            self.shadow(r, radius);
        }
        let t = self.theme;
        self.fill_alpha(r, t.neutral_bg1, radius, opacity);
        self.stroke_alpha(r, t.stroke2, radius, tok::STROKE_THIN, opacity);
    }

    // --- Text ---------------------------------------------------------------------------------

    /// Textbreite in Pixeln (geformt und gecacht).
    pub fn text_width(&mut self, s: &str, st: Style) -> f64 {
        f64::from(self.text.width(st.font, st.size, s))
    }

    /// Text an der Grundlinie `y`.
    pub fn text(&mut self, x: f64, y: f64, s: &str, st: Style, col: Color, align: Align) {
        if s.is_empty() || col.components[3] <= 0.0 {
            return;
        }
        let run = self.text.shape(st.font, s);
        let w = f64::from(run.width(st.size));
        let x = match align {
            Align::Left => x,
            Align::Center => x - w / 2.0,
            Align::Right => x - w,
        };
        self.draw.draw_text(&run, Point::new(x, y), st.size, col);
    }

    /// Text senkrecht an der Zeilenhoehe des Stils in `r` zentriert.
    pub fn text_in(&mut self, r: Rect, x: f64, s: &str, st: Style, col: Color, align: Align) {
        let y = self.baseline(r, st);
        self.text(x, y, s, st, col, align);
    }

    /// Grundlinie fuer eine in `r` zentrierte Zeile des Stils.
    #[must_use]
    pub fn baseline(&self, r: Rect, st: Style) -> f64 {
        let m = self.text.metrics(st.font, st.size);
        let (a, d) = (f64::from(m.ascent), f64::from(m.descent));
        r.center().y + (a - d) / 2.0
    }

    /// Text auf die Breite von `r` minus `pad_x` je Seite gekuerzt;
    /// liefert, was gezeichnet wurde.
    pub fn text_clipped(&mut self, r: Rect, pad_x: f64, s: &str, st: Style, col: Color) -> String {
        let shown = self.ellipsize(s, st, r.width() - 2.0 * pad_x).into_owned();
        self.text_in(r, r.x0 + pad_x, &shown, st, col, Align::Left);
        shown
    }

    pub fn ellipsize<'a>(&mut self, s: &'a str, st: Style, max_w: f64) -> Cow<'a, str> {
        self.text
            .ellipsize(st.font, st.size, s, f32_of(max_w), false)
    }

    /// Umbruch an Leerzeichen; liefert die Zeilen als Teilstuecke von `s`.
    pub fn wrap<'a>(&mut self, s: &'a str, st: Style, max_w: f64) -> Vec<&'a str> {
        self.text
            .wrap(st.font, st.size, s, f32_of(max_w))
            .into_iter()
            .map(|r| &s[r])
            .collect()
    }

    // --- Pfade und Symbole ----------------------------------------------------------------------

    pub fn stroke_path(&mut self, path: &BezPath, width: f64, col: Color) {
        let style = Stroke::new(width)
            .with_caps(Cap::Round)
            .with_join(Join::Round);
        self.draw.stroke(path, &style, col);
    }

    pub fn fill_path(&mut self, path: &BezPath, col: Color) {
        self.draw.fill(path, col);
    }

    /// Symbol mit Kantenlaenge `size`, obere linke Ecke bei `at`.
    pub fn icon(&mut self, icon: Icon, at: Point, size: f64, col: Color) {
        let path = self
            .icons
            .entry(icon)
            .or_insert_with(|| icon.path())
            .clone();
        self.draw
            .push_transform(Affine::translate(at.to_vec2()) * Affine::scale(size / icons::GRID));
        self.stroke_path(&path, icons::STROKE_WIDTH, col);
        self.draw.pop_transform();
    }

    /// Symbol mittig in `r`.
    pub fn icon_in(&mut self, icon: Icon, r: Rect, size: f64, col: Color) {
        let c = r.center();
        self.icon(
            icon,
            Point::new(c.x - size / 2.0, c.y - size / 2.0),
            size,
            col,
        );
    }
}

/// --ease-easy: cubic-bezier(.33,0,.67,1), Newton auf x, dann y.
#[must_use]
pub fn ease(t: f32) -> f32 {
    const X1: f32 = 0.33;
    const X2: f32 = 0.67;
    const NEWTON_STEPS: usize = 5;
    const FLAT: f32 = 1e-6;
    fn bezier(a: f32, c: f32, u: f32) -> f32 {
        let v = 1.0 - u;
        3.0 * v * v * u * a + 3.0 * v * u * u * c + u * u * u
    }
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let mut u = t;
    for _ in 0..NEWTON_STEPS {
        let x = bezier(X1, X2, u) - t;
        let d = 3.0 * (1.0 - u) * (1.0 - u) * X1
            + 6.0 * (1.0 - u) * u * (X2 - X1)
            + 3.0 * u * u * (1.0 - X2);
        if d.abs() < FLAT {
            break;
        }
        u = (u - x / d).clamp(0.0, 1.0);
    }
    bezier(0.0, 1.0, u)
}

/// Rechteck-Treffer wie `SKRect.Contains`: links und oben inklusive,
/// rechts und unten exklusive, damit Nachbarn sich nie teilen.
#[must_use]
pub fn contains(r: Rect, p: Point) -> bool {
    p.x >= r.x0 && p.x < r.x1 && p.y >= r.y0 && p.y < r.y1
}

fn rounded(r: Rect, radius: f64) -> RoundedRect {
    let max = (r.width().min(r.height()) / 2.0).max(0.0);
    RoundedRect::from_rect(r, radius.min(max))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Ein Frame mit fester Groesse; `t` in Millisekunden.
    pub(crate) fn frame(ui: &mut Ui, t_ms: u64) {
        ui.begin_frame(Size::new(800.0, 600.0), Duration::from_millis(t_ms));
    }

    #[test]
    fn ids_are_stable_and_scoped() {
        let mut ui = Ui::new();
        frame(&mut ui, 0);
        let a = ui.id("knopf");
        ui.push_id("liste");
        let b = ui.id("knopf");
        let n0 = ui.next_id();
        let n1 = ui.next_id();
        ui.pop_id();
        ui.pop_id();
        assert_ne!(a, b);
        assert_ne!(n0, n1);
        assert_eq!(ui.id("knopf"), a);
        ui.push_id_int(7);
        assert_ne!(ui.current_id(), Ui::hash(FNV_OFFSET, ""));
        let _ = ui.end_frame();
    }

    #[test]
    fn transitions_ease_over_time_and_are_cleaned_up() {
        let mut ui = Ui::new();
        frame(&mut ui, 0);
        assert!(ui.hover(1, true).abs() < f32::EPSILON);
        let _ = ui.end_frame();
        frame(&mut ui, 75);
        let half = ui.hover(1, true);
        assert!(half > 0.3 && half < 0.7, "{half}");
        assert!(ui.end_frame().animating);
        frame(&mut ui, 500);
        assert!((ui.hover(1, true) - 1.0).abs() < f32::EPSILON);
        assert!(!ui.end_frame().animating);
        // Nicht gezeichnet: der Uebergang ist weg und beginnt neu.
        frame(&mut ui, 600);
        let _ = ui.end_frame();
        frame(&mut ui, 700);
        assert!(!ui.seen(1, ""));
        let _ = ui.end_frame();
        assert!(ease(0.5) > 0.4 && ease(0.5) < 0.6);
        assert!(ease(-1.0).abs() < f32::EPSILON && (ease(2.0) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn hit_testing_respects_clip_overlay_and_capture() {
        let mut ui = Ui::new();
        ui.input.move_mouse(Point::new(15.0, 15.0));
        frame(&mut ui, 0);
        let r = Rect::new(10.0, 10.0, 20.0, 20.0);
        assert!(ui.hit(r));
        assert!(
            !ui.hit(Rect::new(0.0, 0.0, 15.0, 15.0)),
            "rechts/unten exklusiv"
        );
        ui.push_clip(Rect::new(0.0, 0.0, 12.0, 12.0));
        assert!(!ui.hit(r));
        ui.pop_clip();
        ui.capture(5);
        assert!(!ui.hit(r) && ui.has_capture(5));
        ui.begin_overlay();
        let _ = ui.end_frame();
        // Im naechsten Frame sperrt das Overlay alles davor.
        frame(&mut ui, 16);
        assert!(!ui.hit(r));
        ui.begin_overlay();
        assert!(ui.hit(r), "im Overlay trifft es");
        let _ = ui.end_frame();
        frame(&mut ui, 32);
        let _ = ui.end_frame();
        frame(&mut ui, 48);
        assert!(ui.hit(r), "Overlay weg");
        ui.input.mouse_in_window = false;
        assert!(!ui.hit(r));
    }

    #[test]
    fn focus_follows_press_and_tab() {
        let mut ui = Ui::new();
        let (a, b) = (
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rect::new(20.0, 0.0, 30.0, 10.0),
        );
        ui.input.move_mouse(Point::new(5.0, 5.0));
        ui.input.press_left();
        frame(&mut ui, 0);
        assert!(ui.focusable(1, a, false));
        assert!(!ui.focusable(2, b, false));
        assert!(!ui.focusable(3, b, true));
        let _ = ui.end_frame();
        assert!(!ui.focus_visible());
        ui.input.push_key(Key::Tab, Mods::NONE);
        frame(&mut ui, 16);
        assert_eq!(ui.focused(), 2);
        assert!(ui.focus_visible());
        ui.focusable(1, a, false);
        ui.focusable(2, b, false);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Tab, Mods::SHIFT);
        frame(&mut ui, 32);
        assert_eq!(ui.focused(), 1);
        ui.focusable(1, a, false);
        let _ = ui.end_frame();
        ui.input.push_key(Key::Enter, Mods::NONE);
        frame(&mut ui, 48);
        ui.focusable(1, a, false);
        assert!(ui.activated(1));
        assert!(ui.enter_pressed());
        ui.reserve_enter();
        let _ = ui.end_frame();
        ui.input.push_key(Key::Enter, Mods::NONE);
        frame(&mut ui, 64);
        assert!(!ui.enter_pressed(), "reserviert");
        // Nicht mehr angemeldet: Fokus faellt weg.
        let _ = ui.end_frame();
        assert_eq!(ui.focused(), 0);
        ui.set_focus(9, true);
        ui.clear_focus();
        assert_eq!(ui.focused(), 0);
    }

    #[test]
    fn output_carries_cursor_copy_and_wake() {
        let mut ui = Ui::new();
        frame(&mut ui, 1000);
        ui.set_cursor(Cursor::Hand);
        ui.copy("Grüße".into());
        ui.wake_at(1.5);
        let out = ui.end_frame();
        assert_eq!(out.cursor, Cursor::Hand);
        assert_eq!(out.copied.as_deref(), Some("Grüße"));
        assert_eq!(out.wake_in, Some(Duration::from_millis(500)));
        assert!(format!("{ui:?}").contains("Ui"));
        assert_eq!(ui.size(), Size::new(800.0, 600.0));
    }

    #[test]
    fn primitives_skip_invisible_work() {
        let mut ui = Ui::new();
        frame(&mut ui, 0);
        ui.fill(Rect::new(0.0, 0.0, 0.0, 5.0), Color::BLACK, 0.0);
        ui.fill(Rect::new(0.0, 0.0, 5.0, 5.0), crate::gfx::TRANSPARENT, 0.0);
        ui.stroke_alpha(Rect::new(0.0, 0.0, 5.0, 5.0), Color::BLACK, 2.0, 1.0, 0.0);
        ui.text(0.0, 0.0, "", tok::BODY1, Color::BLACK, Align::Left);
        assert!(ui.draw.is_empty());
        ui.fill(Rect::new(0.0, 0.0, 5.0, 5.0), Color::BLACK, 2.0);
        ui.stroke(Rect::new(0.0, 0.0, 5.0, 5.0), Color::BLACK, 0.0, 1.0);
        ui.line(Point::ZERO, Point::new(3.0, 3.0), Color::BLACK, 1.0);
        ui.circle_stroke(Point::ZERO, 3.0, Color::BLACK, 1.0);
        ui.panel(Rect::new(0.0, 0.0, 50.0, 50.0), 4.0, 1.0);
        ui.icon_in(
            Icon::Mic,
            Rect::new(0.0, 0.0, 20.0, 20.0),
            16.0,
            Color::BLACK,
        );
        for align in [Align::Left, Align::Center, Align::Right] {
            ui.text(10.0, 10.0, "Ä", tok::BODY1, Color::BLACK, align);
        }
        let shown = ui.text_clipped(
            Rect::new(0.0, 0.0, 40.0, 20.0),
            4.0,
            "Eiskronenzitadelle",
            tok::BODY1,
            Color::BLACK,
        );
        assert!(shown.ends_with('…'));
        assert_eq!(ui.wrap("a b c", tok::BODY1, 5.0).len(), 3);
        assert!(!ui.draw.is_empty());
        let _ = ui.end_frame();
        assert_eq!(ui.draw.open_layers(), 0);
    }
}
