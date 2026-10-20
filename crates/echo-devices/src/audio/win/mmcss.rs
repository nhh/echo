//! Echtzeitprioritaet fuer Audio-Threads ueber MMCSS: Windows plant den
//! Thread dann vor gewoehnlicher Arbeit ein, und ein voller Prozessor
//! knackt nicht im Ton.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};
use windows::core::w;

/// Der Thread laeuft in der MMCSS-Aufgabe "Pro Audio", solange der Wert
/// lebt. Gehoert dem Thread, der ihn anlegt.
pub(super) struct Mmcss(HANDLE);

impl Mmcss {
    /// `None`, wenn der Dienst fehlt (Server Core, Sandbox); dann laeuft der
    /// Thread mit normaler Prioritaet weiter, was nur bei Last knackt.
    #[allow(unsafe_code)]
    pub(super) fn join() -> Option<Self> {
        let mut task_index = 0u32;
        // SAFETY: `w!` liefert einen statischen, nullterminierten String;
        // `task_index` lebt ueber den Aufruf hinaus.
        let handle = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &raw mut task_index) };
        handle.ok().map(Self)
    }
}

impl Drop for Mmcss {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: Der Handle kommt aus `AvSetMmThreadCharacteristicsW` auf
        // diesem Thread und wird genau einmal zurueckgegeben. Ein Fehler beim
        // Zurueckgeben ist egal, der Thread endet ohnehin.
        let _ = unsafe { AvRevertMmThreadCharacteristics(self.0) };
    }
}
