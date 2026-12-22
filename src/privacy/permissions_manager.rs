// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/privacy/permissions_manager.rs
// Description: Camera, microphone and geolocation arbiter.
// ============================================================================

use crate::db::permissions_db::{PermissionPolicy, PermissionsDatabase};
use std::sync::Arc;

/// A protected device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sensor {
    Camera,
    Microphone,
    Location,
}

impl Sensor {
    pub fn label(self) -> &'static str {
        match self {
            Sensor::Camera => "camera",
            Sensor::Microphone => "microphone",
            Sensor::Location => "location",
        }
    }
}

/// Nothing is granted without a stored rule or an explicit answer to a prompt.
#[derive(Clone)]
pub struct PermissionsManager {
    db: Arc<PermissionsDatabase>,
}

impl PermissionsManager {
    pub fn new(db: Arc<PermissionsDatabase>) -> Self {
        Self { db }
    }

    /// `Allow` only if every sensor is allowed, `Block` if any is blocked,
    /// otherwise `Ask`.
    pub fn decide(&self, host: &str, sensors: &[Sensor]) -> PermissionPolicy {
        let rule = self.db.get_domain_policy(host).ok().flatten();
        let states: Vec<PermissionPolicy> = sensors
            .iter()
            .map(|s| match (&rule, s) {
                (None, _) => PermissionPolicy::Ask,
                (Some(r), Sensor::Camera) => r.camera,
                (Some(r), Sensor::Microphone) => r.microphone,
                (Some(r), Sensor::Location) => r.location,
            })
            .collect();
        if states.contains(&PermissionPolicy::Block) {
            PermissionPolicy::Block
        } else if !states.is_empty() && states.iter().all(|s| *s == PermissionPolicy::Allow) {
            PermissionPolicy::Allow
        } else {
            PermissionPolicy::Ask
        }
    }

    /// Persists the user's answer without disturbing the other sensors.
    pub fn remember(&self, host: &str, sensors: &[Sensor], allow: bool) {
        let rule = self.db.get_domain_policy(host).ok().flatten();
        let (mut camera, mut microphone, mut location) = rule.map_or(
            (PermissionPolicy::Ask, PermissionPolicy::Ask, PermissionPolicy::Ask),
            |r| (r.camera, r.microphone, r.location),
        );
        let value = if allow { PermissionPolicy::Allow } else { PermissionPolicy::Block };
        for sensor in sensors {
            match sensor {
                Sensor::Camera => camera = value,
                Sensor::Microphone => microphone = value,
                Sensor::Location => location = value,
            }
        }
        let _ = self.db.set_policy(host, camera, microphone, location);
    }

    pub fn audit(&self, host: &str, sensors: &[Sensor], allowed: bool) {
        for sensor in sensors {
            let _ = self.db.log_audit(host, sensor.label(), if allowed { "allowed" } else { "blocked" });
        }
    }
}
