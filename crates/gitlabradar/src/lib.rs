//! GitLabRadar desktop app library: the GPUI state bridge over
//! `gitlabradar-core` and the single-instance lock, shared by the binary and
//! the integration tests.

pub mod autolaunch;
pub mod notify;
pub mod single_instance;
pub mod state;
pub mod tray;
pub mod windows;
