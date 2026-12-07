//! Portrait hardscape follows the water height. Its girth, spread and
//! foothills follow the tank width, leaving room to swim around it.

use super::{
    BACK, Dab, FRONT, MID, Site, between, cling_at, dutch_root, fill_banded, int, line, root,
    species, spread, stone, uint,
};
use crate::material::MaterialId;
use crate::plants::PlantSpeciesId;
use crate::{BodyId, Brush, World, WorldError};

/// Joins control points given as (percent across from the high side,
/// percent of the way from the bed to the peak, radius as percent of the
/// width). Short, shallow fills narrow the dabs to leave water around them.
fn contour(
    site: &Site,
    (base, peak): (usize, usize),
    points: &[(usize, usize, usize)],
    weathered: bool,
) -> Vec<Dab> {
    let node = |(across, rise, radius): (usize, usize, usize)| {
        let x = site.col(site.across(across));
        let y = base - (base - peak) * rise / 100;
        let r = (site.across(radius).min(site.water_rows() / 8))
            .max(1)
            .min(y.saturating_sub(site.surface + 2).max(1))
            .min(x.min(site.w - 1 - x).saturating_sub(1).max(1));
        (int(x), int(y.min(site.h - 1 - r)), int(r))
    };
    points
        .windows(2)
        .flat_map(|pair| {
            let (from, to) = (node(pair[0]), node(pair[1]));
            if weathered {
                // Overlap the untrimmed cores of the weathered dabs, even
                // when two facets cut towards one another.
                let len = (to.0 - from.0).abs().max((to.1 - from.1).abs());
                let step = (from.2.min(to.2) / 3).max(1);
                spread(from, to, (len + step - 1) / step)
            } else {
                line(from, to)
            }
        })
        .collect()
}

/// Plant the ledges and sides of each limb or ridge visible at a given row.
/// Stagger the side on successive rows, leaving bare hardscape between patches.
fn climb(
    world: &mut World,
    site: &mut Site,
    body: BodyId,
    plants: &[(PlantSpeciesId, bool)],
    spacing: usize,
    headroom: usize,
) -> Result<(), WorldError> {
    let Some(piece) = world.body(body) else {
        return Ok(());
    };
    let water = crate::scene::material(world, "water")?;
    let bounds = piece.bounds;
    let band = site.layered.then_some(piece.bands.0);
    let rows = bounds.y0.saturating_sub(1)..bounds.y1;
    for (i, y) in rows.step_by(spacing).enumerate() {
        let mut x = bounds.x0.saturating_sub(1);
        let end = (bounds.x1 + 1).min(site.w);
        let outward = if (i % 2 == 0) == site.high_left {
            -1
        } else {
            1
        };
        let plant = plants[i % plants.len()];
        while x < end {
            let attached = [(x, y + 1), (uint(int(x) - outward), y)]
                .into_iter()
                .any(|(sx, sy)| world.body_at(sx, sy) == Some(body));
            if attached
                && y >= site.surface + headroom
                && (y - headroom..=y)
                    .all(|row| world.cell(x, row).is_some_and(|c| c.material == water))
                && cling_at(world, site, (x, y), plant, band)?
            {
                x += spacing / 2;
            } else {
                x += 1;
            }
        }
    }
    Ok(())
}

/// Fill gaps in the foreground after the rosettes are in, including the
/// high side wherever the carpet can root on the bed in front of the stones.
/// Where the water above the bed is deep, the bed is too dim for the carpets:
/// space low-light cryptocorynes along it instead.
fn carpet(
    world: &mut World,
    site: &mut Site,
    sand: std::ops::Range<usize>,
) -> Result<(), WorldError> {
    for u in 1..site.w - 1 {
        if !sand.contains(&u) {
            let x = site.col(u);
            let names: &[&str] = if (u / 12).is_multiple_of(3) {
                &["dwarf_hairgrass"]
            } else {
                &["monte_carlo", "dwarf_hairgrass"]
            };
            if let Some(plant) = site.thrives(world, x, names)? {
                root(world, site, plant, x, true, FRONT)?;
            } else if u.is_multiple_of(3)
                && let Some(plant) = site.thrives(world, x, &["cryptocoryne"])?
            {
                root(world, site, plant, x, true, FRONT)?;
            }
        }
    }
    Ok(())
}

pub(super) fn nature(
    world: &mut World,
    site: &mut Site,
    f: usize,
    wood: MaterialId,
    rock: MaterialId,
    beach: Result<usize, usize>,
) -> Result<(), WorldError> {
    let spider = site.coin();
    let band = site.bands.focal();
    let dabs = tall_wood(site, f, spider)
        .filter(|dabs| dabs.iter().all(|d| site.fits_tank_and_devices(d)));
    let trunk = if let Some(dabs) = dabs {
        site.paint(world, wood, &dabs, band, Brush::Replace)?
    } else {
        None
    };

    // Larger, partly buried stones buttress the roots. Pour them where
    // they meet the wood so a stone can't cut through a root.
    let mut mound = Vec::new();
    for (offset, radius, height) in [(-14, 9, 15), (10, 11, 19), (24, 6, 10)] {
        let x = site.col(site.across(uint(int(f) + offset)));
        let width = site.across(radius) * 2;
        let height = site.across(height).min(site.water_rows() / 5);
        let lean = (int(x) - int(site.col(site.across(f)))) / 3;
        let dabs = stone(x, site.bed_top(x), height, width, lean);
        let band = site.bands.companion(band);
        if dabs.iter().all(|d| site.fits_tank_and_devices(d))
            && let Some(body) = site.paint(world, rock, &dabs, band, Brush::Pour)?
        {
            mound.push(body);
        }
    }

    let fern = (species(world, "java_fern")?, true);
    let anubias = (species(world, "anubias")?, true);
    let moss = (species(world, "christmas_moss")?, false);
    if let Some(body) = trunk {
        climb(world, site, body, &[fern, anubias, fern], 11, 4)?;
        climb(world, site, body, &[moss], 12, 0)?;
    }
    for body in mound {
        climb(world, site, body, &[anubias, fern], 7, 3)?;
        climb(world, site, body, &[moss], 7, 0)?;
    }

    let crypt = species(world, "cryptocoryne")?;
    let sword = species(world, "amazon_sword")?;
    let stem = species(world, "hygrophila")?;
    // Put crowns in the pockets between the root flare and the stones,
    // alternating taller groups and low plants towards the beach.
    for u in (site.across(5)..site.across(93)).step_by(7) {
        let tall = u <= site.across(85) && (u / 7).is_multiple_of(3);
        let plant = if tall { sword } else { crypt };
        for v in u..(u + 7).min(site.w - 1) {
            if root(world, site, plant, site.col(v), true, MID)? {
                break;
            }
        }
    }
    for u in (site.across(8)..site.across(f + 6)).step_by(9) {
        root(world, site, stem, site.col(u), true, BACK)?;
    }
    let sand = beach.map_or(0..0, |start| start.midpoint(site.w)..site.w);
    carpet(world, site, sand)?;
    Ok(())
}

/// Two silhouettes built of tapering limbs: the thin, forked spider wood
/// and the upright snag with a wider, arched root mass.
fn tall_wood(site: &mut Site, f: usize, spider: bool) -> Option<Vec<Dab>> {
    let base = site.bed_top(site.col(site.across(f)));
    let peak = site.h - site.water_rows() * between(&mut site.rng, 81, 87) / 100;
    if peak >= base {
        return None;
    }
    let outline: &[&[(usize, usize, usize)]] = if spider {
        &[
            &[
                (f, 0, 4),
                (f - 6, 27, 3),
                (f - 2, 48, 2),
                (f - 8, 67, 2),
                (f - 13, 86, 1),
                (f - 9, 100, 0),
            ],
            &[
                (f - 6, 27, 3),
                (f - 18, 42, 2),
                (f - 22, 58, 1),
                (f - 20, 70, 0),
            ],
            &[
                (f - 2, 48, 2),
                (f + 11, 58, 2),
                (f + 16, 76, 1),
                (f + 23, 93, 0),
            ],
            &[(f + 11, 58, 2), (f + 26, 66, 1), (f + 30, 82, 0)],
            &[(f - 8, 67, 2), (f + 2, 83, 1), (f + 9, 97, 0)],
            &[(f - 13, 86, 1), (f - 21, 94, 0)],
            &[(f + 16, 76, 1), (f + 10, 87, 0)],
        ]
    } else {
        &[
            &[
                (f, 0, 7),
                (f - 8, 17, 7),
                (f - 13, 34, 5),
                (f - 11, 53, 5),
                (f - 8, 76, 4),
                (f - 9, 94, 3),
                (f - 5, 100, 1),
            ],
            &[(f - 13, 34, 4), (f - 20, 41, 2), (f - 22, 58, 1)],
            &[
                (f - 8, 17, 6),
                (f + 9, 27, 5),
                (f + 20, 21, 3),
                (f + 26, 11, 2),
                (f + 32, 10, 1),
            ],
            &[(f - 11, 53, 4), (f, 62, 2), (f + 8, 64, 1), (f + 13, 70, 0)],
            &[(f - 8, 76, 3), (f - 17, 86, 2), (f - 19, 96, 1)],
        ]
    };
    let mut dabs: Vec<_> = outline
        .iter()
        .flat_map(|points| contour(site, (base, peak), points, false))
        .collect();
    // A root bends down to the actual bed at each end of the flare.
    for (toe, bend) in [(f - 21, f - 16), (f + 21, f + 10)] {
        let x = site.col(site.across(toe));
        let r = int(site.across(if spider { 2 } else { 4 })).max(1);
        let knee = (
            int(site.col(site.across(bend))),
            int(base.saturating_sub(site.across(if spider { 2 } else { 6 }))),
            r,
        );
        dabs.extend(line((int(site.col(site.across(f))), int(base), r), knee));
        dabs.extend(line(knee, (int(x), int(site.bed_top(x)), 1)));
    }
    Some(dabs)
}

const MAIN_RIDGE: [(usize, usize, usize); 7] = [
    (24, 0, 13),
    (22, 16, 14),
    (27, 34, 12),
    (28, 53, 11),
    (34, 77, 7),
    (35, 90, 6),
    (40, 100, 2),
];
const COMPANION_RIDGE: [(usize, usize, usize); 7] = [
    (77, 0, 11),
    (80, 17, 12),
    (76, 39, 12),
    (76, 53, 9),
    (69, 73, 10),
    (67, 92, 6),
    (61, 100, 2),
];

pub(super) fn iwagumi(
    world: &mut World,
    site: &mut Site,
    rock: MaterialId,
) -> Result<(), WorldError> {
    // A sand lane through the lower opening, with carpet along its edges.
    let (start, end) = (site.across(41), site.across(60));
    let sand = crate::scene::material(world, "sand")?;
    let depth = (site.w / 80).max(1);
    for u in start..end {
        let x = site.col(u);
        let height = site.profile[x];
        fill_banded(
            world,
            (x, x + 1),
            height.saturating_sub(depth)..height,
            sand,
            Brush::Replace,
            site.layering,
        )?;
    }

    let main_band = site.bands.focal();
    let anubias = (species(world, "anubias")?, true);
    let moss = (species(world, "java_moss")?, false);
    let christmas = (species(world, "christmas_moss")?, true);
    for (top, band, profile) in [
        (between(&mut site.rng, 60, 63), main_band, &MAIN_RIDGE),
        (
            between(&mut site.rng, 51, 56),
            site.bands.companion(main_band),
            &COMPANION_RIDGE,
        ),
    ] {
        let base = site.bed_top(site.col(site.across(profile[0].0)));
        let peak = site.h - site.water_rows() * top / 100;
        let dabs = contour(site, (base, peak), profile, true);
        if site.fits(&dabs, 0)
            && let Some(body) = site.paint(world, rock, &dabs, band, Brush::Replace)?
        {
            climb(world, site, body, &[anubias], 19, 3)?;
            climb(world, site, body, &[christmas, moss], 10, 0)?;
        }
    }
    for (across, radius, height) in [(12, 7, 16), (37, 6, 10), (89, 6, 12)] {
        let x = site.col(site.across(across));
        let width = site.across(radius) * 2;
        let height = site.across(height).min(site.water_rows() / 6);
        let dabs = stone(
            x,
            site.bed_top(x),
            height,
            width,
            if site.high_left { 2 } else { -2 },
        );
        if dabs.iter().all(|d| site.fits_tank_and_devices(d)) {
            let band = site.bands.companion(main_band);
            if let Some(body) = site.paint(world, rock, &dabs, band, Brush::Pour)? {
                climb(world, site, body, &[anubias], 7, 3)?;
                climb(world, site, body, &[christmas], 7, 0)?;
            }
        }
    }
    let crypt = species(world, "cryptocoryne")?;
    for (lo, hi) in [(3, 44), (56, 98)] {
        let end = site.across(hi);
        for u in (site.across(lo)..end).step_by(8) {
            for v in u..(u + 8).min(end) {
                if root(world, site, crypt, site.col(v), true, MID)? {
                    break;
                }
            }
        }
    }
    // Let the carpet spill a few cells onto each edge of the sand.
    carpet(world, site, site.across(45)..site.across(56))
}

/// Taller, mature plants form the rear streets of both kinds of portrait
/// Dutch tank. In a flat tank the shorter streets step down across the
/// terraces; depth bands give the layered tank a shelf in front of them.
pub(super) fn dutch(world: &mut World, site: &mut Site) -> Result<(), WorldError> {
    let width = (site.w / 7).clamp(8, 56);
    let rear = ["vallisneria", "hygrophila", "cabomba", "ludwigia"];
    let middle = ["cryptocoryne", "bacopa", "ludwigia"];
    let mut start = 1;
    let mut i = 0;
    while start < site.w - 1 {
        let street_width = width * between(&mut site.rng, 85, 115) / 100;
        let end = (start + street_width).min(site.w - 1);
        // On a flat grid, reserve the downhill end of each street for
        // shorter plants, so their tops break the outline of the rear row.
        let rear_end = if site.layered {
            end
        } else {
            start + (end - start).div_ceil(2)
        };
        let tall = site.layered || start < site.across(78);
        // A street whose bed is too dim for its species and hygrophila falls
        // back to vallisneria, unchecked: it may still thin out there (#583).
        let street = site.col(start);
        let sp = site
            .thrives(world, street, &[rear[i % rear.len()], "hygrophila"])?
            .map_or_else(|| species(world, "vallisneria"), Ok)?;
        for u in (start..rear_end).step_by(5) {
            root(world, site, sp, site.col(u), tall, (6, 7))?;
        }

        let mid_start = if site.layered { start } else { rear_end };
        let mid = middle[i % middle.len()];
        let sp = site
            .thrives(world, street, &[mid])?
            .map_or_else(|| species(world, "cryptocoryne"), Ok)?;
        let crypt = species(world, "cryptocoryne")? == sp;
        for u in (mid_start..end).step_by(4) {
            if site.layered {
                dutch_root(world, site, sp, u, 3, crypt)?;
            } else {
                root(world, site, sp, site.col(u), false, MID)?;
            }
        }
        start = end + 1;
        i += 1;
    }

    for u in (1..site.w - 1).step_by(2) {
        let x = site.col(u);
        let Some(carpet) = site.thrives(world, x, &["monte_carlo", "dwarf_hairgrass"])? else {
            continue;
        };
        if site.layered {
            dutch_root(world, site, carpet, u, 1, true)?;
        } else {
            root(world, site, carpet, x, true, FRONT)?;
        }
    }
    Ok(())
}
