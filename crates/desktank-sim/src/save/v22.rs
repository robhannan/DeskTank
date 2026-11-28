//! Format version 22 snapshot types, frozen in wire order like [`super::v1`].

use serde::{Deserialize, Serialize};

use super::v21;

/// A whole tank with substrate front bands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Save {
    /// The grid's spare state values hold front bands.
    pub base: v21::Save,
    /// The nonzero front bands of grains using their state for ecology,
    /// keyed by row-major cell index.
    pub substrate_fronts: Vec<(u32, u8)>,
}
