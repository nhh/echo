/// Ein Lautsprecher einer Kanalanordnung von AC-3 oder DTS. `Surround` ist
/// der einzelne hintere Kanal der Modi 2/1 und 3/1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Speaker {
    Left,
    Right,
    Centre,
    LowFrequency,
    Surround,
    SurroundLeft,
    SurroundRight,
}
