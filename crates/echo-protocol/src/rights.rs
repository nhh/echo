//! Wer darf was. Eine Regel, eine Funktion, ein Grund — und beide Seiten
//! lesen dieselbe: der Server erzwingt sie, der Client graut aus, was der
//! Server ohnehin ablehnen wuerde (echo-32).
//!
//! Rangfolge Gast < Mitglied < Admin < Besitzer. Fuer Handlungen gegen
//! andere gilt durchgehend [`Rights::outranks`]: gleiche oder hoehere Rolle
//! ist tabu, sonst koennten sich zwei Admins gegenseitig hinauswerfen.

use crate::Role;

#[derive(Debug)]
pub struct Rights;

impl Rights {
    /// Gegen jemanden handeln (werfen, bannen, Rolle setzen) darf nur, wer
    /// echt hoeher steht.
    #[must_use]
    pub fn outranks(actor: Role, target: Role) -> bool {
        actor > target
    }

    /// Eigene Emojis anlegen und loeschen (echo-284).
    #[must_use]
    pub fn may_manage_emojis(role: Role) -> bool {
        role >= Role::Admin
    }

    /// Moderieren: werfen, bannen, andere verschieben.
    #[must_use]
    pub fn may_moderate(role: Role) -> bool {
        role >= Role::Admin
    }

    /// Das Bild des Servers setzen oder entfernen (echo-379).
    #[must_use]
    pub fn may_change_server_picture(role: Role) -> bool {
        role >= Role::Admin
    }

    /// Anklopfende Schluessel freischalten oder ablehnen (echo-39).
    #[must_use]
    pub fn may_manage_approvals(role: Role) -> bool {
        Self::may_moderate(role)
    }

    /// Admins kommen ueberall hin, damit ein Server nicht an einem
    /// vergessenen Kanalpasswort zerfaellt.
    #[must_use]
    pub fn may_bypass_channel_password(role: Role) -> bool {
        role >= Role::Admin
    }

    /// Temporaere Kanaele darf jedes Mitglied anlegen, dauerhafte nur ein
    /// Admin: sie ueberleben den letzten Nutzer.
    #[must_use]
    pub fn may_create_channel(role: Role, permanent: bool) -> bool {
        if permanent {
            role >= Role::Admin
        } else {
            role >= Role::Member
        }
    }

    /// Den eigenen temporaeren Kanal raeumt der Ersteller selbst weg.
    #[must_use]
    pub fn may_delete_channel(role: Role, own_temporary: bool) -> bool {
        own_temporary || role >= Role::Admin
    }

    /// Dieselbe Regel wie beim Loeschen (echo-30).
    #[must_use]
    pub fn may_edit_channel(role: Role, own_temporary: bool) -> bool {
        own_temporary || role >= Role::Admin
    }

    /// Deep Channels sind dauerhafte Sub-Communities und daher Admins
    /// vorbehalten.
    #[must_use]
    pub fn may_set_deep_channel(role: Role, permanent: bool) -> bool {
        permanent && role >= Role::Admin
    }

    /// Andere verschieben; sich selbst darf jeder bewegen.
    #[must_use]
    pub fn may_move_others(role: Role) -> bool {
        Self::may_moderate(role)
    }

    /// Der Besitzer vergibt jede Rolle, ein Admin nur unterhalb von Admin —
    /// sonst koennte er sich Gleichrangige schaffen.
    #[must_use]
    pub fn may_assign_role(actor: Role, new_role: Role) -> bool {
        actor == Role::Owner || (actor >= Role::Admin && new_role < Role::Admin)
    }

    /// Dateien in einen Kanal legen (echo-20).
    #[must_use]
    pub fn may_upload(role: Role) -> bool {
        role >= Role::Member
    }

    /// Fremde Dateien loeschen; die eigenen darf jeder Hochladende entfernen.
    #[must_use]
    pub fn may_delete_foreign_files(role: Role) -> bool {
        Self::may_moderate(role)
    }

    /// Chatbilder liegen auf dem Server wie Dateien (echo-166).
    #[must_use]
    pub fn may_send_images(role: Role) -> bool {
        Self::may_upload(role)
    }

    /// Das eigene Profil mit Bild und Text (echo-372).
    #[must_use]
    pub fn may_edit_profile(role: Role) -> bool {
        Self::may_upload(role)
    }

    /// Bild oder Text eines anderen entfernen.
    #[must_use]
    pub fn may_clear_profile(actor: Role, target: Role) -> bool {
        Self::may_moderate(actor) && Self::outranks(actor, target)
    }

    /// Musik, Film oder Bildschirm in den Kanal senden (echo-16, echo-18).
    #[must_use]
    pub fn may_stream(role: Role) -> bool {
        role >= Role::Member
    }

    /// Das private Netz einschalten (echo-388). Eine Adresse bekommt jeder,
    /// aber Gaeste sollen die Rechner der anderen nicht erreichen.
    #[must_use]
    pub fn may_use_vpn(role: Role) -> bool {
        role >= Role::Member
    }

    /// Banner fuer Server und Kanaele setzen (echo-23).
    #[must_use]
    pub fn may_set_banner(role: Role, own_channel: bool) -> bool {
        own_channel || role >= Role::Admin
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Role::{Admin, Guest, Member, Owner};

    #[test]
    fn nobody_acts_against_equals() {
        assert!(Rights::outranks(Owner, Admin));
        assert!(!Rights::outranks(Admin, Admin));
        assert!(!Rights::outranks(Member, Admin));
    }

    #[test]
    fn admins_moderate_members_do_not() {
        for (role, may) in [
            (Guest, false),
            (Member, false),
            (Admin, true),
            (Owner, true),
        ] {
            assert_eq!(Rights::may_moderate(role), may);
            assert_eq!(Rights::may_move_others(role), may);
            assert_eq!(Rights::may_delete_foreign_files(role), may);
            assert_eq!(Rights::may_bypass_channel_password(role), may);
        }
    }

    #[test]
    fn channels_follow_permanence_and_ownership() {
        assert!(Rights::may_create_channel(Member, false));
        assert!(!Rights::may_create_channel(Member, true));
        assert!(!Rights::may_create_channel(Guest, false));
        assert!(Rights::may_create_channel(Admin, true));
        assert!(Rights::may_delete_channel(Guest, true));
        assert!(!Rights::may_delete_channel(Member, false));
        assert!(Rights::may_edit_channel(Member, true));
        assert!(Rights::may_edit_channel(Admin, false));
        assert!(Rights::may_set_deep_channel(Admin, true));
        assert!(Rights::may_set_deep_channel(Owner, true));
        assert!(!Rights::may_set_deep_channel(Admin, false));
        assert!(!Rights::may_set_deep_channel(Member, true));
        assert!(!Rights::may_set_deep_channel(Guest, true));
    }

    #[test]
    fn admins_cannot_create_their_equals() {
        assert!(Rights::may_assign_role(Owner, Owner));
        assert!(Rights::may_assign_role(Admin, Member));
        assert!(!Rights::may_assign_role(Admin, Admin));
        assert!(!Rights::may_assign_role(Member, Guest));
    }

    #[test]
    fn guests_only_listen() {
        assert!(!Rights::may_upload(Guest));
        assert!(!Rights::may_send_images(Guest));
        assert!(!Rights::may_stream(Guest));
        assert!(Rights::may_stream(Member));
        assert!(!Rights::may_use_vpn(Guest));
        assert!(Rights::may_use_vpn(Member));
        assert!(Rights::may_set_banner(Guest, true));
        assert!(!Rights::may_set_banner(Member, false));
        assert!(Rights::may_set_banner(Admin, false));
    }
}
