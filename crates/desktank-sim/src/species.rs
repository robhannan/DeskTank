//! Creature species, loaded from TOML (SPEC §2.4, D8): size, depth zone,
//! surface needs, personality, speed, diet and placeholder pixel art (D11).
//!
//! Each species is one file in `assets/species/`. Its sprite is pixel art
//! written as rows of characters, one per texel, with a colour key; the
//! renderer packs every species' frames into one atlas texture. Sprites
//! are drawn at [`TEXELS_PER_CELL`] texels per cell side, so their sides
//! must be even, and the sprite sets the creature's body: the cells it
//! covers and collides with (half its texel size). Every sprite also gives
//! `fine_frames`: the same poses drawn at four texels per cell side (twice
//! the width and height), which the renderer uses at display scales
//! divisible by four. A species may also glow at night (`[glow]`): an
//! emissive colour the renderer adds after the daylight tint.
//!
//! Units (SPEC §2.1): speeds are in cells per second of world time, depths
//! in cells or as a fraction of the water column (0 the surface, 1 the
//! floor).

use std::collections::BTreeMap;

use serde::Deserialize;
use thiserror::Error;

use crate::material::{MaterialId, MaterialTable};
use crate::palette::{Holds, PalettePath, PalettePathError};
use crate::world::DEPTH_BANDS;

/// Index of a species in the [`SpeciesTable`]; fixed in each species' TOML
/// file so saves stay stable when species are added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpeciesId(pub u8);

/// Sprite texels per cell side: creatures are drawn at twice the grid's
/// resolution, so a 14×6-texel sprite has a 7×3-cell body.
pub const TEXELS_PER_CELL: usize = 2;
/// Largest sprite side, in texels (32 cells, 16 cm; the fine frames are
/// twice it).
pub const MAX_SPRITE_SIDE: usize = 64;
/// Largest device sprite side, in texels (64 cells, 32 cm): a tall device such
/// as the heater is longer than any creature. Creature sprites keep
/// [`MAX_SPRITE_SIDE`].
pub(crate) const MAX_DEVICE_SPRITE_SIDE: usize = 128;
/// Cells per centimetre of real-world size: every species is drawn at this
/// scale, so a 3.5 cm neon tetra is 7 cells long and sits beside a 2.5 cm
/// cherry shrimp (5 cells) as it would in a tank.
pub const CELLS_PER_CM: f32 = 2.0;
/// Smallest and largest territory radius a species may give, in cm.
const MIN_TERRITORY_CM: f32 = 2.0;
const MAX_TERRITORY_CM: f32 = 50.0;
/// The range a species may want to roam, in cm of recent extent.
const MIN_SPACE_CM: f32 = 4.0;
const MAX_SPACE_CM: f32 = 400.0;
/// Largest palette icon side, in pixels (a palette slot's face).
pub const MAX_ICON_SIDE: usize = 8;
/// Fastest allowed speed, in cells per second: under one cell per tick, so
/// a body never skips past a cell it would collide with.
pub const MAX_SPEED: f32 = 16.0;
/// Farthest a species reaches to eat, in cells past its body.
pub const MAX_REACH: u8 = 4;
/// Longest lifespan a species may give, in real days (20 years).
pub const MAX_LIFESPAN_DAYS: u32 = 7300;
/// Default world seconds between breaths for an air-breather.
const DEFAULT_BREATH_INTERVAL_SECONDS: u32 = 20;
/// The range of [`Species::breath_interval_seconds`] for air-breathers.
const BREATH_INTERVAL_SECONDS: std::ops::RangeInclusive<u32> = 10..=600;
/// The range of [`Species::air_tolerance_seconds`]: half a minute to two
/// hours.
const AIR_TOLERANCE_SECONDS: std::ops::RangeInclusive<u32> = 30..=7200;
/// Most colour morphs a species may have (SPEC §2.4, D13).
pub const MAX_MORPHS: usize = 8;
/// Most young in one brood or clutch.
pub const MAX_BROOD: u8 = 16;
/// Shortest `swim_every` a species may give, in seconds (over twice a
/// swim, so a bottom dweller spends most of its time on the bottom).
pub const MIN_SWIM_EVERY: f32 = 10.0;
/// Shortest `burrow_every` a species may give, in seconds (twice a burrow).
pub const MIN_BURROW_EVERY: f32 = 32.0;

/// The part of the tank a species lives in (SPEC §2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    /// Just under the surface.
    Surface,
    /// Open water.
    Mid,
    /// Near the floor.
    Bottom,
    /// Submerged faces of hardscape, plants and tank walls.
    Surfaces,
}

/// Where a species rests at night (SPEC §2.4, #195). The default follows
/// its zone: [`RestSpot::Surface`] for surface fish, [`RestSpot::Plants`]
/// for mid-water fish, and [`RestSpot::InPlace`] for bottom walkers and
/// surface crawlers, which already rest on the bed or a face they hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestSpot {
    /// It settles on the bed below it.
    Bottom,
    /// It drifts in among the nearest plants (the lower part of its zone
    /// where there are none).
    Plants,
    /// It hangs just under the surface.
    Surface,
    /// It stops where it is (a walker sinks back to the bed first).
    InPlace,
    /// It stays up all night (nocturnal species).
    Never,
}

impl RestSpot {
    /// The rest spot of a species in `zone` that gives none.
    #[must_use]
    pub const fn of_zone(zone: Zone) -> Self {
        match zone {
            Zone::Surface => Self::Surface,
            Zone::Mid => Self::Plants,
            Zone::Bottom | Zone::Surfaces => Self::InPlace,
        }
    }
}

/// How a species gets on with others (SPEC §2.4). Schoolers follow their own kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Temperament {
    /// Swims in a group of its own kind.
    Schooling,
    /// Wanders in a loose group of its own kind, with no lead.
    Shoaling,
    /// Gets on with everyone.
    Peaceful,
    /// Defends a patch of the tank.
    Territorial,
}

/// How a species breeds (SPEC §2.4, T9 part 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreedingMode {
    /// The female carries her young (or, for a shrimp, her eggs under her
    /// tail) for `days` and releases them as fry.
    Livebearer,
    /// The female lays a clutch of eggs (the `egg` material) beside her,
    /// which hatch into fry after `days`.
    Eggs,
}

/// A species' breeding, validated. Species without one don't breed in a
/// freshwater tank (a nerite's eggs and an amano's larvae need brackish
/// water).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Breeding {
    /// Livebearer or egg layer.
    pub mode: BreedingMode,
    /// Days a female carries her young, or a clutch takes to hatch.
    pub days: u32,
    /// Fewest and most young in a brood or clutch (1..=[`MAX_BROOD`]).
    pub brood: [u8; 2],
    /// Days a female rests after a brood or clutch before she breeds again.
    pub rest_days: u32,
}

/// A species' night glow (`[glow]` in its TOML): an emissive colour the
/// renderer adds after the daylight tint, scaled by how dark the tank is,
/// so it shows at night, faintly at dusk and not at all by day.
#[derive(Clone, Debug, PartialEq)]
pub struct Glow {
    /// The glow colour (sRGB).
    pub colour: [u8; 3],
    /// How strongly it glows at full darkness, in `(0, 1]`.
    pub strength: f32,
    /// Whether it pulses slowly (between about 82% and 100%).
    pub pulse: bool,
    /// Sprite colours (from the keys in `eyes`) that glow as eye whites:
    /// brighter than the body.
    pub eyes: Vec<[u8; 3]>,
    /// Sprite colours (from the keys in `unlit`) that don't glow, such as
    /// pupils.
    pub unlit: Vec<[u8; 3]>,
}

/// A species' render-only daylight glimmer (`[sheen]` in its TOML).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheen {
    /// Tint of the light reflected by painted highlights (sRGB).
    pub tint: [u8; 3],
    /// How strongly the highlights glimmer, in `(0, 1]`.
    pub strength: f32,
}

/// One look of a species: a colour morph (SPEC §2.4, D13), drawn for one
/// sex and carrying state. Its frames and fine frames are recoloured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// The morph's index in [`Species::morphs`].
    pub morph: u8,
    /// Whether this is the female's look (only species drawn differently
    /// by sex have one).
    pub female: bool,
    /// Coarse frame size in texels, `(width, height)`.
    pub size: (usize, usize),
    /// Animation frames, as [`Sprite::frames`].
    pub frames: Vec<Vec<[u8; 4]>>,
    /// The same poses at twice the size, as [`Sprite::fine_frames`].
    pub fine_frames: Vec<Vec<[u8; 4]>>,
}

/// Pixel art for a species, facing right: `frames` of `width × height`
/// RGBA texels (sRGB; alpha 0 or 255), row-major from the top left. Both
/// sides are even ([`TEXELS_PER_CELL`] texels per cell). `fine_frames` are
/// the same poses at twice the width and height.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sprite {
    /// Width in texels.
    pub width: usize,
    /// Height in texels.
    pub height: usize,
    /// Animation frames.
    pub frames: Vec<Vec<[u8; 4]>>,
    /// The same poses at twice the width and height (four texels per cell
    /// side), one for each of `frames`.
    pub fine_frames: Vec<Vec<[u8; 4]>>,
    /// The palette icon: hand-drawn at one pixel per cell, at most
    /// [`MAX_ICON_SIDE`] a side, in the same colours.
    pub icon: Icon,
}

/// A species' palette icon: `width × height` RGBA pixels (alpha 0 or 255),
/// row-major from the top left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// The pixels.
    pub pixels: Vec<[u8; 4]>,
}

/// One species, validated.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // Independent species traits from the catalogue.
pub struct Species {
    /// Stable ID.
    pub id: SpeciesId,
    /// Unique name, e.g. `"neon_tetra"`.
    pub name: String,
    /// Scientific name shown on the species card.
    pub scientific_name: String,
    /// Short description shown on the species card.
    pub description: String,
    /// The zone it lives in.
    pub zone: Zone,
    /// The band of the water column it keeps to, as fractions from the
    /// surface (0) to the floor (1); `depth[0] < depth[1]`.
    pub depth: [f32; 2],
    /// Front and back depth bands it keeps to, inclusive (D21): `0` is the
    /// front glass, [`DEPTH_BANDS`] − 1 the back. Every band by default.
    pub bands: [u8; 2],
    /// Water depth it needs, in cells (SPEC §2.1).
    pub min_depth: usize,
    /// Whether it needs to reach air at the surface to breathe.
    pub breathes_air: bool,
    /// World seconds between breaths before individual variation (0 for
    /// species that don't need air).
    pub breath_interval_seconds: u32,
    /// For an air-breather, world seconds it lasts once a breath is due
    /// and it can't reach air (0 for the rest): it builds up stress
    /// towards [`crate::STRESS_LIMIT`] over this time and dies of
    /// suffocation at the end. Short for obligate air-breathers (frogs),
    /// long for labyrinth fish, whose gills still take some oxygen.
    pub air_tolerance_seconds: u32,
    /// Whether it is a facultative air-breather: it breathes through its
    /// gills but swims up for a gulp now and then (an axolotl). Unlike
    /// `breathes_air`, a gulper never suffocates, and an empty Air bar only
    /// makes the trip more urgent. It needs an `air` need weight.
    pub gulps_air: bool,
    /// Temperament.
    pub temperament: Temperament,
    /// Optional weights for needs-based steering.
    pub needs: Option<NeedWeights>,
    /// Whether it seeks cover and startles easily.
    pub shy: bool,
    /// Whether it investigates the cursor and nearby pours.
    pub curious: bool,
    /// Tail-flips away from larger approaching swimmers.
    pub skittish: bool,
    /// Cruising speed, cells per second.
    pub speed: f32,
    /// Top speed (chasing food), cells per second.
    pub max_speed: f32,
    /// Materials it eats.
    pub diet: Vec<MaterialId>,
    /// Whether it grazes the film on surfaces and glass.
    pub grazes_algae: bool,
    /// How well it grazes each algae variety, by variety name, in percent
    /// of a full bite (0 ignores it). A variety it has no entry for is
    /// grazed as well as the variety is easy to graze (`resistance` in
    /// `assets/fields.toml`). Empty unless [`Species::grazes_algae`].
    pub grazing: Vec<(String, u8)>,
    /// Real-world body length in cm, nose to tail without antennae or an
    /// outsized fin tail such as a male guppy's (a crab's carapace), drawn
    /// at [`CELLS_PER_CM`]: the sprite is at least this long and adds only
    /// what lies outside it, such as antennae, fins or a crab's legs.
    /// This is the male's length when sexes differ.
    pub length_cm: f32,
    female_length_cm: f32,
    /// How far past its body it takes food, in cells (1..=[`MAX_REACH`]):
    /// 1 for a mouth at the body's edge, more for a filter feeder's fans.
    pub reach: u8,
    /// Seconds between a bottom walker's hops off the substrate (shrimp),
    /// or `None` if it never hops.
    pub hop_every: Option<f32>,
    /// Seconds between a bottom dweller's chances to swim (`None`: it can't
    /// swim, like a snail). A bottom walker or surface crawler that can
    /// swim but would rather not (shrimp, plecos, loaches) lifts off at
    /// one chance in two, swims a short way and settles again.
    pub swim_every: Option<f32>,
    /// Seconds between a bottom walker's chances to burrow into loose
    /// substrate (`None`: it never burrows; the kuhli loach does).
    pub burrow_every: Option<f32>,
    /// Where it rests at night (`rests`; by default from its zone, see
    /// [`RestSpot::of_zone`]).
    pub rests: RestSpot,
    /// Real-world lifespan in days (1..=[`MAX_LIFESPAN_DAYS`]), on the life
    /// clock (SPEC §2.4, T9: a day per `LIFE_DAY_SECONDS` of world time).
    /// Each creature's own lifespan is within ±10% of it.
    pub lifespan_days: u32,
    /// Real-world age at maturity in days (below the lifespan): a well-fed
    /// creature is an adult from this age.
    pub maturity_days: u32,
    /// Seconds between droppings of waste (its bioload), or `None` for a
    /// species that leaves none (every stocked species so far).
    pub waste_every: Option<f32>,
    /// Whether it also eats corpses within reach, a bite at a time.
    pub eats_corpses: bool,
    /// The carpet plant species (by name) a bottom walker plants at a home
    /// it picks on the substrate, then keeps near; `None` for no home.
    pub home_carpet: Option<String>,
    /// Added only by its own cheat (SPEC §2.5): left out of the palette,
    /// the `spawn` cheat and stocking, and it never breeds.
    pub cheat_only: bool,
    /// The palette sub-category it is offered in (`palette = "fish/schooling"`),
    /// or `None` if the palette doesn't offer it (the cheat-only species).
    pub palette: Option<PalettePath>,
    /// Live food (SPEC §2.4 *Live food*): offered from the
    /// Food palette category a pinch at a time, never stocked, bred or
    /// counted against the population cap. It is eaten whole by any
    /// species at least as long whose diet holds [`Species::food_as`],
    /// and dies into a cell of that material.
    pub live_food: bool,
    /// The food material a live food counts as and dies into (`None` for
    /// other species, or a live food whose material the table lacks).
    pub food_as: Option<MaterialId>,
    /// Longest prey it eats, in cm (`None`: it eats no creatures). A
    /// hungry adult takes any smaller creature it touches: fry, shrimp
    /// (SPEC §2.4, T9 part 2).
    pub prey_cm: Option<f32>,
    /// Radius in cm of the territory a `territorial` adult claims where it
    /// settles and drives other fish out of (`None`: it keeps none; only
    /// territorial species may set it).
    pub territory_cm: Option<f32>,
    /// How far it wants to roam, in cm: the diagonal of the box of places it
    /// has visited recently that fills its Space need (`None`: it has no
    /// such need). A betta wants little, a goldfish a lot.
    pub space_cm: Option<f32>,
    /// How it breeds, or `None` if it doesn't in a freshwater tank.
    pub breeding: Option<Breeding>,
    /// Its night glow, or `None` (every species but the blinker).
    pub glow: Option<Glow>,
    /// Its daylight glimmer, if its painted highlights are reflective.
    pub sheen: Option<Sheen>,
    /// Its colour morphs by name, in allele order (append only: saves
    /// store the index). A species with no `[genetics]` has one, `"wild"`.
    pub morphs: Vec<String>,
    /// Recoloured palette icons in allele order.
    pub morph_icons: Vec<Icon>,
    /// Index of the wildtype, which mixed lines revert to.
    pub wildtype: u8,
    /// Index of the morph the palette adds: the sprite's own colours.
    pub palette_morph: u8,
    /// Stock successive palette additions in different inherited colours.
    pub cycle_palette: bool,
    /// Every look: each morph for a male (or either sex), then for a
    /// female if the species is drawn differently by sex, then for a
    /// carrying female if it has carrying art. See [`Species::look`].
    pub looks: Vec<Look>,
    /// Its looks on the front and back panes (#371), if it has pane art:
    /// in the same morph and sex order as the side looks, with a top
    /// view (back) and under view (front) for each. See [`Species::pane_look`].
    pub pane_looks: Vec<Look>,
    /// Its pixel art; half its size in texels is the body size in cells.
    pub sprite: Sprite,
    /// Its main colour (the commonest in the first frame), for swatches.
    pub colour: [u8; 3],
}

impl Species {
    /// The morph's palette icon, or the base sprite icon for an unknown morph.
    #[must_use]
    pub fn morph_icon(&self, morph: u8) -> &Icon {
        self.morph_icons
            .get(usize::from(morph))
            .unwrap_or(&self.sprite.icon)
    }

    /// Food materials, scavenging and prey size for a species card.
    #[must_use]
    pub fn describe_diet(&self, materials: &MaterialTable) -> String {
        let mut items: Vec<_> = self
            .diet
            .iter()
            .filter_map(|&id| materials.get(id))
            .map(|material| material.name.replace('_', " "))
            .collect();
        if self.grazes_algae {
            items.push("algae".to_owned());
        }
        if self.eats_corpses {
            items.push("corpses".to_owned());
        }
        if let Some(cm) = self.prey_cm {
            items.push(format!("prey up to {cm} cm"));
        }
        if items.is_empty() {
            return if self.live_food {
                "none (live food)"
            } else {
                "none"
            }
            .to_owned();
        }
        items.join(", ")
    }

    /// Temperament, habitat, habits and breeding mode for a species card.
    #[must_use]
    pub fn describe_behaviour(&self) -> String {
        let temperament = if self.live_food {
            "live food"
        } else {
            match self.temperament {
                Temperament::Schooling => "schooling",
                Temperament::Shoaling => "shoaling",
                Temperament::Peaceful => "peaceful",
                Temperament::Territorial => "territorial",
            }
        };
        let zone = match self.zone {
            Zone::Surface => "surface swimmer",
            Zone::Mid => "mid-water swimmer",
            Zone::Bottom => "bottom dweller",
            Zone::Surfaces => "surface crawler",
        };
        let mut items = vec![temperament, zone];
        items.extend(
            [
                (self.burrow_every.is_some(), "burrows"),
                (self.hop_every.is_some(), "hops"),
                (self.rests == RestSpot::Never, "nocturnal"),
                (self.home_carpet.is_some(), "plants a home"),
                (self.glow.is_some(), "glows at night"),
            ]
            .into_iter()
            .filter_map(|(present, habit)| present.then_some(habit)),
        );
        if let Some(breeding) = self.breeding {
            items.push(match breeding.mode {
                BreedingMode::Livebearer => "livebearer",
                BreedingMode::Eggs => "egg layer",
            });
        }
        items.join(", ")
    }

    /// Adult body length for a species card: one length, or the male's and
    /// the female's where they differ.
    #[must_use]
    pub fn describe_size(&self) -> String {
        if (self.female_length_cm - self.length_cm).abs() < f32::EPSILON {
            format!("{} cm", self.length_cm)
        } else {
            format!(
                "male {} cm, female {} cm",
                self.length_cm, self.female_length_cm
            )
        }
    }

    /// Minimum water depth, surface air and territory for a species card.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // Tank depths are small enough to retain half-centimetres.
    pub fn describe_requirements(&self) -> String {
        let depth_cm = self.min_depth as f32 / CELLS_PER_CM;
        let mut items = vec![format!("min depth {depth_cm} cm")];
        if self.breathes_air {
            items.push("needs surface air".to_owned());
        }
        if let Some(cm) = self.territory_cm {
            items.push(format!("territory {cm} cm"));
        }
        items.join(", ")
    }

    /// Whether it is a pet the palette, `spawn` and stocking offer: neither
    /// cheat-only nor live food.
    #[must_use]
    pub fn stocked(&self) -> bool {
        !self.cheat_only && !self.live_food
    }

    /// Default sprite's body size in cells, `(width, height)`. Use
    /// [`Self::size_of`] when the creature's sex is known.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        (
            self.sprite.width / TEXELS_PER_CELL,
            self.sprite.height / TEXELS_PER_CELL,
        )
    }

    /// Adult body size in cells, `(width, height)`, for the given sex.
    #[must_use]
    pub fn size_of(&self, female: bool) -> (usize, usize) {
        let (w, h) = self.looks[self.look(0, female, false)].size;
        (w / TEXELS_PER_CELL, h / TEXELS_PER_CELL)
    }

    /// Adult body length in cm for the given sex.
    #[must_use]
    pub fn length_cm_of(&self, female: bool) -> f32 {
        if female {
            self.female_length_cm
        } else {
            self.length_cm
        }
    }

    /// Whether it eats `material`.
    #[must_use]
    pub fn eats(&self, material: MaterialId) -> bool {
        self.diet.contains(&material)
    }

    /// Droppings per minute of world time (its bioload): 0 for a species
    /// that leaves no waste.
    #[must_use]
    pub fn bioload(&self) -> f32 {
        self.waste_every.map_or(0.0, |every| 60.0 / every)
    }

    /// Whether females are drawn differently from males.
    #[must_use]
    pub fn dimorphic(&self) -> bool {
        self.looks.len() > self.morphs.len()
    }

    /// Index in [`Species::looks`] for this morph, sex and carrying state.
    /// Unknown morphs use morph 0. A carrying female without carrying art
    /// uses the usual female look, or the shared look if both sexes look alike.
    #[must_use]
    pub fn look(&self, morph: u8, female: bool, carrying: bool) -> usize {
        self.look_index(morph, female, carrying, self.looks.len())
    }

    /// Index in [`Species::pane_looks`] for this morph, sex and carrying state:
    /// from below on the front pane (`under`), else from above. Returns
    /// `None` without pane art. Fallbacks are the same as for [`Self::look`].
    #[must_use]
    pub fn pane_look(&self, morph: u8, female: bool, carrying: bool, under: bool) -> Option<usize> {
        let count = self.pane_looks.len() / 2;
        (count > 0)
            .then(|| self.look_index(morph, female, carrying, count) * 2 + usize::from(under))
    }

    /// Its body size in cells on either pane (head right), if it has pane art.
    #[must_use]
    pub fn pane_size(&self, female: bool, carrying: bool) -> Option<(usize, usize)> {
        let index = self.pane_look(0, female, carrying, false)?;
        let (w, h) = self.pane_looks[index].size;
        Some((w / TEXELS_PER_CELL, h / TEXELS_PER_CELL))
    }

    fn look_index(&self, morph: u8, female: bool, carrying: bool, looks: usize) -> usize {
        let count = self.morphs.len();
        let morph = if usize::from(morph) < count {
            usize::from(morph)
        } else {
            0
        };
        if female && carrying && looks > 2 * count {
            2 * count + morph
        } else if female && looks > count {
            count + morph
        } else {
            morph
        }
    }

    /// The index of the morph with this name.
    #[must_use]
    pub fn morph(&self, name: &str) -> Option<u8> {
        self.morphs
            .iter()
            .position(|m| m == name)
            .and_then(|i| u8::try_from(i).ok())
    }
}

/// Error loading or validating species.
#[derive(Debug, Error)]
pub enum SpeciesError {
    /// A TOML source didn't parse or didn't match the schema.
    #[error("species source {index}: {source}")]
    Parse {
        /// Index of the source in the list passed in.
        index: usize,
        /// The parse error.
        #[source]
        source: toml::de::Error,
    },
    /// Two species share an ID.
    #[error("duplicate species id {0}")]
    DuplicateId(u8),
    /// Two species share a name.
    #[error("duplicate species name {0:?}")]
    DuplicateName(String),
    /// A property is out of range.
    #[error("species {name:?}: {reason}")]
    Invalid {
        /// Species name.
        name: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// `palette` names no sub-category that holds creatures.
    #[error("species {name:?}: {source}")]
    Palette {
        /// Species name.
        name: String,
        /// What is wrong with the path.
        #[source]
        source: PalettePathError,
    },
    /// The diet names a material that doesn't exist.
    #[error("species {name:?}: unknown food {food:?}")]
    UnknownFood {
        /// Species name.
        name: String,
        /// The missing material.
        food: String,
    },
}

/// Relative influence of each need on steering, in percent of its deficit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NeedWeights {
    /// Influence of missing satiety. Zero leaves hunger out of the species.
    #[serde(default)]
    pub hunger: u8,
    /// Influence of missing nearby company. Zero leaves the need out of the
    /// species (a solitary fish has none).
    #[serde(default)]
    pub social: u8,
    /// Influence of exposure away from plant cover. Zero leaves the need out.
    #[serde(default)]
    pub shelter: u8,
    /// Influence of intrusions into a claimed territory. Zero leaves the need out.
    #[serde(default)]
    pub territory: u8,
    /// Influence of the time since a breath (an air-breather) or a gulp (a
    /// facultative gulper, `gulps_air`). Zero leaves the need out.
    #[serde(default)]
    pub air: u8,
    /// Influence of time spent away from a claimed home (a species with a
    /// `home_carpet`). Zero leaves the need out.
    #[serde(default)]
    pub home: u8,
    /// Influence of too little roaming against the species' `space_cm`.
    /// Zero leaves the need out.
    #[serde(default)]
    pub space: u8,
    /// Influence of an unmet urge to breed (an adult of a species with a
    /// `[breeding]` table). Zero leaves the need out.
    #[serde(default)]
    pub breeding: u8,
}

impl NeedWeights {
    /// Whether the species has a positive weight for this need.
    #[must_use]
    pub const fn supports(&self, need: crate::Need) -> bool {
        match need {
            crate::Need::Hunger => self.hunger > 0,
            crate::Need::Social => self.social > 0,
            crate::Need::Shelter => self.shelter > 0,
            crate::Need::Territory => self.territory > 0,
            crate::Need::Air => self.air > 0,
            crate::Need::Home => self.home > 0,
            crate::Need::Space => self.space > 0,
            crate::Need::Breeding => self.breeding > 0,
            crate::Need::Light | crate::Need::Co2 | crate::Need::Nutrients => false,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)] // independent species traits
struct SpeciesDef {
    id: u8,
    name: String,
    scientific_name: String,
    description: String,
    zone: Zone,
    depth: [f32; 2],
    #[serde(default = "every_band")]
    bands: [u8; 2],
    min_depth: usize,
    #[serde(default)]
    breathes_air: bool,
    #[serde(default)]
    breath_interval_seconds: Option<u32>,
    #[serde(default)]
    air_tolerance_seconds: Option<u32>,
    #[serde(default)]
    gulps_air: bool,
    temperament: Temperament,
    needs: Option<NeedWeights>,
    #[serde(default)]
    shy: bool,
    #[serde(default)]
    curious: bool,
    #[serde(default)]
    skittish: bool,
    speed: f32,
    max_speed: f32,
    diet: Vec<String>,
    #[serde(default)]
    grazing: std::collections::BTreeMap<String, u8>,
    length_cm: f32,
    female_length_cm: Option<f32>,
    #[serde(default = "default_reach")]
    reach: u8,
    #[serde(default)]
    hop_every: Option<f32>,
    #[serde(default)]
    swim_every: Option<f32>,
    #[serde(default)]
    burrow_every: Option<f32>,
    #[serde(default)]
    rests: Option<RestSpot>,
    lifespan_days: u32,
    maturity_days: u32,
    #[serde(default)]
    waste_every: Option<f32>,
    #[serde(default)]
    eats_corpses: bool,
    #[serde(default)]
    home_carpet: Option<String>,
    #[serde(default)]
    cheat_only: bool,
    /// The palette sub-category it is offered in.
    #[serde(default)]
    palette: Option<String>,
    /// The food material a live food counts as (makes it live food).
    #[serde(default)]
    live_food: Option<String>,
    prey_cm: Option<f32>,
    #[serde(default)]
    territory_cm: Option<f32>,
    #[serde(default)]
    space_cm: Option<f32>,
    #[serde(default)]
    breeding: Option<BreedingDef>,
    #[serde(default)]
    genetics: Option<GeneticsDef>,
    #[serde(default)]
    glow: Option<GlowDef>,
    #[serde(default)]
    sheen: Option<SheenDef>,
    sprite: SpriteDef,
}

fn every_band() -> [u8; 2] {
    [0, DEPTH_BANDS - 1]
}

fn default_reach() -> u8 {
    1
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BreedingDef {
    mode: BreedingMode,
    days: u32,
    brood: [u8; 2],
    rest_days: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GlowDef {
    colour: String,
    strength: f32,
    #[serde(default)]
    pulse: bool,
    /// Sprite colour keys that glow as eye whites.
    #[serde(default)]
    eyes: Vec<String>,
    /// Sprite colour keys that don't glow.
    #[serde(default)]
    unlit: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SheenDef {
    tint: String,
    strength: f32,
}

impl SheenDef {
    fn validate(&self) -> Result<Sheen, &'static str> {
        let tint =
            crate::material::parse_colour(&self.tint).ok_or("sheen.tint must be \"#rrggbb\"")?;
        if !(self.strength > 0.0 && self.strength <= 1.0) {
            return Err("sheen.strength must be > 0 and at most 1");
        }
        Ok(Sheen {
            tint,
            strength: self.strength,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeneticsDef {
    #[serde(default)]
    cycle_palette: bool,
    /// The wildtype morph's name.
    wildtype: String,
    /// The name of the morph the sprite's colours draw (the palette's).
    sprite: String,
    morph: Vec<MorphDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MorphDef {
    name: String,
    /// Colours replacing the sprite's, by key.
    #[serde(default)]
    colours: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SpriteDef {
    colours: BTreeMap<String, String>,
    frames: Vec<Vec<String>>,
    #[serde(default)]
    fine_frames: Vec<Vec<String>>,
    icon: Vec<String>,
    /// Frames drawn for a female instead (the same count), for
    /// species whose sexes look different.
    #[serde(default)]
    female_frames: Option<Vec<Vec<String>>>,
    /// The female's poses at twice the size, one for each of
    /// `female_frames` (required with them).
    #[serde(default)]
    female_fine_frames: Option<Vec<Vec<String>>>,
    /// Frames drawn for a carrying female (the female's size and count).
    carrying_frames: Option<Vec<Vec<String>>>,
    /// The carrying female's poses at twice the size.
    carrying_fine_frames: Option<Vec<Vec<String>>>,
    /// Colours replacing the sprite's (after the morph's) on a female.
    #[serde(default)]
    female: Option<BTreeMap<String, String>>,
    /// Frames seen from above, on the back pane (#371): head right, the
    /// base frame count. With `top_fine_frames` and both under views.
    top_frames: Option<Vec<Vec<String>>>,
    /// The top view at twice the size.
    top_fine_frames: Option<Vec<Vec<String>>>,
    /// Frames seen from below, on the front pane: the top view's size.
    under_frames: Option<Vec<Vec<String>>>,
    /// The view from below at twice the size.
    under_fine_frames: Option<Vec<Vec<String>>>,
    /// The female's pane art (both views and resolutions, at its own size).
    female_top_frames: Option<Vec<Vec<String>>>,
    female_top_fine_frames: Option<Vec<Vec<String>>>,
    female_under_frames: Option<Vec<Vec<String>>>,
    female_under_fine_frames: Option<Vec<Vec<String>>>,
    /// Carrying pane art (both views and resolutions, at the female's size).
    carrying_top_frames: Option<Vec<Vec<String>>>,
    carrying_top_fine_frames: Option<Vec<Vec<String>>>,
    carrying_under_frames: Option<Vec<Vec<String>>>,
    carrying_under_fine_frames: Option<Vec<Vec<String>>>,
}

/// The species embedded in the binary (T7a placeholders, D11).
const BUILTIN: &[&str] = &[
    include_str!("../../../assets/species/neon_tetra.toml"),
    include_str!("../../../assets/species/corydoras.toml"),
    include_str!("../../../assets/species/betta.toml"),
    include_str!("../../../assets/species/nerite.toml"),
    include_str!("../../../assets/species/cherry_shrimp.toml"),
    include_str!("../../../assets/species/amano_shrimp.toml"),
    include_str!("../../../assets/species/thai_micro_crab.toml"),
    include_str!("../../../assets/species/honey_gourami.toml"),
    include_str!("../../../assets/species/guppy.toml"),
    include_str!("../../../assets/species/harlequin_rasbora.toml"),
    include_str!("../../../assets/species/otocinclus.toml"),
    include_str!("../../../assets/species/medical_crab.toml"),
    include_str!("../../../assets/species/home_owning_crab.toml"),
    include_str!("../../../assets/species/blinker.toml"),
    include_str!("../../../assets/species/common_goldfish.toml"),
    include_str!("../../../assets/species/fancy_goldfish.toml"),
    include_str!("../../../assets/species/angelfish.toml"),
    include_str!("../../../assets/species/pea_puffer.toml"),
    include_str!("../../../assets/species/flowerhorn.toml"),
    include_str!("../../../assets/species/bristlenose_pleco.toml"),
    include_str!("../../../assets/species/kuhli_loach.toml"),
    include_str!("../../../assets/species/mystery_snail.toml"),
    include_str!("../../../assets/species/ramshorn_snail.toml"),
    include_str!("../../../assets/species/african_dwarf_frog.toml"),
    include_str!("../../../assets/species/axolotl.toml"),
    include_str!("../../../assets/species/common_frog.toml"),
    include_str!("../../../assets/species/live_bloodworm.toml"),
    include_str!("../../../assets/species/live_brine_shrimp.toml"),
];

/// All species, ordered by ID.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesTable {
    species: Vec<Species>,
}

impl SpeciesTable {
    /// The species embedded from `assets/species/*.toml`, with diets looked
    /// up in `materials`. Foods the table lacks (a test's own material set)
    /// are left out of the diets.
    ///
    /// # Errors
    ///
    /// Returns an error if an embedded file is invalid (a build defect,
    /// covered by tests).
    pub fn builtin_for(materials: &MaterialTable) -> Result<Self, SpeciesError> {
        Self::load(BUILTIN, materials, true)
    }

    /// Parses one TOML document per species and validates the set.
    ///
    /// # Errors
    ///
    /// Returns an error if a source doesn't parse, a property is invalid,
    /// IDs or names clash, or a diet names an unknown material.
    pub fn from_toml_sources(
        sources: &[&str],
        materials: &MaterialTable,
    ) -> Result<Self, SpeciesError> {
        Self::load(sources, materials, false)
    }

    fn load(
        sources: &[&str],
        materials: &MaterialTable,
        skip_unknown_food: bool,
    ) -> Result<Self, SpeciesError> {
        let mut defs = Vec::with_capacity(sources.len());
        for (index, src) in sources.iter().enumerate() {
            let def: SpeciesDef =
                toml::from_str(src).map_err(|source| SpeciesError::Parse { index, source })?;
            defs.push(def);
        }
        defs.sort_by_key(|d| d.id);
        for pair in defs.windows(2) {
            if pair[0].id == pair[1].id {
                return Err(SpeciesError::DuplicateId(pair[0].id));
            }
        }
        for (i, d) in defs.iter().enumerate() {
            if defs[..i].iter().any(|o| o.name == d.name) {
                return Err(SpeciesError::DuplicateName(d.name.clone()));
            }
        }
        let species = defs
            .iter()
            .map(|d| validate(d, materials, skip_unknown_food))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { species })
    }

    /// The species with this ID, if any.
    #[must_use]
    pub fn get(&self, id: SpeciesId) -> Option<&Species> {
        self.species
            .binary_search_by_key(&id, |s| s.id)
            .ok()
            .map(|i| &self.species[i])
    }

    /// The ID of the species with this name, if any.
    #[must_use]
    pub fn id(&self, name: &str) -> Option<SpeciesId> {
        self.species.iter().find(|s| s.name == name).map(|s| s.id)
    }

    /// Checks every species' `grazing` table names only varieties for
    /// which `known` is true, so a misspelt key can't fall back silently to
    /// the variety's default.
    ///
    /// # Errors
    ///
    /// Returns an error naming the first species with an unknown key.
    pub fn check_grazing(&self, known: impl Fn(&str) -> bool) -> Result<(), SpeciesError> {
        for s in self.iter() {
            if s.grazing.iter().any(|(name, _)| !known(name)) {
                return Err(SpeciesError::Invalid {
                    name: s.name.clone(),
                    reason: "grazing names an unknown algae variety",
                });
            }
        }
        Ok(())
    }

    /// All species, ordered by ID.
    pub fn iter(&self) -> impl Iterator<Item = &Species> {
        self.species.iter()
    }

    /// Number of species.
    #[must_use]
    pub fn len(&self) -> usize {
        self.species.len()
    }

    /// Whether there are no species.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.species.is_empty()
    }
}

#[allow(clippy::too_many_lines)] // one check per property
fn validate(
    d: &SpeciesDef,
    materials: &MaterialTable,
    skip_unknown_food: bool,
) -> Result<Species, SpeciesError> {
    let invalid = |reason| SpeciesError::Invalid {
        name: d.name.clone(),
        reason,
    };
    if d.scientific_name.trim().is_empty() {
        return Err(invalid("scientific_name must not be empty"));
    }
    if d.description.trim().is_empty() {
        return Err(invalid("description must not be empty"));
    }
    if d.shy && d.curious {
        return Err(invalid("shy and curious cannot both be true"));
    }
    // A flip is told apart by its fright and rest counters, which a
    // hunter's or territory keeper's chases also set.
    if d.skittish
        && (d.zone != Zone::Bottom
            || d.hop_every.is_none()
            || d.shy
            || d.prey_cm.is_some()
            || d.territory_cm.is_some())
    {
        return Err(invalid(
            "only bottom walkers with hop_every that neither hunt, keep a territory nor are shy can be skittish",
        ));
    }
    let [top, bottom] = d.depth;
    if !(0.0..=1.0).contains(&top) || !(0.0..=1.0).contains(&bottom) || top >= bottom {
        return Err(invalid(
            "depth must be [top, bottom] within 0..=1 with top < bottom",
        ));
    }
    if d.bands[0] > d.bands[1] || d.bands[1] >= DEPTH_BANDS {
        return Err(invalid(
            "bands must be [front, back] within 0..DEPTH_BANDS (8) with front <= back",
        ));
    }
    if !(d.speed.is_finite() && d.speed > 0.0 && d.speed <= d.max_speed) {
        return Err(invalid("speed must be > 0 and at most max_speed"));
    }
    if d.max_speed > MAX_SPEED {
        return Err(invalid("max_speed must be at most 16 cells per second"));
    }
    if !(1..=MAX_REACH).contains(&d.reach) {
        return Err(invalid("reach must be 1..=MAX_REACH (4) cells"));
    }
    if let Some(every) = d.hop_every {
        if d.zone != Zone::Bottom {
            return Err(invalid("only bottom walkers hop"));
        }
        if !(every.is_finite() && (1.0..=600.0).contains(&every)) {
            return Err(invalid("hop_every must be 1..=600 seconds"));
        }
    }
    if let Some(every) = d.swim_every {
        if !matches!(d.zone, Zone::Bottom | Zone::Surfaces) {
            return Err(invalid(
                "only bottom walkers and surface crawlers swim now and then",
            ));
        }
        if !(every.is_finite() && (MIN_SWIM_EVERY..=600.0).contains(&every)) {
            return Err(invalid("swim_every must be 10..=600 seconds"));
        }
    }
    if let Some(every) = d.burrow_every {
        if d.zone != Zone::Bottom {
            return Err(invalid("only bottom walkers burrow"));
        }
        if !(every.is_finite() && (MIN_BURROW_EVERY..=600.0).contains(&every)) {
            return Err(invalid("burrow_every must be 32..=600 seconds"));
        }
    }
    if !(1..=MAX_LIFESPAN_DAYS).contains(&d.lifespan_days)
        || d.maturity_days == 0
        || d.maturity_days >= d.lifespan_days
    {
        return Err(invalid(
            "lifespan_days must be 1..=7300 and maturity_days 1..lifespan_days",
        ));
    }
    if let Some(every) = d.waste_every
        && !(every.is_finite() && (1.0..=600.0).contains(&every))
    {
        return Err(invalid("waste_every must be 1..=600 seconds"));
    }
    match (d.breathes_air, d.air_tolerance_seconds) {
        (true, Some(t)) if AIR_TOLERANCE_SECONDS.contains(&t) => {}
        (false, None) => {}
        _ => {
            return Err(invalid(
                "an air-breather needs air_tolerance_seconds (30..=7200), and only an air-breather",
            ));
        }
    }
    if let Some(seconds) = d.breath_interval_seconds
        && !(d.breathes_air && BREATH_INTERVAL_SECONDS.contains(&seconds))
    {
        return Err(invalid(
            "breath_interval_seconds must be 10..=600 and is only for an air-breather",
        ));
    }
    if d.gulps_air
        && (d.breathes_air || d.zone == Zone::Surfaces || d.needs.is_none_or(|w| w.air == 0))
    {
        return Err(invalid(
            "gulps_air is for a swimmer or walker that doesn't need air to breathe and weights air",
        ));
    }
    if let Some(w) = d.needs {
        if w.hunger == 0
            && w.social == 0
            && w.shelter == 0
            && w.territory == 0
            && w.air == 0
            && w.home == 0
            && w.space == 0
            && w.breeding == 0
        {
            return Err(invalid("needs must weight at least one need"));
        }
        if w.breeding > 0 && d.breeding.is_none() {
            return Err(invalid("breeding needs a [breeding] table"));
        }
        if w.space > 0 && d.space_cm.is_none() {
            return Err(invalid("space needs space_cm"));
        }
        if w.home > 0 && d.home_carpet.is_none() {
            return Err(invalid("home needs home_carpet"));
        }
        if w.air > 0 && !(d.breathes_air || d.gulps_air) {
            return Err(invalid("air needs breathes_air or gulps_air"));
        }
        if w.hunger == 0
            && (!d.diet.is_empty()
                || d.prey_cm.is_some()
                || (d.territory_cm.is_some() && w.territory == 0))
        {
            return Err(invalid(
                "feeding and hunting require hunger, and defence requires territory or hunger",
            ));
        }
        if w.territory > 0 && d.territory_cm.is_none() {
            return Err(invalid("territory needs territory_cm"));
        }
        if (w.social > 0
            && !matches!(
                d.temperament,
                Temperament::Schooling | Temperament::Shoaling
            ))
            || (d.temperament == Temperament::Schooling && w.social == 0)
        {
            return Err(invalid(
                "social is required for schoolers with needs and allowed only for schoolers and shoalers",
            ));
        }
    }
    if d.home_carpet.is_some() && d.zone != Zone::Bottom {
        return Err(invalid("only bottom walkers keep a home"));
    }
    if !d.grazing.is_empty() && !d.diet.iter().any(|food| food == "algae") {
        return Err(invalid("only an algae grazer has a grazing table"));
    }
    if d.grazing.values().any(|&percent| percent > 100) {
        return Err(invalid("grazing is a percentage, 0..=100"));
    }
    let mut diet = Vec::with_capacity(d.diet.len());
    for food in &d.diet {
        if food == "algae" {
            continue;
        }
        match materials.id(food) {
            Some(id) => diet.push(id),
            None if skip_unknown_food => {}
            None => {
                return Err(SpeciesError::UnknownFood {
                    name: d.name.clone(),
                    food: food.clone(),
                });
            }
        }
    }
    if d.cheat_only && d.palette.is_some() {
        return Err(invalid("a cheat-only species has no palette category"));
    }
    let palette = d
        .palette
        .as_deref()
        .map(|p| PalettePath::parse(p, Holds::Creatures))
        .transpose()
        .map_err(|source| SpeciesError::Palette {
            name: d.name.clone(),
            source,
        })?;
    let food_as = match &d.live_food {
        None => None,
        Some(food) => {
            if d.cheat_only
                || d.breeding.is_some()
                || d.genetics.is_some()
                || d.prey_cm.is_some()
                || d.territory_cm.is_some()
                || !d.diet.is_empty()
            {
                return Err(invalid(
                    "live food has an empty diet, no breeding, genetics, prey or territory, \
                     and isn't cheat-only",
                ));
            }
            match materials.id(food) {
                Some(id) => Some(id),
                None if skip_unknown_food => None,
                None => {
                    return Err(SpeciesError::UnknownFood {
                        name: d.name.clone(),
                        food: food.clone(),
                    });
                }
            }
        }
    };
    let sprite = sprite(&d.sprite).map_err(invalid)?;
    let (morphs, wildtype, palette_morph, looks, pane_looks, morph_icons) =
        looks(d, &sprite).map_err(invalid)?;
    let female_size = looks.get(morphs.len()).unwrap_or(&looks[0]).size;
    if !length_fits(d.length_cm, (sprite.width, sprite.height)) {
        return Err(invalid(
            "length_cm must be > 0 and fit the sprite at CELLS_PER_CM",
        ));
    }
    let female_length_cm = d.female_length_cm.unwrap_or(d.length_cm);
    if !length_fits(female_length_cm, female_size) {
        return Err(invalid(if d.female_length_cm.is_some() {
            "female_length_cm must be > 0 and fit the female sprite at CELLS_PER_CM"
        } else {
            "length_cm does not fit the female sprite at CELLS_PER_CM: set female_length_cm"
        }));
    }
    // Only a livebearer (or a shrimp carrying her eggs) is ever carrying:
    // an egg layer lays a clutch instead, so its carrying art would never show.
    if d.sprite.carrying_frames.is_some()
        && !matches!(&d.breeding, Some(b) if b.mode == BreedingMode::Livebearer)
    {
        return Err(invalid(
            "carrying_frames need [breeding] mode = \"livebearer\"",
        ));
    }
    if let Some(prey) = d.prey_cm
        && !(prey.is_finite() && prey > 0.0 && prey < d.length_cm.min(female_length_cm))
    {
        return Err(invalid(
            "prey_cm must be > 0 and below both length_cm and female_length_cm",
        ));
    }
    if let Some(radius) = d.territory_cm
        && !(radius.is_finite()
            && (MIN_TERRITORY_CM..=MAX_TERRITORY_CM).contains(&radius)
            && d.temperament == Temperament::Territorial)
    {
        return Err(invalid(
            "territory_cm must be 2..=50 and only for a territorial species",
        ));
    }
    if let Some(range) = d.space_cm
        && !(range.is_finite()
            && (MIN_SPACE_CM..=MAX_SPACE_CM).contains(&range)
            && d.needs.is_some_and(|w| w.space > 0))
    {
        return Err(invalid(
            "space_cm must be 4..=400 and only for a species that weights space",
        ));
    }
    let breeding = d
        .breeding
        .as_ref()
        .map(breeding)
        .transpose()
        .map_err(invalid)?;
    let glow = d
        .glow
        .as_ref()
        .map(|g| glow(g, &d.sprite.colours))
        .transpose()
        .map_err(invalid)?;
    let sheen = d
        .sheen
        .as_ref()
        .map(SheenDef::validate)
        .transpose()
        .map_err(invalid)?;
    let colour = main_colour(&sprite);
    Ok(Species {
        id: SpeciesId(d.id),
        name: d.name.clone(),
        scientific_name: d.scientific_name.clone(),
        description: d.description.clone(),
        zone: d.zone,
        depth: d.depth,
        bands: d.bands,
        min_depth: d.min_depth,
        breathes_air: d.breathes_air,
        breath_interval_seconds: if d.breathes_air {
            d.breath_interval_seconds
                .unwrap_or(DEFAULT_BREATH_INTERVAL_SECONDS)
        } else {
            0
        },
        air_tolerance_seconds: d.air_tolerance_seconds.unwrap_or(0),
        gulps_air: d.gulps_air,
        temperament: d.temperament,
        needs: d.needs,
        shy: d.shy,
        curious: d.curious,
        skittish: d.skittish,
        speed: d.speed,
        max_speed: d.max_speed,
        diet,
        grazes_algae: d.diet.iter().any(|food| food == "algae"),
        grazing: d.grazing.iter().map(|(n, &p)| (n.clone(), p)).collect(),
        length_cm: d.length_cm,
        female_length_cm,
        reach: d.reach,
        hop_every: d.hop_every,
        swim_every: d.swim_every,
        burrow_every: d.burrow_every,
        rests: d.rests.unwrap_or(RestSpot::of_zone(d.zone)),
        lifespan_days: d.lifespan_days,
        maturity_days: d.maturity_days,
        waste_every: d.waste_every,
        eats_corpses: d.eats_corpses,
        home_carpet: d.home_carpet.clone(),
        cheat_only: d.cheat_only,
        palette,
        live_food: d.live_food.is_some(),
        food_as,
        prey_cm: d.prey_cm,
        territory_cm: d.territory_cm,
        space_cm: d.space_cm,
        breeding,
        glow,
        sheen,
        morphs,
        morph_icons,
        wildtype,
        palette_morph,
        cycle_palette: d.genetics.as_ref().is_some_and(|g| g.cycle_palette),
        looks,
        pane_looks,
        sprite,
        colour,
    })
}

fn length_fits(length: f32, (w, h): (usize, usize)) -> bool {
    // Sprite sides are at most 64 texels: exact in f32.
    #[allow(clippy::cast_precision_loss)]
    let drawn_cm = w.max(h) as f32 / TEXELS_PER_CELL as f32 / CELLS_PER_CM;
    length > 0.0 && length <= drawn_cm
}

fn breeding(b: &BreedingDef) -> Result<Breeding, &'static str> {
    let [low, high] = b.brood;
    if !(1..=MAX_BROOD).contains(&low) || !(low..=MAX_BROOD).contains(&high) {
        return Err("breeding.brood must be [fewest, most] within 1..=16");
    }
    if !(1..=365).contains(&b.days) || !(1..=365).contains(&b.rest_days) {
        return Err("breeding.days and rest_days must be 1..=365");
    }
    Ok(Breeding {
        mode: b.mode,
        days: b.days,
        brood: b.brood,
        rest_days: b.rest_days,
    })
}

fn glow(g: &GlowDef, colours: &BTreeMap<String, String>) -> Result<Glow, &'static str> {
    let colour =
        crate::material::parse_colour(&g.colour).ok_or("glow.colour must be \"#rrggbb\"")?;
    if !(g.strength.is_finite() && g.strength > 0.0 && g.strength <= 1.0) {
        return Err("glow.strength must be > 0 and at most 1");
    }
    let key = colour_key(colours)?;
    let resolve = |keys: &[String]| {
        keys.iter()
            .map(|k| {
                let mut chars = k.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => key.get(&c).map(|c| [c[0], c[1], c[2]]),
                    _ => None,
                }
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("glow.eyes and glow.unlit must be sprite colour keys")
    };
    Ok(Glow {
        colour,
        strength: g.strength,
        pulse: g.pulse,
        eyes: resolve(&g.eyes)?,
        unlit: resolve(&g.unlit)?,
    })
}

/// The morph names, the wildtype's and the sprite's indices, every look,
/// the pane looks and the morph icons.
type Looks = (Vec<String>, u8, u8, Vec<Look>, Vec<Look>, Vec<Icon>);

#[derive(Clone, Copy)]
struct LookArt<'a> {
    frames: &'a [Vec<String>],
    fine: &'a [Vec<String>],
    size: (usize, usize),
}

fn alternate_art<'a>(
    frames: Option<&'a [Vec<String>]>,
    fine: Option<&'a [Vec<String>]>,
    count: usize,
) -> Result<Option<LookArt<'a>>, &'static str> {
    match (frames, fine) {
        (None, None) => Ok(None),
        (Some(frames), Some(fine)) if frames.len() == count && fine.len() == count => {
            let size = frame_size(frames, MAX_SPRITE_SIDE)?;
            Ok(Some(LookArt { frames, fine, size }))
        }
        _ => {
            Err("female and carrying art each need coarse and fine frames matching the base count")
        }
    }
}

/// Both pane views or neither, with the base pose count and a shared size.
fn pane_pair<'a>(
    [top, top_fine, under, under_fine]: [Option<&'a [Vec<String>]>; 4],
    count: usize,
    reason: &'static str,
) -> Result<Option<[LookArt<'a>; 2]>, &'static str> {
    let top = alternate_art(top, top_fine, count).map_err(|_| reason)?;
    let under = alternate_art(under, under_fine, count).map_err(|_| reason)?;
    match (top, under) {
        (None, None) => Ok(None),
        (Some(top), Some(under)) if top.size == under.size => Ok(Some([top, under])),
        _ => Err(reason),
    }
}

fn pane_art(def: &SpriteDef, count: usize) -> Result<Vec<(bool, [LookArt<'_>; 2])>, &'static str> {
    let base = pane_pair(
        [
            def.top_frames.as_deref(),
            def.top_fine_frames.as_deref(),
            def.under_frames.as_deref(),
            def.under_fine_frames.as_deref(),
        ],
        count,
        "pane art needs top_frames, top_fine_frames, under_frames and under_fine_frames, \
         the base frame count, top and under of one size",
    )?;
    let female = pane_pair(
        [
            def.female_top_frames.as_deref(),
            def.female_top_fine_frames.as_deref(),
            def.female_under_frames.as_deref(),
            def.female_under_fine_frames.as_deref(),
        ],
        count,
        "female pane art needs coarse and fine top and under frames, \
         the base frame count, top and under of one size",
    )?;
    let carrying = pane_pair(
        [
            def.carrying_top_frames.as_deref(),
            def.carrying_top_fine_frames.as_deref(),
            def.carrying_under_frames.as_deref(),
            def.carrying_under_fine_frames.as_deref(),
        ],
        count,
        "carrying pane art needs coarse and fine top and under frames, \
         the base frame count, top and under of one size",
    )?;
    if let Some(carrying) = carrying
        && female.is_none_or(|f| f[0].size != carrying[0].size)
    {
        return Err("carrying pane art requires female pane art and must match its size");
    }
    if female.is_some() && base.is_none() {
        return Err("female pane art requires base pane art");
    }
    let female = female.or_else(|| def.female.as_ref().and(base));
    Ok(base
        .into_iter()
        .map(|views| (false, views))
        .chain(
            female
                .into_iter()
                .chain(carrying)
                .map(|views| (true, views)),
        )
        .collect())
}

fn look_art<'a>(
    def: &'a SpriteDef,
    sprite: &Sprite,
) -> Result<Vec<(bool, LookArt<'a>)>, &'static str> {
    let base = LookArt {
        frames: &def.frames,
        fine: &def.fine_frames,
        size: (sprite.width, sprite.height),
    };
    let female = alternate_art(
        def.female_frames.as_deref(),
        def.female_fine_frames.as_deref(),
        base.frames.len(),
    )?
    .or_else(|| def.female.as_ref().map(|_| base));
    let carrying = alternate_art(
        def.carrying_frames.as_deref(),
        def.carrying_fine_frames.as_deref(),
        base.frames.len(),
    )?;
    if let Some(carrying) = carrying
        && female.is_none_or(|f| f.size != carrying.size)
    {
        return Err("carrying_frames require a female look and must match its size");
    }
    Ok(std::iter::once((false, base))
        .chain(female.into_iter().chain(carrying).map(|art| (true, art)))
        .collect())
}

fn looks(d: &SpeciesDef, sprite: &Sprite) -> Result<Looks, &'static str> {
    let wild = MorphDef {
        name: "wild".to_owned(),
        colours: BTreeMap::new(),
    };
    let (defs, wildtype, palette) = match &d.genetics {
        Some(g) => {
            let find = |name: &str| g.morph.iter().position(|m| m.name == name);
            let wildtype = find(&g.wildtype).ok_or("genetics.wildtype must name a morph")?;
            let palette = find(&g.sprite).ok_or("genetics.sprite must name a morph")?;
            if !g.morph[palette].colours.is_empty() {
                return Err("the sprite's morph takes the sprite's colours");
            }
            (g.morph.iter().collect::<Vec<_>>(), wildtype, palette)
        }
        None => (vec![&wild], 0, 0),
    };
    if defs.is_empty() || defs.len() > MAX_MORPHS {
        return Err("a species has 1..=8 morphs");
    }
    for (i, m) in defs.iter().enumerate() {
        if m.name.is_empty() || defs[..i].iter().any(|o| o.name == m.name) {
            return Err("morph names must be unique and not empty");
        }
    }
    let base = colour_key(&d.sprite.colours)?;
    let recolour = |key: &mut BTreeMap<char, [u8; 4]>,
                    over: &BTreeMap<String, String>|
     -> Result<(), &'static str> {
        for (c, rgba) in colour_key(over)? {
            let slot = key
                .get_mut(&c)
                .ok_or("morph and female colours must replace a sprite colour")?;
            *slot = rgba;
        }
        Ok(())
    };
    let art = look_art(&d.sprite, sprite)?;
    let mut looks = Vec::with_capacity(defs.len() * art.len());
    let mut morph_icons = Vec::with_capacity(defs.len());
    for (female, art) in art {
        for (i, m) in defs.iter().enumerate() {
            let mut key = base.clone();
            recolour(&mut key, &m.colours)?;
            if !female {
                morph_icons.push(Icon {
                    width: sprite.icon.width,
                    height: sprite.icon.height,
                    pixels: texels(&d.sprite.icon, sprite.icon.width, &key)?,
                });
            }
            if female && let Some(f) = &d.sprite.female {
                recolour(&mut key, f)?;
            }
            let (w, h) = art.size;
            looks.push(Look {
                // At most MAX_MORPHS.
                morph: u8::try_from(i).unwrap_or(0),
                female,
                size: art.size,
                frames: decode_frames(art.frames, (w, h), &key)?,
                fine_frames: decode_frames(art.fine, (w * 2, h * 2), &key)?,
            });
        }
    }
    let mut pane_looks = Vec::new();
    for (female, views) in pane_art(&d.sprite, sprite.frames.len())? {
        for (i, m) in defs.iter().enumerate() {
            let mut key = base.clone();
            recolour(&mut key, &m.colours)?;
            if female && let Some(f) = &d.sprite.female {
                recolour(&mut key, f)?;
            }
            for art in views {
                let (w, h) = art.size;
                pane_looks.push(Look {
                    morph: u8::try_from(i).unwrap_or(0),
                    female,
                    size: art.size,
                    frames: decode_frames(art.frames, (w, h), &key)?,
                    fine_frames: decode_frames(art.fine, (w * 2, h * 2), &key)?,
                });
            }
        }
    }
    let index = |i: usize| u8::try_from(i).unwrap_or(0);
    Ok((
        defs.iter().map(|m| m.name.clone()).collect(),
        index(wildtype),
        index(palette),
        looks,
        pane_looks,
        morph_icons,
    ))
}

/// A colour key: one character to an opaque colour.
fn colour_key(colours: &BTreeMap<String, String>) -> Result<BTreeMap<char, [u8; 4]>, &'static str> {
    let mut key = BTreeMap::new();
    for (k, v) in colours {
        let mut chars = k.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Err("sprite colour keys must be one character");
        };
        if c == '.' {
            return Err("'.' is transparent and can't be a colour key");
        }
        let rgb = crate::material::parse_colour(v).ok_or("sprite colours must be \"#rrggbb\"")?;
        key.insert(c, [rgb[0], rgb[1], rgb[2], 255]);
    }
    Ok(key)
}

/// Turns character rows into RGBA frames.
pub(crate) fn sprite(def: &SpriteDef) -> Result<Sprite, &'static str> {
    sprite_within(def, MAX_SPRITE_SIDE)
}

/// [`sprite`] with sides of up to `max_side` texels.
pub(crate) fn sprite_within(def: &SpriteDef, max_side: usize) -> Result<Sprite, &'static str> {
    let key = colour_key(&def.colours)?;
    let (width, height) = frame_size(&def.frames, max_side)?;
    if def.fine_frames.is_empty() {
        return Err("a sprite needs fine_frames: every pose again at twice the width and height");
    }
    if def.fine_frames.len() != def.frames.len() {
        return Err("fine_frames must have one pose for each of frames");
    }
    let frames = decode_frames(&def.frames, (width, height), &key)?;
    let fine_frames = decode_frames(&def.fine_frames, (width * 2, height * 2), &key)?;
    let icon_height = def.icon.len();
    let icon_width = def.icon.first().map_or(0, |r| r.chars().count());
    if !(1..=MAX_ICON_SIDE).contains(&icon_width) || !(1..=MAX_ICON_SIDE).contains(&icon_height) {
        return Err("icon sides must be 1..=8 pixels");
    }
    let icon = Icon {
        width: icon_width,
        height: icon_height,
        pixels: texels(&def.icon, icon_width, &key)?,
    };
    Ok(Sprite {
        width,
        height,
        frames,
        fine_frames,
        icon,
    })
}

fn frame_size(frames: &[Vec<String>], max_side: usize) -> Result<(usize, usize), &'static str> {
    let first = frames.first().ok_or("a sprite needs at least one frame")?;
    let height = first.len();
    let width = first.first().map_or(0, |r| r.chars().count());
    if !(2..=max_side).contains(&width) || !(2..=max_side).contains(&height) {
        return Err(if max_side == MAX_SPRITE_SIDE {
            "sprite sides must be 2..=64 texels"
        } else {
            "device sprite sides must be 2..=128 texels"
        });
    }
    if width % TEXELS_PER_CELL != 0 || height % TEXELS_PER_CELL != 0 {
        return Err("sprite sides must be even (two texels per cell)");
    }
    Ok((width, height))
}

fn decode_frames(
    frames: &[Vec<String>],
    (w, h): (usize, usize),
    key: &BTreeMap<char, [u8; 4]>,
) -> Result<Vec<Vec<[u8; 4]>>, &'static str> {
    frames
        .iter()
        .map(|rows| {
            if rows.len() != h {
                return Err("every frame must be as tall as the first (fine frames twice it)");
            }
            texels(rows, w, key)
        })
        .collect()
}

/// Rows of `width` keyed characters as RGBA texels.
fn texels(
    rows: &[String],
    width: usize,
    key: &BTreeMap<char, [u8; 4]>,
) -> Result<Vec<[u8; 4]>, &'static str> {
    let mut out = Vec::with_capacity(width * rows.len());
    for row in rows {
        if row.chars().count() != width {
            return Err("every sprite row must be the same width");
        }
        for c in row.chars() {
            out.push(match c {
                '.' => [0; 4],
                c => *key
                    .get(&c)
                    .ok_or("sprite uses a character with no colour")?,
            });
        }
    }
    Ok(out)
}

/// The commonest opaque colour of the first frame (the first one wins a
/// tie).
fn main_colour(sprite: &Sprite) -> [u8; 3] {
    let mut counts: Vec<([u8; 4], usize)> = Vec::new();
    for t in sprite.frames.first().into_iter().flatten() {
        if t[3] == 0 {
            continue;
        }
        match counts.iter_mut().find(|(c, _)| c == t) {
            Some((_, n)) => *n += 1,
            None => counts.push((*t, 1)),
        }
    }
    let mut best = ([0x80, 0x80, 0x80, 255], 0);
    for &(c, n) in &counts {
        if n > best.1 {
            best = (c, n);
        }
    }
    [best.0[0], best.0[1], best.0[2]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn materials() -> MaterialTable {
        MaterialTable::builtin().unwrap()
    }

    const OK: &str = r##"
        id = 9
        name = "test_fish"
        scientific_name = "Piscis fictus"
        description = "A small fish for species tests."
        zone = "mid"
        depth = [0.2, 0.6]
        min_depth = 10
        temperament = "peaceful"
        length_cm = 1.0
        lifespan_days = 100
        maturity_days = 10
        speed = 2.0
        max_speed = 4.0
        diet = ["flake_food"]
        [sprite]
        colours = { a = "#102030", b = "#405060" }
        frames = [
            ["aabbaa", "aabbaa", ".aa...", ".aa..."],
            ["aabbaa", "aabbaa", "aa..aa", "aa..aa"],
        ]
        icon = ["aab", "a.a"]
        fine_frames = [
            ["aaaabbbbaaaa", "aaaabbbbaaaa", "aaaabbbbaaaa", "aaaabbbbaaaa",
             ".aaaa.......", ".aaaa.......", ".aaaa.......", ".aaaa......."],
            ["aaaabbbbaaaa", "aaaabbbbaaaa", "aaaabbbbaaaa", "aaaabbbbaaaa",
             "aaaa....aaaa", "aaaa....aaaa", "aaaa....aaaa", "aaaa....aaaa"],
        ]
    "##;

    #[test]
    fn morph_icons_recolour_the_base_icon() {
        let table = SpeciesTable::builtin_for(&materials()).unwrap();
        let shrimp = table.get(table.id("cherry_shrimp").unwrap()).unwrap();
        let red = shrimp.morph_icon(0);
        let blue = shrimp.morph_icon(2);
        assert_eq!(shrimp.morph_icons.len(), shrimp.morphs.len());
        assert_eq!(red, &shrimp.sprite.icon);
        assert_ne!(red, blue);
        assert_eq!((blue.width, blue.height), (red.width, red.height));
        // The first body pixel uses the same colour key in both icons.
        assert_eq!(blue.pixels[3], [0x2a, 0x4f, 0xa8, 255]);
        assert!(
            blue.pixels
                .iter()
                .zip(&red.pixels)
                .all(|(b, r)| b[3] == r[3])
        );

        let neon = table.get(table.id("neon_tetra").unwrap()).unwrap();
        assert_eq!(neon.morph_icons.len(), 1);
        assert_eq!(neon.morph_icon(0), &neon.sprite.icon);
        assert_eq!(neon.morph_icon(1), &neon.sprite.icon);
    }

    #[test]
    fn builtin_species_have_card_text() {
        let materials = materials();
        let table = SpeciesTable::builtin_for(&materials).unwrap();
        for species in table.iter() {
            assert!(
                !species.scientific_name.trim().is_empty(),
                "{}",
                species.name
            );
            assert!(!species.description.trim().is_empty(), "{}", species.name);
            assert!(
                !species.describe_diet(&materials).is_empty(),
                "{}",
                species.name
            );
            assert!(!species.describe_behaviour().is_empty(), "{}", species.name);
            assert!(species.describe_size().ends_with(" cm"), "{}", species.name);
            assert!(
                !species.describe_requirements().is_empty(),
                "{}",
                species.name
            );
        }
    }

    #[test]
    fn blank_card_metadata_is_invalid() {
        let materials = materials();
        for (field, value, expected_reason) in [
            (
                "scientific_name",
                "Piscis fictus",
                "scientific_name must not be empty",
            ),
            (
                "description",
                "A small fish for species tests.",
                "description must not be empty",
            ),
        ] {
            for blank in ["", "   \\t"] {
                let source = OK.replace(
                    &format!("{field} = \"{value}\""),
                    &format!("{field} = \"{blank}\""),
                );
                assert!(matches!(
                    SpeciesTable::from_toml_sources(&[&source], &materials),
                    Err(SpeciesError::Invalid { reason, .. }) if reason == expected_reason
                ));
            }
            let missing = OK.replace(&format!("{field} = \"{value}\""), "");
            assert_ne!(missing, OK, "{field} not in template");
            assert!(matches!(
                SpeciesTable::from_toml_sources(&[&missing], &materials),
                Err(SpeciesError::Parse { .. })
            ));
        }
    }

    #[test]
    fn species_cards_describe_simulation_traits() {
        let materials = materials();
        let table = SpeciesTable::builtin_for(&materials).unwrap();
        for (name, diet, behaviour, requirements) in [
            (
                "neon_tetra",
                "flake food, bloodworm, brine shrimp",
                "schooling, mid-water swimmer, egg layer",
                "min depth 12 cm",
            ),
            (
                "betta",
                "flake food, bloodworm, brine shrimp, sinking pellet, prey up to 2.5 cm",
                "territorial, surface swimmer, egg layer",
                "min depth 16 cm, needs surface air, territory 15 cm",
            ),
            (
                "kuhli_loach",
                "sinking pellet, bloodworm, brine shrimp",
                "shoaling, bottom dweller, burrows, nocturnal, egg layer",
                "min depth 6 cm",
            ),
            (
                "cherry_shrimp",
                "detritus, algae wafer, sinking pellet, flake food, algae",
                "peaceful, bottom dweller, hops, livebearer",
                "min depth 6 cm",
            ),
            (
                "live_bloodworm",
                "none (live food)",
                "live food, bottom dweller",
                "min depth 2 cm",
            ),
            (
                "blinker",
                "flake food, sinking pellet, bloodworm, brine shrimp, algae wafer, detritus, dead plant, algae, corpses, prey up to 1.5 cm",
                "peaceful, mid-water swimmer, glows at night",
                "min depth 24 cm",
            ),
        ] {
            let species = table.get(table.id(name).unwrap()).unwrap();
            assert_eq!(species.describe_diet(&materials), diet, "{name}");
            assert_eq!(species.describe_behaviour(), behaviour, "{name}");
            assert_eq!(species.describe_requirements(), requirements, "{name}");
        }
    }

    #[test]
    fn species_card_formats_half_centimetre_depth_and_empty_diet() {
        let materials = materials();
        let source = OK
            .replace("min_depth = 10", "min_depth = 11")
            .replace("diet = [\"flake_food\"]", "diet = []");
        let table = SpeciesTable::from_toml_sources(&[&source], &materials).unwrap();
        let species = table.iter().next().unwrap();
        assert_eq!(species.describe_requirements(), "min depth 5.5 cm");
        assert_eq!(species.describe_diet(&materials), "none");
    }

    #[test]
    fn species_card_sizes_name_both_sexes_only_where_they_differ() {
        let table = SpeciesTable::builtin_for(&materials()).unwrap();
        let size = |name: &str| {
            table
                .iter()
                .find(|s| s.name == name)
                .unwrap()
                .describe_size()
        };
        assert_eq!(size("guppy"), "male 3 cm, female 4.5 cm");
        assert_eq!(size("neon_tetra"), "3.5 cm");
    }

    #[test]
    fn shy_defaults_to_false_and_requires_a_boolean() {
        let m = materials();
        let species = |source: &str| SpeciesTable::from_toml_sources(&[source], &m);
        assert!(!species(OK).unwrap().get(SpeciesId(9)).unwrap().shy);
        for (value, expected) in [("true", true), ("false", false)] {
            let source = OK.replace("min_depth = 10", &format!("min_depth = 10\nshy = {value}"));
            assert_eq!(
                species(&source).unwrap().get(SpeciesId(9)).unwrap().shy,
                expected
            );
        }
        let bad = OK.replace("min_depth = 10", "min_depth = 10\nshy = 1");
        assert!(species(&bad).is_err());
    }

    #[test]
    fn skittish_defaults_to_false_and_requires_a_bottom_hopper() {
        let m = materials();
        let parse = |zone: &str, fields: &str| {
            let source = OK
                .replace("zone = \"mid\"", &format!("zone = \"{zone}\""))
                .replace("min_depth = 10", &format!("min_depth = 10\n{fields}"));
            SpeciesTable::from_toml_sources(&[&source], &m)
        };
        for (zone, fields, expected) in [
            ("mid", "", false),
            ("mid", "skittish = false", false),
            ("bottom", "hop_every = 5.0\nskittish = true", true),
        ] {
            let table = parse(zone, fields).unwrap();
            assert_eq!(table.get(SpeciesId(9)).unwrap().skittish, expected);
        }
        assert!(parse("bottom", "hop_every = 5.0\nskittish = 1").is_err());
        for (zone, fields) in [
            ("mid", "hop_every = 5.0\nskittish = true"),
            ("bottom", "skittish = true"),
            ("bottom", "hop_every = 5.0\nskittish = true\nshy = true"),
            ("bottom", "hop_every = 5.0\nskittish = true\nprey_cm = 0.1"),
        ] {
            assert!(matches!(
                parse(zone, fields),
                Err(SpeciesError::Invalid { reason, .. }) if reason.contains("skittish")
            ));
        }
    }

    #[test]
    fn curious_defaults_to_false_and_cannot_be_combined_with_shy() {
        let m = materials();
        let species = |source: &str| SpeciesTable::from_toml_sources(&[source], &m);
        assert!(!species(OK).unwrap().get(SpeciesId(9)).unwrap().curious);
        let parse =
            |fields| species(&OK.replace("min_depth = 10", &format!("min_depth = 10\n{fields}")));
        for (fields, expected) in [("curious = true", true), ("curious = false", false)] {
            assert_eq!(
                parse(fields).unwrap().get(SpeciesId(9)).unwrap().curious,
                expected
            );
        }
        assert!(parse("curious = 1").is_err());
        assert!(matches!(
            parse("curious = true\nshy = true"),
            Err(SpeciesError::Invalid { reason, .. }) if reason.contains("shy and curious")
        ));
    }

    #[test]
    fn parses_shoaling_temperament() {
        let source = OK.replace("temperament = \"peaceful\"", "temperament = \"shoaling\"");
        let table = SpeciesTable::from_toml_sources(&[&source], &materials()).unwrap();
        assert_eq!(
            table.get(SpeciesId(9)).unwrap().temperament,
            Temperament::Shoaling
        );
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn builtin_species_load() {
        let m = materials();
        let t = SpeciesTable::builtin_for(&m).unwrap();
        assert_eq!(t.len(), 28);
        for name in [
            "neon_tetra",
            "corydoras",
            "betta",
            "nerite",
            "cherry_shrimp",
            "amano_shrimp",
            "thai_micro_crab",
            "honey_gourami",
            "guppy",
            "harlequin_rasbora",
            "otocinclus",
        ] {
            let s = t.get(t.id(name).unwrap()).unwrap();
            assert!(!s.diet.is_empty(), "{name} eats something");
            assert!(s.sprite.frames.len() >= 2, "{name} animates");
            let icon = &s.sprite.icon;
            assert!(icon.pixels.iter().any(|p| p[3] > 0), "{name} has an icon");
            let (w, h) = s.size();
            // The betta's halfmoon fins spread to 20 cells.
            let most = if name == "betta" { 20 } else { 16 };
            assert!(w <= most && h <= 16, "{name} is at most {most}x16 cells");
        }
        // Between them they eat every T5 food.
        for food in ["flake_food", "sinking_pellet", "bloodworm", "algae_wafer"] {
            let id = m.id(food).unwrap();
            assert!(t.iter().any(|s| s.eats(id)), "nobody eats {food}");
        }
        // Live bloodworms are live food counting as frozen bloodworms, eaten
        // by every species that eats those, and not stocked.
        let worm = t.get(t.id("live_bloodworm").unwrap()).unwrap();
        assert!(worm.live_food && !worm.stocked() && !worm.cheat_only);
        assert_eq!(worm.food_as, m.id("bloodworm"));
        assert!(worm.breeding.is_none() && worm.diet.is_empty());
        // Live food lives on the bed: it never rises for air or suffocates.
        assert!(!worm.breathes_air && worm.air_tolerance_seconds == 0);
        assert_eq!(worm.zone, Zone::Bottom);
        assert!((1.0..=2.0).contains(&worm.length_cm));
        let shrimp = t.get(t.id("live_brine_shrimp").unwrap()).unwrap();
        assert!(shrimp.live_food && !shrimp.stocked() && !shrimp.cheat_only);
        assert_eq!(shrimp.food_as, m.id("brine_shrimp"));
        assert!(shrimp.breeding.is_none() && shrimp.diet.is_empty());
        assert_eq!(shrimp.zone, Zone::Mid);
        assert_eq!(t.iter().filter(|s| s.live_food).count(), 2);
        let betta = t.get(t.id("betta").unwrap()).unwrap();
        assert!(betta.breathes_air);
        assert_eq!(betta.zone, Zone::Surface);
        // Shrimp walk the bottom and hop; the crab crawls and filter-feeds.
        for name in ["cherry_shrimp", "amano_shrimp"] {
            let s = t.get(t.id(name).unwrap()).unwrap();
            assert_eq!(s.zone, Zone::Bottom);
            assert!(s.hop_every.is_some(), "{name} hops");
            assert!(s.grazes_algae, "{name} grazes algae");
        }
        let crab = t.get(t.id("thai_micro_crab").unwrap()).unwrap();
        assert_eq!(
            (crab.zone, crab.reach, crab.size()),
            (Zone::Surfaces, 2, (3, 3))
        );
        // Every crawler's body is odd on both sides, so it stays on whole
        // cells after a quarter turn.
        for s in t.iter().filter(|s| s.zone == Zone::Surfaces) {
            let (w, h) = s.size();
            assert!(w % 2 == 1 && h % 2 == 1, "{} has even sides", s.name);
        }
        // The honey gourami breathes air like the betta, slower and over a
        // deeper band; the harlequin schools and the otocinclus crawls and
        // grazes.
        let gourami = t.get(t.id("honey_gourami").unwrap()).unwrap();
        assert!(gourami.breathes_air);
        assert_eq!(gourami.zone, Zone::Surface);
        assert!(gourami.speed < betta.speed && gourami.depth[1] > betta.depth[1]);
        // Frogs need air far sooner than the labyrinth fish.
        for frog in ["african_dwarf_frog", "common_frog"] {
            let frog = t.get(t.id(frog).unwrap()).unwrap();
            assert!(frog.breath_interval_seconds < gourami.breath_interval_seconds);
            assert!(frog.breath_interval_seconds < betta.breath_interval_seconds);
            assert!(frog.air_tolerance_seconds * 4 <= gourami.air_tolerance_seconds);
            assert!(frog.air_tolerance_seconds * 4 <= betta.air_tolerance_seconds);
        }
        let guppy = t.get(t.id("guppy").unwrap()).unwrap();
        assert_eq!(guppy.temperament, Temperament::Shoaling);
        let rasbora = t.get(t.id("harlequin_rasbora").unwrap()).unwrap();
        assert_eq!(
            (rasbora.zone, rasbora.temperament),
            (Zone::Mid, Temperament::Schooling)
        );
        let oto = t.get(t.id("otocinclus").unwrap()).unwrap();
        assert_eq!((oto.zone, oto.size()), (Zone::Surfaces, (7, 3)));
        assert!(oto.grazes_algae);
    }

    /// Species the owner chose to leave without a `[needs]` table (#437). A
    /// new species that is not listed here must have one, so a future
    /// species added without needs fails this test. Empty: every shipped
    /// species has needs, the live food (Shelter only) and the cheat-only
    /// creatures included.
    const WITHOUT_NEEDS: &[&str] = &[];

    /// The needs every shipped species weights (#437), in the order of
    /// [`Need`]'s variants. Weights are in each species' own file; this
    /// pins which needs a species has, so adding or dropping one is a
    /// deliberate change here too. Left out on purpose: live food has no
    /// Hunger (worms burrow, brine shrimp flee to cover: Shelter only);
    /// corydoras and kuhli loach have no Space (bottom dwellers).
    const SPECIES_NEEDS: &[(&str, &[crate::Need])] = {
        use crate::Need::{Air, Breeding, Home, Hunger, Shelter, Social, Space, Territory};
        &[
            ("african_dwarf_frog", &[Hunger, Air, Breeding]),
            ("amano_shrimp", &[Hunger, Shelter]),
            ("angelfish", &[Hunger, Territory, Space, Breeding]),
            ("axolotl", &[Hunger, Shelter, Air, Breeding]),
            ("betta", &[Hunger, Territory, Air, Space, Breeding]),
            ("blinker", &[Hunger, Space]),
            ("bristlenose_pleco", &[Hunger, Shelter, Breeding]),
            ("cherry_shrimp", &[Hunger, Shelter, Breeding]),
            ("common_frog", &[Hunger, Air]),
            ("common_goldfish", &[Hunger, Social, Space, Breeding]),
            ("corydoras", &[Hunger, Social, Breeding]),
            ("fancy_goldfish", &[Hunger, Space, Breeding]),
            ("flowerhorn", &[Hunger, Territory, Space]),
            ("guppy", &[Hunger, Social, Space, Breeding]),
            ("harlequin_rasbora", &[Hunger, Social, Space, Breeding]),
            ("home_owning_crab", &[Hunger, Home]),
            ("honey_gourami", &[Hunger, Shelter, Air, Space, Breeding]),
            ("kuhli_loach", &[Hunger, Social, Shelter, Breeding]),
            ("live_bloodworm", &[Shelter]),
            ("live_brine_shrimp", &[Shelter]),
            ("medical_crab", &[Hunger, Shelter]),
            ("mystery_snail", &[Hunger]),
            ("neon_tetra", &[Hunger, Social, Space, Breeding]),
            ("nerite", &[Hunger]),
            ("otocinclus", &[Hunger, Social, Breeding]),
            ("pea_puffer", &[Hunger, Territory, Space, Breeding]),
            ("ramshorn_snail", &[Hunger, Breeding]),
            ("thai_micro_crab", &[Hunger, Shelter]),
        ]
    };

    /// Every species file in `assets/species` is in the catalogue and has
    /// individual needs, bar the explicit exceptions in [`WITHOUT_NEEDS`]
    /// (#437's catalogue reconciliation).
    #[test]
    fn every_shipped_species_has_needs() {
        let m = materials();
        let t = SpeciesTable::builtin_for(&m).unwrap();
        // Each file on disk is built in (a species added without being
        // listed in BUILTIN would otherwise be skipped by the checks below).
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/species");
        let mut files: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
            .collect();
        files.sort();
        let mut names: Vec<_> = t.iter().map(|s| s.name.clone()).collect();
        names.sort();
        assert_eq!(files, names, "every species file is built in, and back");
        for name in WITHOUT_NEEDS {
            assert!(names.contains(&(*name).to_owned()), "{name} is a species");
        }
        for s in t.iter() {
            let exempt = WITHOUT_NEEDS.contains(&s.name.as_str());
            assert_eq!(
                s.needs.is_none(),
                exempt,
                "{}: needs are required unless listed in WITHOUT_NEEDS",
                s.name
            );
        }
        // The pinned table covers exactly the catalogue and matches each
        // species' weights.
        let mut pinned: Vec<_> = SPECIES_NEEDS.iter().map(|(n, _)| (*n).to_owned()).collect();
        pinned.sort();
        let expected: Vec<_> = names
            .iter()
            .filter(|n| !WITHOUT_NEEDS.contains(&n.as_str()))
            .cloned()
            .collect();
        assert_eq!(pinned, expected, "SPECIES_NEEDS lists every species");
        for &(name, needs) in SPECIES_NEEDS {
            let w = t.get(t.id(name).unwrap()).unwrap().needs.unwrap();
            for need in [
                crate::Need::Hunger,
                crate::Need::Social,
                crate::Need::Shelter,
                crate::Need::Territory,
                crate::Need::Air,
                crate::Need::Home,
                crate::Need::Space,
                crate::Need::Breeding,
            ] {
                assert_eq!(w.supports(need), needs.contains(&need), "{name}: {need:?}");
            }
        }
        // The cheat-only and live-food species keep their specialities.
        for name in ["blinker", "medical_crab"] {
            assert!(t.get(t.id(name).unwrap()).unwrap().cheat_only);
        }
        for name in ["live_bloodworm", "live_brine_shrimp"] {
            let w = t.get(t.id(name).unwrap()).unwrap().needs.unwrap();
            assert_eq!((w.hunger, w.shelter > 0), (0, true), "{name}");
        }
    }

    /// The cheat-only crabs (SPEC §2.5): peaceful bottom walkers that never
    /// breed, eat everything edible that isn't alive and leave far more
    /// waste than any stocked species; the home owner plants a carpet.
    #[test]
    fn the_cheat_only_crabs() {
        let m = materials();
        let t = SpeciesTable::builtin_for(&m).unwrap();
        let get = |name| t.get(t.id(name).unwrap()).unwrap();
        let crabs = [get("medical_crab"), get("home_owning_crab")];
        // Everything edible that isn't alive (and not waste, which would
        // cancel their bioload).
        let foods = [
            "flake_food",
            "sinking_pellet",
            "bloodworm",
            "algae_wafer",
            "detritus",
            "dead_plant",
        ];
        let never = ["leaf", "stem", "root", "runner", "seed", "cutting", "waste"];
        let stocked_bioload = t
            .iter()
            .filter(|s| !s.cheat_only)
            .map(Species::bioload)
            .fold(0.0, f32::max);
        for crab in crabs {
            assert!(crab.cheat_only && crab.breeding.is_none(), "{}", crab.name);
            assert_eq!(
                (crab.zone, crab.temperament, crab.size()),
                (Zone::Bottom, Temperament::Peaceful, (6, 7))
            );
            for food in foods {
                assert!(crab.eats(m.id(food).unwrap()), "{} eats {food}", crab.name);
            }
            for food in never {
                assert!(!crab.eats(m.id(food).unwrap()), "{} eats {food}", crab.name);
            }
            assert!(crab.grazes_algae && crab.eats_corpses);
            assert!(crab.bioload() >= 10.0 * stocked_bioload.max(1.0));
        }
        assert_eq!(crabs[0].home_carpet, None);
        assert_eq!(crabs[1].home_carpet.as_deref(), Some("dwarf_hairgrass"));
    }

    /// The cheat-only blinker (SPEC §2.5): a 15 cm goldfish-like mid-water
    /// swimmer, the only species bigger than 16 cells and the only one
    /// that glows. It eats fry and the smallest invertebrates but no adult
    /// of the small schooling fish, and leaves the most waste.
    #[test]
    fn the_cheat_only_blinker() {
        let m = materials();
        let t = SpeciesTable::builtin_for(&m).unwrap();
        let get = |name| t.get(t.id(name).unwrap()).unwrap();
        let blinker = get("blinker");
        assert!(blinker.cheat_only && blinker.breeding.is_none());
        assert_eq!(
            (blinker.zone, blinker.temperament, blinker.size()),
            (Zone::Mid, Temperament::Peaceful, (30, 22))
        );
        assert_eq!((blinker.sprite.width, blinker.sprite.height), (60, 44));
        assert!(blinker.sprite.width <= MAX_SPRITE_SIDE);
        assert!((blinker.length_cm - 15.0).abs() < f32::EPSILON);
        assert_eq!(blinker.sprite.frames.len(), 4);
        // It needs more water than it is tall.
        assert!(blinker.min_depth >= 2 * blinker.size().1);
        assert!(blinker.grazes_algae);
        for food in [
            "flake_food",
            "sinking_pellet",
            "bloodworm",
            "algae_wafer",
            "detritus",
            "dead_plant",
        ] {
            assert!(blinker.eats(m.id(food).unwrap()), "eats {food}");
        }
        for food in ["leaf", "stem", "root", "waste"] {
            assert!(!blinker.eats(m.id(food).unwrap()), "eats {food}");
        }
        assert!(blinker.eats_corpses);
        // Prey: the micro crab, but no adult schooler or cherry shrimp.
        let prey = blinker.prey_cm.unwrap();
        assert!(get("thai_micro_crab").length_cm <= prey);
        for name in ["neon_tetra", "harlequin_rasbora", "cherry_shrimp", "guppy"] {
            assert!(get(name).length_cm > prey, "eats adult {name}");
        }
        // The heaviest bioload of all.
        assert!(
            t.iter()
                .filter(|s| s.id != blinker.id)
                .all(|s| s.bioload() < blinker.bioload())
        );
        // It alone glows: green, pulsing, eye whites bright, pupils dark.
        let glow = blinker.glow.as_ref().unwrap();
        assert_eq!(glow.colour, [0x7c, 0xff, 0x4f]);
        assert!((glow.strength - 0.35).abs() < f32::EPSILON && glow.pulse);
        assert_eq!(glow.eyes, [[0xe9, 0xf5, 0xfc], [0xa9, 0xca, 0xdd]]);
        assert_eq!(glow.unlit, [[0x14, 0x14, 0x14]]);
        assert_eq!(t.iter().filter(|s| s.glow.is_some()).count(), 1);
        // Its outline is a dark shade of its orange, not near-black.
        let outline = [0x8a, 0x42, 0x16];
        assert!(blinker.sprite.frames[0].iter().any(|t| t[..3] == outline));
    }

    #[test]
    fn glow_is_optional_and_checked() {
        let m = materials();
        let with = |glow: &str| OK.replacen("[sprite]", &format!("{glow}\n[sprite]"), 1);
        let plain = SpeciesTable::from_toml_sources(&[OK], &m).unwrap();
        assert_eq!(plain.iter().next().unwrap().glow, None);
        let lit = with(
            r##"[glow]
            colour = "#7cff4f"
            strength = 0.5
            eyes = ["b"]
            unlit = ["a"]"##,
        );
        let t = SpeciesTable::from_toml_sources(&[&lit], &m).unwrap();
        let glow = t.iter().next().unwrap().glow.clone().unwrap();
        assert_eq!(
            glow,
            Glow {
                colour: [0x7c, 0xff, 0x4f],
                strength: 0.5,
                pulse: false,
                eyes: vec![[0x40, 0x50, 0x60]],
                unlit: vec![[0x10, 0x20, 0x30]],
            }
        );
        for bad in [
            r#"colour = "green"
            strength = 0.5"#,
            r##"colour = "#7cff4f"
            strength = 0.0"##,
            r##"colour = "#7cff4f"
            strength = 1.5"##,
            r##"colour = "#7cff4f"
            strength = nan"##,
            r##"colour = "#7cff4f"
            strength = 0.5
            eyes = ["z"]"##,
            r##"colour = "#7cff4f"
            strength = 0.5
            unlit = ["ab"]"##,
            r##"colour = "#7cff4f"
            strength = 0.5
            halo = 3"##,
            "strength = 0.5",
        ] {
            let src = with(&format!("[glow]\n{bad}"));
            assert!(
                SpeciesTable::from_toml_sources(&[&src], &m).is_err(),
                "accepted {bad}"
            );
        }
    }

    #[test]
    fn sheen_is_optional_and_checked() {
        let materials = materials();
        let with = |sheen: &str| OK.replacen("[sprite]", &format!("[sheen]\n{sheen}\n[sprite]"), 1);
        let plain = SpeciesTable::from_toml_sources(&[OK], &materials).unwrap();
        assert_eq!(plain.iter().next().unwrap().sheen, None);
        let lit = with("tint = \"#a2edff\"\nstrength = 0.5");
        let table = SpeciesTable::from_toml_sources(&[&lit], &materials).unwrap();
        assert_eq!(
            table.iter().next().unwrap().sheen,
            Some(Sheen {
                tint: [0xa2, 0xed, 0xff],
                strength: 0.5
            })
        );
        for bad in [
            "tint = \"cyan\"\nstrength = 0.5",
            "tint = \"#a2edff\"\nstrength = 0.0",
            "tint = \"#a2edff\"\nstrength = 1.5",
            "tint = \"#a2edff\"\nstrength = nan",
            "tint = \"#a2edff\"\nstrength = 0.5\nmask = \"stripe\"",
            "strength = 0.5",
        ] {
            assert!(
                SpeciesTable::from_toml_sources(&[&with(bad)], &materials).is_err(),
                "accepted {bad}"
            );
        }
        let built_in = SpeciesTable::builtin_for(&materials).unwrap();
        let mut reflective: Vec<_> = built_in
            .iter()
            .filter(|s| s.sheen.is_some())
            .map(|s| s.name.as_str())
            .collect();
        reflective.sort_unstable();
        assert_eq!(
            reflective,
            ["angelfish", "guppy", "harlequin_rasbora", "neon_tetra"]
        );
    }

    /// Sprites up to [`MAX_SPRITE_SIDE`] texels a side load (the blinker is
    /// 60), and one texel pair more is refused.
    #[test]
    fn sprites_may_be_up_to_the_largest_side() {
        let m = materials();
        let sized = |side: usize| {
            let row = format!("\"{}\"", "a".repeat(side));
            let fine = format!("\"{}\"", "a".repeat(side * 2));
            let rows = |r: &str, n: usize| vec![r; n].join(", ");
            format!(
                r##"
                id = 9
                name = "big"
                scientific_name = "Piscis magnus"
                description = "A fish with a large sprite."
                zone = "mid"
                depth = [0.2, 0.6]
                min_depth = 10
                temperament = "peaceful"
                length_cm = 1.0
                lifespan_days = 100
                maturity_days = 10
                speed = 2.0
                max_speed = 4.0
                diet = ["flake_food"]
                [sprite]
                colours = {{ a = "#102030" }}
                frames = [[{}]]
                icon = ["a"]
                fine_frames = [[{}]]
                "##,
                rows(&row, 2),
                rows(&fine, 4)
            )
        };
        let ok = SpeciesTable::from_toml_sources(&[&sized(MAX_SPRITE_SIDE)], &m).unwrap();
        assert_eq!(ok.iter().next().unwrap().size(), (MAX_SPRITE_SIDE / 2, 1));
        let err = SpeciesTable::from_toml_sources(&[&sized(MAX_SPRITE_SIDE + 2)], &m).unwrap_err();
        assert!(err.to_string().contains("2..=64"), "{err}");
    }

    /// The fish at [`CELLS_PER_CM`]: a male guppy's body is the shortest
    /// (its fan tail drawn past it), then the neon and otocinclus, the
    /// harlequin and honey gourami, and the betta the longest and deepest.
    #[test]
    fn fish_are_sized_to_scale() {
        let t = SpeciesTable::builtin_for(&materials()).unwrap();
        let get = |name| t.get(t.id(name).unwrap()).unwrap();
        // Sprite width in cm, fins included.
        #[allow(clippy::cast_precision_loss)]
        let drawn = |s: &Species| s.size().0 as f32 / CELLS_PER_CM;
        let (guppy, tetra, oto, rasbora, gourami) = (
            get("guppy"),
            get("neon_tetra"),
            get("otocinclus"),
            get("harlequin_rasbora"),
            get("honey_gourami"),
        );
        assert!(guppy.length_cm < tetra.length_cm);
        assert!(tetra.length_cm <= oto.length_cm && oto.length_cm < rasbora.length_cm);
        // Real-world ranges.
        assert!((2.5..=3.5).contains(&guppy.length_cm));
        assert!((3.5..=4.0).contains(&oto.length_cm));
        assert!((4.0..=4.5).contains(&rasbora.length_cm));
        assert!((4.0..=5.0).contains(&gourami.length_cm));
        // The guppy's fan tail adds 1–1.5 cm; the others are drawn to
        // length.
        assert!((1.0..=1.5).contains(&(drawn(guppy) - guppy.length_cm)));
        for s in [oto, rasbora, gourami] {
            assert!((drawn(s) - s.length_cm).abs() < 0.01, "{}", s.name);
        }
        assert!(rasbora.size().1 > tetra.size().1, "harlequins are deeper");
        assert!(gourami.size().1 > rasbora.size().1, "gouramis are deeper");
        // The betta: a 6–6.5 cm body with
        // halfmoon fins drawn up to 4 cm past it and tall finnage.
        let betta = get("betta");
        assert!((6.0..=6.5).contains(&betta.length_cm));
        assert!((2.0..=4.0).contains(&(drawn(betta) - betta.length_cm)));
        for s in [guppy, tetra, oto, rasbora, gourami] {
            assert!(betta.length_cm > s.length_cm, "{}", s.name);
            assert!(betta.size().1 > s.size().1, "{}", s.name);
        }
        // It needs water twice as deep as it is tall.
        assert!(betta.min_depth >= 2 * betta.size().1);
    }

    /// Real-world sizes at [`CELLS_PER_CM`]: the Thai micro crab is the
    /// smallest invertebrate, then the cherry, then the amano, each in its
    /// range, beside a neon tetra about a female cherry's size.
    #[test]
    fn invertebrates_are_sized_to_scale() {
        let t = SpeciesTable::builtin_for(&materials()).unwrap();
        let get = |name| t.get(t.id(name).unwrap()).unwrap();
        // Sprite width in cm, antennae and legs included.
        #[allow(clippy::cast_precision_loss)]
        let drawn = |s: &Species| s.size().0 as f32 / CELLS_PER_CM;
        let (crab, cherry, amano) = (
            get("thai_micro_crab"),
            get("cherry_shrimp"),
            get("amano_shrimp"),
        );
        let tetra = get("neon_tetra");
        assert!(crab.length_cm < cherry.length_cm && cherry.length_cm < amano.length_cm);
        assert!(drawn(crab) < drawn(cherry) && drawn(cherry) < drawn(amano));
        // Body lengths (the crab's carapace).
        assert!((0.5..=1.0).contains(&crab.length_cm));
        assert!((1.5..=3.5).contains(&cherry.length_cm));
        assert!((3.0..=5.0).contains(&amano.length_cm));
        assert!((3.0..=4.0).contains(&tetra.length_cm));
        // The crab's legs span 1.5–2.5 cm, two thirds of a cherry or so.
        assert!((1.5..=2.5).contains(&drawn(crab)));
        assert!(drawn(crab) < drawn(cherry));
        // Shrimp antennae add at most 1 cm past the body; the amano's are
        // the longer.
        for s in [cherry, amano] {
            let extra = drawn(s) - s.length_cm;
            assert!(
                (0.0..=1.0).contains(&extra),
                "{} antennae {extra} cm",
                s.name
            );
        }
        assert!(drawn(amano) - amano.length_cm > drawn(cherry) - cherry.length_cm);
        // Every species is drawn at the shared scale; only the betta's
        // halfmoon fins reach 4 cm past its body.
        for s in t.iter() {
            let fins = if s.name == "betta" { 4.0 } else { 1.5 };
            assert!(
                s.length_cm <= drawn(s) && drawn(s) - s.length_cm <= fins,
                "{}",
                s.name
            );
        }
    }

    /// The shrimp's swatches are their body colours, not the outline: the
    /// coarse frames keep more body than outline texels.
    #[test]
    fn shrimp_swatches_are_their_body_colours() {
        let t = SpeciesTable::builtin_for(&materials()).unwrap();
        let get = |name| t.get(t.id(name).unwrap()).unwrap();
        assert_eq!(get("cherry_shrimp").colour, [0xd4, 0x2a, 0x2e]);
        assert_eq!(get("amano_shrimp").colour, [0xb3, 0xa8, 0x8c]);
    }

    /// Cherry shrimp since #315: a 2.5 cm male, a 3 cm female and the same
    /// female berried, whose yellow-orange eggs no morph recolours.
    #[test]
    fn cherry_shrimp_sexes_and_berried_eggs() {
        const EGG: [u8; 4] = [0xf4, 0xa8, 0x30, 255];
        let t = SpeciesTable::builtin_for(&materials()).unwrap();
        let cherry = t.get(t.id("cherry_shrimp").unwrap()).unwrap();
        assert!((cherry.length_cm - 2.5).abs() < f32::EPSILON);
        assert!((cherry.length_cm_of(true) - 3.0).abs() < f32::EPSILON);
        assert_eq!(cherry.size_of(false), (6, 2));
        assert_eq!(cherry.size_of(true), (7, 2));
        for morph in 0..4 {
            let berried = &cherry.looks[cherry.look(morph, true, true)];
            let plain = &cherry.looks[cherry.look(morph, true, false)];
            assert_eq!(berried.size, plain.size, "morph {morph}");
            for (eggs, plain) in [
                (&berried.frames, &plain.frames),
                (&berried.fine_frames, &plain.fine_frames),
            ] {
                assert!(eggs.iter().flatten().any(|t| *t == EGG), "morph {morph}");
                assert!(!plain.iter().flatten().any(|t| *t == EGG), "morph {morph}");
            }
        }
        let (red, blue) = (cherry.look(0, true, true), cherry.look(2, true, true));
        assert_ne!(cherry.looks[red].frames, cherry.looks[blue].frames);
    }

    /// T9 part 2: who breeds and how, who eats whom, and the colour morphs
    /// and female looks.
    #[test]
    fn breeding_predators_and_morphs() {
        let t = SpeciesTable::builtin_for(&materials()).unwrap();
        let get = |name| t.get(t.id(name).unwrap()).unwrap();
        for name in ["guppy", "cherry_shrimp"] {
            let b = get(name).breeding.unwrap();
            assert_eq!(b.mode, BreedingMode::Livebearer, "{name}");
        }
        for name in [
            "neon_tetra",
            "corydoras",
            "betta",
            "honey_gourami",
            "harlequin_rasbora",
            "otocinclus",
        ] {
            assert_eq!(
                get(name).breeding.unwrap().mode,
                BreedingMode::Eggs,
                "{name}"
            );
        }
        for name in ["nerite", "amano_shrimp", "thai_micro_crab"] {
            assert!(get(name).breeding.is_none(), "{name}");
        }
        // Predators: the betta takes a cherry shrimp but not an amano;
        // guppies and gouramis only fry, shrimplets and crabs.
        let prey = |name| get(name).prey_cm.unwrap_or(0.0);
        assert!(prey("betta") >= get("cherry_shrimp").length_cm);
        assert!(prey("betta") < get("amano_shrimp").length_cm);
        for name in ["guppy", "honey_gourami"] {
            assert!(prey(name) < get("cherry_shrimp").length_cm, "{name}");
            assert!(prey(name) >= get("thai_micro_crab").length_cm, "{name}");
        }
        assert_eq!(prey("neon_tetra"), 0.0);
        // Cherry shrimp: the palette's red, reverting to a brown wildtype,
        // and blue and yellow; since #315 a smaller, slimmer male, a larger
        // female and a berried female, in every morph.
        let cherry = get("cherry_shrimp");
        assert_eq!(cherry.morphs, ["red", "wild", "blue", "yellow"]);
        assert_eq!((cherry.palette_morph, cherry.wildtype), (0, 1));
        assert!(cherry.dimorphic());
        assert_eq!(cherry.looks.len(), 12);
        assert_eq!(cherry.looks[0].frames, cherry.sprite.frames);
        assert_eq!(cherry.looks[0].fine_frames, cherry.sprite.fine_frames);
        let brown = &cherry.looks[usize::from(cherry.wildtype)];
        assert_ne!(brown.frames, cherry.sprite.frames);
        assert_ne!(brown.fine_frames, cherry.sprite.fine_frames);
        assert_eq!(cherry.look(2, true, true), 10);
        assert_eq!(cherry.look(2, true, false), 6);
        assert_eq!(cherry.look(2, false, true), 2);
        // Guppies: females have their own frames, in every strain.
        let guppy = get("guppy");
        assert_eq!(guppy.morphs, ["wild", "red", "blue"]);
        assert!(guppy.dimorphic());
        assert_eq!(guppy.looks.len(), 6);
        assert_eq!(
            (guppy.look(1, false, false), guppy.look(1, true, true)),
            (1, 4)
        );
        let (male, female) = (&guppy.looks[1], &guppy.looks[4]);
        assert_eq!((male.morph, male.female), (1, false));
        assert_eq!((female.morph, female.female), (1, true));
        assert_ne!(male.frames, female.frames);
        assert_eq!(female.frames.len(), guppy.sprite.frames.len());
        // Species without genetics have the one wild look.
        let tetra = get("neon_tetra");
        assert_eq!((tetra.morphs.len(), tetra.looks.len()), (1, 1));
        assert_eq!(tetra.looks[0].frames, tetra.sprite.frames);
        assert_eq!(tetra.look(5, true, true), 0);
    }

    #[test]
    fn only_an_air_breather_has_an_air_tolerance() {
        let m = materials();
        let with = |extra: &str| {
            SpeciesTable::from_toml_sources(
                &[&OK.replace("diet = [", &format!("{extra}\ndiet = ["))],
                &m,
            )
        };
        let frog = with("breathes_air = true\nair_tolerance_seconds = 180").unwrap();
        assert_eq!(frog.get(SpeciesId(9)).unwrap().air_tolerance_seconds, 180);
        assert_eq!(
            with("")
                .unwrap()
                .get(SpeciesId(9))
                .unwrap()
                .air_tolerance_seconds,
            0
        );
        for bad in [
            "breathes_air = true",
            "breathes_air = true\nair_tolerance_seconds = 10",
            "breathes_air = true\nair_tolerance_seconds = 9000",
            "air_tolerance_seconds = 180",
        ] {
            assert!(
                matches!(with(bad), Err(SpeciesError::Invalid { .. })),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_an_air_breather_has_a_breath_interval() {
        let m = materials();
        let with = |extra: &str| {
            SpeciesTable::from_toml_sources(
                &[&OK.replace("diet = [", &format!("{extra}\ndiet = ["))],
                &m,
            )
        };
        let interval = |extra: &str| {
            with(extra)
                .unwrap()
                .get(SpeciesId(9))
                .unwrap()
                .breath_interval_seconds
        };
        let breather = "breathes_air = true\nair_tolerance_seconds = 180";
        assert_eq!(interval(""), 0);
        assert_eq!(interval(breather), 20);
        for seconds in [10, 120, 600] {
            assert_eq!(
                interval(&format!("{breather}\nbreath_interval_seconds = {seconds}")),
                seconds
            );
        }
        for bad in [
            "breath_interval_seconds = 120".to_owned(),
            format!("{breather}\nbreath_interval_seconds = 9"),
            format!("{breather}\nbreath_interval_seconds = 601"),
        ] {
            assert!(
                matches!(with(&bad), Err(SpeciesError::Invalid { .. })),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_grazing_table_is_only_for_an_algae_grazer_and_a_percentage() {
        let m = materials();
        let with = |diet: &str, grazing: &str| {
            SpeciesTable::from_toml_sources(
                &[&OK.replace(
                    "diet = [\"flake_food\"]",
                    &format!("diet = {diet}\ngrazing = {grazing}"),
                )],
                &m,
            )
        };
        let table = with(
            "[\"flake_food\", \"algae\"]",
            "{ diatoms = 100, green_spot = 0 }",
        )
        .unwrap();
        let s = table.get(SpeciesId(9)).unwrap();
        assert!(s.grazes_algae);
        assert_eq!(
            s.grazing,
            [("diatoms".to_owned(), 100), ("green_spot".to_owned(), 0)]
        );
        let known = |name: &str| ["diatoms", "green_spot"].contains(&name);
        assert!(table.check_grazing(known).is_ok());
        let typo = with("[\"flake_food\", \"algae\"]", "{ diatom = 0 }").unwrap();
        assert!(matches!(
            typo.check_grazing(known),
            Err(SpeciesError::Invalid { reason, .. }) if reason.contains("unknown algae variety")
        ));
        let plain = with("[\"flake_food\", \"algae\"]", "{}").unwrap();
        assert!(plain.get(SpeciesId(9)).unwrap().grazes_algae);
        for (diet, grazing) in [
            ("[\"flake_food\"]", "{ diatoms = 100 }"),
            ("[\"flake_food\", \"algae\"]", "{ diatoms = 101 }"),
        ] {
            assert!(
                matches!(with(diet, grazing), Err(SpeciesError::Invalid { .. })),
                "{diet} {grazing}"
            );
        }
    }

    #[test]
    fn a_territory_is_only_for_a_territorial_species() {
        let m = materials();
        // 2–50 cm across.
        let territory = |temperament: &str, cm: &str| {
            SpeciesTable::from_toml_sources(
                &[&OK.replace(
                    "temperament = \"peaceful\"",
                    &format!("temperament = \"{temperament}\"\nterritory_cm = {cm}"),
                )],
                &m,
            )
        };
        let held = territory("territorial", "15.0").unwrap();
        assert_eq!(held.get(SpeciesId(9)).unwrap().territory_cm, Some(15.0));
        for (temperament, cm) in [
            ("peaceful", "15.0"),
            ("territorial", "1.0"),
            ("territorial", "51.0"),
            ("territorial", "nan"),
        ] {
            assert!(
                matches!(
                    territory(temperament, cm),
                    Err(SpeciesError::Invalid { .. })
                ),
                "{temperament} {cm}"
            );
        }
    }

    #[test]
    fn rejects_bad_breeding_and_genetics() {
        let m = materials();
        let with = |extra: &str| {
            let src = OK.replace("[sprite]", &format!("{extra}\n[sprite]"));
            SpeciesTable::from_toml_sources(&[&src], &m)
        };
        let breeding = |days: u32, brood: &str| {
            format!("[breeding]\nmode = \"eggs\"\ndays = {days}\nbrood = {brood}\nrest_days = 5\n")
        };
        assert!(with(&breeding(2, "[2, 4]")).is_ok());
        for bad in [
            breeding(0, "[2, 4]"),
            breeding(2, "[0, 4]"),
            breeding(2, "[5, 4]"),
            breeding(2, "[2, 17]"),
        ] {
            assert!(
                matches!(with(&bad), Err(SpeciesError::Invalid { .. })),
                "{bad}"
            );
        }
        let genetics = |wild: &str, sprite: &str, colours: &str| {
            format!(
                "[genetics]\nwildtype = \"{wild}\"\nsprite = \"{sprite}\"\n\
                 [[genetics.morph]]\nname = \"plain\"\n\
                 [[genetics.morph]]\nname = \"dark\"\ncolours = {colours}\n"
            )
        };
        let ok = with(&genetics("dark", "plain", "{ a = \"#000000\" }")).unwrap();
        let s = ok.get(SpeciesId(9)).unwrap();
        assert_eq!((s.wildtype, s.palette_morph, s.looks.len()), (1, 0, 2));
        assert_eq!(s.looks[1].frames[0][0], [0, 0, 0, 255]);
        for bad in [
            genetics("feral", "plain", "{ a = \"#000000\" }"),
            genetics("dark", "fancy", "{ a = \"#000000\" }"),
            // The sprite's morph is the sprite's colours.
            genetics("plain", "dark", "{ a = \"#000000\" }"),
            // Only the sprite's colour keys can change.
            genetics("dark", "plain", "{ z = \"#000000\" }"),
        ] {
            assert!(
                matches!(with(&bad), Err(SpeciesError::Invalid { .. })),
                "{bad}"
            );
        }
        // Prey shorter than the predator.
        assert!(matches!(
            SpeciesTable::from_toml_sources(
                &[&OK.replace("length_cm = 1.0", "length_cm = 1.0\nprey_cm = 1.0")],
                &m
            ),
            Err(SpeciesError::Invalid { .. })
        ));
    }

    fn poses(colour: char, w: usize, h: usize, count: usize) -> String {
        let row = format!("\"{}\"", colour.to_string().repeat(w));
        let pose = format!("[{}]", vec![row; h].join(", "));
        format!("[{}]", vec![pose; count].join(", "))
    }

    fn art(name: &str, w: usize, h: usize, colour: char) -> String {
        format!(
            "\n{name}_frames = {}\n{name}_fine_frames = {}",
            poses(colour, w, h, 2),
            poses(colour, w * 2, h * 2, 2)
        )
    }

    #[test]
    fn female_frames_can_have_their_own_size() {
        let m = materials();
        let parse = |fields: &str| SpeciesTable::from_toml_sources(&[&format!("{OK}{fields}")], &m);
        let table = parse(&art("female", 8, 6, 'a')).unwrap();
        let s = table.get(SpeciesId(9)).unwrap();
        assert_eq!(s.size_of(false), (3, 2));
        assert_eq!(s.size_of(true), (4, 3));
        let female = &s.looks[s.look(0, true, false)];
        assert_eq!(female.size, (8, 6));
        assert_eq!(female.frames[1].len(), 8 * 6);
        assert_eq!(female.fine_frames[1].len(), 16 * 12);

        let good = poses('a', 8, 6, 2);
        for fields in [
            format!("female_frames = {good}"),
            format!("female_fine_frames = {}", poses('a', 16, 12, 2)),
            format!(
                "female_frames = {}\nfemale_fine_frames = {}",
                poses('a', 8, 6, 1),
                poses('a', 16, 12, 1)
            ),
            format!(
                "female_frames = {good}\nfemale_fine_frames = {}",
                poses('a', 16, 12, 1)
            ),
            format!(
                "female_frames = {good}\nfemale_fine_frames = {}",
                poses('a', 16, 6, 2)
            ),
            format!(
                "female_frames = {good}\nfemale_fine_frames = {}",
                poses('a', 8, 12, 2)
            ),
            art("female", 7, 6, 'a'),
            art("female", 8, 65, 'a'),
            art("female", 8, 5, 'a'),
        ] {
            assert!(
                matches!(parse(&fields), Err(SpeciesError::Invalid { .. })),
                "{fields}"
            );
        }
    }

    #[test]
    fn pane_art_uses_the_morph_sex_and_carrying_state() {
        let m = materials();
        let base = art("top", 6, 4, 'a') + &art("under", 6, 4, 'b');
        let female = art("female_top", 8, 6, 'a') + &art("female_under", 8, 6, 'b');
        let carrying = art("carrying_top", 8, 6, 'b') + &art("carrying_under", 8, 6, 'a');
        let parse =
            |fields: &str| SpeciesTable::from_toml_sources(&[&format!("{OK}{base}{fields}")], &m);
        let table = parse(&format!("{female}{carrying}")).unwrap();
        let species = table.get(SpeciesId(9)).unwrap();
        assert_eq!(species.pane_size(false, false), Some((3, 2)));
        assert_eq!(species.pane_size(true, false), Some((4, 3)));
        assert_eq!(species.pane_size(true, true), Some((4, 3)));
        for (female, carrying, under, pixel) in [
            (false, false, false, [16, 32, 48, 255]),
            (false, true, true, [64, 80, 96, 255]),
            (true, false, false, [16, 32, 48, 255]),
            (true, false, true, [64, 80, 96, 255]),
            (true, true, false, [64, 80, 96, 255]),
            (true, true, true, [16, 32, 48, 255]),
        ] {
            let look = species.pane_look(0, female, carrying, under).unwrap();
            assert_eq!(species.pane_looks[look].frames[0][0], pixel);
            assert_eq!(species.pane_looks[look].fine_frames[0][0], pixel);
            assert_eq!(species.pane_look(255, female, carrying, under), Some(look));
        }
        let table = parse(&female).unwrap();
        let species = table.get(SpeciesId(9)).unwrap();
        assert_eq!(
            species.pane_look(0, true, true, true),
            species.pane_look(0, true, false, true)
        );
    }

    #[test]
    fn pane_art_requires_complete_matching_views() {
        let m = materials();
        let base = art("top", 6, 4, 'a') + &art("under", 6, 4, 'b');
        let female_top = art("female_top", 8, 6, 'a');
        let female = format!("{female_top}{}", art("female_under", 8, 6, 'b'));
        let carrying = art("carrying_top", 8, 6, 'b') + &art("carrying_under", 8, 6, 'a');
        let malformed = |prefix, fine_width, fine_count| {
            format!(
                "\n{prefix}_frames = {}\n{prefix}_fine_frames = {}",
                poses('a', 8, 6, 2),
                poses('a', fine_width, 12, fine_count),
            )
        };
        for fields in [
            female_top.clone(),
            format!("{female_top}{}", art("female_under", 6, 6, 'b')),
            format!("{female_top}{}", malformed("female_under", 16, 1)),
            format!("{female_top}{}", malformed("female_under", 12, 2)),
            carrying,
            format!(
                "{female}{}{}",
                art("carrying_top", 6, 4, 'b'),
                art("carrying_under", 6, 4, 'b')
            ),
            format!("{female}{}", art("carrying_top", 8, 6, 'b')),
            format!(
                "{female}{}{}",
                art("carrying_top", 8, 6, 'b'),
                malformed("carrying_under", 16, 1)
            ),
            format!(
                "{female}{}{}",
                art("carrying_top", 8, 6, 'b'),
                art("carrying_under", 8, 4, 'b')
            ),
        ] {
            assert!(
                matches!(
                    SpeciesTable::from_toml_sources(&[&format!("{OK}{base}{fields}")], &m),
                    Err(SpeciesError::Invalid { .. })
                ),
                "{fields}"
            );
        }
        assert!(matches!(
            SpeciesTable::from_toml_sources(&[&format!("{OK}{female}")], &m),
            Err(SpeciesError::Invalid { reason, .. }) if reason == "female pane art requires base pane art"
        ));
    }

    #[test]
    fn female_length_fits_her_own_sprite_and_limits_prey() {
        let m = materials();
        let parse = |fields: &str, w, h| {
            let src = OK.replace("length_cm = 1.0", &format!("length_cm = 1.0\n{fields}"));
            SpeciesTable::from_toml_sources(&[&format!("{src}{}", art("female", w, h, 'a'))], &m)
        };
        let table = parse("female_length_cm = 2.0", 8, 6).unwrap();
        let s = table.get(SpeciesId(9)).unwrap();
        assert!((s.length_cm_of(false) - 1.0).abs() < f32::EPSILON);
        assert!((s.length_cm_of(true) - 2.0).abs() < f32::EPSILON);
        let table = parse("", 8, 6).unwrap();
        assert!((table.get(SpeciesId(9)).unwrap().length_cm_of(true) - 1.0).abs() < f32::EPSILON);
        for value in ["0.0", "-1.0", "nan", "inf", "2.01"] {
            assert!(matches!(
                parse(&format!("female_length_cm = {value}"), 8, 6),
                Err(SpeciesError::Invalid { reason, .. }) if reason.starts_with("female_length_cm")
            ));
        }
        assert!(matches!(parse("", 2, 2), Err(SpeciesError::Invalid { .. })));
        for fields in [
            "female_length_cm = 0.75\nprey_cm = 0.75",
            "female_length_cm = 2.0\nprey_cm = 1.0",
        ] {
            assert!(matches!(
                parse(fields, 8, 6),
                Err(SpeciesError::Invalid { reason, .. }) if reason.starts_with("prey_cm")
            ));
        }
        assert!(parse("female_length_cm = 0.75\nprey_cm = 0.5", 8, 6).is_ok());
    }

    #[test]
    fn carrying_looks_follow_female_looks_for_each_morph() {
        let m = materials();
        let genetics = r##"
            [genetics]
            wildtype = "plain"
            sprite = "plain"
            [[genetics.morph]]
            name = "plain"
            [[genetics.morph]]
            name = "dark"
            colours = { b = "#010203" }
        "##;
        let livebearer =
            "[breeding]\nmode = \"livebearer\"\ndays = 28\nbrood = [3, 8]\nrest_days = 7\n";
        let base = OK.replace("[sprite]", &format!("{genetics}\n{livebearer}[sprite]"));
        let parse =
            |fields: &str| SpeciesTable::from_toml_sources(&[&format!("{base}{fields}")], &m);
        let female = art("female", 8, 6, 'a');
        let carrying = art("carrying", 8, 6, 'b');
        // An egg layer is never carrying, so carrying art is refused.
        let eggs = format!("{}{female}{carrying}", base.replace("livebearer", "eggs"));
        assert!(matches!(
            SpeciesTable::from_toml_sources(&[&eggs], &m),
            Err(SpeciesError::Invalid { .. })
        ));
        let table = parse(&format!("{female}{carrying}")).unwrap();
        let s = table.get(SpeciesId(9)).unwrap();
        assert_eq!(s.looks.len(), 6);
        assert_eq!(s.look(1, false, true), 1);
        assert_eq!(s.look(1, true, false), 3);
        assert_eq!(s.look(1, true, true), 5);
        assert_eq!(s.look(u8::MAX, true, true), 4);
        let look = &s.looks[5];
        assert_eq!((look.size, look.morph, look.female), ((8, 6), 1, true));
        assert_eq!(look.frames[0][0], [1, 2, 3, 255]);
        assert_eq!(look.fine_frames[1][0], [1, 2, 3, 255]);
        assert_eq!(
            parse(&female)
                .unwrap()
                .get(SpeciesId(9))
                .unwrap()
                .look(1, true, true),
            3
        );

        // Female recolours also establish a female look, with the base size.
        let base_size = art("carrying", 6, 4, 'b');
        assert!(parse(&format!("{base_size}\nfemale = {{ b = \"#ffffff\" }}")).is_ok());
        let good = poses('b', 8, 6, 2);
        for fields in [
            base_size.clone(),
            format!("{female}{base_size}"),
            format!("{female}\ncarrying_frames = {good}"),
            format!(
                "{female}\ncarrying_frames = {good}\ncarrying_fine_frames = {}",
                poses('b', 16, 12, 1)
            ),
            format!(
                "{female}\ncarrying_frames = {good}\ncarrying_fine_frames = {}",
                poses('b', 16, 11, 2)
            ),
        ] {
            assert!(matches!(parse(&fields), Err(SpeciesError::Invalid { .. })));
        }
    }

    #[test]
    fn parses_sprites_and_colours() {
        let t = SpeciesTable::from_toml_sources(&[OK], &materials()).unwrap();
        let s = t.get(SpeciesId(9)).unwrap();
        assert_eq!((s.sprite.width, s.sprite.height), (6, 4));
        assert_eq!(s.size(), (3, 2));
        assert_eq!(s.sprite.frames[0][0], [0x10, 0x20, 0x30, 255]);
        assert_eq!(s.sprite.frames[0][12], [0; 4]);
        assert_eq!(s.colour, [0x10, 0x20, 0x30]);
        assert_eq!((s.sprite.icon.width, s.sprite.icon.height), (3, 2));
        assert_eq!(s.sprite.icon.pixels[2], [0x40, 0x50, 0x60, 255]);
        assert_eq!(s.sprite.icon.pixels[4], [0; 4]);
    }

    /// A morph or female colour set that recolours the sprite must also
    /// recolour the keys only its fine art uses, or a blue shrimp drawn
    /// finely would keep the red sprite's shading. Listed keys are colours
    /// every strain shares (the guppy's pale belly, front body outline and
    /// scale shade, eye glint, and the female's body/iris keys; the cherry
    /// shrimp's eggs).
    #[test]
    fn recolours_cover_the_keys_only_fine_art_uses() {
        let keys = |frames: &[Vec<String>]| -> BTreeSet<char> {
            frames
                .iter()
                .flatten()
                .flat_map(|r| r.chars())
                .filter(|&c| c != '.')
                .collect()
        };
        for src in BUILTIN {
            let d: SpeciesDef = toml::from_str(src).unwrap();
            let mut fine_only = &keys(&d.sprite.fine_frames) - &keys(&d.sprite.frames);
            for (coarse, fine) in [
                (&d.sprite.female_frames, &d.sprite.female_fine_frames),
                (&d.sprite.carrying_frames, &d.sprite.carrying_fine_frames),
            ] {
                if let (Some(c), Some(f)) = (coarse, fine) {
                    fine_only.extend(&keys(f) - &keys(c));
                }
            }
            for (_, views) in pane_art(&d.sprite, d.sprite.frames.len()).unwrap() {
                for art in views {
                    fine_only.extend(&keys(art.fine) - &keys(art.frames));
                }
            }
            let sets = d
                .genetics
                .iter()
                .flat_map(|g| g.morph.iter().map(|m| &m.colours))
                .chain(d.sprite.female.as_ref());
            for colours in sets.filter(|c| !c.is_empty()) {
                let over: BTreeSet<char> =
                    colours.keys().filter_map(|k| k.chars().next()).collect();
                let shared: &[char] = match d.name.as_str() {
                    "guppy" => &['D', 'S', 'a', 'e', 'p', 'u', 'w', 'G', 'O'],
                    // The berried shrimp's eggs, which no morph recolours.
                    "cherry_shrimp" => &['y', 'u', 'z'],
                    _ => &[],
                };
                let missing: Vec<_> = fine_only
                    .difference(&over)
                    .filter(|c| !shared.contains(c))
                    .collect();
                assert!(missing.is_empty(), "{}: {missing:?} not recoloured", d.name);
            }
        }
    }

    #[test]
    fn fine_art_is_required_and_must_match_the_base_poses_at_double_size() {
        let materials = materials();
        let table = SpeciesTable::builtin_for(&materials).unwrap();
        for s in table.iter() {
            let art = &s.sprite;
            assert_eq!(art.fine_frames.len(), art.frames.len(), "{}", s.name);
            let side = art.width * art.height * 4;
            assert!(
                art.fine_frames.iter().all(|f| f.len() == side),
                "{}",
                s.name
            );
        }
        let parse = |src: &str| SpeciesTable::from_toml_sources(&[src], &materials);
        let (head, _) = OK.split_once("fine_frames").unwrap();
        assert!(matches!(
            parse(head),
            Err(SpeciesError::Invalid { reason, .. }) if reason.contains("fine_frames")
        ));
        // Two base poses in the 6×4 test frame need two 12×8 fine poses.
        let row = "aaaaaaaaaaaa";
        let pose =
            |rows: usize, row: &str| format!("[{}]", vec![format!("{row:?}"); rows].join(", "));
        let good = pose(8, row);
        assert!(parse(&format!("{head}fine_frames = [{good}, {good}]")).is_ok());
        let one = format!("[{good}]");
        let short = format!("[{0}, {0}]", pose(7, row));
        let narrow = format!("[{0}, {0}]", pose(8, &row[1..]));
        for invalid in ["[]", one.as_str(), short.as_str(), narrow.as_str()] {
            assert!(
                matches!(
                    parse(&format!("{head}fine_frames = {invalid}")),
                    Err(SpeciesError::Invalid { .. })
                ),
                "{invalid}"
            );
        }
    }

    #[test]
    fn depth_bands_default_to_every_band_and_are_checked() {
        let m = materials();
        let t = SpeciesTable::from_toml_sources(&[OK], &m).unwrap();
        assert_eq!(t.get(SpeciesId(9)).unwrap().bands, [0, DEPTH_BANDS - 1]);
        let with = |bands: &str| {
            let src = OK.replace(
                "min_depth = 10",
                &format!("min_depth = 10\nbands = {bands}"),
            );
            SpeciesTable::from_toml_sources(&[&src], &m)
        };
        assert_eq!(
            with("[2, 5]").unwrap().get(SpeciesId(9)).unwrap().bands,
            [2, 5]
        );
        assert_eq!(
            with("[3, 3]").unwrap().get(SpeciesId(9)).unwrap().bands,
            [3, 3]
        );
        for bad in ["[5, 2]", "[0, 8]", "[9, 9]"] {
            assert!(
                matches!(with(bad), Err(SpeciesError::Invalid { .. })),
                "bands = {bad}"
            );
        }
        for s in SpeciesTable::builtin_for(&m).unwrap().iter() {
            let front = match s.name.as_str() {
                "honey_gourami" => 3,
                "kuhli_loach" => 2,
                _ => 0,
            };
            assert_eq!(s.bands, [front, DEPTH_BANDS - 1], "{}", s.name);
            assert_eq!(s.shy, front > 0, "{}", s.name);
        }
    }

    #[test]
    fn rejects_bad_swims_and_burrows() {
        let m = materials();
        let bad = |from: &str, to: &str| {
            let src = OK.replace(from, to);
            assert_ne!(src, OK, "{from:?} not in the template");
            SpeciesTable::from_toml_sources(&[&src], &m)
        };
        let walker = |extra: &str| {
            let src = OK
                .replace("zone = \"mid\"", "zone = \"bottom\"")
                .replace("min_depth = 10", &format!("min_depth = 10\n{extra}"));
            SpeciesTable::from_toml_sources(&[&src], &m)
        };
        // Only bottom dwellers swim now and then, every 10..=600 s, and only
        // walkers burrow, every 32..=600 s.
        assert!(matches!(
            bad("min_depth = 10", "min_depth = 10\nswim_every = 20.0"),
            Err(SpeciesError::Invalid { .. })
        ));
        assert!(walker("swim_every = 20.0\nburrow_every = 40.0").is_ok());
        let crawler = OK
            .replace("zone = \"mid\"", "zone = \"surfaces\"")
            .replace("min_depth = 10", "min_depth = 10\nswim_every = 20.0");
        assert!(SpeciesTable::from_toml_sources(&[&crawler], &m).is_ok());
        assert!(matches!(
            SpeciesTable::from_toml_sources(&[&crawler.replace("swim_every", "burrow_every")], &m),
            Err(SpeciesError::Invalid { .. })
        ));
        for extra in [
            "swim_every = 9.0",
            "swim_every = 601.0",
            "swim_every = nan",
            "burrow_every = 31.0",
            "burrow_every = inf",
        ] {
            assert!(
                matches!(walker(extra), Err(SpeciesError::Invalid { .. })),
                "{extra}"
            );
        }
    }

    #[test]
    fn rejects_bad_lengths_reaches_and_hops() {
        let m = materials();
        let bad = |from: &str, to: &str| {
            let src = OK.replace(from, to);
            assert_ne!(src, OK, "{from:?} not in the template");
            SpeciesTable::from_toml_sources(&[&src], &m)
        };
        assert!(matches!(
            bad("min_depth = 10", "min_depth = 10\nreach = 0"),
            Err(SpeciesError::Invalid { .. })
        ));
        assert!(matches!(
            bad("min_depth = 10", "min_depth = 10\nreach = 5"),
            Err(SpeciesError::Invalid { .. })
        ));
        // A length the sprite can't hold at CELLS_PER_CM (3 cells: 1.5 cm).
        for length in ["length_cm = 2.0", "length_cm = 0.0", "length_cm = nan"] {
            assert!(
                matches!(
                    bad("length_cm = 1.0", length),
                    Err(SpeciesError::Invalid { .. })
                ),
                "{length}"
            );
        }
        // Only bottom walkers hop, every 1..=600 s.
        assert!(matches!(
            bad("min_depth = 10", "min_depth = 10\nhop_every = 5.0"),
            Err(SpeciesError::Invalid { .. })
        ));
        let walker = |extra: &str| {
            let src = OK
                .replace("zone = \"mid\"", "zone = \"bottom\"")
                .replace("min_depth = 10", &format!("min_depth = 10\n{extra}"));
            SpeciesTable::from_toml_sources(&[&src], &m)
        };
        for every in ["0.5", "601.0", "nan", "inf"] {
            assert!(
                matches!(
                    walker(&format!("hop_every = {every}")),
                    Err(SpeciesError::Invalid { .. })
                ),
                "hop_every = {every}"
            );
        }
        // Maturity comes before the end of a lifespan of at most 20 years.
        for (from, to) in [
            ("lifespan_days = 100", "lifespan_days = 0"),
            ("lifespan_days = 100", "lifespan_days = 7301"),
            ("maturity_days = 10", "maturity_days = 0"),
            ("maturity_days = 10", "maturity_days = 100"),
        ] {
            assert!(
                matches!(bad(from, to), Err(SpeciesError::Invalid { .. })),
                "{to}"
            );
        }
        // Waste every 1..=600 s; only walkers keep a home.
        for every in ["0.5", "601.0", "nan"] {
            assert!(
                matches!(
                    bad(
                        "min_depth = 10",
                        &format!("min_depth = 10\nwaste_every = {every}")
                    ),
                    Err(SpeciesError::Invalid { .. })
                ),
                "waste_every = {every}"
            );
        }
        assert!(matches!(
            bad(
                "min_depth = 10",
                "min_depth = 10\nhome_carpet = \"monte_carlo\""
            ),
            Err(SpeciesError::Invalid { .. })
        ));
        assert!(walker("home_carpet = \"monte_carlo\"\nwaste_every = 2.0").is_ok());
        let ok = walker("hop_every = 6.0\nreach = 4").unwrap();
        let s = ok.get(SpeciesId(9)).unwrap();
        assert_eq!((s.hop_every, s.reach), (Some(6.0), 4));
    }

    #[test]
    fn rejects_bad_definitions() {
        let m = materials();
        let bad = |from: &str, to: &str| {
            let src = OK.replace(from, to);
            assert_ne!(src, OK, "{from:?} not in the template");
            SpeciesTable::from_toml_sources(&[&src], &m)
        };
        assert!(matches!(
            bad("[0.2, 0.6]", "[0.6, 0.2]"),
            Err(SpeciesError::Invalid { .. })
        ));
        assert!(matches!(
            bad("max_speed = 4.0", "max_speed = 40.0"),
            Err(SpeciesError::Invalid { .. })
        ));
        assert!(matches!(
            bad("[\"flake_food\"]", "[\"cake\"]"),
            Err(SpeciesError::UnknownFood { .. })
        ));
        // Ragged rows, an unkeyed character, odd sides.
        assert!(matches!(
            bad("\"aa..aa\", \"aa..aa\"]", "\"aa..aa\", \"aa..a\"]"),
            Err(SpeciesError::Invalid { .. })
        ));
        assert!(matches!(
            bad("\"aa..aa\", \"aa..aa\"]", "\"aa..aa\", \"aa..az\"]"),
            Err(SpeciesError::Invalid { .. })
        ));
        // Icons: at most 8 a side, every row the same width, keyed colours.
        for icon in [
            "[\"aaaaaaaaa\"]",
            "[\"a\", \"a\", \"a\", \"a\", \"a\", \"a\", \"a\", \"a\", \"a\"]",
            "[]",
            "[\"aa\", \"a\"]",
            "[\"az\"]",
        ] {
            assert!(
                matches!(
                    bad("icon = [\"aab\", \"a.a\"]", &format!("icon = {icon}")),
                    Err(SpeciesError::Invalid { .. })
                ),
                "{icon}"
            );
        }
        let odd_width = OK
            .replace("aabbaa", "aabbaaa")
            .replace(".aa...", ".aa....")
            .replace("aa..aa", "aa..aaa");
        assert!(matches!(
            SpeciesTable::from_toml_sources(&[&odd_width], &m),
            Err(SpeciesError::Invalid { reason, .. }) if reason.contains("even")
        ));
        let odd_height = OK
            .replace("\".aa...\"]", "\".aa...\", \"aaaaaa\"]")
            .replace("\"aa..aa\"]", "\"aa..aa\", \"aaaaaa\"]");
        assert!(matches!(
            SpeciesTable::from_toml_sources(&[&odd_height], &m),
            Err(SpeciesError::Invalid { reason, .. }) if reason.contains("even")
        ));
        assert!(matches!(
            bad("zone = \"mid\"", "zone = \"sky\""),
            Err(SpeciesError::Parse { .. })
        ));
        assert!(matches!(
            SpeciesTable::from_toml_sources(&[OK, OK], &m),
            Err(SpeciesError::DuplicateId(9))
        ));
    }
}
