use super::super::super::breathing::URGENT;
use super::*;
use crate::rng::chunk_stream;
use crate::{Brush, Rect};

/// Species that must reach air or die, and a row to start each in.
const OBLIGATE: [(&str, i64); 4] = [
    ("betta", 20),
    ("honey_gourami", 30),
    ("african_dwarf_frog", 70),
    ("common_frog", 14),
];

fn air_tank(name: &str, row: i64) -> (World, CreatureId) {
    let mut world = World::new(
        WorldConfig {
            width: 200,
            height: 100,
            seed: 11,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let species = world.species().id(name).unwrap();
    let id = world.add_creature(species, 100, row).unwrap();
    (world, id)
}

/// The surface gaps a decision reads: refreshed once a tick while some
/// breather is searching.
fn open_air(world: &mut World) {
    let mut gaps = Vec::new();
    world.surface_gaps(&mut gaps);
    world.creatures.gaps = gaps;
}

fn choose(
    world: &World,
    c: &Creature,
    food: Option<(i32, i32, i32)>,
    rival: Option<Intruder>,
    seed: u64,
) -> Action {
    let k = world.grown_kind(c).unwrap();
    let mut c = c.clone();
    let mut rng = chunk_stream(seed, world.tick, 99);
    world.choose_need_action(&k, &mut c, food, None, rival, &mut rng)
}

fn rival_at(distance_cells: i64) -> Intruder {
    Intruder {
        id: CreatureId(900),
        distance: distance_cells * i64::from(ONE),
    }
}

fn labels(world: &World, id: CreatureId) -> Vec<&'static str> {
    world
        .creature_card(id)
        .unwrap()
        .needs
        .iter()
        .map(|r| r.need.label())
        .collect()
}

fn air_reading(world: &World, id: CreatureId) -> u8 {
    world
        .creature_card(id)
        .unwrap()
        .needs
        .iter()
        .find(|r| r.need == Need::Air)
        .unwrap()
        .satisfaction
}

/// Moves `id` up to the highest row where its body fits, which has air just
/// above it where it can breathe or gulp, and returns whether it got there.
fn move_to_surface(world: &mut World, id: CreatureId) -> bool {
    let c = world.creature(id).unwrap();
    let k = world.grown_kind(c).unwrap();
    let x = i64::from(c.x / ONE);
    let first = i64::try_from(world.surface_row()).unwrap() + i64::from(k.h) / 2;
    for row in first..first + 4 {
        if world.move_creature(id, x, row) {
            world.release_creature(id);
            let b = world.creature_body(world.creature(id).unwrap());
            return b.y0 > 0
                && (b.x0..b.x1).any(|x| {
                    world.cells[(b.y0 - 1) * world.width + x].material == world.creatures.air
                });
        }
    }
    false
}

#[test]
fn a_breath_is_weighed_against_food_and_nothing() {
    for (name, row) in OBLIGATE {
        let (mut world, id) = air_tank(name, row);
        open_air(&mut world);
        let original = world.creature(id).unwrap().clone();
        let k = world.grown_kind(&original).unwrap();
        let food = Some((original.x + 2 * ONE, original.y, k.top));

        // Just after a breath nothing sends it up, however little it has
        // eaten: the Air bar is full.
        let mut fresh = original.clone();
        fresh.next_breath = world.tick + 100_000;
        fresh.satiety = 0;
        assert_eq!(world.air_satisfaction(&k, &fresh), 100, "{name}");
        for seed in 1..32 {
            assert_ne!(
                choose(&world, &fresh, food, None, seed),
                Action::Surface,
                "{name}"
            );
        }

        // With a breath due the bar is half-way, and a fed fish goes up
        // even with a meal beside it...
        let mut due = original.clone();
        due.next_breath = world.tick;
        due.satiety = FULL;
        assert_eq!(world.air_satisfaction(&k, &due), 50, "{name}");
        for seed in 1..32 {
            assert_eq!(
                choose(&world, &due, food, None, seed),
                Action::Surface,
                "{name} fed, seed {seed}"
            );
            // ...and so does one with nothing else to do.
            assert_eq!(
                choose(&world, &due, None, None, seed),
                Action::Surface,
                "{name} idle, seed {seed}"
            );
        }

        // A starving one finishes the meal in front of it first...
        due.satiety = 0;
        for seed in 1..32 {
            assert_eq!(
                choose(&world, &due, food, None, seed),
                Action::Forage,
                "{name} starving, seed {seed}"
            );
        }
        // ...but not a meal at the far end of the tank.
        let far = Some((original.x - 180 * ONE, original.y, k.top));
        for seed in 1..32 {
            assert_eq!(
                choose(&world, &due, far, None, seed),
                Action::Surface,
                "{name} far from food, seed {seed}"
            );
        }
    }
}

#[test]
fn a_betta_drives_off_a_rival_before_a_due_breath_and_surfaces_when_it_is_urgent() {
    let (mut world, id) = air_tank("betta", 20);
    open_air(&mut world);
    let mut c = world.creature(id).unwrap().clone();
    c.home = Some((100, 20));
    c.satiety = FULL;
    c.next_breath = world.tick;
    c.needs.territory_pressure = 80;
    let mut calm = c.clone();
    calm.needs.territory_pressure = 0;
    for seed in 1..32 {
        assert_eq!(
            choose(&world, &c, None, Some(rival_at(5)), seed),
            Action::Patrol,
            "a drive-off outweighs a breath, seed {seed}"
        );
        assert_eq!(
            choose(&world, &calm, None, None, seed),
            Action::Surface,
            "no rival, seed {seed}"
        );
    }

    // In the world, on a sensing tick with a rival in the claim, the same
    // betta defends until the breath is urgent, and then goes up.
    let rival = world
        .add_creature(world.species().id("common_goldfish").unwrap(), 105, 20)
        .unwrap();
    world.creature_mut(id).unwrap().home = Some((100, 20));
    // A sensing tick of the betta's, after the new fish is no longer held.
    world.tick = 2 * URGENT + (10 - u64::from(id.0) % 10) % 10;
    let list = std::mem::take(&mut world.creatures.list);
    world.snapshot_near(&list);
    world.creatures.list = list;
    let k = world.grown_kind(&c).unwrap();
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    let mut waiting = world.creature(id).unwrap().clone();
    waiting.needs.territory_pressure = 80;
    waiting.satiety = FULL;
    waiting.next_breath = world.tick - URGENT + 1;
    let mut urgent = waiting.clone();
    urgent.next_breath = world.tick - URGENT;
    let (_, y, _) = world
        .steering_target(&k, &mut waiting, &mut None, &mut rng)
        .motion;
    assert_eq!(waiting.needs.action, Action::Patrol);
    assert_eq!(waiting.quarry, Some(rival));
    assert_eq!(y, world.creature(rival).unwrap().y, "still after the rival");
    let (_, y, _) = world
        .steering_target(&k, &mut urgent, &mut None, &mut rng)
        .motion;
    assert!(y < urgent.y, "an urgent breath is taken first");
    assert_eq!(urgent.needs.action, Action::Idle);
}

#[test]
fn a_breather_with_air_to_spare_surfaces_by_choice_and_by_the_urgent_mark() {
    for (name, row) in OBLIGATE {
        let (mut world, id) = air_tank(name, row);
        world.tick = 2 * URGENT;
        open_air(&mut world);
        let k = world.grown_kind(world.creature(id).unwrap()).unwrap();
        // Due, with nothing else to do, it chooses to go up...
        let mut c = world.creature(id).unwrap().clone();
        c.next_breath = world.tick;
        let mut rng = chunk_stream(world.seed, world.tick, 99);
        assert!(!world.must_surface(&k, &c), "{name} can still wait");
        let (_, y, speed) = world
            .steering_target(&k, &mut c, &mut None, &mut rng)
            .motion;
        assert_eq!(c.needs.action, Action::Surface, "{name}");
        assert!(y < c.y && speed == k.top, "{name} rises at top speed");
        // ...and once it is overdue it goes up without any choice.
        let mut urgent = world.creature(id).unwrap().clone();
        urgent.next_breath = world.tick - URGENT;
        assert!(world.must_surface(&k, &urgent), "{name}");
        let (_, y, _) = world
            .steering_target(&k, &mut urgent, &mut None, &mut rng)
            .motion;
        assert!(y < urgent.y, "{name}");
        // A species without the need would not have waited for either.
        let mut legacy = k;
        legacy.needs = k.needs.map(|w| NeedWeights { air: 0, ..w });
        assert!(world.must_surface(&legacy, &c), "{name}");
    }
}

#[test]
fn a_honey_gourami_keeps_most_of_its_air_after_twenty_seconds() {
    let (mut world, id) = air_tank("honey_gourami", 30);
    let ticks_per_second = u64::from(TICKS_PER_SECOND);
    let interval = 96 * ticks_per_second..=150 * ticks_per_second;
    let c = world.creature(id).unwrap();
    assert!(interval.contains(&(c.next_breath - world.tick)));
    assert_eq!(air_reading(&world, id), 100);

    assert!(move_to_surface(&mut world, id));
    world.creature_mut(id).unwrap().next_breath = world.tick;
    world.tick();
    let due = world.creature(id).unwrap().next_breath;
    assert!(interval.contains(&(due - world.tick)));
    assert_eq!(air_reading(&world, id), 100);

    world.tick += 20 * ticks_per_second;
    assert!(air_reading(&world, id) >= 90);
    world.tick = due;
    assert_eq!(air_reading(&world, id), 50);
}

#[test]
fn the_bar_falls_to_half_at_the_due_mark_then_to_empty_at_suffocation() {
    for (name, row) in OBLIGATE {
        let (mut world, id) = air_tank(name, row);
        let mut c = world.creature(id).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        world.tick = 100_000;
        let bar = |world: &World, c: &Creature| world.air_satisfaction(&k, c);
        let between = world.between_breaths(&k, &c);
        c.next_breath = world.tick + between;
        assert_eq!(bar(&world, &c), 100, "{name} just after a breath");
        c.next_breath = world.tick + between / 2;
        assert!((74..=76).contains(&bar(&world, &c)), "{name} half-way");
        c.next_breath = world.tick;
        assert_eq!(bar(&world, &c), 50, "{name} due");
        let span = 45 * 20 + k.air_tolerance;
        c.next_breath = world.tick - span / 2;
        assert!((24..=26).contains(&bar(&world, &c)), "{name} half-way late");
        c.next_breath = world.tick - span;
        assert_eq!(bar(&world, &c), 0, "{name} at suffocation");
        c.next_breath = 0;
        assert_eq!(bar(&world, &c), 0, "{name} long overdue");
        c.next_breath = u64::MAX;
        assert_eq!(bar(&world, &c), 100, "{name} never due");
    }
}

#[test]
fn individuals_differ_at_each_species_food_and_air_crossover() {
    // A starving fish has appetite 100. Food this many cells away is
    // always eaten first, equally likely to be, and always left for the
    // breath, for a breath that has just fallen due (a wholly stale gulp
    // for the axolotl).
    for (name, row, [near, tie, far]) in [
        ("betta", 12, [20, 40, 70]),
        ("honey_gourami", 30, [30, 70, 110]),
        ("african_dwarf_frog", 70, [20, 50, 80]),
        ("common_frog", 14, [30, 70, 110]),
        ("axolotl", 96, [40, 110, 190]),
    ] {
        let (mut world, id) = air_tank(name, row);
        open_air(&mut world);
        let original = world.creature(id).unwrap();
        let k = world.grown_kind(original).unwrap();
        let weights = k.needs.unwrap();
        let choose_at = |distance: i32, seed_id: u32| {
            let mut c = original.clone();
            c.id = CreatureId(seed_id);
            c.satiety = 0;
            if k.gulps_air {
                c.needs.air = 100;
            } else {
                c.next_breath = world.tick;
            }
            let food = Some((c.x - distance * ONE, c.y, k.top));
            let mut rng = chunk_stream(world.seed, world.tick, 99);
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng)
        };
        assert!(weights.hunger > 0 && weights.air > 0, "{name}");
        for seed_id in 16..48 {
            assert_eq!(choose_at(near, seed_id), Action::Forage, "{name} near");
            assert_eq!(choose_at(far, seed_id), Action::Surface, "{name} far");
        }
        let outcomes: Vec<_> = (16..48).map(|seed_id| choose_at(tie, seed_id)).collect();
        assert!(
            outcomes.contains(&Action::Forage) && outcomes.contains(&Action::Surface),
            "{name}: the same distance should yield both choices"
        );
    }
}

#[test]
fn inspect_lists_the_air_bar_last_and_it_refills_after_a_breath() {
    let order = [
        (
            "betta",
            20,
            &["Hunger", "Territory", "Air", "Space", "Breeding"][..],
        ),
        (
            "honey_gourami",
            30,
            &["Hunger", "Shelter", "Air", "Space", "Breeding"][..],
        ),
        ("african_dwarf_frog", 70, &["Hunger", "Air", "Breeding"][..]),
        ("common_frog", 14, &["Hunger", "Air"][..]),
        ("axolotl", 96, &["Hunger", "Shelter", "Air", "Breeding"][..]),
    ];
    for (name, row, expected) in order {
        let (mut world, id) = air_tank(name, row);
        assert_eq!(labels(&world, id), expected, "{name}");
        let kind = world.grown_kind(world.creature(id).unwrap()).unwrap();
        // Overdue, or stale: the bar is low...
        if kind.gulps_air {
            world.creature_mut(id).unwrap().needs.air = 80;
            assert_eq!(air_reading(&world, id), 20, "{name}");
        } else {
            world.creature_mut(id).unwrap().next_breath = world.tick;
            assert_eq!(air_reading(&world, id), 50, "{name}");
        }
        // ...and it refills when it takes the breath or gulp.
        assert!(
            move_to_surface(&mut world, id),
            "{name} fits at the surface"
        );
        world.tick();
        assert_eq!(air_reading(&world, id), 100, "{name}");
        // The other bars are untouched by it.
        assert_eq!(labels(&world, id), expected, "{name}");
    }
}

#[test]
fn air_weights_are_checked_against_how_a_species_breathes() {
    let materials = MaterialTable::builtin().unwrap();
    let load = |source: &str| crate::SpeciesTable::from_toml_sources(&[source], &materials);
    let betta = include_str!("../../../../../../../assets/species/betta.toml");
    let axolotl = include_str!("../../../../../../../assets/species/axolotl.toml");
    let tetra = include_str!("../../../../../../../assets/species/neon_tetra.toml");
    assert!(load(betta).is_ok() && load(axolotl).is_ok());
    // A breather may leave Air out (it then surfaces as soon as a breath
    // is due); an Air weight needs a way to breathe air.
    assert!(load(&betta.replace("air = 140", "")).is_ok());
    assert!(load(&betta.replace("air = 140", "air = 0")).is_ok());
    assert!(load(&tetra.replace("hunger = 180", "hunger = 180\nair = 50")).is_err());
    // A gulper needs the weight, and isn't also an obligate breather.
    assert!(load(&axolotl.replace("air = 100", "")).is_err());
    let both = axolotl.replace(
        "gulps_air = true",
        "gulps_air = true\nbreathes_air = true\nair_tolerance_seconds = 120",
    );
    assert!(load(&both).is_err());
    // Without the flag, Air has no way to be met.
    assert!(load(&axolotl.replace("gulps_air = true", "")).is_err());
}

/// A tank with a sand bed and a rock lid over the columns `lid` on the
/// water's top rows, leaving gaps elsewhere as a mat of plants would.
fn lidded_tank(width: usize, lid: std::ops::Range<usize>) -> World {
    let mut world = World::new(
        WorldConfig {
            width,
            height: 100,
            seed: 13,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let sand = world.materials().id("sand").unwrap();
    let rock = world.materials().id("rock").unwrap();
    let rect = |x0, y0, x1, y1| Rect { x0, y0, x1, y1 };
    world
        .fill_rect(rect(0, 94, width, 100), sand, Brush::Replace)
        .unwrap();
    let s = world.surface_row();
    if lid.start < lid.end {
        world
            .fill_rect(rect(lid.start, s, lid.end, s + 3), rock, Brush::Replace)
            .unwrap();
        let body = world.body_at(lid.start, s).unwrap();
        assert!(world.set_anchored(body, true));
    }
    world
}

/// Tops each fish's stomach up to half: hungry enough to feed, never to
/// starve, so hunger competes with air throughout.
fn keep_half_fed(world: &mut World, ids: &[CreatureId]) {
    for &id in ids {
        if let Some(c) = world.creature_mut(id) {
            c.satiety = c.satiety.max(FULL / 2);
        }
    }
}

fn breather_under_narrow_slot() -> (World, CreatureId) {
    let mut world = World::new(
        WorldConfig {
            width: 135,
            height: 300,
            seed: 11,
            water_level: 0.96,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let gourami = world.species().id("honey_gourami").unwrap();
    let id = world.add_creature(gourami, 57, 81).unwrap();
    let rock = world.materials().id("rock").unwrap();
    world.set_build_band(Some(0));
    // An 8-cell slot in the roof, and room to swim down and round the
    // right wall. Each block spans all bands, so shifting alone cannot help.
    for (x0, y0, x1, y1) in [
        (0, 40, 53, 75),
        (61, 40, 101, 75),
        (0, 73, 48, 106),
        (66, 73, 106, 106),
    ] {
        world
            .fill_rect(Rect { x0, y0, x1, y1 }, rock, Brush::Replace)
            .unwrap();
        let body = world.body_at(x0, y1 - 1).unwrap();
        assert!(world.set_anchored(body, true));
    }
    let fish = world.creature_mut(id).unwrap();
    fish.next_breath = 0;
    let kind = world.grown_kind(world.creature(id).unwrap()).unwrap();
    assert!(kind.w > 8);
    (world, id)
}

#[test]
fn a_wide_breather_swims_down_to_get_around_a_narrow_slot() {
    use super::super::super::breathing::GRACE;

    let (mut world, id) = breather_under_narrow_slot();
    let mut deepest = 81;
    // A reachable route should be found on the first search, well before
    // suffocation. The fish must go down far enough to round the right wall.
    for _ in 0..GRACE {
        world.tick();
        let fish = world.creature(id).unwrap();
        deepest = deepest.max(fish.cell().1);
        if fish.next_breath > world.tick {
            assert!(deepest >= 106, "the fish must have rounded the wall");
            return;
        }
    }
    panic!(
        "the fish never escaped the pocket: {:?}",
        world.creature(id)
    );
}

#[test]
fn a_breather_saved_mid_escape_follows_the_same_route_after_load() {
    let (mut world, id) = breather_under_narrow_slot();
    // Save while it is swimming down the pocket, before it can round the wall.
    for _ in 0..40 {
        world.tick();
    }
    let fish = world.creature(id).unwrap();
    assert!(fish.cell().1 > 81 && fish.cell().0 < 106);
    assert!(fish.next_breath <= world.tick);
    let rock = world.materials().id("rock").unwrap();
    world
        .fill_rect(
            Rect {
                x0: 106,
                y0: 108,
                x1: 112,
                y1: 125,
            },
            rock,
            Brush::Replace,
        )
        .unwrap();
    let ledge = world.body_at(106, 108).unwrap();
    assert!(world.set_anchored(ledge, true));

    let mut loaded = crate::save::decode(
        &crate::save::encode(&world),
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    assert_eq!(world.state_hash(), loaded.state_hash());

    for _ in 0..super::super::super::breathing::GRACE {
        world.tick();
        loaded.tick();
        let pose = |w: &World| {
            let fish = w.creature(id).unwrap();
            (fish.x, fish.y, fish.z)
        };
        assert_eq!(pose(&world), pose(&loaded), "tick {}", world.tick);
        assert_eq!(
            world.state_hash(),
            loaded.state_hash(),
            "tick {}",
            world.tick
        );
    }
    assert!(world.creature(id).unwrap().next_breath > world.tick);
}

#[test]
fn obligate_breathers_do_not_drown_in_a_long_mixed_run() {
    let mut world = lidded_tank(240, 0..70);
    let s = i64::try_from(world.surface_row()).unwrap();
    let id = |w: &World, name: &str| w.species().id(name).unwrap();
    let mut breathers = Vec::new();
    for (name, x, depth) in [
        ("betta", 220, 12),
        ("honey_gourami", 40, 20),
        ("african_dwarf_frog", 110, 30),
        ("african_dwarf_frog", 140, 60),
        ("common_frog", 160, 15),
    ] {
        breathers.push(world.add_creature(id(&world, name), x, s + depth).unwrap());
    }
    // Some are prey, so these are company and competition for the food,
    // not part of what is checked.
    let mut others = Vec::new();
    for (name, x, depth) in [
        ("common_goldfish", 20, 25),
        ("common_goldfish", 190, 30),
        ("neon_tetra", 100, 35),
        ("neon_tetra", 104, 36),
        ("neon_tetra", 98, 34),
        ("axolotl", 120, 85),
    ] {
        others.push(world.add_creature(id(&world, name), x, s + depth).unwrap());
    }
    let everyone: Vec<_> = breathers.iter().chain(&others).copied().collect();
    let flake = world.materials().id("flake_food").unwrap();
    let worm = world.materials().id("bloodworm").unwrap();

    let mut breaths = vec![0_u32; breathers.len()];
    let mut worst = vec![0_u64; breathers.len()];
    let mut by_choice = 0;
    let mut last = vec![0_u64; breathers.len()];
    let duration = 12 * 60 * u64::from(TICKS_PER_SECOND);
    for tick in 0..duration {
        if tick % 20 == 0 {
            keep_half_fed(&mut world, &everyone);
        }
        if tick % 300 == 0 {
            // Flakes by the open water, worms on the bed.
            let x = 135 + usize::try_from(tick / 300 % 90).unwrap();
            world.set_cell(x, world.surface_row() + 4, flake).unwrap();
            let bed = 93 - usize::try_from(tick / 300 % 3).unwrap();
            world.set_cell(60 + x % 120, bed, worm).unwrap();
        }
        world.tick();
        for (n, &fish) in breathers.iter().enumerate() {
            let c = world
                .creature(fish)
                .unwrap_or_else(|| panic!("breather {n} died at tick {tick}"));
            let k = world.grown_kind(c).unwrap();
            assert!(
                !world.out_of_air(&k, c),
                "breather {n} out of air at {tick}"
            );
            if c.next_breath > last[n] && last[n] > 0 {
                breaths[n] += 1;
            }
            last[n] = c.next_breath;
            worst[n] = worst[n].max(world.tick.saturating_sub(c.next_breath));
            by_choice += u32::from(c.needs.action == Action::Surface);
        }
    }
    for (n, &fish) in breathers.iter().enumerate() {
        let c = world.creature(fish).unwrap();
        let k = world.grown_kind(c).unwrap();
        let grace = 45 * u64::from(TICKS_PER_SECOND);
        // Even if every breath takes the full grace, this many fit in the run.
        let minimum = duration / (world.between_breaths(&k, c) + grace);
        assert_eq!(c.stress(), 0, "breather {n} was never short of air");
        assert!(
            u64::from(breaths[n]) >= minimum,
            "breather {n} breathed {} times, expected at least {minimum}",
            breaths[n]
        );
        // Never anywhere near the 45 s that starts suffocation.
        assert!(worst[n] < grace, "breather {n} waited {} ticks", worst[n]);
    }
    assert!(by_choice > 0, "the choice was exercised");
}

#[test]
fn the_axolotl_gulps_from_time_to_time_and_sinks_back_to_the_bed() {
    let mut world = lidded_tank(160, 0..0);
    let s = i64::try_from(world.surface_row()).unwrap();
    let axolotl = world.species().id("axolotl").unwrap();
    let id = world.add_creature(axolotl, 80, s + 85).unwrap();
    let top_row = world.surface_row();
    let mut prev = 0;
    let (mut gulps, mut since, mut back_after) = (0, None, Vec::new());
    for tick in 0..20 * 60 * 20_u64 {
        if tick % 20 == 0 {
            keep_half_fed(&mut world, &[id]);
        }
        world.tick();
        let c = world.creature(id).unwrap();
        if prev > 20 && c.needs.air == 0 {
            gulps += 1;
            since = Some(tick);
            let b = world.creature_body(c);
            assert!(b.y0 <= top_row + 2, "it gulps at the surface, at {tick}");
        }
        if let Some(at) = since
            && world.in_zone(c)
        {
            back_after.push(tick - at);
            since = None;
        }
        prev = c.needs.air;
    }
    // About every two to four minutes it goes up, and it is back in its
    // bottom zone within a minute of each gulp.
    assert!((4..=9).contains(&gulps), "{gulps} gulps in 20 minutes");
    assert!(back_after.len() + 1 >= gulps, "{back_after:?}");
    assert!(
        back_after.iter().all(|&ticks| ticks < 60 * 20),
        "{back_after:?}"
    );
    assert_eq!(world.creature(id).unwrap().stress(), 0);
}

#[test]
fn an_axolotl_kept_from_the_surface_still_lives_with_an_empty_bar() {
    // Rock over every column: there is no air to reach.
    let mut world = lidded_tank(160, 0..160);
    let s = i64::try_from(world.surface_row()).unwrap();
    let axolotl = world.species().id("axolotl").unwrap();
    let id = world.add_creature(axolotl, 80, s + 85).unwrap();
    let (zone_top, _) = world.zone_rows(axolotl).unwrap();
    let mut empty_at = None;
    for tick in 0..20 * 60 * 20_u64 {
        if tick % 20 == 0 {
            keep_half_fed(&mut world, &[id]);
        }
        world.tick();
        let c = world.creature(id).unwrap();
        assert_ne!(c.needs.action, Action::Surface, "{tick}");
        assert!(world.creature_body(c).y0 + 2 >= zone_top, "{tick}");
        if c.needs.air == 100 && empty_at.is_none() {
            empty_at = Some(tick);
        }
    }
    // Four to six minutes from a gulp to a wholly stale observation.
    let empty_at = empty_at.expect("the observation runs out");
    assert!((4_500..8_400).contains(&empty_at), "{empty_at} ticks");
    assert_eq!(air_reading(&world, id), 0);
    let c = world.creature(id).unwrap();
    assert_eq!(c.needs.air, 100);
    assert_eq!(c.stress(), 0, "an empty bar never harms it");
}

#[test]
fn an_axolotl_swimming_up_does_not_drift_back_down() {
    let (mut world, id) = air_tank("axolotl", 96);
    world.creature_mut(id).unwrap().needs.air = 100;
    let mut rose = 0;
    let mut last = world.creature(id).unwrap().y;
    for _ in 0..400 {
        world.tick();
        let c = world.creature(id).unwrap();
        if c.needs.action == Action::Surface {
            assert!(c.y <= last, "no sinking on the way up");
            rose += i32::from(c.y < last);
        }
        last = c.y;
    }
    assert!(rose > 100, "{rose} rising ticks");
}

#[test]
fn air_state_round_trips_and_replays_for_every_breather() {
    let build = || {
        let mut world = lidded_tank(200, 0..120);
        let s = i64::try_from(world.surface_row()).unwrap();
        let mut ids = Vec::new();
        for (name, x, depth) in [
            ("betta", 30, 14),
            ("honey_gourami", 60, 20),
            ("african_dwarf_frog", 130, 50),
            ("common_frog", 150, 20),
            ("axolotl", 100, 85),
        ] {
            let species = world.species().id(name).unwrap();
            ids.push(world.add_creature(species, x, s + depth).unwrap());
        }
        // A stale gulp: a non-zero Air observation.
        world.creature_mut(ids[4]).unwrap().needs.air = 63;
        (world, ids)
    };
    let run = |world: &mut World, ticks: u64| {
        for _ in 0..ticks {
            world.tick();
        }
    };
    let (mut world, ids) = build();
    run(&mut world, 100);
    assert!(world.creature(ids[4]).unwrap().needs.air >= 63);
    assert!(
        ids.iter()
            .any(|&id| state(&world, id).action == Action::Surface),
        "someone is on its way up"
    );
    assert!(world.to_v24().needs.iter().any(|n| n.observations[3] > 0));
    let bytes = save::encode(&world);
    let mut loaded = save::decode(&bytes, world.materials().clone()).unwrap();
    assert_eq!(loaded.state_hash(), world.state_hash());
    assert_eq!(save::encode(&loaded), bytes);
    for &id in &ids {
        assert_eq!(air_reading(&loaded, id), air_reading(&world, id));
        assert_eq!(state(&loaded, id), state(&world, id));
    }
    // A fresh run from the same seed reaches the same state.
    let (mut replay, _) = build();
    run(&mut replay, 100);
    assert_eq!(replay.state_hash(), world.state_hash());
    for tick in 0..600 {
        world.tick();
        loaded.tick();
        replay.tick();
        assert_eq!(loaded.state_hash(), world.state_hash(), "loaded, {tick}");
        assert_eq!(replay.state_hash(), world.state_hash(), "replay, {tick}");
    }
}

#[test]
fn only_a_gulper_can_save_an_air_observation() {
    let mut world = lidded_tank(160, 0..0);
    let s = i64::try_from(world.surface_row()).unwrap();
    let mut ids = Vec::new();
    for (name, depth) in [("betta", 12), ("axolotl", 85), ("neon_tetra", 30)] {
        let species = world.species().id(name).unwrap();
        ids.push(world.add_creature(species, 80, s + depth).unwrap());
    }
    let materials = world.materials().clone();
    let snapshot = world.to_v24();
    let at = |id: CreatureId| world.creatures().iter().position(|c| c.id() == id).unwrap();
    let load = |change: &dyn Fn(&mut NeedState), id: CreatureId| {
        let mut bad = snapshot.clone();
        change(&mut bad.needs[at(id)]);
        World::from_v24(bad, materials.clone())
    };
    let (betta, axolotl, tetra) = (ids[0], ids[1], ids[2]);
    // The axolotl keeps one, up to a whole percent.
    assert!(load(&|s: &mut NeedState| s.observations[3] = 63, axolotl).is_ok());
    assert!(load(&|s: &mut NeedState| s.observations[3] = 100, axolotl).is_ok());
    assert!(load(&|s: &mut NeedState| s.observations[3] = 101, axolotl).is_err());
    // A breather's follows its breath timer, and a fish with no Air need
    // has neither an observation nor the action.
    assert!(load(&|s: &mut NeedState| s.observations[3] = 1, betta).is_err());
    assert!(load(&|s: &mut NeedState| s.observations[3] = 1, tetra).is_err());
    let surfacing = |s: &mut NeedState| (s.action, s.remaining) = (6, 5);
    assert!(load(&surfacing, betta).is_ok());
    assert!(load(&surfacing, axolotl).is_ok());
    assert!(load(&surfacing, tetra).is_err());
    assert!(load(&|s: &mut NeedState| (s.action, s.remaining) = (7, 5), betta).is_err());
}

/// Gulps and aborted trips (Surface dropped without a gulp) of a half-fed
/// axolotl in an open 160×200 tank over `minutes`, on `seed`.
fn axolotl_trips(seed: u64, minutes: u64) -> (u32, u32) {
    let mut world = World::new(
        WorldConfig {
            width: 160,
            height: 200,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let sand = world.materials().id("sand").unwrap();
    let bed = Rect {
        x0: 0,
        y0: 194,
        x1: 160,
        y1: 200,
    };
    world.fill_rect(bed, sand, Brush::Replace).unwrap();
    let axolotl = world.species().id("axolotl").unwrap();
    let id = world.add_creature(axolotl, 80, 180).unwrap();
    let (mut gulps, mut aborts) = (0, 0);
    let (mut prev_air, mut prev_action, mut gulped) = (0, Action::Idle, false);
    for tick in 0..minutes * 60 * 20 {
        if tick % 20 == 0 {
            keep_half_fed(&mut world, &[id]);
        }
        world.tick();
        let c = world.creature(id).unwrap();
        if prev_air > 20 && c.needs.air == 0 {
            gulps += 1;
            gulped = true;
        }
        if prev_action == Action::Surface && c.needs.action != Action::Surface {
            aborts += u32::from(!gulped);
            gulped = false;
        }
        (prev_air, prev_action) = (c.needs.air, c.needs.action);
    }
    (gulps, aborts)
}

#[test]
fn an_axolotl_that_sets_out_for_a_gulp_does_not_turn_back() {
    // A tall tank, so the rise takes the best part of half a minute and
    // outlasts the end of its search window. Just past its tolerance a
    // gulper wants a gulp by a point or two, which must not flip it
    // between rising and wandering, and a rise doesn't end with the window.
    // Over half an hour it gulps every three or four minutes and drops a
    // trip without a gulp (but for a meal) hardly ever: before, on these
    // seeds, up to thirty-odd times.
    for seed in 1..=6 {
        let (gulps, aborts) = axolotl_trips(seed, 30);
        assert!(
            (7..=12).contains(&gulps),
            "seed {seed}: {gulps} gulps in 30 minutes"
        );
        assert!(
            aborts * 4 <= gulps,
            "seed {seed}: {aborts} trips dropped for {gulps} gulps"
        );
    }
}

/// Share of ticks (percent) a half-fed axolotl spends in Surface, and its
/// longest unbroken run in ticks, over `minutes` in a tank where the only
/// open water is walled off from it: a rock lid over the left side and a
/// rock wall from the lid to the bed at x 96..128, across every depth band.
/// It starts on the left, out of reach of the open water.
fn axolotl_surface_runs(seed: u64, minutes: u64) -> (u64, u64) {
    let mut world = World::new(
        WorldConfig {
            width: 160,
            height: 200,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let sand = world.materials().id("sand").unwrap();
    let rock = world.materials().id("rock").unwrap();
    let rect = |x0, y0, x1, y1| Rect { x0, y0, x1, y1 };
    world
        .fill_rect(rect(0, 194, 160, 200), sand, Brush::Replace)
        .unwrap();
    let s = world.surface_row();
    let axolotl = world.species().id("axolotl").unwrap();
    let id = world.add_creature(axolotl, 40, 180).unwrap();
    // A rigid body spans the depth bands its thickness covers (a quarter
    // of a band per cell), and leaves two free unless it is built in a
    // chosen band: built in the front band, 32 cells thick is every band.
    world.set_build_band(Some(0));
    world
        .fill_rect(rect(0, s, 96, s + 32), rock, Brush::Replace)
        .unwrap();
    world
        .fill_rect(rect(96, s, 128, 194), rock, Brush::Replace)
        .unwrap();
    let barrier = world.body_at(96, s + 10).unwrap();
    assert!(world.set_anchored(barrier, true));
    let lid = world.body_at(0, s).unwrap();
    assert!(world.set_anchored(lid, true));
    world.tick();
    assert_eq!(world.rigid_bands(s * 160 + 40), Some((0, 7)));
    assert_eq!(world.rigid_bands(100 * 160 + 110), Some((0, 7)));
    let (mut total, mut run, mut longest) = (0, 0, 0);
    let ticks = minutes * 60 * 20;
    for tick in 0..ticks {
        if tick % 20 == 0 {
            keep_half_fed(&mut world, &[id]);
        }
        world.tick();
        if world.creature(id).unwrap().needs.action == Action::Surface {
            total += 1;
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    (total * 100 / ticks, longest)
}

#[test]
fn an_axolotl_gives_up_on_a_surface_it_cannot_reach() {
    // The open water is walled off from it, so the surface can't be
    // reached however long it rises. A gulper that has set out carries on
    // past its search window, but only for a bound: it backs off, wanders
    // and feeds, and tries again later. Before the bound it stayed in
    // Surface for a single run of some seventeen minutes (88% of the time),
    // pressed against the wall; now no run outlasts the window and the
    // bound (100 s), and it spends some 57% of the time rising.
    for seed in 1..=4 {
        let (share, longest) = axolotl_surface_runs(seed, 20);
        let seconds = longest / 20;
        assert!(
            seconds <= 110,
            "seed {seed}: a run of {seconds} s in Surface"
        );
        assert!(share <= 65, "seed {seed}: {share}% of the time in Surface");
    }
}
