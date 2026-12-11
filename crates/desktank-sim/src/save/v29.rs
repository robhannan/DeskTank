//! Format version 29 adds the optional Full ecosystem fields. An absent
//! payload means Simple mode, as in all earlier saves.

use serde::{Deserialize, Serialize};

use super::{v1, v28};

/// Ammonia, nitrite, nitrate, dissolved oxygen, temperature, in that order.
pub(crate) type FullFields = [v1::Field; 5];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Save {
    pub base: v28::Save,
    pub ecosystem: Option<FullFields>,
}
