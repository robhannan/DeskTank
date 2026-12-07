//! Portrait hardscape follows the water height. Its girth, spread and
//! foothills follow the tank width, leaving room to swim around it.

use super::{
    Dab, FRONT, Site, between, cling_at, fill_banded, int, line, nature_midground, nature_plants,
    root, species, spread, stone, uint,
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

/// Find ledges and sides at chosen heights, including under the canopy.
fn climb(
    world: &mut World,
    site: &mut Site,
    body: BodyId,
    tiers: &[(usize, (PlantSpeciesId, bool))],
) -> Result<(), WorldError> {
    let Some(piece) = world.body(body) else {
        return Ok(());
    };
    let water = crate::scene::material(world, "water")?;
    let bounds = piece.bounds;
    let band = site.layered.then_some(piece.bands.0);
    for (i, &(pct, plant)) in tiers.iter().enumerate() {
        let target = bounds.y0 + (bounds.y1 - bounds.y0) * pct / 100;
        let from_left = (i % 2 == 0) == site.high_left;
        'tier: for ledge in [true, false] {
            for y in target.saturating_sub(4).max(bounds.y0 - 1)..(target + 5).min(bounds.y1) {
                for offset in 0..bounds.x1 - bounds.x0 {
                    let edge = if from_left {
                        bounds.x0 + offset
                    } else {
                        bounds.x1 - 1 - offset
                    };
                    let (x, rock_y) = if ledge {
                        (edge, y + 1)
                    } else if from_left {
                        (edge - 1, y)
                    } else {
                        (edge + 1, y)
                    };
                    if world.body_at(edge, rock_y) == Some(body)
                        && world.cell(x, y).is_some_and(|c| c.material == water)
                        && cling_at(world, site, (x, y), plant, band)?
                    {
                        break 'tier;
                    }
                }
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
    let focal = site.across(f);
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
        let lean = (int(x) - int(site.col(focal))) / 3;
        let dabs = stone(x, site.bed_top(x), height, width, lean);
        let band = site.bands.companion(band);
        if dabs.iter().all(|d| site.fits_tank_and_devices(d))
            && let Some(body) = site.paint(world, rock, &dabs, band, Brush::Pour)?
        {
            mound.push(body);
        }
    }

    let reach = nature_plants(world, site, focal, beach)?;
    if site.layered {
        nature_midground(world, site, reach)?;
    }

    let fern = (species(world, "java_fern")?, true);
    let anubias = (species(world, "anubias")?, true);
    let moss = (
        species(
            world,
            if site.coin() {
                "java_moss"
            } else {
                "christmas_moss"
            },
        )?,
        false,
    );
    if let Some(body) = trunk {
        climb(
            world,
            site,
            body,
            &[
                (13, anubias),
                (23, fern),
                (35, anubias),
                (49, fern),
                (68, anubias),
                (82, fern),
                (7, moss),
                (19, moss),
                (31, moss),
                (43, moss),
                (58, moss),
                (72, moss),
                (90, moss),
            ],
        )?;
    }
    for body in mound {
        climb(world, site, body, &[(12, anubias), (32, moss)])?;
    }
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
    let moss = (species(world, "java_moss")?, false);
    let christmas = (species(world, "christmas_moss")?, false);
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
            climb(
                world,
                site,
                body,
                &[
                    (6, christmas),
                    (17, moss),
                    (29, christmas),
                    (44, moss),
                    (57, christmas),
                    (72, moss),
                    (83, christmas),
                ],
            )?;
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
                climb(world, site, body, &[(20, christmas)])?;
            }
        }
    }
    let grass = species(
        world,
        if site.coin() {
            "dwarf_hairgrass"
        } else {
            "monte_carlo"
        },
    )?;
    for u in (1..site.w - 1).step_by(2) {
        if !(start..end).contains(&u) {
            root(world, site, grass, site.col(u), true, FRONT)?;
        }
    }
    Ok(())
}
