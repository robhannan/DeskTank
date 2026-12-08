//! Draw a surface crawler against the local contour of its support.

use super::{Creature, FEET, ONE, Pane, World, Zone, body, pitch, position_in_cells};

/// A crawler's drawing pose on a slope, derived from the current cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfacePose {
    /// Clockwise degrees added to the crawler's quarter turn, regardless
    /// of which way the sprite is mirrored.
    pub degrees: i8,
    centre: (i32, i32),
}

impl SurfacePose {
    /// Sprite centre in cells, shifted to put the rotated foot on the face.
    #[must_use]
    pub fn centre(&self) -> (f32, f32) {
        position_in_cells(self.centre.0, self.centre.1)
    }
}

// A short, symmetric run averages the steps of a diagonal. Compare its
// halves so a sharp corner doesn't look like a slope.
const HALF_RUN: i32 = 8;

impl World {
    /// The sprite pose of an edge crawler on a slanted face in its band.
    /// Flat faces, open water and the front/back panes use the normal pose.
    #[must_use]
    pub fn creature_surface_pose(&self, c: &Creature) -> Option<SurfacePose> {
        if c.pane != Pane::Off || (c.turn == 0 && self.kind(c.species)?.zone != Zone::Surfaces) {
            return None;
        }
        let kind = self.grown_kind(c)?;
        let rect = body(&kind, c.turn, c.x, c.y, self.width, self.height)?;
        let (nx, ny) = FEET[usize::from(c.turn)];
        let (across, start, end, row) = match (nx, ny) {
            (0, 1) => (c.x, rect.x0, rect.x1, rect.y1),
            (0, -1) => (c.x, rect.x0, rect.x1, rect.y0.checked_sub(1)?),
            (1, 0) => (c.y, rect.y0, rect.y1, rect.x1),
            _ => (c.y, rect.y0, rect.y1, rect.x0.checked_sub(1)?),
        };
        if row >= if nx == 0 { self.height } else { self.width } {
            return None; // tank glass
        }
        let (start, end, row) = (
            i32::try_from(start).ok()?,
            i32::try_from(end).ok()?,
            i32::try_from(row).ok()?,
        );
        let across = across.div_euclid(ONE);
        let foot = (nx, ny);
        let cell = |at| if nx == 0 { (at, row) } else { (row, at) };
        let band = c.band();
        let solid = |(x, y)| {
            let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
                return true;
            };
            if x >= self.width || y >= self.height {
                return true;
            }
            let index = y * self.width + x;
            self.cells[index].material != self.creatures.air && self.blocks(index, Some(band))
        };

        // Start from the support closest to the middle of the foot. If
        // only a diagonal cell holds the crawler, start on its exposed edge.
        let radius = (across - start).max(end - 1 - across);
        let edge = std::iter::once(across)
            .chain((1..=radius).flat_map(|d| [across - d, across + d]))
            .filter(|at| (start..end).contains(at))
            .find_map(|at| Edge::at(cell(at), foot, &solid))
            .or_else(|| {
                let sides = if nx == 0 {
                    [(1, 0), (-1, 0)]
                } else {
                    [(0, 1), (0, -1)]
                };
                [(start - 1, sides[1]), (end, sides[0])]
                    .into_iter()
                    .find_map(|(at, side)| {
                        Edge::at(cell(at), foot, &solid)
                            .or_else(|| Edge::at(cell(at), side, &solid))
                    })
            })?;
        edge.pose(c, foot, kind.h, &solid)
    }
}

/// An edge between an open cell and a blocking neighbour.
#[derive(Clone, Copy)]
struct Edge {
    water: (i32, i32),
    inward: (i32, i32),
}

impl Edge {
    fn at(
        (x, y): (i32, i32),
        (nx, ny): (i32, i32),
        solid: &impl Fn((i32, i32)) -> bool,
    ) -> Option<Self> {
        let water = (x - nx, y - ny);
        (solid((x, y)) && !solid(water)).then_some(Self {
            water,
            inward: (nx, ny),
        })
    }

    /// Midpoint in half-cells.
    fn middle(self) -> (i32, i32) {
        (
            2 * self.water.0 + 1 + self.inward.0,
            2 * self.water.1 + 1 + self.inward.1,
        )
    }

    /// Follow the connected outline. At a diagonal join, stay on the
    /// same blocking cell rather than jumping to the one across the corner.
    fn advance(&mut self, direction: i32, solid: &impl Fn((i32, i32)) -> bool) {
        let (x, y) = self.water;
        let (nx, ny) = self.inward;
        let (tx, ty) = (ny * direction, -nx * direction);
        let outer = (x + tx, y + ty);
        let inner = (x + tx + nx, y + ty + ny);
        if !solid(inner) {
            self.water = inner;
            self.inward = (-tx, -ty);
        } else if solid(outer) {
            self.inward = (tx, ty);
        } else {
            self.water = outer;
        }
    }

    fn pose(
        self,
        c: &Creature,
        (nx, ny): (i32, i32),
        height: i32,
        solid: &impl Fn((i32, i32)) -> bool,
    ) -> Option<SurfacePose> {
        let (x, y) = self.middle();
        let mut sum = (0, 0);
        let mut tangent = (0, 0);
        let mut trace = |direction| {
            let mut edge = self;
            let mut delta = (0, 0);
            for step in 1..=HALF_RUN {
                edge.advance(direction, solid);
                let (px, py) = edge.middle();
                delta = (px - x, py - y);
                sum.0 += delta.0;
                sum.1 += delta.1;
                // Least-squares direction over the outline, using signed
                // edge steps as the parameter. Its mean is zero.
                tangent.0 += delta.0 * step * direction;
                tangent.1 += delta.1 * step * direction;
            }
            delta
        };
        let angle = |dx, dy| {
            let along: i32 = dx * ny - dy * nx;
            let into: i32 = dx * nx + dy * ny;
            (along > 0).then(|| {
                pitch::heading_degrees(along.unsigned_abs(), into.unsigned_abs())
                    * i8::try_from(into.signum()).unwrap_or(0)
            })
        };
        let (ax, ay) = trace(-1);
        let back = angle(-ax, -ay)?;
        if back == 0 {
            return None;
        }
        let (bx, by) = trace(1);
        let ahead = angle(bx, by)?;
        if back.signum() != ahead.signum() || back.abs_diff(ahead) > 22 {
            return None;
        }
        let degrees = angle(tangent.0, tangent.1)?;
        if degrees == 0 {
            return None;
        }
        let (cos, sin) = pitch::factors(degrees);
        let sin = sin * i32::from(degrees.signum());
        let (fx, fy) = (nx * cos - ny * sin, nx * sin + ny * cos);

        // Fit the face through the mean outline point, then slide the
        // sprite along the face normal until its rotated foot meets it.
        let scale = ONE / 2;
        let dx = x * scale - c.x + sum.0 * scale / (2 * HALF_RUN + 1);
        let dy = y * scale - c.y + sum.1 * scale / (2 * HALF_RUN + 1);
        let shift = (dx * fx + dy * fy) / ONE - height * ONE / 2;
        Some(SurfacePose {
            degrees,
            centre: (c.x + shift * fx / ONE, c.y + shift * fy / ONE),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DEPTH_BANDS, MaterialTable, WorldConfig, world::creatures::extent};

    const ORIGIN: i32 = 32 * ONE;
    const ROCK_BAND: u8 = DEPTH_BANDS - 1;

    fn tank() -> World {
        World::new(
            WorldConfig {
                width: 64,
                height: 64,
                ..WorldConfig::default()
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap()
    }

    fn crawler(world: &mut World, name: &str, turn: u8) -> Creature {
        let species = world.species().id(name).unwrap();
        let id = world.add_creature(species, 12, 12).unwrap();
        let mut c = world.creature(id).unwrap().clone();
        c.turn = turn;
        c.z = i32::from(ROCK_BAND) * ONE;
        c
    }

    fn rock_face(world: &mut World, turn: u8, rise: i32, run: i32) {
        let rock = world.materials().id("rock").unwrap();
        world.set_build_band(Some(ROCK_BAND));
        let (nx, ny) = FEET[usize::from(turn)];
        for y in 0..64 {
            for x in 0..64 {
                let dx = i32::try_from(x).unwrap() * ONE + ONE / 2 - ORIGIN;
                let dy = i32::try_from(y).unwrap() * ONE + ONE / 2 - ORIGIN;
                let (along, into) = (dx * ny - dy * nx, dx * nx + dy * ny);
                if run * into >= rise * along {
                    world.set_cell(x, y, rock).unwrap();
                }
            }
        }
    }

    fn place(world: &World, c: &mut Creature, along: i32) {
        let k = world.grown_kind(c).unwrap();
        let (nx, ny) = FEET[usize::from(c.turn)];
        for into in -24..24 {
            (c.x, c.y) = (
                ORIGIN + (along * ny + into * nx) * ONE,
                ORIGIN + (-along * nx + into * ny) * ONE,
            );
            if !world.fits(&k, c.turn, c.x + nx * ONE, c.y + ny * ONE, c.band()) {
                assert!(world.fits(&k, c.turn, c.x, c.y, c.band()));
                return;
            }
        }
        panic!("no support at {along}, turn {}", c.turn);
    }

    #[test]
    fn diagonal_steps_give_the_same_pose_angle_in_each_quarter_turn() {
        for turn in 0..4 {
            for sign in [-1, 1] {
                let mut world = tank();
                let name = if sign > 0 { "nerite" } else { "otocinclus" };
                let mut c = crawler(&mut world, name, turn);
                rock_face(&mut world, turn, sign, 1);
                let height = world.grown_kind(&c).unwrap().h;
                let (nx, ny) = FEET[usize::from(turn)];
                for along in -4..=4 {
                    place(&world, &mut c, along);
                    // Include the state that holds by a box corner alone.
                    for back in 0..=1 {
                        let mut held = c.clone();
                        held.x -= back * nx * ONE;
                        held.y -= back * ny * ONE;
                        let k = world.grown_kind(&held).unwrap();
                        assert!(world.on_surface(&k, held.turn, held.x, held.y, held.band()));
                        let pose = world.creature_surface_pose(&held).unwrap_or_else(|| panic!("{name}, turn {turn}, sign {sign}, along {along}, back {back}, cell {:?}", held.cell()));
                        assert_eq!(i32::from(pose.degrees), sign * 45);
                        let (cos, sin) = pitch::factors(pose.degrees);
                        let dx = pose.centre.0 - ORIGIN;
                        let dy = pose.centre.1 - ORIGIN;
                        let foot_along = dx * ny - dy * nx - sign * sin * height / 2;
                        let foot_into = dx * nx + dy * ny + cos * height / 2;
                        assert!((foot_into - sign * foot_along).abs() < ONE);
                        held.z -= ONE;
                        assert_eq!(world.creature_surface_pose(&held), None);
                    }
                }
            }
        }
    }

    #[test]
    fn flat_faces_and_glass_keep_the_quarter_turn_pose() {
        for turn in 0..4 {
            let mut glass = tank();
            let mut c = crawler(&mut glass, "nerite", turn);
            let k = glass.grown_kind(&c).unwrap();
            let (w, h) = extent(&k, turn);
            let gap_x = (64 - w) * ONE / 2;
            let gap_y = (64 - h) * ONE / 2;
            let (nx, ny) = FEET[usize::from(turn)];
            (c.x, c.y) = (ORIGIN + nx * gap_x, ORIGIN + ny * gap_y);
            assert!(glass.on_surface(&k, turn, c.x, c.y, c.band()));
            assert_eq!(glass.creature_surface_pose(&c), None);

            let mut world = tank();
            rock_face(&mut world, turn, 0, 1);
            for along in -4..=4 {
                place(&world, &mut c, along);
                assert_eq!(world.creature_surface_pose(&c), None);
            }
        }
    }

    #[test]
    fn shallow_and_steep_steps_average_to_a_consistent_angle() {
        for (rise, run, expected) in [(3, 5, 31), (5, 3, 59)] {
            let mut world = tank();
            let mut c = crawler(&mut world, "nerite", 0);
            rock_face(&mut world, 0, rise, run);
            for along in -6..=6 {
                place(&world, &mut c, along);
                let pose = world
                    .creature_surface_pose(&c)
                    .unwrap_or_else(|| panic!("no pose for {rise}/{run} slope at {along}"));
                assert!(pose.degrees.abs_diff(expected) <= 3, "{pose:?}");
            }
        }
    }
}
