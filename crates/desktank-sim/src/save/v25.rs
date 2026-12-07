//! Format version 25 snapshot types, frozen in wire order like [`super::v1`].

use serde::{Deserialize, Serialize};

use super::v24;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Save {
    /// The v24 snapshot, with its eighth-turn pitches written as zero.
    pub base: v24::Save,
    /// Whole degrees, in creature list order. Negative is nose-up.
    pub pitch_degrees: Vec<i8>,
}
