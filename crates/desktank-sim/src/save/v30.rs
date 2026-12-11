//! Format version 30 adds the heater setting. Earlier saves load with the
//! ecology's default heater.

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
