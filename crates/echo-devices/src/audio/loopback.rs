//! Wessen Ton Process Loopback aufnimmt (echo-218, echo-221).
//!
//! Eine schlichte Loopback-Aufnahme des Lautsprechers naehme auch die
//! Stimmen im Kanal auf, die echo abspielt. Darum entweder der ganze
//! Systemton ohne echo selbst, oder genau ein Programm mit seinen
//! Kindprozessen (Browser spielen Ton oft in einem Unterprozess ab).

/// Was aufgenommen wird.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackTarget {
    /// Alles, was Windows ausgibt, ausser echo und seinen Kindern.
    SystemWithoutEcho,
    /// Ein Programm (Prozess-ID) und seine Kinder.
    Program(u32),
}

/// Prozess-ID und Modus fuer die Aktivierung: `true` heisst
/// INCLUDE_TARGET_PROCESS_TREE, `false` EXCLUDE_TARGET_PROCESS_TREE.
#[must_use]
pub fn loopback_params(target: LoopbackTarget, own_process: u32) -> (u32, bool) {
    match target {
        LoopbackTarget::SystemWithoutEcho => (own_process, false),
        LoopbackTarget::Program(process) => (process, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_excludes_echo_and_a_program_includes_its_children() {
        assert_eq!(
            loopback_params(LoopbackTarget::SystemWithoutEcho, 42),
            (42, false)
        );
        assert_eq!(loopback_params(LoopbackTarget::Program(7), 42), (7, true));
    }
}
