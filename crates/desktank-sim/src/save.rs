//! Save files (SPEC §2.6, T8): a versioned envelope around a compressed
//! snapshot of a [`World`].
//!
//! This module is the format only: bytes in, bytes out, with no file
//! system, so the native app (files, an ownership lock, atomic writes) and
//! the web (`IndexedDB`, WB3) share it.
//!
//! **Envelope** (little-endian, [`HEADER_LEN`] bytes, then the payload):
//!
//! | Bytes | Field |
//! |---|---|
//! | 0–7 | magic, [`MAGIC`] |
//! | 8–9 | format version ([`FORMAT_VERSION`]) |
//! | 10–11 | reserved, 0 |
//! | 12–15 | payload length in bytes |
//! | 16–19 | CRC-32 (IEEE) of the payload |
//!
//! **Payload**: an LZ4 block (its uncompressed size prepended as a
//! little-endian `u32`) holding the `postcard` encoding of the version's
//! snapshot (`save::v1::Save` for version 1, `save::v2::Save` for 2,
//! `save::v3::Save` for 3, `save::v4::Save` for 4, `save::v5::Save` for 5,
//! `save::v6::Save` for 6, `save::v7::Save` for 7, `save::v8::Save` for 8,
//! `save::v9::Save` for 9, `save::v10::Save` for 10, `save::v11::Save` for 11,
//! `save::v12::Save` for 12, `save::v13::Save` for 13, `save::v14::Save`
//! for 14, `save::v15::Save` for 15, `save::v16::Save` for 16,
//! `save::v17::Save` for 17, `save::v18::Save` for 18,
//! `save::v19::Save` for 19, `save::v20::Save` for 20, `save::v21::Save`
//! for 21, `save::v22::Save` for 22, `save::v23::Save` for 23,
//! `save::v24::Save` for 24, `save::v25::Save` for 25, `save::v26::Save` for 26,
//! `save::v27::Save` for 27, `save::v28::Save` for 28,
//! `save::v29::Save` for 29, `save::v30::Save` for 30,
//! `save::v31::Save` for 31).
//! The grid inside it is stored
//! as planes: material and state run-length encoded, colour noise as its
//! difference from the noise a fresh tank has there (mostly zero runs for
//! the LZ4 pass).
//!
//! **What is saved** is everything that changes as the tank runs, so a
//! loaded world has the same [`World::state_hash`] and continues exactly as
//! the saved one would have: the size, seed, tick and surface row; the
//! grid; the chunks' pending work and sleep timers; the rigid bodies with
//! their pose and reference shape (T4c) and the next body id (T4b); the
//! random-tick lists and cursor, and the nutrient, CO₂ and light fields
//! (T5); the plant table with its update bookkeeping (T6b); the creatures
//! (T7) with their age, growth, energy and stress, the corpses, easy mode
//! and the population cap (T9, version 2), and their sex, colour-morph
//! alleles and breeding state, the egg clutches and every species' morph
//! names (T9 part 2, version 3); each creature's depth and
//! target depth and each corpse's band (D21, version 4); and each
//! creature's home (a home owning species', version 5); and each
//! creature's name (T9 part 3, version 6); and each floater's raft, its
//! motion as a buoyant body (T6c part 2, version 7); and each plant's
//! colouration (T6d, version 8); and each creature's quarry, pursuit
//! counter and fright (hunting and territory, version 9); and the
//! sub-cell outline masks of rigid cells and bodies' shapes (version 10);
//! the device table (D27, version 12), device filtration (version 13),
//! ball rotation (version 14), and whether each creature is asleep for
//! the night and how long it stays up after being woken (version 15),
//! the pane each creature crawls (version 16), and surface and glass algae
//! film, each byte a variety and a density (version 17). Earlier algae
//! material cells become water and surfaces start bare. Version 18 adds
//! each creature's swim pitch in eighth turns. Older saves start with level
//! swim poses.
//! Version 19 adds the time ratio and its fractional life-tick remainder;
//! older saves run at ratio 1. Version 20 adds social satisfaction and
//! action commitment. Older saves start without either. Version 21 adds the
//! depth band each rigid body, plant and device was built in (D21); older
//! saves keep the bands bodies and plants derive from the seed and their id,
//! and devices lie against the back glass. Version 22 adds substrate
//! front bands. Older grains fill the whole depth. Version 23 adds rear
//! grains covered by nearer plants. Older saves start with no covered grains.
//! Version 24 gives each slow creature need its own observation. In saves
//! from versions 20–23 the shared observation goes to the applicable need.
//! Version 25 stores swim pitch in whole degrees. Pitch from versions 18–24
//! converts at 45 degrees per eighth turn.
//! Version 26 stores loose powder bands. Loose powder in earlier saves
//! load unbanded. Version 27 changes the scale of creature satiety.
//! Version 28 stores each device's size. Devices in earlier saves are Medium.
//! Version 29 stores Full ecosystem fields when enabled. Earlier saves load
//! in Simple mode. A Simple save is the version 28 payload plus one byte
//! for the absent Full fields. Version 30 stored a tank-level heater setting;
//! version 31 drops it (it loads and is ignored) and stores the thermostat
//! target of each heater device (#662). A heater in an earlier save (the
//! device had no behaviour then) is at the default target; sizes are
//! stored with every device since version 28.
//! Random streams are derived from `(seed, tick, stream)` (SPEC
//! §2.1), so no generator state is stored. Lookups built from the material,
//! species and reaction tables are rebuilt on load; the tables come from
//! the build, and the save records the name behind every material and
//! species id so a load can check they still match. The built-in reaction
//! table and field settings are assumed ([`World::new`]).
//!
//! **Versions.** A newer build reads every older version: each version
//! keeps its snapshot types (`v1`, …) and a migration to the next, and
//! [`decode`] runs them in turn. A version newer than the build is
//! rejected. Version 2 (T9) migrates a version 1 tank's creatures to
//! well-fed adults just mature, with the default cap and easy mode off.
//! Version 3 (T9 part 2) gives a version 2 tank's creatures the morph they
//! were drawn in (the palette's) and alternates their sexes within each
//! species in id order; none is carrying, and each settles for a day
//! before breeding. A species' morphs may only be appended to: a save
//! whose morph names aren't a prefix of the build's is a mismatch. Death
//! causes are saved as codes and may only be appended to (suffocation
//! was added within version 10; an older build rejects a corpse with a
//! code it doesn't know).
//! Version 4 (D21) puts a version 3 tank's creatures at rest in the band a
//! creature just added would start in (a hash of the seed and its id,
//! within its species' bands), and its corpses in the front band.
//! Version 5 migrates a version 4 tank's creatures with no home, version
//! 6 a version 5 tank's with no name, version 7 a version 6 tank with
//! no rafts (no build before it had floaters), and version 8 a version 7
//! tank's plants uncoloured, and version 9 a version 8 tank's creatures
//! calm, with no quarry and no rest from a chase, version 10 a
//! version 9 tank's rigid cells whole, and version 11 resets pre-v11
//! driftwood cells' random colour-noise bits to dry (preserving glue).
//! Loading version 11 or older turns each connected group of legacy filter
//! outlet cells into an internal filter placed at the group's centre on the
//! nearer side glass, leaving the group as it was where no filter fits
//! (D27). Version 13 (DV3) adds each device's filtration state (media load,
//! biological maturity and intake guard); version 12 migrates with clean
//! fresh media and guard off. Version 14 adds the ball roll angles; older
//! tanks start with zero rotation. Version 15 (#195) adds each creature's
//! rest for the night; version 14 migrates with every creature awake.
//! Version 16 (#371) adds the pane each creature crawls; version 15
//! migrates with every creature off the panes. Loading any save with legacy `bubbler` cells
//! turns each connected group into a bed-mounted prefab bubbler where one
//! fits, leaving boxed-in groups as legacy cells (DV7).

use thiserror::Error;

use crate::material::MaterialTable;
use crate::species::{SpeciesId, SpeciesTable};
use crate::world::{DEPTH_BANDS, LIFE_DAY_TICKS, World, WorldError, default_band};

pub(crate) mod v1;
pub(crate) mod v10;
pub(crate) mod v11;
pub(crate) mod v12;
pub(crate) mod v13;
pub(crate) mod v14;
pub(crate) mod v15;
pub(crate) mod v16;
pub(crate) mod v17;
pub(crate) mod v18;
pub(crate) mod v19;
pub(crate) mod v2;
pub(crate) mod v20;
pub(crate) mod v21;
pub(crate) mod v22;
pub(crate) mod v23;
pub(crate) mod v24;
pub(crate) mod v25;
pub(crate) mod v26;
pub(crate) mod v27;
pub(crate) mod v28;
pub(crate) mod v29;
pub(crate) mod v3;
pub(crate) mod v30;
pub(crate) mod v31;
pub(crate) mod v4;
pub(crate) mod v5;
pub(crate) mod v6;
pub(crate) mod v7;
pub(crate) mod v8;
pub(crate) mod v9;

/// The first eight bytes of every save.
pub const MAGIC: [u8; 8] = *b"DeskTank";
/// The format version [`encode`] writes.
pub const FORMAT_VERSION: u16 = 31;
/// Envelope header size in bytes.
pub const HEADER_LEN: usize = 20;
/// Largest uncompressed payload a save may declare (256 MiB): bounds the
/// allocation a damaged or hostile file can ask for.
const MAX_PAYLOAD: usize = 256 << 20;

/// Why a save couldn't be read.
#[derive(Debug, Error, PartialEq)]
pub enum SaveError {
    /// The bytes don't start with [`MAGIC`].
    #[error("not a DeskTank save")]
    NotASave,
    /// The file is shorter than its header says.
    #[error("the save is truncated ({have} of {want} bytes)")]
    Truncated {
        /// Bytes present.
        have: usize,
        /// Bytes the header declares.
        want: usize,
    },
    /// The file is longer than its header says.
    #[error("the save has {0} unexpected bytes after its payload")]
    TrailingBytes(usize),
    /// Written by a newer DeskTank (or an unknown version).
    #[error("save format version {0} is not supported (this build reads 1..={FORMAT_VERSION})")]
    UnsupportedVersion(u16),
    /// The payload doesn't match its checksum.
    #[error("the save's checksum doesn't match: it is damaged")]
    Checksum,
    /// The payload couldn't be decompressed or decoded.
    #[error("the save's payload is damaged: {0}")]
    Payload(String),
    /// A material or species id now names something else (or nothing).
    #[error("the save doesn't match this build: {0}")]
    Mismatch(String),
    /// The snapshot is inconsistent (sizes, indices out of range).
    #[error("the save is invalid: {0}")]
    Invalid(String),
    /// The world couldn't be created.
    #[error(transparent)]
    World(#[from] WorldError),
}

/// Encodes `world` as a save file of the current [`FORMAT_VERSION`].
#[must_use]
pub fn encode(world: &World) -> Vec<u8> {
    let snapshot = world.to_v31();
    // Serialising plain data to a Vec can't fail.
    let raw = postcard::to_allocvec(&snapshot).unwrap_or_default();
    wrap(FORMAT_VERSION, &raw)
}

/// The envelope around `raw`, a `version` snapshot's encoding.
fn wrap(version: u16, raw: &[u8]) -> Vec<u8> {
    let payload = lz4_flex::block::compress_prepend_size(raw);
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    // Payloads are far below 4 GiB (MAX_SIDE² cells).
    #[allow(clippy::cast_possible_truncation)]
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(&payload).to_le_bytes());
    out.extend_from_slice(&payload);
    out
}

/// Reads a save file into a world built on `materials` (the table the save
/// was written with, or a later one that keeps its ids).
///
/// # Errors
///
/// Returns an error if the bytes aren't an intact save of a supported
/// version, or the snapshot doesn't fit the tables or itself.
pub fn decode(bytes: &[u8], materials: MaterialTable) -> Result<World, SaveError> {
    let (version, payload) = open(bytes)?;
    let mut world = match version {
        31 => World::from_v31(decode_snapshot(payload)?, materials)?,
        30 => World::from_v30(decode_snapshot(payload)?, materials)?,
        29 => World::from_v29(decode_snapshot(payload)?, materials)?,
        28 => World::from_v28(decode_snapshot(payload)?, materials)?,
        26 | 27 => World::from_v26(decode_snapshot::<v27::Save>(payload)?, materials, None)?,
        25 => World::from_v25(decode_snapshot(payload)?, materials)?,
        24 => World::from_v24(decode_snapshot(payload)?, materials)?,
        23 => World::from_v23(decode_snapshot(payload)?, materials)?,
        22 => World::from_v22(decode_snapshot(payload)?, materials)?,
        21 => World::from_v21(decode_snapshot(payload)?, materials)?,
        20 => World::from_v20(decode_snapshot(payload)?, materials)?,
        19 => World::from_v19(decode_snapshot(payload)?, materials)?,
        18 => World::from_v18(decode_snapshot(payload)?, materials, None)?,
        17 => World::from_v17(decode_snapshot(payload)?, materials, None)?,
        16 => World::from_v16(decode_snapshot(payload)?, materials, None)?,
        15 => World::from_v15(decode_snapshot(payload)?, materials, None)?,
        14 => World::from_v14(decode_snapshot(payload)?, materials, None)?,
        13 => World::from_v13(decode_snapshot(payload)?, materials, None)?,
        12 => World::from_v12(decode_snapshot(payload)?, materials)?,
        _ => decode_v11(version, payload, materials)?,
    };
    if version < 22 {
        world.migrate_substrate_bands();
    }
    if version < 12 {
        world.adopt_legacy_outlets();
    }
    if version < 17 {
        world.migrate_algae();
    }
    if version < 27 {
        world.migrate_satiety();
    }
    world.adopt_legacy_bubblers();
    world.settle_loaded_shrimp_panes();
    Ok(world)
}

fn decode_snapshot<T: serde::de::DeserializeOwned>(payload: &[u8]) -> Result<T, SaveError> {
    let raw = decompress(payload)?;
    postcard::from_bytes(&raw).map_err(|e| SaveError::Payload(e.to_string()))
}

/// Decodes a version 1–11 payload.
fn decode_v11(version: u16, payload: &[u8], materials: MaterialTable) -> Result<World, SaveError> {
    let raw = decompress(payload)?;
    let payload = |e: postcard::Error| SaveError::Payload(e.to_string());
    let from_v10 = |s: v10::Save| World::from_v10_migrated(s, materials.clone());
    let from_v8 = |s: v8::Save| from_v10(v10::Save::from_v9(v9::Save::from_v8(s)));
    let from_v7 = |s: v7::Save| from_v8(v8::Save::from_v7(s));
    let from_v6 = |s: v6::Save| from_v7(v7::Save::from_v6(s));
    if version == 11 {
        let snapshot: v11::Save = postcard::from_bytes(&raw).map_err(payload)?;
        return World::from_v11(snapshot, materials);
    }
    if version == 10 {
        let snapshot: v10::Save = postcard::from_bytes(&raw).map_err(payload)?;
        return from_v10(snapshot);
    }
    if version == 9 {
        let snapshot: v9::Save = postcard::from_bytes(&raw).map_err(payload)?;
        return from_v10(v10::Save::from_v9(snapshot));
    }
    if version == 8 {
        let snapshot: v8::Save = postcard::from_bytes(&raw).map_err(payload)?;
        return from_v8(snapshot);
    }
    if version == 7 {
        let snapshot: v7::Save = postcard::from_bytes(&raw).map_err(payload)?;
        return from_v7(snapshot);
    }
    if version == 6 {
        let snapshot: v6::Save = postcard::from_bytes(&raw).map_err(payload)?;
        return from_v6(snapshot);
    }
    if version == 5 {
        let snapshot: v5::Save = postcard::from_bytes(&raw).map_err(payload)?;
        return from_v6(v6::Save::from_v5(snapshot));
    }
    if version == 4 {
        let snapshot: v4::Save = postcard::from_bytes(&raw).map_err(payload)?;
        return from_v6(v6::Save::from_v5(v5::Save::from_v4(snapshot)));
    }
    let species =
        || SpeciesTable::builtin_for(&materials).map_err(|e| WorldError::Species(e.to_string()));
    let snapshot = match version {
        1 | 2 => {
            let species = species()?;
            let v2 = if version == 1 {
                let v1: v1::Save = postcard::from_bytes(&raw).map_err(payload)?;
                v2::Save::from_v1(v1, |id| {
                    species
                        .get(SpeciesId(id))
                        .map_or(0, |s| s.maturity_days.saturating_mul(LIFE_DAY_TICKS))
                })
            } else {
                postcard::from_bytes(&raw).map_err(payload)?
            };
            v3::Save::from_v2(v2, |id| {
                species.get(SpeciesId(id)).map(|s| v3::Before {
                    palette_morph: s.palette_morph,
                    morphs: s.morphs.clone(),
                })
            })
        }
        3 => postcard::from_bytes(&raw).map_err(payload)?,
        v => return Err(SaveError::UnsupportedVersion(v)),
    };
    let species = species()?;
    let seed = snapshot.seed;
    let snapshot = v4::Save::from_v3(snapshot, |id, s| {
        let bands = species
            .get(SpeciesId(s))
            .map_or((0, DEPTH_BANDS - 1), |s| (s.bands[0], s.bands[1]));
        default_band(seed, id, bands)
    });
    from_v6(v6::Save::from_v5(v5::Save::from_v4(snapshot)))
}

/// Checks the envelope (magic, version, length, checksum) without decoding
/// the snapshot. Returns the format version.
///
/// # Errors
///
/// As [`decode`], for the envelope.
pub fn check(bytes: &[u8]) -> Result<u16, SaveError> {
    open(bytes).map(|(version, _)| version)
}

/// Validates the envelope; returns the version and the payload.
fn open(bytes: &[u8]) -> Result<(u16, &[u8]), SaveError> {
    if bytes.len() < MAGIC.len() || bytes[..MAGIC.len()] != MAGIC {
        return Err(SaveError::NotASave);
    }
    if bytes.len() < HEADER_LEN {
        return Err(SaveError::Truncated {
            have: bytes.len(),
            want: HEADER_LEN,
        });
    }
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let u32_at =
        |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let version = u16_at(8);
    if version == 0 || version > FORMAT_VERSION || u16_at(10) != 0 {
        return Err(SaveError::UnsupportedVersion(version));
    }
    let len = u32_at(12) as usize;
    let want = HEADER_LEN + len;
    match bytes.len() {
        have if have < want => return Err(SaveError::Truncated { have, want }),
        have if have > want => return Err(SaveError::TrailingBytes(have - want)),
        _ => {}
    }
    let payload = &bytes[HEADER_LEN..];
    if crc32fast::hash(payload) != u32_at(16) {
        return Err(SaveError::Checksum);
    }
    Ok((version, payload))
}

/// Decompresses an LZ4 block with its size prepended, refusing sizes above
/// [`MAX_PAYLOAD`] or beyond what LZ4 can expand the input to.
fn decompress(payload: &[u8]) -> Result<Vec<u8>, SaveError> {
    let Some(size) = payload.get(..4) else {
        return Err(SaveError::Payload("no size".to_owned()));
    };
    let size = u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize;
    // LZ4 expands at most about 255:1.
    if size > MAX_PAYLOAD || size > payload.len().saturating_mul(255) {
        return Err(SaveError::Payload(format!("implausible size {size}")));
    }
    lz4_flex::block::decompress_size_prepended(payload)
        .map_err(|e| SaveError::Payload(e.to_string()))
}

/// Run-length encodes `values`: (run length, value) pairs.
pub(crate) fn runs<T: Copy + PartialEq>(values: impl IntoIterator<Item = T>) -> Vec<(u32, T)> {
    let mut out: Vec<(u32, T)> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some((n, last)) if *last == v && *n < u32::MAX => *n += 1,
            _ => out.push((1, v)),
        }
    }
    out
}

/// Expands runs into exactly `len` values.
///
/// # Errors
///
/// Returns [`SaveError::Invalid`] if the runs don't add up to `len`.
pub(crate) fn unrun<T: Copy>(
    runs: &[(u32, T)],
    len: usize,
    what: &str,
) -> Result<Vec<T>, SaveError> {
    let total: u64 = runs.iter().map(|&(n, _)| u64::from(n)).sum();
    if total != len as u64 {
        return Err(SaveError::Invalid(format!(
            "{what} covers {total} cells, the grid has {len}"
        )));
    }
    let mut out = Vec::with_capacity(len);
    for &(n, v) in runs {
        out.extend(core::iter::repeat_n(v, n as usize));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v28_round_trips_sizes_and_v27_uses_medium() {
        use crate::{DeviceKind, FilterSize};
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        let internal = world
            .add_device(DeviceKind::InternalFilter, 4, 45, false)
            .unwrap()
            .unwrap();
        let sponge = world
            .add_device(DeviceKind::SpongeFilter, 72, 50, false)
            .unwrap()
            .unwrap();
        world.tick();
        let old = wrap(27, &postcard::to_allocvec(&world.to_v26()).unwrap());
        let migrated = decode(&old, materials.clone()).unwrap();
        assert_eq!(migrated.state_hash(), world.state_hash());
        assert!(migrated.devices().all(|d| d.size == FilterSize::Medium));

        assert!(world.set_device_size(internal, FilterSize::Small));
        assert!(world.set_device_size(sponge, FilterSize::Large));
        assert!(world.set_device_maturity(sponge, 0.25));
        world.tick();
        let encoded = encode(&world);
        assert_eq!(check(&encoded), Ok(FORMAT_VERSION));
        let mut loaded = decode(&encoded, materials).unwrap();
        assert_eq!(loaded.state_hash(), world.state_hash());
        assert_eq!(loaded.device(internal).unwrap().size, FilterSize::Small);
        assert_eq!(loaded.device(sponge).unwrap().size, FilterSize::Large);
        assert_eq!(encode(&loaded), encoded);
        for _ in 0..5 {
            loaded.tick();
            world.tick();
            assert_eq!(loaded.state_hash(), world.state_hash());
        }
    }

    #[test]
    fn v28_rejects_invalid_device_sizes() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        world
            .add_device(crate::DeviceKind::InternalFilter, 4, 36, false)
            .unwrap()
            .unwrap();
        world
            .add_device(crate::DeviceKind::Bubbler, 44, 60, false)
            .unwrap()
            .unwrap();
        let snapshot = world.to_v28();
        for records in [
            Vec::new(),
            vec![snapshot.device_sizes[0].clone(); 2],
            vec![
                v28::DeviceSize {
                    id: 99,
                    name: "medium".into(),
                },
                snapshot.device_sizes[1].clone(),
            ],
            vec![
                v28::DeviceSize {
                    id: 1,
                    name: "giant".into(),
                },
                snapshot.device_sizes[1].clone(),
            ],
            vec![
                snapshot.device_sizes[0].clone(),
                v28::DeviceSize {
                    id: 2,
                    name: "small".into(),
                },
            ],
        ] {
            let mut invalid = snapshot.clone();
            invalid.device_sizes = records;
            let bytes = wrap(28, &postcard::to_allocvec(&invalid).unwrap());
            assert!(matches!(
                decode(&bytes, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
    }

    #[test]
    fn v28_rejects_a_smaller_size_record_for_a_larger_device() {
        use crate::{DeviceKind, FilterSize};
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        world
            .add_device_sized(DeviceKind::InternalFilter, FilterSize::Large, 4, 45, false)
            .unwrap()
            .unwrap();
        let mut snapshot = world.to_v28();
        snapshot.device_sizes[0].name = "small".into();
        let bytes = wrap(28, &postcard::to_allocvec(&snapshot).unwrap());
        assert!(matches!(
            decode(&bytes, materials),
            Err(SaveError::Invalid(_))
        ));
    }

    #[test]
    fn v26_satiety_migrates_to_the_same_fraction_of_a_full_stomach() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        let tetra = world.species().id("neon_tetra").unwrap();
        let fish = world.add_creature(tetra, 32, 20).unwrap();
        for (old_ticks, new_ticks) in [
            (0, 0),
            (600, 9_000),
            (1_800, 27_000),
            (2_400, 36_000),
            (3_000, 36_000),
        ] {
            assert!(world.set_creature_satiety(fish, old_ticks));
            let old = wrap(26, &postcard::to_allocvec(&world.to_v26()).unwrap());
            let loaded = decode(&old, materials.clone()).unwrap();
            assert!(world.set_creature_satiety(fish, new_ticks));
            assert_eq!(loaded.state_hash(), world.state_hash());

            let bytes = encode(&loaded);
            assert_eq!(check(&bytes), Ok(FORMAT_VERSION));
            let loaded_again = decode(&bytes, materials.clone()).unwrap();
            assert_eq!(loaded_again.state_hash(), world.state_hash());
        }
    }

    #[test]
    fn v28_loads_in_simple_ecosystem_mode() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        world.add_to_field(crate::FieldKind::Nutrient, 0, 0, 0.5);
        let old = wrap(28, &postcard::to_allocvec(&world.to_v28()).unwrap());
        let loaded = decode(&old, materials).unwrap();
        assert_eq!(loaded.ecosystem_mode(), crate::EcosystemMode::Simple);
        assert_eq!(loaded.state_hash(), world.state_hash());
        assert!(loaded.try_field(crate::FieldKind::Ammonia).is_none());
    }

    /// A Full tank with a 200 W heater set to 28 °C.
    fn world_with_a_heater() -> (World, crate::DeviceId) {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials).unwrap();
        world.set_ecosystem_mode(crate::EcosystemMode::Full);
        let id = world
            .add_device_sized(
                crate::DeviceKind::Heater,
                crate::FilterSize::Large,
                4,
                40,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(world.set_heater_target(id, 28.0), Some(28.0));
        (world, id)
    }

    #[test]
    fn a_heaters_size_and_target_are_saved() {
        let (world, id) = world_with_a_heater();
        let loaded = decode(&encode(&world), MaterialTable::builtin().unwrap()).unwrap();
        let d = loaded.device(id).unwrap();
        assert_eq!(d.kind, crate::DeviceKind::Heater);
        assert_eq!(d.size, crate::FilterSize::Large);
        assert_eq!(d.target.to_bits(), 28.0_f32.to_bits());
        assert_eq!(loaded.state_hash(), world.state_hash());
    }

    #[test]
    fn earlier_saves_load_heaters_at_the_default_target() {
        let (world, id) = world_with_a_heater();
        let default = crate::DEFAULT_HEATER_TARGET.to_bits();
        // Version 29 has no targets at all.
        let old = wrap(29, &postcard::to_allocvec(&world.to_v29()).unwrap());
        let loaded = decode(&old, MaterialTable::builtin().unwrap()).unwrap();
        let d = loaded.device(id).unwrap();
        assert_eq!(
            (d.size, d.target.to_bits()),
            (crate::FilterSize::Large, default)
        );
        // Version 30 stored a tank-level heater, which is ignored.
        let v30 = v30::Save {
            base: world.to_v29(),
            heater: v30::Heater {
                on: false,
                target: 31.0,
            },
        };
        let old = wrap(30, &postcard::to_allocvec(&v30).unwrap());
        let loaded = decode(&old, MaterialTable::builtin().unwrap()).unwrap();
        assert_eq!(loaded.ecosystem_mode(), crate::EcosystemMode::Full);
        assert_eq!(loaded.device(id).unwrap().target.to_bits(), default);
    }

    #[test]
    fn rejects_an_invalid_heater_target() {
        let (world, id) = world_with_a_heater();
        let mut other = world.clone();
        let filter = other
            .add_device(crate::DeviceKind::InternalFilter, 600, 40, false)
            .unwrap()
            .unwrap();
        let mut cases = Vec::new();
        for target in [f32::NAN, 5.0, 50.0] {
            let mut bad = world.to_v31();
            bad.heater_targets[0].target = target;
            cases.push(bad);
        }
        // A duplicate record, and one for a device that isn't a heater or is missing.
        let mut dup = world.to_v31();
        dup.heater_targets.push(dup.heater_targets[0]);
        cases.push(dup);
        for wrong in [filter.0, 99] {
            let mut bad = other.to_v31();
            bad.heater_targets.push(v31::HeaterTarget {
                id: wrong,
                target: 25.0,
            });
            cases.push(bad);
        }
        assert_eq!(world.to_v31().heater_targets[0].id, id.0);
        for bad in cases {
            let bytes = wrap(FORMAT_VERSION, &postcard::to_allocvec(&bad).unwrap());
            assert!(
                matches!(
                    decode(&bytes, MaterialTable::builtin().unwrap()),
                    Err(SaveError::Invalid(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn rejects_invalid_full_ecosystem_fields() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        world.set_ecosystem_mode(crate::EcosystemMode::Full);
        let snapshot = world.to_v29();
        for values in [
            vec![],
            vec![f32::NAN; world.field(crate::FieldKind::O2).values().len()],
        ] {
            let mut bad = snapshot.clone();
            bad.ecosystem.as_mut().unwrap()[3].values = values;
            let bytes = wrap(29, &postcard::to_allocvec(&bad).unwrap());
            assert!(matches!(
                decode(&bytes, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
    }

    #[test]
    fn v25_food_loads_unbanded() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        let food = materials.id("sinking_pellet").unwrap();
        world.set_build_band(Some(4));
        world.set_cell(8, 0, food).unwrap();
        let old = wrap(25, &postcard::to_allocvec(&world.to_v25()).unwrap());
        let loaded = decode(&old, materials).unwrap();
        assert_eq!(loaded.cells(), world.cells());
        assert_eq!(loaded.powder_band(8), None);
        assert_ne!(loaded.state_hash(), world.state_hash());
    }

    #[test]
    fn v26_rejects_invalid_powder_band_entries() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        let food = materials.id("sinking_pellet").unwrap();
        let sand = materials.id("sand").unwrap();
        world.set_cell(1, 0, food).unwrap();
        world.set_cell(2, 0, sand).unwrap();
        let snapshot = world.to_v26();
        for bands in [
            vec![(0, 1)],
            vec![(1, crate::DEPTH_BANDS)],
            vec![(1, 0), (1, 1)],
            vec![(2, 1)],
            vec![(u32::MAX, 1)],
        ] {
            let mut invalid = snapshot.clone();
            invalid.powder_bands = bands;
            let bytes = wrap(26, &postcard::to_allocvec(&invalid).unwrap());
            assert!(matches!(
                decode(&bytes, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
    }

    #[test]
    fn v23_need_observations_migrate_to_the_species_slot() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        let tetra = world.species().id("neon_tetra").unwrap();
        let gourami = world.species().id("honey_gourami").unwrap();
        world.add_creature(tetra, 40, 160).unwrap();
        world.add_creature(tetra, 50, 160).unwrap();
        // The short run ends before its first breath is due. A surfacing
        // decision has no v23 code, and this checks the observations.
        let surface = i64::try_from(world.surface_row()).unwrap() + 3;
        world.add_creature(gourami, 90, surface).unwrap();
        for _ in 0..12 {
            world.tick();
        }
        // Saves before v24 held no roaming extents: they start anew.
        world.forget_roaming();
        let mut before = world.to_v25();
        assert!(before.base.needs[0].observations[0] > 0);
        assert!(before.base.needs[2].observations[1] > 0);
        let old = wrap(23, &postcard::to_allocvec(&world.to_v23()).unwrap());
        // The v23 fixture has level poses, so compare both worlds at level.
        before.pitch_degrees.fill(0);
        let level = wrap(25, &postcard::to_allocvec(&before).unwrap());
        let level = decode(&level, materials.clone()).unwrap();
        let migrated = decode(&old, materials).unwrap();
        assert_eq!(migrated.to_v24().needs, before.base.needs);
        assert_eq!(migrated.state_hash(), level.state_hash());
    }

    #[test]
    fn v22_keeps_banded_grains_uncovered() {
        let materials = MaterialTable::builtin().unwrap();
        let soil = materials.id("aquasoil").unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        world.set_build_band(Some(6));
        world.set_cell(0, 10, soil).unwrap();
        let old = wrap(22, &postcard::to_allocvec(&world.to_v22()).unwrap());
        let migrated = decode(&old, materials).unwrap();
        let i = 10 * migrated.width();
        assert_eq!(migrated.covered_substrate(i), None);
        assert_eq!(migrated.substrate_front_band(i), Some(6));
        assert_eq!(migrated.state_hash(), world.state_hash());
    }

    #[test]
    fn v21_substrate_loads_in_band_zero_with_its_nutrient_charge() {
        let materials = MaterialTable::builtin().unwrap();
        let soil = materials.id("aquasoil").unwrap();
        let sand = materials.id("sand").unwrap();
        let mut world = World::new(
            crate::WorldConfig {
                width: 16,
                height: 16,
                ..crate::WorldConfig::default()
            },
            materials.clone(),
        )
        .unwrap();
        world.set_cell(0, 15, soil).unwrap();
        world.set_cell(1, 15, sand).unwrap();
        for _ in 0..100 {
            world.tick();
        }
        let charge = world.cell(0, 15).unwrap().state;
        assert!(charge > 0);
        let old = wrap(21, &postcard::to_allocvec(&world.to_v21()).unwrap());
        let migrated = decode(&old, materials).unwrap();
        let i = 15 * migrated.width();
        assert_eq!(migrated.substrate_front_band(i), Some(0));
        assert_eq!(migrated.substrate_front_band(i + 1), Some(0));
        assert_eq!(migrated.cell(0, 15).unwrap().state, charge);
        assert_eq!(migrated.state_hash(), world.state_hash());
    }

    #[test]
    fn v21_saves_build_bands_and_v20_migrates_to_derived_and_default_bands() {
        use crate::{DeviceKind, PlantStage};
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(
            crate::WorldConfig {
                width: 128,
                height: 100,
                seed: 5,
                water_level: 1.0,
            },
            materials.clone(),
        )
        .unwrap();
        let rock = materials.id("rock").unwrap();
        let soil = materials.id("aquasoil").unwrap();
        let bed = crate::Rect {
            x0: 0,
            y0: 90,
            x1: 128,
            y1: 100,
        };
        world.fill_rect(bed, soil, crate::Brush::Replace).unwrap();
        let plain = world.paint_into(30, 40, 3, rock, crate::Brush::Pour, None);
        let plain = plain.unwrap().1.unwrap();
        world.set_build_band(Some(3));
        let built = world.paint_into(90, 40, 3, rock, crate::Brush::Pour, None);
        let built = built.unwrap().1.unwrap();
        let species = world.plant_species().id("hygrophila").unwrap();
        let plant = world
            .place_plant(species, PlantStage::Mature, 60, 50, false)
            .unwrap();
        let device = world
            .add_device(DeviceKind::SpongeFilter, 100, 80, false)
            .unwrap();
        world.set_build_band(None);
        let (plant, device) = (plant.unwrap(), device.unwrap());
        assert_eq!(world.body(built).unwrap().bands.0, 3);
        assert_eq!(world.plant(plant).unwrap().band, 3);
        assert_eq!(world.device_bands(device).unwrap().0, 3);

        let saved = world.to_v21();
        assert_eq!(saved.body_fronts, vec![(built.0, 3)]);
        assert_eq!(saved.plant_bands, vec![(plant.0, 3)]);
        assert_eq!(saved.device_bands.len(), 1);
        let loaded = decode(&encode(&world), materials.clone()).unwrap();
        assert_eq!(loaded.state_hash(), world.state_hash());
        assert_eq!(
            loaded.body(built).unwrap().bands,
            world.body(built).unwrap().bands
        );
        assert_eq!(loaded.plant(plant).unwrap().band, 3);
        assert_eq!(loaded.device_bands(device), world.device_bands(device));

        // A version 20 save has no bands: bodies and plants derive theirs,
        // devices lie against the back glass.
        let old = wrap(20, &postcard::to_allocvec(&world.to_v20()).unwrap());
        let migrated = decode(&old, materials.clone()).unwrap();
        assert_eq!(check(&encode(&migrated)), Ok(FORMAT_VERSION));
        assert_eq!(
            migrated.body(plain).unwrap().bands,
            world.body(plain).unwrap().bands
        );
        assert_ne!(migrated.plant(plant).unwrap().band, 3);
        assert_eq!(
            migrated.device_bands(device),
            Some(migrated.device_bands_for(DeviceKind::SpongeFilter, None))
        );
        assert_eq!(
            migrated.device_bands(device).unwrap().1,
            crate::DEPTH_BANDS - 1
        );

        // Bands outside the tank, or for what isn't there, are rejected.
        for corrupt in [
            |s: &mut v21::Save| s.body_fronts[0].1 = 8,
            |s: &mut v21::Save| s.body_fronts[0].0 = 999,
            |s: &mut v21::Save| s.plant_bands[0].1 = 200,
            |s: &mut v21::Save| s.plant_bands[0].0 = 999,
            |s: &mut v21::Save| s.device_bands[0].1 = [5, 2],
            |s: &mut v21::Save| s.device_bands[0].1 = [0, 8],
            |s: &mut v21::Save| s.device_bands[0].0 = 999,
        ] {
            let mut bad = world.to_v21();
            corrupt(&mut bad);
            let bytes = wrap(21, &postcard::to_allocvec(&bad).unwrap());
            assert!(matches!(
                decode(&bytes, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
    }

    #[test]
    fn v19_saves_the_time_ratio_and_v18_migrates_to_real_time() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        let betta = world.species().id("betta").unwrap();
        let fish = world.add_creature(betta, 32, 20).unwrap();

        // A version 18 save restores the tank at real time with scaled satiety.
        assert!(world.set_creature_satiety(fish, 1_800));
        let old = wrap(18, &postcard::to_allocvec(&world.to_v18()).unwrap());
        let migrated = decode(&old, materials.clone()).unwrap();
        assert!((migrated.time_ratio() - 1.0).abs() < f32::EPSILON);
        assert!(world.set_creature_satiety(fish, 27_000));
        assert_eq!(migrated.state_hash(), world.state_hash());
        assert_eq!(check(&encode(&migrated)), Ok(FORMAT_VERSION));

        // Ratio and fraction round-trip, and the tank carries on the same.
        world.set_time_ratio(2.5);
        for _ in 0..7 {
            world.tick();
        }
        let saved = world.to_v19();
        assert!((saved.time_ratio - 2.5).abs() < f32::EPSILON);
        assert_eq!(saved.life_accum, 500);
        let mut loaded = decode(&encode(&world), materials.clone()).unwrap();
        assert!((loaded.time_ratio() - 2.5).abs() < f32::EPSILON);
        assert_eq!(loaded.state_hash(), world.state_hash());
        for _ in 0..50 {
            world.tick();
            loaded.tick();
        }
        assert_eq!(loaded.state_hash(), world.state_hash());
        assert_ne!(loaded.state_hash(), migrated.state_hash());

        for (time_ratio, life_accum) in [
            (f32::NAN, 0),
            (f32::INFINITY, 0),
            (0.0, 0),
            (0.05, 0),
            (100.5, 0),
            (1.0, 1000),
        ] {
            let mut bad = world.to_v19();
            (bad.time_ratio, bad.life_accum) = (time_ratio, life_accum);
            let bytes = wrap(19, &postcard::to_allocvec(&bad).unwrap());
            assert!(matches!(
                decode(&bytes, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
    }

    #[test]
    fn v18_swim_pitch_migrates_to_degrees_and_v17_starts_level() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        let tetra = world.species().id("neon_tetra").unwrap();
        let nerite = world.species().id("nerite").unwrap();
        world.add_creature(tetra, 32, 20).unwrap();
        world.add_creature(nerite, 48, 30).unwrap();

        let old = wrap(17, &postcard::to_allocvec(&world.to_v17()).unwrap());
        let level = decode(&old, materials.clone()).unwrap();
        assert!(level.creatures().iter().all(|c| c.pitch_degrees() == 0));
        // v17 has no social observation. Compare the pitch hash against
        // the v18 migration of the same creatures, with the same needs.
        let old = wrap(18, &postcard::to_allocvec(&world.to_v18()).unwrap());
        let unpitched = decode(&old, materials.clone()).unwrap();
        assert_eq!(level.state_hash(), unpitched.state_hash());

        let mut saved = world.to_v18();
        saved.pitches[0] = -1;
        let bytes = wrap(18, &postcard::to_allocvec(&saved).unwrap());
        let posed = decode(&bytes, materials.clone()).unwrap();
        assert_ne!(posed.state_hash(), level.state_hash());
        assert_eq!(posed.creatures()[0].pitch_degrees(), -45);
        let bytes = encode(&posed);
        assert_eq!(check(&bytes), Ok(FORMAT_VERSION));
        let loaded = decode(&bytes, materials.clone()).unwrap();
        assert_eq!(loaded.creatures()[0].pitch_degrees(), -45);
        assert_eq!(loaded.state_hash(), posed.state_hash());

        for invalid in [vec![-1], vec![3, 0], vec![0, -1]] {
            saved.pitches = invalid;
            let bytes = wrap(18, &postcard::to_allocvec(&saved).unwrap());
            assert!(matches!(
                decode(&bytes, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
    }

    #[test]
    fn v24_pitch_migrates_and_whole_degrees_round_trip() {
        let materials = MaterialTable::builtin().unwrap();
        let mut world = World::new(crate::WorldConfig::default(), materials.clone()).unwrap();
        for (name, x) in [("neon_tetra", 32), ("betta", 48), ("nerite", 64)] {
            world
                .add_creature(world.species().id(name).unwrap(), x, 30)
                .unwrap();
        }

        let mut old = world.to_v24();
        old.base.base.pitches = vec![-2, 1, 0];
        let bytes = wrap(24, &postcard::to_allocvec(&old).unwrap());
        let migrated = decode(&bytes, materials.clone()).unwrap();
        assert_eq!(migrated.creatures()[0].pitch_degrees(), -90);
        assert_eq!(migrated.creatures()[1].pitch_degrees(), 45);
        assert_eq!(migrated.creatures()[2].pitch_degrees(), 0);

        let mut saved = migrated.to_v25();
        saved.pitch_degrees[1] = 20;
        let mut posed = World::from_v25(saved.clone(), materials.clone()).unwrap();
        assert_ne!(posed.state_hash(), migrated.state_hash());
        let bytes = encode(&posed);
        assert_eq!(check(&bytes), Ok(FORMAT_VERSION));
        let mut loaded = decode(&bytes, materials.clone()).unwrap();
        assert_eq!(loaded.creatures()[0].pitch_degrees(), -90);
        assert_eq!(loaded.creatures()[1].pitch_degrees(), 20);
        assert_eq!(loaded.state_hash(), posed.state_hash());
        assert_eq!(encode(&loaded), bytes);
        for _ in 0..20 {
            posed.tick();
            loaded.tick();
        }
        assert_eq!(loaded.state_hash(), posed.state_hash());

        for invalid in [vec![20, 0], vec![91, 0, 0], vec![-91, 0, 0], vec![0, 0, 20]] {
            saved.pitch_degrees = invalid;
            let bytes = wrap(25, &postcard::to_allocvec(&saved).unwrap());
            assert!(matches!(
                decode(&bytes, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
    }

    #[test]
    fn v15_and_v16_algae_material_migrates_to_water() {
        let materials = MaterialTable::builtin().unwrap();
        let mut w = World::new(
            crate::WorldConfig {
                width: 16,
                height: 16,
                ..crate::WorldConfig::default()
            },
            materials.clone(),
        )
        .unwrap();
        let sand = materials.id("sand").unwrap();
        let (algae, water) = (
            materials.id("algae").unwrap(),
            materials.id("water").unwrap(),
        );
        w.set_cell(3, 15, sand).unwrap();
        let with_algae = |grid: &mut v1::Grid| {
            let mut ids = unrun(&grid.materials, 16 * 16, "test grid").unwrap();
            ids[14 * 16 + 3] = algae.0;
            grid.materials = runs(ids);
        };
        let mut v15 = w.to_v15();
        with_algae(&mut v15.base.base.base.base.base.base.grid);
        // Version 16 (the snails' panes) predates the coat too.
        let mut v16 = w.to_v16();
        with_algae(&mut v16.base.base.base.base.base.base.base.grid);
        for bytes in [
            wrap(15, &postcard::to_allocvec(&v15).unwrap()),
            wrap(16, &postcard::to_allocvec(&v16).unwrap()),
        ] {
            let migrated = decode(&bytes, materials.clone()).unwrap();
            assert_eq!(migrated.cell(3, 14).unwrap().material, water);
            assert_eq!(migrated.cell(3, 15).unwrap().material, sand);
            assert!(migrated.coat().iter().all(|&v| v == 0));
            assert_eq!(migrated.material_counts()[usize::from(algae.0)], 0);
            assert_eq!(check(&encode(&migrated)), Ok(FORMAT_VERSION));
        }
    }

    #[test]
    fn v17_rejects_unknown_coat_and_glass_varieties() {
        let materials = MaterialTable::builtin().unwrap();
        let mut w = World::new(
            crate::WorldConfig {
                width: 16,
                height: 16,
                ..crate::WorldConfig::default()
            },
            materials.clone(),
        )
        .unwrap();
        let sand = materials.id("sand").unwrap();
        w.set_cell(3, 15, sand).unwrap();
        assert!(w.set_algae_coat(3, 15, 7));
        let mut coat = w.coat().to_vec();
        assert_eq!(coat[15 * 16 + 3], 0x17);
        assert!(decode(&encode(&w), materials.clone()).is_ok());
        // The known varieties load; bare, unused and dense-less bytes don't.
        for variety in 1u8..=4 {
            coat[15 * 16 + 3] = variety << 4 | 7;
            let mut saved = w.to_v17();
            saved.coat = runs(coat.iter().copied());
            let bytes = wrap(17, &postcard::to_allocvec(&saved).unwrap());
            let loaded = decode(&bytes, materials.clone()).unwrap();
            assert_eq!(loaded.coat()[15 * 16 + 3], variety << 4 | 7);
            assert_eq!(loaded.coated_cells_of(variety), 1);
        }
        for bad in [0x07u8, 0x57, 0xf7, 0x30] {
            coat[15 * 16 + 3] = bad;
            let mut saved = w.to_v17();
            saved.coat = runs(coat.iter().copied());
            let bytes = wrap(17, &postcard::to_allocvec(&saved).unwrap());
            assert!(
                matches!(
                    decode(&bytes, materials.clone()),
                    Err(SaveError::Invalid(_))
                ),
                "byte {bad:#04x}"
            );
        }
        // The glass planes are checked the same way, and the front's cap.
        let mut saved = w.to_v17();
        let planes = w.front_glass_algae().len();
        for (byte, ok) in [(0x35u8, true), (0x36, false), (0x55, false), (0x30, false)] {
            let mut front = vec![0; planes];
            front[0] = byte;
            saved.front = runs(front);
            let bytes = wrap(17, &postcard::to_allocvec(&saved).unwrap());
            assert_eq!(decode(&bytes, materials.clone()).is_ok(), ok, "{byte:#04x}");
        }
    }

    #[test]
    fn runs_round_trip() {
        let v = [0u8, 0, 0, 5, 5, 1, 0, 0];
        let r = runs(v);
        assert_eq!(r, vec![(3, 0), (2, 5), (1, 1), (2, 0)]);
        assert_eq!(unrun(&r, v.len(), "x").unwrap(), v);
        assert!(unrun(&r, 9, "x").is_err());
        assert_eq!(runs(core::iter::empty::<u8>()), Vec::new());
    }

    /// D27: loading a version 11 tank turns each filter outlet into an
    /// internal filter on the nearer glass, at the outlet's height; one
    /// with no room for a filter stays a legacy outlet.
    #[test]
    fn version_11_filter_outlets_become_internal_filters() {
        let mut w = World::new(
            crate::WorldConfig {
                width: 160,
                height: 90,
                seed: 3,
                water_level: 0.9,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let outlet = w.materials().id("filter_outlet").unwrap();
        let rock = w.materials().id("rock").unwrap();
        w.paint(3, 40, 1, outlet, crate::Brush::Pour).unwrap();
        w.paint(40, 75, 1, outlet, crate::Brush::Pour).unwrap();
        // The right side is solid rock: no room on that glass.
        let rocky = crate::Rect {
            x0: 120,
            y0: 9,
            x1: 160,
            y1: 90,
        };
        w.fill_rect(rocky, rock, crate::Brush::Replace).unwrap();
        w.paint(150, 60, 1, outlet, crate::Brush::Replace).unwrap();
        for _ in 0..20 {
            w.tick();
        }
        let raw = postcard::to_allocvec(&w.to_v11()).unwrap();
        let bytes = wrap(11, &raw);
        assert_eq!(check(&bytes), Ok(11));
        let mut loaded = decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
        let devices: Vec<_> = loaded.devices().copied().collect();
        assert_eq!(devices.len(), 2);
        let art = loaded.device_kinds().get(crate::DeviceKind::InternalFilter);
        for (d, row) in devices.iter().zip([40, 75]) {
            assert!(!d.facing_left && d.x == 0, "on the left glass: {d:?}");
            assert_eq!(d.y + art.size.1 / 2, row, "{d:?}");
        }
        // The walled-in outlet is still there, still driving the jet.
        let counts = loaded.material_counts();
        assert_eq!(counts[usize::from(outlet.0)], 9);
        // Its cells are gone from the glass; the filters drive the jet.
        assert_ne!(loaded.cell(3, 40).unwrap().material, outlet);
        for _ in 0..2 {
            loaded.tick();
        }
        assert!(loaded.current_at(30, 32)[0] > 1.0);
        assert!(loaded.current_at(30, 68)[0] > 1.0);
        // It saves as version 12 and loads to the same state.
        let again = encode(&loaded);
        assert_eq!(check(&again), Ok(FORMAT_VERSION));
        let back = decode(&again, MaterialTable::builtin().unwrap()).unwrap();
        assert_eq!(back.state_hash(), loaded.state_hash());
        assert_eq!(back.devices().count(), 2);
        // A device listed where its cells aren't, or on top of another, is
        // rejected.
        let table = || MaterialTable::builtin().unwrap();
        let mut moved = loaded.to_v12();
        moved.devices[0].x += 1;
        assert!(matches!(
            World::from_v12(moved, table()),
            Err(SaveError::Invalid(_))
        ));
        let mut twice = loaded.to_v12();
        let mut copy = twice.devices[0].clone();
        copy.id = 9;
        twice.devices.push(copy);
        assert!(matches!(
            World::from_v12(twice, table()),
            Err(SaveError::Invalid(_))
        ));
    }

    /// DV7: loading a version 12 tank turns each connected group of legacy
    /// `bubbler` cells into a bed-mounted prefab bubbler where one fits, and
    /// leaves boxed-in groups as legacy cells.
    #[test]
    fn version_12_bubblers_become_prefab_bubblers() {
        let mut w = World::new(
            crate::WorldConfig {
                width: 160,
                height: 90,
                seed: 5,
                water_level: 0.9,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let bubbler = w.materials().id("bubbler").unwrap();
        let rock = w.materials().id("rock").unwrap();
        let water = w.materials().id("water").unwrap();
        // Open legacy 5x2 bubbler on the floor.
        for dx in 0..5 {
            w.set_cell(40 + dx, 89, bubbler).unwrap();
        }
        for dx in 1..4 {
            w.set_cell(40 + dx, 88, bubbler).unwrap();
        }
        // Boxed-in legacy bubbler inside a narrow rock niche (no room for 14x6).
        w.fill_rect(
            crate::Rect {
                x0: 120,
                y0: 70,
                x1: 140,
                y1: 90,
            },
            rock,
            crate::Brush::Replace,
        )
        .unwrap();
        w.fill_rect(
            crate::Rect {
                x0: 128,
                y0: 70,
                x1: 132,
                y1: 88,
            },
            water,
            crate::Brush::Replace,
        )
        .unwrap();
        for dx in 0..3 {
            w.set_cell(129 + dx, 87, bubbler).unwrap();
        }
        let raw = postcard::to_allocvec(&w.to_v12()).unwrap();
        let bytes = wrap(12, &raw);
        assert_eq!(check(&bytes), Ok(12));

        let loaded = decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
        let devices: Vec<_> = loaded.devices().copied().collect();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].kind, crate::DeviceKind::Bubbler);
        assert_eq!(
            loaded.material_counts()[usize::from(bubbler.0)],
            3,
            "boxed-in legacy group stays legacy"
        );
        // Re-saves as current format and round-trips with identical hash.
        let again = decode(&encode(&loaded), MaterialTable::builtin().unwrap()).unwrap();
        assert_eq!(again.state_hash(), loaded.state_hash());
    }

    #[test]
    fn rejects_bad_plant_colours() {
        let mut world = World::new(
            crate::WorldConfig {
                width: 64,
                height: 32,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let soil = world.materials().id("aquasoil").unwrap();
        let bed = crate::Rect {
            x0: 0,
            y0: 26,
            x1: 64,
            y1: 32,
        };
        world.fill_rect(bed, soil, crate::Brush::Replace).unwrap();
        let rotala = world.plant_species().id("rotala").unwrap();
        world
            .paint_plant(32, 24, 0, rotala, crate::Propagule::Cuttings)
            .unwrap();
        for _ in 0..200 {
            world.tick();
        }
        let id = world.plants().next().unwrap().id.0;
        let mut good = world.to_v9();
        let colour = |plant, colour| v9::PlantColour { plant, colour };
        good.colours = vec![colour(id, 0.5)];
        let load = |s: v9::Save| World::from_v9(s, MaterialTable::builtin().unwrap());
        let loaded = load(good.clone()).unwrap();
        assert!((loaded.plants().next().unwrap().colour - 0.5).abs() < f32::EPSILON);
        for bad in [
            vec![colour(id, 1.5)],
            vec![colour(id, f32::NAN)],
            vec![colour(id + 100, 0.5)],
            vec![colour(id, 0.5), colour(id, 0.25)],
        ] {
            let mut s = good.clone();
            s.colours = bad;
            assert!(matches!(load(s), Err(SaveError::Invalid(_))));
        }
    }

    #[test]
    fn old_food_lists_gain_settled_fronds() {
        let mut world = World::new(
            crate::WorldConfig::default(),
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let frond = world.materials().id("floating_leaf").unwrap();
        world
            .paint(
                20,
                i64::try_from(world.surface_row()).unwrap(),
                0,
                frond,
                crate::Brush::Replace,
            )
            .unwrap();
        for _ in 0..20 {
            world.tick();
        }
        let mut saved = world.to_v9();
        assert_eq!(saved.life.food.iter().map(Vec::len).sum::<usize>(), 1);
        saved.life.food.iter_mut().for_each(Vec::clear);
        let restored = World::from_v9(saved, MaterialTable::builtin().unwrap()).unwrap();
        assert_eq!(restored.to_v9().life.food, world.to_v9().life.food);
    }

    #[test]
    fn rejects_snapshots_that_dont_fit() {
        let mut world = World::new(
            crate::WorldConfig {
                width: 128,
                height: 48,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let rock = world.materials().id("rock").unwrap();
        world.paint(20, 10, 3, rock, crate::Brush::Pour).unwrap();
        world.tick();
        let good = world.to_v9();
        let load = |s: v9::Save| World::from_v9(s, MaterialTable::builtin().unwrap());
        assert!(load(good.clone()).is_ok());

        let mut renamed = good.clone();
        renamed.materials[0].name = "unobtainium".to_owned();
        assert!(matches!(load(renamed), Err(SaveError::Mismatch(_))));
        let mut gone = good.clone();
        gone.species.push(v1::Named {
            id: 250,
            name: "kraken".to_owned(),
        });
        assert!(matches!(load(gone), Err(SaveError::Mismatch(_))));

        let mut short = good.clone();
        short.grid.variants.pop();
        assert!(matches!(load(short), Err(SaveError::Invalid(_))));
        let mut runs = good.clone();
        runs.grid.materials[0].0 += 1;
        assert!(matches!(load(runs), Err(SaveError::Invalid(_))));
        let mut body = good.clone();
        body.bodies[0].cells.push(128 * 48);
        assert!(matches!(load(body), Err(SaveError::Invalid(_))));
        let mut chunks = good.clone();
        chunks.chunks.pop();
        assert!(matches!(load(chunks), Err(SaveError::Invalid(_))));
        let mut listed = good.clone();
        // Cell (100, 0) lies in the second chunk.
        listed.life.living[0].push(100);
        assert!(matches!(load(listed), Err(SaveError::Invalid(_))));
        let mut field = good.clone();
        field.life.nutrient.values[0] = f32::NAN;
        assert!(matches!(load(field), Err(SaveError::Invalid(_))));
        // Corpses are no bigger than the adult and release a third of
        // their cells, as a death makes them.
        let mut dead = good.clone();
        let tetra = world.species().id("neon_tetra").unwrap();
        dead.creatures.corpses.push(v6::Corpse {
            species: tetra.0,
            cause: 0,
            x: 20 * 256,
            y: 20 * 256,
            w: 7,
            h: 3,
            facing_left: false,
            band: 3,
            died: 0,
            released: 0,
            total: 7,
            morph: 0,
            female: false,
        });
        assert!(load(dead.clone()).is_ok());
        for bad in [
            |c: &mut v6::Corpse| c.w = 255,
            |c: &mut v6::Corpse| c.h = 0,
            |c: &mut v6::Corpse| c.total = 65_535,
            |c: &mut v6::Corpse| c.released = 7,
            |c: &mut v6::Corpse| c.morph = 1,
            |c: &mut v6::Corpse| c.band = DEPTH_BANDS,
        ] {
            let mut s = dead.clone();
            bad(&mut s.creatures.corpses[0]);
            assert!(matches!(load(s), Err(SaveError::Invalid(_))));
        }
        let mut capped = good.clone();
        capped.creatures.cap = 0;
        assert!(matches!(load(capped), Err(SaveError::Invalid(_))));
        let mut big = good;
        big.width = 9000;
        assert!(matches!(load(big), Err(SaveError::World(_))));
    }

    /// Crafted version 3 saves with breeding state no tank makes: a
    /// carrying male, a pregnancy longer than the species', alleles outside
    /// its morphs, and clutches that are malformed or of a species that lays
    /// no eggs.
    #[test]
    fn rejects_bad_breeding_state() {
        let mut world = World::new(
            crate::WorldConfig {
                width: 128,
                height: 48,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let guppy = world.species().id("guppy").unwrap();
        let tetra = world.species().id("neon_tetra").unwrap();
        let nerite = world.species().id("nerite").unwrap();
        for (x, female) in [(40, false), (60, true)] {
            let traits = crate::Traits {
                female: Some(female),
                ..crate::Traits::default()
            };
            world
                .add_creature_with_traits(guppy, x, 20, traits)
                .unwrap();
        }
        let mut good = world.to_v9();
        let gestation =
            world.species().get(guppy).unwrap().breeding.unwrap().days * crate::LIFE_DAY_TICKS;
        let female = good
            .creatures
            .list
            .iter()
            .position(|c| c.base.female)
            .unwrap();
        let male = 1 - female;
        good.creatures.list[female].base.carrying = gestation;
        good.creatures.clutches.push(v3::Clutch {
            id: 1,
            species: tetra.0,
            mother: [0, 0],
            sire: [0, 0],
            hatch: 100,
            eggs: vec![130, 140],
        });
        good.creatures.next_clutch = 2;
        let load = |s: v9::Save| World::from_v9(s, MaterialTable::builtin().unwrap());
        assert!(load(good.clone()).is_ok());
        // The next clutch id is only where the search starts: 0 becomes 1.
        let mut zero = good.clone();
        zero.creatures.next_clutch = 0;
        assert!(load(zero).is_ok());

        let creature_bad: [fn(&mut v6::Creature); 3] = [
            |c| c.carrying += 1,
            |c| c.alleles = [0, 9],
            |c| c.sire = [9, 0],
        ];
        for (n, bad) in creature_bad.iter().enumerate() {
            let mut s = good.clone();
            bad(&mut s.creatures.list[female].base);
            assert!(matches!(load(s), Err(SaveError::Invalid(_))), "female {n}");
        }
        let mut carrying_male = good.clone();
        carrying_male.creatures.list[male].base.carrying = 1;
        assert!(matches!(load(carrying_male), Err(SaveError::Invalid(_))));

        let clutch_bad: [fn(&mut v3::Clutch); 7] = [
            |c| c.id = 0,
            |c| c.species = 250,
            |c| c.mother = [0, 9],
            |c| c.sire = [9, 9],
            |c| c.eggs = vec![140, 130],
            |c| c.eggs = vec![130, 130],
            |c| c.eggs = vec![128 * 48],
        ];
        for (n, bad) in clutch_bad.iter().enumerate() {
            let mut s = good.clone();
            bad(&mut s.creatures.clutches[0]);
            assert!(matches!(load(s), Err(SaveError::Invalid(_))), "clutch {n}");
        }
        let mut snail = good.clone();
        snail.creatures.clutches[0].species = nerite.0;
        assert!(matches!(load(snail), Err(SaveError::Invalid(_))));
        let mut live = good.clone();
        live.creatures.clutches[0].species = guppy.0;
        assert!(matches!(load(live), Err(SaveError::Invalid(_))));
        let mut twice = good.clone();
        let again = twice.creatures.clutches[0].clone();
        twice.creatures.clutches.push(again);
        assert!(matches!(load(twice), Err(SaveError::Invalid(_))));
        let mut many = good;
        let one = many.creatures.clutches[0].clone();
        many.creatures.clutches = (1..=65)
            .map(|id| v3::Clutch { id, ..one.clone() })
            .collect();
        assert!(matches!(load(many), Err(SaveError::Invalid(_))));
    }

    #[test]
    fn rejects_homes_outside_the_grid_or_for_species_without_one() {
        let mut world = World::new(
            crate::WorldConfig {
                width: 64,
                height: 48,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        for name in ["neon_tetra", "home_owning_crab"] {
            let s = world.species().id(name).unwrap();
            world.add_creature(s, 32, 30).unwrap();
        }
        let good = world.to_v9();
        let load = |s: v9::Save| World::from_v9(s, MaterialTable::builtin().unwrap());
        let with = |i: usize, home| {
            let mut s = good.clone();
            s.creatures.list[i].base.home = Some(home);
            load(s)
        };
        let owner = with(1, (10, 40)).unwrap();
        assert_eq!(owner.creatures()[1].home(), Some((10, 40)));
        assert!(matches!(with(1, (64, 40)), Err(SaveError::Invalid(_))));
        assert!(matches!(with(1, (10, 48)), Err(SaveError::Invalid(_))));
        assert!(matches!(with(0, (10, 40)), Err(SaveError::Invalid(_))));
    }

    #[test]
    fn rejects_pursuit_state_a_tank_wouldnt_have() {
        use crate::world::pursuit::{DRIVE_TICKS, FEAR_TICKS, HUNT_TICKS, PURSUIT_REST};
        let mut world = World::new(
            crate::WorldConfig {
                width: 64,
                height: 48,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        for name in ["betta", "neon_tetra"] {
            let s = world.species().id(name).unwrap();
            world.add_creature(s, 32, 30).unwrap();
        }
        let good = world.to_v9();
        let load = |s: v9::Save| World::from_v9(s, MaterialTable::builtin().unwrap());
        let with = |quarry: Option<u32>, pursuit: u16, fear: u16| {
            let mut s = good.clone();
            let c = &mut s.creatures.list[0];
            (c.quarry, c.pursuit, c.fear) = (quarry, pursuit, fear);
            load(s)
        };
        let hunting = with(Some(2), HUNT_TICKS.max(DRIVE_TICKS), FEAR_TICKS).unwrap();
        let betta = &hunting.creatures()[0];
        assert_eq!(betta.quarry(), Some(crate::CreatureId(2)));
        assert_eq!(betta.fear(), u32::from(FEAR_TICKS));
        assert!(with(None, PURSUIT_REST, 0).is_ok());
        let bad = [
            (Some(1), 0, 0),
            (Some(9), 0, 0),
            (Some(2), HUNT_TICKS.max(DRIVE_TICKS) + 1, 0),
            (None, PURSUIT_REST + 1, 0),
            (None, 0, FEAR_TICKS + 1),
        ];
        for (quarry, pursuit, fear) in bad {
            assert!(
                matches!(with(quarry, pursuit, fear), Err(SaveError::Invalid(_))),
                "{quarry:?} {pursuit} {fear}"
            );
        }
    }

    #[test]
    fn snaps_a_target_depth_between_bands_instead_of_rejecting_the_tank() {
        let mut world = World::new(
            crate::WorldConfig {
                width: 64,
                height: 48,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let cherry = world.species().id("cherry_shrimp").unwrap();
        world.add_creature(cherry, 32, 30).unwrap();
        let good = world.to_v9();
        let load = |z: i32, tz: i32| {
            let mut s = good.clone();
            (s.creatures.list[0].base.z, s.creatures.list[0].base.tz) = (z, tz);
            World::from_v9(s, MaterialTable::builtin().unwrap())
        };
        let target = |w: &World| w.to_v9().creatures.list[0].base.tz;
        // The Pixel save: z = tz = 1216, between bands 4 and 5 (256 per band).
        let loaded = load(1216, 1216).unwrap();
        assert_eq!(loaded.creatures()[0].band(), 5);
        assert_eq!(target(&loaded), 5 * 256);
        // A target in whole bands is kept, even when it is not the band it is in.
        assert_eq!(target(&load(2 * 256, 3 * 256).unwrap()), 3 * 256);
        // One outside the tank's depth is still rejected.
        assert!(matches!(load(1216, 8 * 256), Err(SaveError::Invalid(_))));
        assert!(matches!(load(1216, -256), Err(SaveError::Invalid(_))));
    }

    #[test]
    fn keeps_names_and_rejects_ones_a_host_wouldnt_keep() {
        let mut world = World::new(
            crate::WorldConfig {
                width: 64,
                height: 48,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let tetra = world.species().id("neon_tetra").unwrap();
        let id = world.add_creature(tetra, 32, 30).unwrap();
        world.set_creature_name(id, "Bubbles");
        let good = world.to_v9();
        assert_eq!(good.creatures.list[0].base.name, "Bubbles");
        let load = |s: v9::Save| World::from_v9(s, MaterialTable::builtin().unwrap());
        let with = |name: &str| {
            let mut s = good.clone();
            s.creatures.list[0].base.name = name.to_owned();
            load(s)
        };
        assert_eq!(
            with("Bubbles").unwrap().creatures()[0].name(),
            Some("Bubbles")
        );
        assert_eq!(with("").unwrap().creatures()[0].name(), None);
        let long = "x".repeat(crate::MAX_NAME_CHARS + 1);
        for bad in [" Bubbles", "Bub  bles", "Bub\u{7}bles", long.as_str()] {
            assert!(matches!(with(bad), Err(SaveError::Invalid(_))), "{bad:?}");
        }
    }

    /// A raft must belong to a floater plant, once, with a pose in range;
    /// a floater the save has no raft for gets one at rest.
    #[test]
    fn rejects_rafts_that_dont_fit_and_fills_in_missing_ones() {
        let mut world = World::new(
            crate::WorldConfig {
                width: 64,
                height: 48,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let duckweed = world.plant_species().id("duckweed").unwrap();
        world
            .paint_plant(20, 20, 0, duckweed, crate::Propagule::Buds)
            .unwrap();
        while world.plant_count() == 0 {
            world.tick();
        }
        // A stem cell drawn in starts a plant of the default species.
        let stem = world.materials().id("stem").unwrap();
        world.set_cell(40, 40, stem).unwrap();
        world.tick();
        assert_eq!(world.plant_count(), 2);
        let mut bad_rolls = world.to_v14();
        assert_eq!(bad_rolls.raft_rolls, [0]);
        bad_rolls.raft_rolls.clear();
        let bad_bytes = wrap(14, &postcard::to_allocvec(&bad_rolls).unwrap());
        assert!(matches!(
            decode(&bad_bytes, MaterialTable::builtin().unwrap()),
            Err(SaveError::Invalid(_))
        ));
        let good = world.to_v9();
        assert_eq!(good.rafts.len(), 1, "only the floater has a raft");
        let load = |s: v9::Save| World::from_v9(s, MaterialTable::builtin().unwrap());
        assert_eq!(load(good.clone()).unwrap().state_hash(), world.state_hash());
        let floater = good.rafts[0].plant;
        let other = good
            .plants
            .table
            .iter()
            .find(|p| p.id != floater)
            .unwrap()
            .id;
        // A raft may belong to any plant: an unrooted cutting drifts too
        // (#469), so a save with one needs no new version.
        let mut piece = good.clone();
        piece.rafts[0].plant = other;
        piece.rafts.push(good.rafts[0]);
        assert_eq!(load(piece).unwrap().to_v9().rafts.len(), 2);
        let bad: [fn(&mut v9::Raft, u16); 3] = [
            |r, _| r.plant = 999,
            |r, _| r.off = (0, 5 * 256),
            |r, _| r.vel = (-5 * 256, 0),
        ];
        for (n, bad) in bad.iter().enumerate() {
            let mut s = good.clone();
            bad(&mut s.rafts[0], other);
            assert!(matches!(load(s), Err(SaveError::Invalid(_))), "raft {n}");
        }
        let mut twice = good.clone();
        twice.rafts.push(twice.rafts[0]);
        assert!(matches!(load(twice), Err(SaveError::Invalid(_))));
        let mut missing = good;
        missing.rafts.clear();
        let filled = load(missing).unwrap();
        assert_eq!(filled.to_v9().rafts.len(), 1);
    }

    #[test]
    fn rejects_bad_envelopes() {
        let world = World::new(
            crate::WorldConfig {
                width: 16,
                height: 16,
                ..crate::WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let good = encode(&world);
        assert_eq!(check(&good), Ok(FORMAT_VERSION));
        let t = || MaterialTable::builtin().unwrap();

        assert_eq!(decode(b"PNG", t()).err(), Some(SaveError::NotASave));
        assert!(matches!(
            decode(&good[..good.len() - 1], t()),
            Err(SaveError::Truncated { .. })
        ));
        let mut long = good.clone();
        long.push(0);
        assert_eq!(decode(&long, t()).err(), Some(SaveError::TrailingBytes(1)));
        let mut newer = good.clone();
        newer[8..10].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
        assert_eq!(
            decode(&newer, t()).err(),
            Some(SaveError::UnsupportedVersion(FORMAT_VERSION + 1))
        );
        let mut flipped = good.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x40;
        assert_eq!(decode(&flipped, t()).err(), Some(SaveError::Checksum));
        // A payload with a matching checksum that claims a huge size.
        let mut bomb = good[..HEADER_LEN].to_vec();
        let payload = [0xff, 0xff, 0xff, 0x7f, 0, 0];
        bomb[12..16].copy_from_slice(&6u32.to_le_bytes());
        bomb[16..20].copy_from_slice(&crc32fast::hash(&payload).to_le_bytes());
        bomb.extend_from_slice(&payload);
        assert!(matches!(decode(&bomb, t()), Err(SaveError::Payload(_))));
    }
}
