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
    /// Action codes (the low three bits) are as in [`super::v20`], with 5
    /// for Patrol, 6 for Surface and 7 for `ReturnHome`. A roam is the wander
    /// code (3) with the roaming bit set in the Space byte. For a blocked walker
    /// or crawler the five bits above them hold the low bits of what it saw
    /// of the plants in reach.
    pub action: u8,
    /// Ticks left in the decision (at most 23, the low five bits). For a
    /// blocked walker or crawler the three bits above them hold the high
    /// bits of what it saw of the plants in reach.
    pub remaining: u8,
    /// Social satisfaction, shelter exposure, territory pressure, Air
    /// (how stale a facultative gulper's last gulp is; an obligate
    /// air-breather's Air bar follows its saved breath timer, so its slot
    /// is zero), Breeding (reserved), Home (the away pressure of a creature
    /// with a home) and Space (flags: bit 0, the action is a roam; bit 1, a
    /// roam was given up until its next try). Unused slots are zero. The
    /// top bit of the exposure byte (which only reaches 100) marks a walker
    /// or crawler whose last walk in search of cover found none it could
    /// reach; the top bit of the Home byte (which only reaches 100) marks
    /// a crab that gave up a blocked walk home until its next try.
    pub observations: [u8; 7],
    /// The roaming extent of a creature with a Space need: min x, max x,
    /// min y, max y in coarse cells of four cells, counted from 1. All four
    /// are zero before its first look, and for a species without Space.
    pub space_bounds: [u16; 4],
}
