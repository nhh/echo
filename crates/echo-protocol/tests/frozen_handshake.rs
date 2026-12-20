//! Der Anfang des Handschlags ist eingefroren (echo-358): `Open`,
//! `Challenge` und `Reply` muessen in jeder Protokollversion gleich
//! aussehen, sonst kann ein alter Client nicht mehr lesen, welche Version
//! der Server verlangt, und auch kein Update anbieten. Schlaegt dieser Test
//! fehl, wurde eine dieser Varianten verschoben oder veraendert.

#![allow(clippy::unwrap_used)]

use echo_protocol::{Envelope, Message, decode, encode};

/// `bytes` ist der Rumpf; `encode` setzt die Laenge als vier Byte davor.
fn roundtrip(envelope: &Envelope, bytes: &[u8]) {
    let frame = encode(envelope).unwrap();
    let (length, body) = frame.split_at(4);
    assert_eq!(length, u32::try_from(bytes.len()).unwrap().to_le_bytes());
    assert_eq!(body, bytes);
    assert_eq!(&decode(bytes).unwrap(), envelope);
}

#[test]
fn open_is_frozen() {
    let open = Envelope {
        request_id: 1,
        message: Message::Open { version: 35 },
    };
    roundtrip(&open, &[1, 0, 35]);
}

#[test]
fn challenge_is_frozen() {
    let challenge = Envelope {
        request_id: 1,
        message: Message::Challenge {
            nonce: String::new(),
            server_name: "S".into(),
            version: 36,
            app_version: "0.7.0".into(),
            needs_password: true,
        },
    };
    roundtrip(
        &challenge,
        &[1, 1, 0, 1, b'S', 36, 5, b'0', b'.', b'7', b'.', b'0', 1],
    );
}

#[test]
fn reply_is_frozen() {
    let reply = Envelope {
        request_id: 1,
        message: Message::Reply {
            ok: false,
            error: Some("x".into()),
        },
    };
    roundtrip(&reply, &[1, 4, 0, 1, 1, b'x']);
}
