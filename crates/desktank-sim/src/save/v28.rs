//! Format version 28 adds each device's size option.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Save {
    pub base: super::v27::Save,
    pub device_sizes: Vec<DeviceSize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct DeviceSize {
    pub id: u16,
    pub name: String,
}
