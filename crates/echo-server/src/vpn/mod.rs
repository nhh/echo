//! Das private Netz zwischen den Mitgliedern (echo-388). Der Server ist
//! darin nur der Verteiler: er nimmt IPv4-Pakete aus den Tunneln und reicht
//! sie nach Zieladresse weiter. Er hat selbst keine Adresse und keinen
//! Adapter, braucht also keine Rechte am System.

mod subnet;
mod tunnel;

pub use subnet::{SubnetError, VpnSubnet};
pub(crate) use tunnel::{Tunnel, TunnelRegistry, VpnRoutes, run};
