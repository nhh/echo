//! Fragen an andere Prozesse: lebt er noch, wie heisst er.

use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::audio::programs::{description_key, exe_stem};

/// Laengster Pfad, den Windows fuer eine Exe meldet (lange Pfade).
const MAX_IMAGE_PATH: usize = 32_768;

/// Ein Handle auf einen Prozess, nur zum Warten auf sein Ende.
pub(super) struct ProcessWatch(HANDLE);

// SAFETY-Begruendung fuer `Send`: ein Prozess-Handle ist ein Kernel-Objekt
// und von jedem Thread aus gueltig.
#[allow(unsafe_code)]
// SAFETY: siehe oben; der Handle wird nur gelesen und einmal geschlossen.
unsafe impl Send for ProcessWatch {}

impl ProcessWatch {
    /// `None`, wenn der Prozess schon weg ist oder mit mehr Rechten laeuft;
    /// dann endet das Teilen erst, wenn der Nutzer es beendet.
    #[allow(unsafe_code)]
    pub(super) fn open(process_id: u32) -> Option<Self> {
        // SAFETY: OpenProcess hat keine Zeiger-Argumente; ein Fehler kommt
        // als `Err` zurueck.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, process_id) };
        handle.ok().map(Self)
    }

    /// Ist der Prozess beendet? Wartet nicht.
    #[allow(unsafe_code)]
    pub(super) fn has_exited(&self) -> bool {
        // SAFETY: Der Handle ist offen, solange `self` lebt.
        let state = unsafe { WaitForSingleObject(self.0, 0) };
        state == WAIT_OBJECT_0
    }
}

impl Drop for ProcessWatch {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: Der Handle stammt aus `OpenProcess` und wird nur hier
        // geschlossen.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Wie ein Programm sich nennt: die Beschreibung seiner Exe ("Mozilla
/// Firefox"), sonst der Dateiname. `None`, wenn der Prozess weg ist; laeuft
/// er mit mehr Rechten als echo, heisst er nach seiner Nummer.
pub(super) fn program_name(process_id: u32) -> Option<String> {
    match image_path(process_id) {
        Ok(path) => description(&path).or_else(|| exe_stem(&path)),
        Err(denied) => denied.then(|| format!("Prozess {process_id}")),
    }
}

/// Der Pfad der Exe; im Fehler `true`, wenn der Zugriff verweigert wurde.
#[allow(unsafe_code)]
fn image_path(process_id: u32) -> Result<String, bool> {
    // SAFETY: OpenProcess hat keine Zeiger-Argumente.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) }
        .map_err(|e| e.code() == ERROR_ACCESS_DENIED.to_hresult())?;
    let mut buffer = vec![0u16; MAX_IMAGE_PATH];
    let mut length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
    // SAFETY: `buffer` fasst `length` Zeichen, Windows schreibt hoechstens
    // so viele und meldet die geschriebene Laenge in `length`.
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &raw mut length,
        )
    };
    // SAFETY: Der Handle stammt aus OpenProcess und wird hier geschlossen.
    let _ = unsafe { CloseHandle(process) };
    result.map_err(|_| false)?;
    let length = usize::try_from(length).unwrap_or(0).min(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..length]))
}

/// Die Beschreibung aus der Versionsinfo der Exe, wenn es eine gibt.
#[allow(unsafe_code)]
fn description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    // SAFETY: `path` ist nullterminiert und lebt ueber den Aufruf.
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 {
        return None;
    }
    let mut info = vec![0u8; usize::try_from(size).ok()?];
    // SAFETY: `info` fasst `size` Bytes, so viele schreibt Windows hoechstens.
    unsafe { GetFileVersionInfoW(&path, None, size, info.as_mut_ptr().cast()) }.ok()?;

    let translation = query(&info, w!("\\VarFileInfo\\Translation"), Length::Bytes)?;
    let [language, codepage] = translation.get(..2)?.try_into().ok()?;
    let key = HSTRING::from(description_key(language, codepage));
    let text = query(&info, PCWSTR(key.as_ptr()), Length::Chars)?;
    let text = String::from_utf16_lossy(text);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Wie VerQueryValueW die Laenge meldet: bei Binaerwerten in Bytes, bei
/// Texten in Zeichen.
#[derive(Clone, Copy)]
enum Length {
    Bytes,
    Chars,
}

/// Ein Wert aus der Versionsinfo als 16-Bit-Woerter.
#[allow(unsafe_code)]
fn query(info: &[u8], key: PCWSTR, unit: Length) -> Option<&[u16]> {
    let mut value = std::ptr::null_mut();
    let mut length = 0u32;
    // SAFETY: `info` ist ein von GetFileVersionInfoW gefuellter Block, `key`
    // ist nullterminiert; Windows zeigt mit `value` in `info` hinein.
    let found =
        unsafe { VerQueryValueW(info.as_ptr().cast(), key, &raw mut value, &raw mut length) };
    if !found.as_bool() || value.is_null() {
        return None;
    }
    let length = usize::try_from(length).ok()?;
    let words = match unit {
        Length::Bytes => length / 2,
        Length::Chars => length,
    };
    let start = value.cast::<u8>() as usize;
    let base = info.as_ptr() as usize;
    // Der Wert muss ganz in `info` liegen; sonst lieber kein Name.
    let offset = start.checked_sub(base)?;
    if !start.is_multiple_of(2) || offset + words * 2 > info.len() {
        return None;
    }
    // SAFETY: Bereich und Ausrichtung sind oben gegen `info` geprueft, und
    // die Lebensdauer haengt an `info`.
    Some(unsafe { std::slice::from_raw_parts(value.cast::<u16>(), words) })
}
