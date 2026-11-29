//! Format version 23 snapshot types, frozen in wire order like [`super::v1`].

use serde::{Deserialize, Serialize};

use super::v22;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Save {
    pub base: v22::Save,
    pub covered_substrate: Vec<Grain>,
}

/// A rear grain stored at the same grid index as a nearer plant cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Grain {
    pub index: u32,
    pub material: u8,
    pub variant: u8,
    pub state: u16,
    pub front_band: u8,
}
