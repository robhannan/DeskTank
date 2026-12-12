//! Format version 30 adds a tank-level heater setting. Version 31 removed it
//! (a heater is a device now), so a version 30 save loads and the setting is
//! ignored.

use serde::{Deserialize, Serialize};

use super::v29;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct Heater {
    pub on: bool,
    /// Target in °C.
    pub target: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Save {
    pub base: v29::Save,
    pub heater: Heater,
}
