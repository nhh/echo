//! Ein angenommener Client, wie der Rest des Servers ihn sieht: Kennung,
//! Name, Rolle, Kanal, und wie man ihm etwas schickt. Steuernachrichten
//! gehen ueber eine Sendequeue mit genau einem Schreiber; Sprache als
//! QUIC-Datagramm, sonst als eigener unidirektionaler Stream je Frame.
//!
//! Bilder der Streams, denen er zuschaut, stellen sich in eine eigene
//! Warteschlange und gehen ueber einen einzigen geordneten Stream (echo-49).
//!
//! Was sich aendert, aendert `ServerState` unter seiner Sperre. Kanal und
//! Stummschaltung liegen zusaetzlich in Atomics, weil der Sprachweg sie fuer
//! jedes Paket ohne Sperre liest.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use echo_protocol::{ClientDto, Envelope, LeaveReason, Message, Role, encode};
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::rate_limit::PacketLimiter;
use crate::streams::{Delivery, KeyframeSkip, SharedFrame};
use crate::ticks;

/// Haengt der Client, stapeln sich keine Frames: darueber wird verworfen.
const MAX_VOICE_IN_FLIGHT: usize = 64;

/// So lange darf die Sendequeue noch leeren, bevor ein geworfener Client
/// getrennt wird; sonst kaeme `Kicked` nicht mehr an.
const CLOSE_DELAY: Duration = Duration::from_millis(250);

/// Hoechstens so viele Bilder warten je Zuschauer, gut vier Sekunden bei
/// 60 fps; was darueber kommt, wird verworfen, und der Stream springt zum
/// naechsten Keyframe (echo-80). Haelt den Speicher begrenzt, auch wenn die
/// Verbindung ganz steht.
pub(crate) const MAX_VIDEO_QUEUED: usize = 256;

/// Talk Power der Admins; Clients zeigen damit, wer sprechen darf.
const ADMIN_TALK_POWER: i32 = 100;

/// Ein kodierter Rahmen der Sendequeue; wer an viele schickt, kodiert nur
/// einmal (echo-80). `Bytes`, damit quinn den Puffer teilt statt ihn je
/// Empfaenger zu kopieren.
pub(crate) type Frame = Bytes;

/// Was die Verbindung dem Client mitgibt.
#[derive(Debug, Clone)]
pub(crate) struct ClientLink {
    pub(crate) connection: quinn::Connection,
    pub(crate) outbox: mpsc::Sender<Frame>,
    /// Bilder an diesen Zuschauer, gelesen vom Videoweg der Verbindung.
    pub(crate) video: mpsc::Sender<SharedFrame>,
    pub(crate) closing: CancellationToken,
}

#[derive(Debug)]
struct Info {
    name: String,
    role: Role,
    away_message: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Client {
    id: u16,
    fingerprint: String,
    link: ClientLink,
    info: Mutex<Info>,
    /// Unix-Millisekunden.
    connected_at: i64,
    vpn_address: Option<Ipv4Addr>,
    vpn_active: AtomicBool,
    channel: AtomicU64,
    input_muted: AtomicBool,
    output_muted: AtomicBool,
    leave: Mutex<(LeaveReason, Option<String>)>,
    voice_in_flight: Arc<AtomicUsize>,
    voice_limiter: PacketLimiter,
    video_skip: KeyframeSkip,
}

/// Wie ein Client anfaengt.
#[derive(Debug)]
pub(crate) struct NewClient {
    pub(crate) id: u16,
    pub(crate) fingerprint: String,
    pub(crate) name: String,
    pub(crate) role: Role,
    pub(crate) channel: u64,
    pub(crate) input_muted: bool,
    pub(crate) output_muted: bool,
    pub(crate) vpn_address: Option<Ipv4Addr>,
}

impl Client {
    #[must_use]
    pub(crate) fn new(new: NewClient, link: ClientLink) -> Self {
        Self {
            id: new.id,
            fingerprint: new.fingerprint,
            link,
            info: Mutex::new(Info {
                name: new.name,
                role: new.role,
                away_message: None,
            }),
            connected_at: ticks::unix_millis_now(),
            vpn_address: new.vpn_address,
            vpn_active: AtomicBool::new(false),
            channel: AtomicU64::new(new.channel),
            input_muted: AtomicBool::new(new.input_muted),
            output_muted: AtomicBool::new(new.output_muted),
            leave: Mutex::new((LeaveReason::Left, None)),
            voice_in_flight: Arc::new(AtomicUsize::new(0)),
            voice_limiter: PacketLimiter::for_audio(),
            video_skip: KeyframeSkip::default(),
        }
    }

    #[must_use]
    pub(crate) fn id(&self) -> u16 {
        self.id
    }

    #[must_use]
    pub(crate) fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    #[must_use]
    pub(crate) fn connected_at(&self) -> i64 {
        self.connected_at
    }

    #[must_use]
    pub(crate) fn name(&self) -> String {
        self.info.lock().name.clone()
    }

    pub(crate) fn set_name(&self, name: String) {
        self.info.lock().name = name;
    }

    #[must_use]
    pub(crate) fn role(&self) -> Role {
        self.info.lock().role
    }

    pub(crate) fn set_role(&self, role: Role) {
        self.info.lock().role = role;
    }

    pub(crate) fn set_away(&self, message: Option<String>) {
        self.info.lock().away_message = message;
    }

    #[must_use]
    pub(crate) fn channel(&self) -> u64 {
        self.channel.load(Ordering::Acquire)
    }

    pub(crate) fn set_channel(&self, channel: u64) {
        self.channel.store(channel, Ordering::Release);
    }

    #[must_use]
    pub(crate) fn input_muted(&self) -> bool {
        self.input_muted.load(Ordering::Relaxed)
    }

    pub(crate) fn set_input_muted(&self, muted: bool) {
        self.input_muted.store(muted, Ordering::Relaxed);
    }

    #[must_use]
    pub(crate) fn output_muted(&self) -> bool {
        self.output_muted.load(Ordering::Relaxed)
    }

    pub(crate) fn set_output_muted(&self, muted: bool) {
        self.output_muted.store(muted, Ordering::Relaxed);
    }

    /// Die feste Adresse im privaten Netz; `None`, wenn es aus ist.
    #[must_use]
    pub(crate) fn vpn_address(&self) -> Option<Ipv4Addr> {
        self.vpn_address
    }

    pub(crate) fn set_vpn_active(&self, active: bool) {
        self.vpn_active.store(active, Ordering::Relaxed);
    }

    #[must_use]
    pub(crate) fn to_dto(&self) -> ClientDto {
        let info = self.info.lock();
        ClientDto {
            id: self.id,
            channel: self.channel(),
            name: info.name.clone(),
            fingerprint: self.fingerprint.clone(),
            role: info.role,
            input_muted: self.input_muted(),
            output_muted: self.output_muted(),
            away_message: info.away_message.clone(),
            talk_power: if info.role >= Role::Admin {
                ADMIN_TALK_POWER
            } else {
                0
            },
            vpn_address: self.vpn_address,
            vpn_active: self.vpn_active.load(Ordering::Relaxed),
        }
    }

    /// Prueft, ob der Client gerade ein weiteres Sprachpaket senden darf.
    #[must_use]
    pub(crate) fn allow_voice(&self) -> bool {
        self.voice_limiter.allow()
    }

    // --- Senden ---------------------------------------------------------------

    /// Ein Ereignis ohne Anfrage.
    pub(crate) fn send(&self, message: Message) {
        self.send_envelope(&Envelope::event(message));
    }

    /// Eine Antwort auf die Anfrage `request_id`.
    pub(crate) fn reply(&self, request_id: u32, message: Message) {
        self.send_envelope(&Envelope {
            request_id,
            message,
        });
    }

    fn send_envelope(&self, envelope: &Envelope) {
        // Was sich nicht kodieren laesst (zu gross), kann auch nicht ankommen.
        if let Ok(frame) = encode(envelope) {
            self.send_frame(Frame::from(frame));
        }
    }

    /// Ist die Queue voll, haengt der Client: dann bekommt er nichts mehr und
    /// wird getrennt, statt dass der Server fuer ihn Speicher sammelt.
    pub(crate) fn send_frame(&self, frame: Frame) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.link.outbox.try_send(frame) {
            self.close_later(LeaveReason::Timeout, "kommt nicht hinterher".into());
        }
    }

    /// Als Datagramm, wenn die Verbindung das kann und der Frame passt; sonst
    /// ein Frame = ein unidirektionaler Stream.
    pub(crate) fn send_voice(&self, frame: &Bytes) {
        match self.link.connection.send_datagram(frame.clone()) {
            Ok(()) | Err(quinn::SendDatagramError::ConnectionLost(_)) => {}
            Err(_) => self.send_voice_as_stream(frame.clone()),
        }
    }

    fn send_voice_as_stream(&self, frame: Bytes) {
        if self.voice_in_flight.fetch_add(1, Ordering::AcqRel) >= MAX_VOICE_IN_FLIGHT {
            self.voice_in_flight.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        let connection = self.link.connection.clone();
        let in_flight = Arc::clone(&self.voice_in_flight);
        tokio::spawn(async move {
            // Verbindung weg oder ueberlastet: der Frame ist verloren, mehr nicht.
            if let Ok(mut stream) = connection.open_uni().await {
                let _ = stream.write_all(&frame).await;
                let _ = stream.finish();
            }
            in_flight.fetch_sub(1, Ordering::AcqRel);
        });
    }

    /// Stellt ein Bild fuer den Videoweg an. `true`, wenn die Warteschlange
    /// ueberlief und der Sender um ein Keyframe gebeten werden muss.
    pub(crate) fn queue_video(&self, frame: SharedFrame) -> bool {
        match self.link.video.try_send(frame) {
            Err(mpsc::error::TrySendError::Full(frame)) => self.video_skip.skip(frame.sender),
            // Geschlossen heisst: die Verbindung ist schon zu.
            Ok(()) | Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    /// Ob ein Bild aus der Warteschlange noch hinaus soll.
    #[must_use]
    pub(crate) fn video_delivery(&self, frame: &SharedFrame) -> Delivery {
        self.video_skip.delivery(frame, Instant::now())
    }

    /// Der Videostream brach ab; `true`, wenn um ein Keyframe gebeten werden muss.
    pub(crate) fn skip_video(&self, stream: u16) -> bool {
        self.video_skip.skip(stream)
    }

    // --- Ende -----------------------------------------------------------------

    /// Trennt nach kurzer Zeit, damit die Sendequeue noch leert (`Kicked`).
    pub(crate) fn close_later(&self, reason: LeaveReason, detail: String) {
        *self.leave.lock() = (reason, Some(detail));
        let closing = self.link.closing.clone();
        tokio::spawn(async move {
            tokio::time::sleep(CLOSE_DELAY).await;
            closing.cancel();
        });
    }

    /// Warum der Client gehen musste, wenn nicht von selbst.
    #[must_use]
    pub(crate) fn leave_reason(&self) -> (LeaveReason, Option<String>) {
        self.leave.lock().clone()
    }
}
