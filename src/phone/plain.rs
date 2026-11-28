//! Phone access without a certificate (REQ-047). The wire protocol is pure;
//! serving it comes with the rest of the mode.
pub mod allow;
pub mod pairing;
pub mod serve;
pub mod session;
pub mod state;
pub mod wire;
