//! Wann ein Ton fuer Betreten oder Verlassen spielt (wie `ChannelCues`
//! in `Cues.cs`): beim eigenen Kanalwechsel und wenn jemand in den eigenen
//! Kanal kommt oder ihn verlaesst.

use std::collections::HashSet;

use echo_core::ServerSnapshot;
use echo_media::voice::Cue;

#[derive(Debug, Default)]
pub struct ChannelCues {
    channel: u64,
    mates: HashSet<u16>,
}

impl ChannelCues {
    /// Der Ton zum neuen Stand, sonst `None`. Wechselt man selbst den Kanal,
    /// zaehlt das allein; wer im neuen schon ist, kommt nicht dazu.
    pub fn update(&mut self, snapshot: &ServerSnapshot) -> Option<Cue> {
        let channel = snapshot.me().map_or(0, |c| c.channel);
        let mates: HashSet<u16> = snapshot
            .clients
            .iter()
            .filter(|c| channel != 0 && c.channel == channel && !c.is_self)
            .map(|c| c.id)
            .collect();
        let previous_channel = std::mem::replace(&mut self.channel, channel);
        let previous = std::mem::replace(&mut self.mates, mates);
        if channel != previous_channel {
            return Some(if channel == 0 { Cue::Leave } else { Cue::Join });
        }
        if self.mates.difference(&previous).next().is_some() {
            Some(Cue::Join)
        } else if previous.difference(&self.mates).next().is_some() {
            Some(Cue::Leave)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    #[test]
    fn own_moves_and_mates_coming_and_going() {
        let mut cues = ChannelCues::default();
        let mut snap = demo::snapshot();
        assert_eq!(cues.update(&snap), Some(Cue::Join), "Betreten");
        assert_eq!(cues.update(&snap), None, "nichts geaendert");

        // Jemand aus einem anderen Kanal kommt dazu.
        let own = snap.own_channel().map(|c| c.id).unwrap();
        let anduin = snap
            .clients
            .iter()
            .position(|c| c.name == "Anduin")
            .unwrap();
        snap.clients[anduin].channel = own;
        assert_eq!(cues.update(&snap), Some(Cue::Join));
        snap.clients.remove(anduin);
        assert_eq!(cues.update(&snap), Some(Cue::Leave));

        // Ein anderer Kanal aendert sich: kein Ton.
        let grom = snap.clients.iter().position(|c| c.name == "Grom").unwrap();
        snap.clients.remove(grom);
        assert_eq!(cues.update(&snap), None);

        assert_eq!(
            cues.update(&ServerSnapshot::default()),
            Some(Cue::Leave),
            "getrennt"
        );
    }
}
