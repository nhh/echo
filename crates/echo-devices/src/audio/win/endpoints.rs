//! Die Endpunkte und Sitzungen des Systems.

use wasapi::{Device, DeviceEnumerator, Role, SampleType, SessionState, WaveFormat};

use super::com::on_com_thread;
use super::process::program_name;
use crate::DeviceError;
use crate::audio::{
    AudioDevice, AudioProgram, Direction, MixFormat, SessionInfo, choose_device, collect_programs,
};

/// Die Standardgeraete sind die "Kommunikation"-Rollen, wie beim
/// Originalclient.
pub(super) const DEFAULT_ROLE: Role = Role::Communications;

pub(super) fn direction(direction: Direction) -> wasapi::Direction {
    match direction {
        Direction::Capture => wasapi::Direction::Capture,
        Direction::Render => wasapi::Direction::Render,
    }
}

fn os(context: &'static str) -> impl Fn(wasapi::WasapiError) -> DeviceError {
    move |e| DeviceError::os(context, e)
}

/// Die aktiven Geraete einer Richtung. Dauert einige Millisekunden; nicht
/// im Frame aufrufen.
pub fn list_devices(direction: Direction) -> Result<Vec<AudioDevice>, DeviceError> {
    on_com_thread(move || {
        let enumerator = DeviceEnumerator::new().map_err(os("Geräte"))?;
        devices(&enumerator, direction)
    })
}

/// Die Geraete einer Richtung mit dem Standardgeraet markiert; auf einem
/// Thread mit COM.
pub(super) fn devices(
    enumerator: &DeviceEnumerator,
    flow: Direction,
) -> Result<Vec<AudioDevice>, DeviceError> {
    let wanted = direction(flow);
    let default_id = enumerator
        .get_default_device_for_role(&wanted, &DEFAULT_ROLE)
        .and_then(|d| d.get_id())
        .ok();
    let collection = enumerator
        .get_device_collection(&wanted)
        .map_err(os("Geräte"))?;
    let mut list = Vec::new();
    for device in &collection {
        // Ein Geraet, das beim Auflisten verschwindet, fehlt eben.
        let Ok(device) = device else { continue };
        let Ok(id) = device.get_id() else { continue };
        let name = device.get_friendlyname().unwrap_or_else(|_| id.clone());
        let is_default = default_id.as_deref() == Some(id.as_str());
        list.push(AudioDevice {
            id,
            name,
            is_default,
        });
    }
    Ok(list)
}

/// Das Geraet zur ID, sonst das Standardgeraet; mit seinem Eintrag.
pub(super) fn open_device(
    enumerator: &DeviceEnumerator,
    flow: Direction,
    wanted: Option<&str>,
) -> Result<(Device, AudioDevice), DeviceError> {
    let list = devices(enumerator, flow)?;
    let chosen = choose_device(&list, wanted)
        .cloned()
        .ok_or(DeviceError::NoDevice(flow))?;
    let device = enumerator.get_device(&chosen.id).map_err(os("Gerät"))?;
    Ok((device, chosen))
}

/// Das Format, wie Windows es meldet, auf das Noetige gekuerzt.
pub(super) fn mix_format(format: &WaveFormat) -> MixFormat {
    MixFormat {
        sample_rate: format.get_samplespersec(),
        channels: format.get_nchannels(),
        bits: format.get_bitspersample(),
        valid_bits: format.get_validbitspersample(),
        float: matches!(format.get_subformat(), Ok(SampleType::Float)),
    }
}

/// Das Format fuer `initialize_client`.
pub(super) fn wave_format(format: MixFormat) -> WaveFormat {
    let sample = if format.float {
        SampleType::Float
    } else {
        SampleType::Int
    };
    WaveFormat::new(
        usize::from(format.bits),
        usize::from(format.valid_bits),
        &sample,
        usize::try_from(format.sample_rate).unwrap_or(usize::MAX),
        usize::from(format.channels),
        None,
    )
}

/// Die Programme mit Ton auf allen Wiedergabegeraeten, ohne echo selbst.
/// Dauert einige Millisekunden; nicht im Frame aufrufen.
pub fn list_programs() -> Result<Vec<AudioProgram>, DeviceError> {
    on_com_thread(|| {
        let enumerator = DeviceEnumerator::new().map_err(os("Programme"))?;
        let collection = enumerator
            .get_device_collection(&wasapi::Direction::Render)
            .map_err(os("Programme"))?;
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
