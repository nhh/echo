//! Die Formen einer Tafel (echo-183), nach dem Vorbild von tldraw: Stift und
//! Marker (Freihand), Rechteck, Ellipse, Raute, Pfeil, Text und Notiz.
//!
//! Jede Form ist ein eigener Datensatz; der Server speichert ihr JSON in den
//! Archiven und liest es nie. Das JSON folgt darum dem Format des
//! C#-Vorgaengers: Felder in dessen Reihenfolge und camelCase, Aufzaehlungen
//! als Text, fehlende Felder mit ihrem Standard, `null` wird nicht
//! geschrieben. Nur Umlaute stehen hier als UTF-8 statt als `\u`-Folge;
//! beide Seiten lesen beides.

use std::fmt::Write as _;

use serde_json::{Map, Value};

/// So lang darf eine Form als JSON sein; ein langer Strich hat einige
/// tausend Punkte, mehr braucht kein Mensch am Stueck.
pub const MAX_SHAPE_JSON: usize = 64 * 1024;

/// Eine Aufzaehlung, deren Werte im JSON als ihr Name stehen; aeltere
/// Clients schrieben auch die Nummer.
trait JsonEnum: Sized + Copy + 'static {
    const ALL: &'static [Self];
    fn name(self) -> &'static str;

    fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::String(text) => Self::ALL
                .iter()
                .copied()
                .find(|v| v.name().eq_ignore_ascii_case(text)),
            Value::Number(number) => {
                let index = usize::try_from(number.as_u64()?).ok()?;
                Self::ALL.get(index).copied()
            }
            _ => None,
        }
    }
}

macro_rules! json_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl JsonEnum for $name {
            const ALL: &'static [Self] = &[$(Self::$variant),+];

            fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant)),+
                }
            }
        }
    };
}

json_enum!(
    /// Was fuer eine Form.
    ShapeKind {
        Draw,
        Highlight,
        Rectangle,
        Ellipse,
        Diamond,
        Arrow,
        Text,
        Note,
    }
);

json_enum!(
    /// Die Farben der Tafel; wie in tldraw benannt, das Aussehen waehlt die
    /// Oberflaeche je Theme (Schwarz wird im Dunkeln hell).
    BoardColor {
        Black,
        Grey,
        Violet,
        Blue,
        LightBlue,
        Green,
        Yellow,
        Orange,
        Red,
        LightRed,
    }
);

json_enum!(
    /// Strichstaerke und Schriftgroesse.
    BoardSize { S, M, L, XL }
);

json_enum!(BoardFill { None, Semi, Solid });

json_enum!(BoardDash {
    Solid,
    Dashed,
    Dotted
});

/// Ein Pfeilende: frei bei (`x`, `y`), oder an der Form `bound` angedockt,
/// an der Stelle `anchor_x`/`anchor_y` ihres Rahmens (0 bis 1). Angedockt
/// folgt es der Form; `x` und `y` sind dann nur der Ort, falls die Form
/// verschwindet.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrowEnd {
    pub x: f32,
    pub y: f32,
    pub bound: Option<String>,
    pub anchor_x: f32,
    pub anchor_y: f32,
}

/// Wo ein angedocktes Ende ohne Angabe sitzt: in der Mitte.
const CENTER_ANCHOR: f32 = 0.5;

impl ArrowEnd {
    /// Ein freies Ende.
    #[must_use]
    pub fn free(x: f32, y: f32) -> Self {
        Self {
            x,
            y,
            bound: None,
            anchor_x: CENTER_ANCHOR,
            anchor_y: CENTER_ANCHOR,
        }
    }

    /// An `shape` angedockt, in der Mitte ihres Rahmens.
    #[must_use]
    pub fn bound_to(x: f32, y: f32, shape: &str) -> Self {
        Self {
            bound: Some(shape.to_owned()),
            ..Self::free(x, y)
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let end = Self {
            x: float(object, "x", 0.0)?,
            y: float(object, "y", 0.0)?,
            bound: match object.get("bound") {
                None | Some(Value::Null) => None,
                Some(Value::String(id)) => Some(id.clone()),
                Some(_) => return None,
            },
            anchor_x: float(object, "anchorX", CENTER_ANCHOR)?,
            anchor_y: float(object, "anchorY", CENTER_ANCHOR)?,
        };
        Some(end)
    }

    fn write_json(&self, out: &mut String) {
        out.push('{');
        write_f32(out, "x", self.x);
        out.push(',');
        write_f32(out, "y", self.y);
        if let Some(bound) = &self.bound {
            out.push(',');
            write_string(out, "bound", bound);
        }
        out.push(',');
        write_f32(out, "anchorX", self.anchor_x);
        out.push(',');
        write_f32(out, "anchorY", self.anchor_y);
        out.push('}');
    }
}

/// Eine Form auf der Tafel; wer zuletzt aendert, gewinnt. `index` ist die
/// Stapelfolge, hoeher liegt oben.
///
/// Rahmen `x`, `y`, `w`, `h` fuer Rechteck, Ellipse, Raute, Text und Notiz;
/// Stift und Marker haben ihre `points` (x, y im Wechsel) relativ zu `x`,
/// `y`; Pfeile ihre beiden Enden.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardShape {
    pub id: String,
    pub kind: ShapeKind,
    pub index: f64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub points: Vec<f32>,
    pub text: String,
    pub color: BoardColor,
    pub size: BoardSize,
    pub fill: BoardFill,
    pub dash: BoardDash,
    pub start: Option<ArrowEnd>,
    pub end: Option<ArrowEnd>,
}

impl BoardShape {
    /// Eine Form mit den Standardwerten des Formats.
    #[must_use]
    pub fn new(id: &str, kind: ShapeKind) -> Self {
        Self {
            id: id.to_owned(),
            kind,
            index: 0.0,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            points: Vec::new(),
            text: String::new(),
            color: BoardColor::Black,
            size: BoardSize::M,
            fill: BoardFill::None,
            dash: BoardDash::Solid,
            start: None,
            end: None,
        }
    }

    /// Eine neue, zufaellige Kennung: 32 Hexziffern wie eine GUID ohne
    /// Striche.
    #[must_use]
    pub fn new_id() -> String {
        let mut bytes = [0u8; 16];
        // Ohne Zufall des Systems taugt auch die Zeit: die Kennung muss nur
        // auf dieser Tafel eindeutig sein.
        if getrandom::getrandom(&mut bytes).is_err() {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            bytes = nanos.to_le_bytes();
        }
        bytes.iter().fold(String::with_capacity(32), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
    }

    /// Das JSON, wie es ueber das Netz und in die Archive geht.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(128 + self.points.len() * 8);
        out.push('{');
        write_string(&mut out, "id", &self.id);
        out.push(',');
        write_string(&mut out, "kind", self.kind.name());
        out.push(',');
        out.push_str("\"index\":");
        push_f64(&mut out, self.index);
        for (key, value) in [("x", self.x), ("y", self.y), ("w", self.w), ("h", self.h)] {
            out.push(',');
            write_f32(&mut out, key, value);
        }
        out.push_str(",\"points\":[");
        for (i, point) in self.points.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_f32(&mut out, *point);
        }
        out.push_str("],");
        write_string(&mut out, "text", &self.text);
        for (key, name) in [
            ("color", self.color.name()),
            ("size", self.size.name()),
            ("fill", self.fill.name()),
            ("dash", self.dash.name()),
        ] {
            out.push(',');
            write_string(&mut out, key, name);
        }
        for (key, end) in [("start", &self.start), ("end", &self.end)] {
            if let Some(end) = end {
                let _ = write!(out, ",\"{key}\":");
                end.write_json(&mut out);
            }
        }
        out.push('}');
        out
    }

    /// Liest eine Form; `None`, wenn das JSON kaputt ist oder nicht passt.
    /// Kommt von anderen, darum wird nichts geglaubt, was nicht stimmt: eine
    /// kaputte Form legte sonst jeden lahm, der die Tafel oeffnet.
    #[must_use]
    pub fn from_json(json: &str, expected_id: &str) -> Option<Self> {
        if json.len() > MAX_SHAPE_JSON {
            return None;
        }
        let value: Value = serde_json::from_str(json).ok()?;
        let object = value.as_object()?;
        if object.get("id")?.as_str()? != expected_id {
            return None;
        }
        let shape = Self {
            id: expected_id.to_owned(),
            kind: ShapeKind::from_json(object.get("kind")?)?,
            index: number(object, "index", 0.0)?,
            x: float(object, "x", 0.0)?,
            y: float(object, "y", 0.0)?,
            w: float(object, "w", 0.0)?,
            h: float(object, "h", 0.0)?,
            points: points(object)?,
            text: match object.get("text") {
                None => String::new(),
                Some(text) => text.as_str()?.to_owned(),
            },
            color: optional_enum(object, "color", BoardColor::Black)?,
            size: optional_enum(object, "size", BoardSize::M)?,
            fill: optional_enum(object, "fill", BoardFill::None)?,
            dash: optional_enum(object, "dash", BoardDash::Solid)?,
            start: arrow_end(object, "start")?,
            end: arrow_end(object, "end")?,
        };
        Some(shape)
    }
}

/// Eine Zahl; fehlt sie, der Standard. NaN, Unendlich und alles, was keine
/// Zahl ist, machen die Form ungueltig.
fn number(object: &Map<String, Value>, key: &str, default: f64) -> Option<f64> {
    match object.get(key) {
        None => Some(default),
        Some(value) => value.as_f64().filter(|v| v.is_finite()),
    }
}

#[allow(clippy::cast_possible_truncation)]
fn float(object: &Map<String, Value>, key: &str, default: f32) -> Option<f32> {
    // Zu gross fuer f32 wird unendlich und faellt durch.
    number(object, key, f64::from(default))
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
}

/// Paare von endlichen Zahlen; fehlt das Feld, keine Punkte.
fn points(object: &Map<String, Value>) -> Option<Vec<f32>> {
    let Some(value) = object.get("points") else {
        return Some(Vec::new());
    };
    let list = value.as_array()?;
    if list.len() % 2 != 0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    list.iter()
        .map(|v| v.as_f64().map(|v| v as f32).filter(|v| v.is_finite()))
        .collect()
}

fn optional_enum<T: JsonEnum>(object: &Map<String, Value>, key: &str, default: T) -> Option<T> {
    object.get(key).map_or(Some(default), T::from_json)
}

/// `Some(None)` fuer kein Ende, `None` fuer ein kaputtes.
// Das aeussere `Option` ist "gueltig", wie bei allen Feldern hier, damit
// `from_json` mit `?` liest; ein eigener Typ dafuer waere nur Zeremonie.
#[allow(clippy::option_option)]
fn arrow_end(object: &Map<String, Value>, key: &str) -> Option<Option<ArrowEnd>> {
    match object.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(value) => ArrowEnd::from_json(value).map(Some),
    }
}

fn write_string(out: &mut String, key: &str, value: &str) {
    let _ = write!(out, "\"{key}\":");
    // Ein String laesst sich immer als JSON schreiben.
    out.push_str(&serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned()));
}

fn write_f32(out: &mut String, key: &str, value: f32) {
    let _ = write!(out, "\"{key}\":");
    push_f32(out, value);
}

/// So kurz, wie es die Zahl genau wiedergibt: `0`, `1.5`, `0.1`. Ueber
/// `Value` stuende fuer ein f32 `0.10000000149011612` da.
fn push_f32(out: &mut String, value: f32) {
    if value.is_finite() {
        let _ = write!(out, "{value}");
    } else {
        out.push('0');
    }
}

fn push_f64(out: &mut String, value: f64) {
    if value.is_finite() {
        let _ = write!(out, "{value}");
    } else {
        out.push('0');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrow() -> BoardShape {
        BoardShape {
            color: BoardColor::Blue,
            size: BoardSize::XL,
            dash: BoardDash::Dashed,
            start: Some(ArrowEnd {
                anchor_x: 0.25,
                anchor_y: 0.75,
                ..ArrowEnd::bound_to(1.0, 2.0, "r1")
            }),
            end: Some(ArrowEnd::free(30.0, 40.0)),
            ..BoardShape::new("a1", ShapeKind::Arrow)
        }
    }

    #[test]
    fn a_shape_survives_json() {
        let shape = arrow();
        let json = shape.to_json();
        assert_eq!(BoardShape::from_json(&json, "a1"), Some(shape));
        assert!(json.contains("\"kind\":\"Arrow\""));
        assert_eq!(BoardShape::from_json(&json, "anders"), None);

        let stroke = BoardShape {
            points: vec![0.0, 0.1, 2.5, -3.0],
            text: "Grüße \"zitiert\"".into(),
            index: 1.000_000_1,
            ..BoardShape::new("s", ShapeKind::Highlight)
        };
        assert_eq!(BoardShape::from_json(&stroke.to_json(), "s"), Some(stroke));
    }

    #[test]
    fn the_json_looks_like_the_one_of_the_csharp_client() {
        insta::assert_snapshot!(arrow().to_json());
    }

    #[test]
    fn json_of_the_csharp_client_is_read() {
        // So schrieb der C#-Client eine Notiz (System.Text.Json).
        let json = r#"{"id":"n","kind":"Note","index":3,"x":10.5,"y":-2,"w":200,"h":100,"points":[],"text":"Hallo","color":"LightRed","size":"L","fill":"Solid","dash":"Dotted"}"#;
        let note = BoardShape::from_json(json, "n").unwrap();
        assert_eq!(note.kind, ShapeKind::Note);
        assert_eq!(note.color, BoardColor::LightRed);
        assert_eq!(note.size, BoardSize::L);
        assert!((note.index - 3.0).abs() < f64::EPSILON);
        assert_eq!(note.to_json(), json);
        // Nur das Noetigste: der Rest hat seinen Standard.
        let bare =
            BoardShape::from_json(r#"{"id":"b","kind":"rectangle","extra":1}"#, "b").unwrap();
        assert_eq!(bare.size, BoardSize::M);
        assert_eq!(
            BoardShape::from_json(r#"{"id":"c","kind":2,"color":4}"#, "c").map(|s| s.color),
            Some(BoardColor::LightBlue)
        );
    }

    #[test]
    fn foreign_junk_is_refused() {
        for json in [
            "{kaputt",
            "[]",
            r#"{"id":"d","kind":"Draw","points":[1,2,3]}"#,
            r#"{"id":"d","kind":"Draw","points":null}"#,
            r#"{"id":"d","kind":"Draw","points":[1,"2"]}"#,
            r#"{"id":"d","kind":"Text","text":null}"#,
            r#"{"id":"d","kind":99}"#,
            r#"{"id":"d"}"#,
            r#"{"id":"d","kind":"Rectangle","color":42}"#,
            r#"{"id":"d","kind":"Rectangle","x":1e300}"#,
            r#"{"id":"d","kind":"Arrow","start":{"x":"NaN","y":0}}"#,
            r#"{"id":"d","kind":"Arrow","start":{"x":0,"bound":5}}"#,
            r#"{"id":"d","kind":"Arrow","end":7}"#,
            r#"{"id":null,"kind":"Note"}"#,
        ] {
            assert_eq!(BoardShape::from_json(json, "d"), None, "{json}");
        }
        let long = format!(
            r#"{{"id":"d","kind":"Text","text":"{}"}}"#,
            "x".repeat(MAX_SHAPE_JSON)
        );
        assert_eq!(BoardShape::from_json(&long, "d"), None);
    }

    #[test]
    fn new_ids_are_hex_and_differ() {
        let (a, b) = (BoardShape::new_id(), BoardShape::new_id());
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn numbers_are_written_short() {
        let mut out = String::new();
        push_f32(&mut out, 0.1);
        out.push(' ');
        push_f32(&mut out, f32::NAN);
        out.push(' ');
        push_f64(&mut out, f64::INFINITY);
        out.push(' ');
        push_f64(&mut out, 0.1);
        assert_eq!(out, "0.1 0 0 0.1");
    }
}
