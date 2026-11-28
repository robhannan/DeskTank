//! Format version 21 snapshot types, frozen in wire order like [`super::v1`].

use serde::{Deserialize, Serialize};

use super::v20;

/// A whole tank with the depth bands things were built in (D21).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Save {
    pub base: v20::Save,
    /// The front band each rigid body (and ornament) was built in, by body
    /// id; a body not listed has its band derived from the seed and its id.
    pub body_fronts: Vec<(u16, u8)>,
    /// The band each plant was built in, by plant id; a plant not listed has
    /// one derived from the seed and its id.
    pub plant_bands: Vec<(u16, u8)>,
    /// Every device's `[front, back]` bands, by device id; a device not
    /// listed lies against the back glass.
    pub device_bands: Vec<(u16, [u8; 2])>,
}
