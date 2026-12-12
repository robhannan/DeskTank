//! Tests of what the light from the top does (shading, depth, plant and
//! algae needs) in tanks narrow enough for the side light (#647) to wash it
//! out. A test calls [`guard`] first; until it ends, [`world`] builds worlds
//! whose panes let in no light. Without a guard, [`world`] is
//! [`World::new`].

use std::cell::Cell;

use desktank_sim::{Ecology, MaterialTable, World, WorldConfig};

const REACTIONS: &str = include_str!("../../../../assets/reactions.toml");
const FIELDS: &str = include_str!("../../../../assets/fields.toml");

thread_local! {
    static TOP_ONLY: Cell<bool> = const { Cell::new(false) };
}

/// Keeps the calling test's worlds top-lit until it is dropped.
pub struct Guard;

pub fn guard() -> Guard {
    TOP_ONLY.set(true);
    Guard
}

impl Drop for Guard {
    fn drop(&mut self) {
        TOP_ONLY.set(false);
    }
}

/// The built-in ecology with `side = 0`.
pub fn ecology(materials: &MaterialTable) -> Ecology {
    let fields = FIELDS.replace("side = 0.15", "side = 0.0");
    assert!(fields != FIELDS, "assets/fields.toml's side light moved");
    Ecology::from_toml(REACTIONS, &fields, materials, false).unwrap()
}

/// [`World::new`], with no side light under a [`guard`].
pub fn world(config: WorldConfig, materials: MaterialTable) -> World {
    if TOP_ONLY.get() {
        let ecology = ecology(&materials);
        World::with_ecology(config, materials, ecology).unwrap()
    } else {
        World::new(config, materials).unwrap()
    }
}
