//! Format version 26 snapshot types, frozen in wire order like [`super::v1`].

use serde::{Deserialize, Serialize};

use super::v25;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Save {
    pub base: v25::Save,
    /// Grid index and depth band of each banded loose particle.
    pub powder_bands: Vec<(u32, u8)>,
}
