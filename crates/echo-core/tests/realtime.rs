//! Der Aufnahme-Thread schickt Sprache, ohne zu allokieren (CLAUDE.md 4,
//! echo-257). Der zaehlende Allocator gilt nur fuer dieses Testprogramm.

use assert_no_alloc::{AllocDisabler, assert_no_alloc, reset_violation_count, violation_count};
mod common;

#[global_allocator]
static ALLOCATOR: AllocDisabler = AllocDisabler;

#[test]
fn sending_voice_does_not_allocate() {
    let client = common::TestClient::new();
    let mut voice = client.session.voice_sender();
    let packet = [7u8; 80];
    reset_violation_count();
    assert_no_alloc(|| {
        // Mehr als der Ring fasst: auch das Ueberlaufen bleibt ohne Heap.
        for _ in 0..64 {
            voice.send(&packet);
        }
        voice.send(&[]);
    });
    assert_eq!(violation_count(), 0);
}
