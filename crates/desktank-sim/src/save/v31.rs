//! Format version 31 stores each heater's thermostat target. Version 30's
//! tank-level heater setting is dropped (a heater is a device now), so this
//! layer sits on version 29; a heater in a save without a target is at the
//! default.

use serde::{Deserialize, Serialize};

use super::v29;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct HeaterTarget {
    pub id: u16,
    /// Target in °C.
    pub target: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Save {
    pub base: v29::Save,
    pub heater_targets: Vec<HeaterTarget>,
}
