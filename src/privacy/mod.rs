// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/privacy/mod.rs
// Description: Content blocking and device permission subsystem.
// ============================================================================

pub mod adblocker;
pub mod filters;
pub mod permissions_manager;

pub use adblocker::{AdBlockEngine, FilterAction};
pub use permissions_manager::{PermissionsManager, Sensor};
