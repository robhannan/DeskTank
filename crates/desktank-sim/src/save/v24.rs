//! Format version 24 snapshot types, frozen in wire order like [`super::v1`].

use serde::{Deserialize, Serialize};

use super::{v19, v23};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Save {
    pub base: v19::Save,
    pub body_fronts: Vec<(u16, u8)>,
    pub plant_bands: Vec<(u16, u8)>,
    pub device_bands: Vec<(u16, [u8; 2])>,
    pub substrate_fronts: Vec<(u32, u8)>,
    pub covered_substrate: Vec<v23::Grain>,
    pub needs: Vec<NeedState>,
}

/// One creature's decision and slow need readings, in creature list order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NeedState {
    /// Action codes are as in [`super::v20`].
    pub action: u8,
    pub remaining: u8,
    /// Social satisfaction, shelter exposure, then Territory, Air, Breeding,
    /// Home and Space. Unused slots are zero. The top bit of the exposure
    /// byte (which only reaches 100) marks a walker or crawler whose last
    /// walk in search of cover found none it could reach.
    pub observations: [u8; 7],
    /// Reserved for Space: min x, max x, min y, max y in coarse cells.
    /// All four are zero until used.
    pub space_bounds: [u16; 4],
}
