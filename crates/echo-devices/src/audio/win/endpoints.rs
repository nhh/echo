//! Die Sitzungen des Systems: welche Programme gerade Ton machen.

use wasapi::{Device, DeviceEnumerator, SessionState};

use super::com::on_com_thread;
use super::process::program_name;
use crate::DeviceError;
use crate::audio::{AudioProgram, SessionInfo, collect_programs};

fn os(context: crate::OsContext) -> impl Fn(wasapi::WasapiError) -> DeviceError {
    move |e| DeviceError::os(context, e)
}

/// Die Programme mit Ton auf allen Wiedergabegeraeten, ohne echo selbst.
/// Dauert einige Millisekunden; nicht im Frame aufrufen.
pub fn list_programs() -> Result<Vec<AudioProgram>, DeviceError> {
    on_com_thread(|| {
        let enumerator = DeviceEnumerator::new().map_err(os(crate::OsContext::Programs))?;
        let collection = enumerator
            .get_device_collection(&wasapi::Direction::Render)
            .map_err(os(crate::OsContext::Programs))?;
        let mut sessions = Vec::new();
        for device in collection.into_iter().flatten() {
            collect_sessions(&device, &mut sessions);
        }
        Ok(collect_programs(
            sessions,
            std::process::id(),
            &mut program_name,
        ))
    })
}

/// Die Sitzungen eines Geraets; was sich nicht lesen laesst, fehlt.
fn collect_sessions(device: &Device, sessions: &mut Vec<SessionInfo>) {
    let Ok(manager) = device.get_iaudiosessionmanager() else {
        return;
    };
    let Ok(enumerator) = manager.get_audiosessionenumerator() else {
        return;
    };
    let count = enumerator.get_count().unwrap_or(0);
    for index in 0..count {
        let Ok(session) = enumerator.get_session(index) else {
            continue;
        };
        sessions.push(SessionInfo {
            // Die Systemklaenge gehoeren keinem einzelnen Prozess: 0.
            process_id: session.get_process_id().unwrap_or(0),
            display_name: session.get_display_name().unwrap_or_default(),
            active: matches!(session.get_state(), Ok(SessionState::Active)),
        });
    }
}
