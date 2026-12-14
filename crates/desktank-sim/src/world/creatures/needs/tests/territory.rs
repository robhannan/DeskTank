use super::super::super::centre_of;
use super::super::super::pursuit::SENSE_EVERY;
use super::*;
use crate::Traits;
use crate::rng::chunk_stream;

const TERRITORIAL: [&str; 4] = ["angelfish", "betta", "flowerhorn", "pea_puffer"];

fn territory_tank(name: &str) -> (World, CreatureId) {
    let mut world = World::new(
        WorldConfig {
            width: 220,
            height: 96,
            seed: 7,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let species = world.species().id(name).unwrap();
    let row = if name == "betta" { 18 } else { 42 };
    let fish = world.add_creature(species, 80, row).unwrap();
    let c = world.creature_mut(fish).unwrap();
    c.home = Some((80, u32::try_from(row).unwrap()));
    c.next_breath = 200;
    world.tick = SENSE_EVERY - u64::from(fish.0);
    (world, fish)
}

fn add_rival(world: &mut World, fish: CreatureId) -> CreatureId {
    let row = i64::from(world.creature(fish).unwrap().y / ONE);
    let species = world.species().id("common_goldfish").unwrap();
    world.add_creature(species, 85, row).unwrap()
}

fn snapshot(world: &mut World) {
    let list = std::mem::take(&mut world.creatures.list);
    world.snapshot_near(&list);
    world.creatures.list = list;
}

#[test]
fn a_clear_claim_leaves_room_for_idle_forage_and_patrol() {
    for name in TERRITORIAL {
        let (mut world, fish) = territory_tank(name);
        snapshot(&mut world);
        let mut c = world.creature(fish).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        let mut rng = chunk_stream(world.seed, world.tick, 99);
        assert_eq!(
            world.choose_need_action(&k, &mut c, None, None, None, &mut rng),
            Action::Idle,
            "{name}"
        );
        c.satiety = 0;
        let food = Some((c.x + ONE, c.y, k.top));
        assert_eq!(
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng),
            Action::Forage,
            "{name}"
        );
        // With no food about, the same starving fish patrols its claim.

        // A diagonal wander aim inside the old bounding rectangle is
        // outside the radius. Patrolling steers to a point in the claim.
        c.needs.interrupt();
        c.needs.territory_pressure = 90;
        let (hx, hy) = (c.x, c.y);
        let radius = k.territory * ONE;
        (c.tx, c.ty, c.retarget) = (hx + radius, hy + radius, 9);
        let (x, y, speed) = world
            .steering_target(&k, &mut c, &mut None, &mut rng)
            .motion;
        assert_eq!(c.needs.action, Action::Patrol, "{name}");
        assert_eq!(c.quarry, None, "{name}");
        assert_eq!(speed, k.cruise, "{name}");
        assert!(
            (1..=i64::from(radius)).contains(&dist(x - hx, y - hy)),
            "{name}"
        );
        assert_eq!(c.needs.territory_pressure, 86, "{name}");

        let mut patrolling = c;
        world.observe_territory(&k, &mut patrolling);
        assert_eq!(patrolling.needs.territory_pressure, 78, "{name}");
    }
}

#[test]
fn an_intruder_is_driven_off_at_both_hunger_extremes() {
    for name in TERRITORIAL {
        let (mut world, fish) = territory_tank(name);
        let rival = add_rival(&mut world, fish);
        world.set_easy_mode(true);
        snapshot(&mut world);
        let rival_position = world.creature(rival).unwrap();
        for satiety in [0, FULL] {
            let mut c = world.creature(fish).unwrap().clone();
            c.satiety = satiety;
            let k = world.grown_kind(&c).unwrap();
            let mut rng = chunk_stream(world.seed, world.tick, 99);
            // No food is offered. Even an empty stomach cannot prevent
            // defence, and a full one makes the same choice.
            let target = world
                .steering_target(&k, &mut c, &mut None, &mut rng)
                .motion;
            assert_eq!(c.needs.action, Action::Patrol, "{name} {satiety}");
            assert_eq!(c.quarry, Some(rival), "{name} {satiety}");
            assert_eq!(
                target,
                (rival_position.x, rival_position.y, k.top),
                "{name}"
            );
            assert_eq!(c.needs.territory_pressure, 8, "{name}");

            // On the next sense sample, driving the same rival eases the loss.
            c.needs.territory_pressure = 30;
            world.observe_territory(&k, &mut c).unwrap();
            assert_eq!(c.needs.territory_pressure, 26, "{name}");
        }
    }
}

#[test]
fn individuals_differ_at_each_species_hunger_territory_crossover() {
    // A starving fish has appetite 100. Put prey or food as far away
    // as the rival, where the nominal scores cross at these pressures.
    for (name, hunger, territory, pressure) in [
        ("angelfish", 145, 175, 83),
        ("betta", 125, 170, 74),
        ("flowerhorn", 140, 225, 62),
        ("pea_puffer", 175, 185, 95),
    ] {
        let (mut world, fish) = territory_tank(name);
        add_rival(&mut world, fish);
        snapshot(&mut world);
        let original = world.creature(fish).unwrap();
        let k = world.grown_kind(original).unwrap();
        let weights = k.needs.unwrap();
        assert_eq!(
            (weights.hunger, weights.territory),
            (hunger, territory),
            "{name}"
        );
        let mut foraged = false;
        let mut defended = false;
        for id in 16..48 {
            let mut c = original.clone();
            c.id = CreatureId(id);
            c.satiety = 0;
            c.needs.territory_pressure = pressure;
            let rival = world.find_intruder(&k, &c).unwrap();
            let food = Some((2 * c.x - world.creature(rival.id).unwrap().x, c.y, k.top));
            // Keep the decision stream fixed so only the individual's
            // weights vary from one choice to the next.
            let mut rng = chunk_stream(world.seed, world.tick, 99);
            match world.choose_need_action(&k, &mut c, food, None, Some(rival), &mut rng) {
                Action::Forage => {
                    assert_eq!(c.quarry, None, "{name}");
                    foraged = true;
                }
                Action::Patrol => {
                    assert!(c.quarry.is_some(), "{name}");
                    defended = true;
                }
                other => panic!("{name}: expected forage or drive-off, got {other:?}"),
            }
        }
        assert!(foraged && defended, "{name}");
    }
}

#[test]
fn inspect_and_save_follow_an_intrusion_and_recovery() {
    for name in TERRITORIAL {
        let setup = || {
            let (mut world, fish) = territory_tank(name);
            let rival = add_rival(&mut world, fish);
            world.tick -= 1;
            (world, fish, rival)
        };
        let (mut world, fish, rival) = setup();
        let card = world.creature_card(fish).unwrap();
        assert_eq!(
            card.needs,
            [
                NeedReading {
                    need: Need::Hunger,
                    satisfaction: 75
                },
                NeedReading {
                    need: Need::Territory,
                    satisfaction: 100
                },
            ]
            .into_iter()
            // A betta's breath is not due yet (see `territory_tank`), so
            // its Air bar is a point or two under full.
            .chain((name == "betta").then(|| NeedReading {
                need: Need::Air,
                satisfaction: card.needs[2].satisfaction,
            }))
            // Every territorial species wants room to roam, and it starts full.
            .chain([NeedReading {
                need: Need::Space,
                satisfaction: 100,
            }])
            // ...and one that breeds has no urge to yet.
            .chain((name != "flowerhorn").then_some(NeedReading {
                need: Need::Breeding,
                satisfaction: 100,
            }))
            .collect::<Vec<_>>(),
            "{name}"
        );
        world.tick();
        assert_eq!(readings(&world, fish)[1], 92, "{name}");
        assert_eq!(state(&world, fish).action, Action::Patrol, "{name}");
        assert_eq!(world.creature(fish).unwrap().quarry, Some(rival), "{name}");

        let mut invalid = world.to_v24();
        invalid.needs[0].observations[2] = 101;
        assert!(matches!(
            World::from_v24(invalid, world.materials().clone()),
            Err(SaveError::Invalid(_))
        ));
        let bytes = save::encode(&world);
        let mut loaded = save::decode(&bytes, world.materials().clone()).unwrap();
        let (mut replay, ..) = setup();
        replay.tick();
        assert_eq!(state(&loaded, fish), state(&world, fish), "{name}");
        assert_eq!(readings(&loaded, fish)[1], 92, "{name}");
        assert_eq!(save::encode(&loaded), bytes, "{name}");
        let row = i64::from(world.creature(rival).unwrap().y / ONE);
        for tank in [&mut world, &mut loaded, &mut replay] {
            assert!(tank.move_creature(rival, 170, row), "{name}");
            tank.release_creature(rival);
        }
        for tick in 1..=3 * SENSE_EVERY {
            for tank in [&mut world, &mut loaded, &mut replay] {
                tank.tick();
            }
            assert_eq!(
                loaded.state_hash(),
                world.state_hash(),
                "{name} tick {tick}"
            );
            assert_eq!(
                replay.state_hash(),
                world.state_hash(),
                "{name} tick {tick}"
            );
            if tick < SENSE_EVERY {
                assert_eq!(readings(&world, fish)[1], 92, "{name} tick {tick}");
            }
        }
        assert_eq!(readings(&world, fish)[1], 100, "{name}");
        assert_eq!(world.creature(fish).unwrap().quarry, None, "{name}");
    }
}

#[test]
fn territory_weights_require_a_claim_radius() {
    let materials = MaterialTable::builtin().unwrap();
    let puffer = include_str!("../../../../../../../assets/species/pea_puffer.toml");
    let load = |source: &str| crate::SpeciesTable::from_toml_sources(&[source], &materials);
    assert!(load(puffer).is_ok());
    assert!(matches!(
        load(&puffer.replace("territory_cm = 5", "# no claim radius")),
        Err(crate::SpeciesError::Invalid {
            reason: "territory needs territory_cm",
            ..
        })
    ));
}

#[test]
fn a_betta_just_after_a_breath_still_drives_off_a_rival() {
    let (mut world, fish) = territory_tank("betta");
    let rival = add_rival(&mut world, fish);
    snapshot(&mut world);
    let rival_at = world.creature(rival).unwrap();
    let (rx, ry) = (rival_at.x, rival_at.y);
    let mut c = world.creature(fish).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    // Its breath was taken a moment ago, so the optional surface skim is on.
    c.next_breath = world.tick + 100_000;
    let (x, y, _) = world
        .steering_target(&k, &mut c, &mut None, &mut rng)
        .motion;
    assert_eq!(c.needs.action, Action::Patrol);
    assert_eq!(c.quarry, Some(rival));
    assert_eq!((x, y), (rx, ry), "the skim does not delay the drive-off");

    // Without a rival the same betta does skim the surface.
    let (mut world, fish) = territory_tank("betta");
    snapshot(&mut world);
    let mut c = world.creature(fish).unwrap().clone();
    c.next_breath = world.tick + 100_000;
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    let (_, y, _) = world
        .steering_target(&k, &mut c, &mut None, &mut rng)
        .motion;
    assert_eq!(y, c.y - ONE);
}

#[test]
fn a_distant_hunt_is_not_lost_to_idle_wandering() {
    let (world, fish) = territory_tank("pea_puffer");
    let mut c = world.creature(fish).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    // Barely hungry, with prey at the edge of its sense: the nominal pull
    // is smaller than the wander score's range.
    c.satiety = FULL / 4 * 3;
    assert!(c.hungry());
    let prey = Some((c.x + 40 * ONE, c.y, k.top));
    let choose = |c: &Creature, seed| {
        let mut c = c.clone();
        let mut rng = chunk_stream(seed, world.tick, 99);
        world.choose_need_action(&k, &mut c, prey, None, None, &mut rng)
    };
    assert!(
        (1..64).any(|seed| choose(&c, seed) != Action::Forage),
        "without a hunt under way, wandering can win"
    );
    c.quarry = Some(CreatureId(900));
    for seed in 1..64 {
        assert_eq!(choose(&c, seed), Action::Forage, "seed {seed}");
    }
}

/// How many of 64 individuals with the given satiety take food a cell
/// away at full pressure, with the claim empty or a rival lingering in it
/// while the fish rests from a drive.
fn forage_counts(name: &str, satiety: u16) -> [usize; 2] {
    let (mut world, fish) = territory_tank(name);
    add_rival(&mut world, fish);
    snapshot(&mut world);
    let original = world.creature(fish).unwrap();
    let k = world.grown_kind(original).unwrap();
    let rival = world.find_intruder(&k, original).unwrap();
    [false, true].map(|lingering| {
        (16..80)
            .filter(|&id| {
                let mut c = original.clone();
                c.id = CreatureId(id);
                c.satiety = satiety;
                c.needs.territory_pressure = 100;
                c.needs.interrupt();
                if lingering {
                    // Resting after a drive, so it cannot start another yet.
                    c.pursuit = 60;
                }
                let food = Some((c.x + ONE, c.y, k.top));
                let seen = lingering.then_some(Intruder {
                    id: rival.id,
                    distance: rival.distance,
                });
                let mut rng = chunk_stream(world.seed, world.tick, 99);
                world.choose_need_action(&k, &mut c, food, None, seen, &mut rng) == Action::Forage
            })
            .count()
    })
}

#[test]
fn a_starving_fish_takes_food_beside_it_however_crowded_its_claim() {
    // Before the fix a flowerhorn and a betta never did, and an angelfish
    // and a pea puffer did only in 4 and 16 of the 64.
    for name in TERRITORIAL {
        assert_eq!(forage_counts(name, 0), [64, 64], "{name}");
    }
}

#[test]
fn a_lingering_rival_adds_pressure_more_slowly_while_the_fish_rests() {
    for name in TERRITORIAL {
        let (mut world, fish) = territory_tank(name);
        add_rival(&mut world, fish);
        snapshot(&mut world);
        let k = world.grown_kind(world.creature(fish).unwrap()).unwrap();
        let sample = |pursuit| {
            let mut c = world.creature(fish).unwrap().clone();
            (c.needs.action, c.needs.territory_pressure) = (Action::Patrol, 40);
            c.pursuit = pursuit;
            world.observe_territory(&k, &mut c).unwrap();
            c.needs.territory_pressure
        };
        assert_eq!(sample(60), 46, "{name} resting");
        assert_eq!(sample(0), 48, "{name} ready to drive again");
    }
}

#[test]
fn a_fish_resting_from_a_drive_does_not_browse_its_claim() {
    for name in TERRITORIAL {
        let (world, fish) = territory_tank(name);
        let original = world.creature(fish).unwrap();
        let k = world.grown_kind(original).unwrap();
        for (pursuit, browses) in [(60, false), (0, true)] {
            for id in 16..48 {
                let mut c = original.clone();
                c.id = CreatureId(id);
                (c.satiety, c.needs.territory_pressure) = (FULL, 80);
                c.pursuit = pursuit;
                c.needs.interrupt();
                let mut rng = chunk_stream(world.seed, world.tick, 99);
                let action = world.choose_need_action(&k, &mut c, None, None, None, &mut rng);
                assert_eq!(action == Action::Patrol, browses, "{name} {pursuit} {id}");
            }
        }
    }
}

#[test]
fn a_starving_fish_eats_within_half_a_minute_with_a_rival_in_its_claim() {
    for name in TERRITORIAL {
        let (mut world, fish) = territory_tank(name);
        let rival = add_rival(&mut world, fish);
        let (rx, ry) = {
            let r = world.creature(rival).unwrap();
            (r.x, r.y)
        };
        let food = world
            .materials()
            .id(match name {
                "flowerhorn" => "sinking_pellet",
                "pea_puffer" => "bloodworm",
                _ => "flake_food",
            })
            .unwrap();
        let c = world.creature_mut(fish).unwrap();
        (c.satiety, c.needs.territory_pressure) = (0, 100);
        let (fx, fy) = (i64::from(c.x / ONE) + 4, i64::from(c.y / ONE));
        let mut ate_at = None;
        for tick in 0..30 * 20 {
            // The rival stays put, so it lingers in the claim all the time.
            let r = world.creature_mut(rival).unwrap();
            (r.x, r.y) = (rx, ry);
            if tick % 10 == 0 {
                world
                    .set_cell(
                        usize::try_from(fx).unwrap(),
                        usize::try_from(fy).unwrap(),
                        food,
                    )
                    .unwrap();
            }
            world.tick();
            if world.creature(fish).unwrap().eaten() > 0 {
                ate_at = Some(tick);
                break;
            }
        }
        assert!(ate_at.is_some(), "{name} never ate");
    }
}

/// A territorial fish's 30 minutes in a tank where pellets are sprinkled
/// every 100 seconds, with the breathing it would really have.
struct Crowd {
    /// Goldfish that wander through its claim.
    goldfish: usize,
    /// Rivals of its own species and sex, besides the fish itself.
    rivals: usize,
}

/// Per-mille of the run the fish spends with an empty stomach and
/// patrolling, and its mean Territory reading in per cent.
struct Run {
    hungry: u64,
    patrol: u64,
    territory: u64,
}

fn crowded_run(name: &str, width: usize, crowd: &Crowd, seed: u64) -> Run {
    let mut world = World::new(
        WorldConfig {
            width,
            height: 96,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let species = world.species().id(name).unwrap();
    let row = if name == "betta" { 18 } else { 42 };
    let middle = to_i64(width) / 2;
    let male = Traits {
        female: Some(false),
        ..Traits::default()
    };
    let fish = world
        .add_creature_with_traits(species, middle, row, male)
        .unwrap();
    for i in 1..=to_i64(crowd.rivals) {
        let at = middle + 12 * i;
        world
            .add_creature_with_traits(species, at, row, male)
            .unwrap();
    }
    let common = world.species().id("common_goldfish").unwrap();
    for i in 0..to_i64(crowd.goldfish) {
        world.add_creature(common, middle + 6 + 5 * i, row).unwrap();
    }
    let pellet = world.materials().id("sinking_pellet").unwrap();
    let ticks = 30 * 60 * 20;
    let (mut hungry, mut patrol, mut pressure) = (0, 0, 0);
    for tick in 0..ticks {
        if tick % (100 * 20) == 0 {
            crate::cheats::feed_with(&mut world, pellet);
        }
        world.tick();
        let c = world.creature(fish).unwrap();
        hungry += u64::from(c.satiety == 0);
        patrol += u64::from(c.needs.action == Action::Patrol);
        pressure += u64::from(c.needs.territory_pressure);
    }
    Run {
        hungry: hungry * 1000 / ticks,
        patrol: patrol * 1000 / ticks,
        territory: 100 - pressure / ticks,
    }
}

#[test]
fn a_crowded_tank_does_not_leave_a_territorial_fish_hungry() {
    // Averages over seeds. Without a territory need (the base layer) the
    // flowerhorn was at zero satiety for 13 per mille of the run and the
    // betta, breathing as here, for about 29 over these eight seeds. The
    // Territory layer left the betta near 47; with Space (later in the
    // stack) it reads about 72 to 73 on these seeds, so its bound of 80 has
    // only a few per mille of headroom. Single seeds range from 0 to about
    // 227, so the eight-seed mean moves with any change to seeded choices.
    // The first version of the Territory layer, with pressure held through
    // rests and unbounded patrol, left the flowerhorn at 251, patrolling for
    // 72 to 96 per cent of the run. The betta breathes air here: a fish that
    // skims the surface on every tick never decides between food and its
    // claim at all.
    for (name, width, goldfish, seeds, hungry, patrolling) in [
        ("flowerhorn", 120, 3, 4, 100, 600),
        ("betta", 70, 5, 8, 80, 600),
    ] {
        let crowd = Crowd {
            goldfish,
            rivals: 0,
        };
        let runs = (1..=seeds).map(|seed| crowded_run(name, width, &crowd, seed));
        let (h, p) = runs.fold((0, 0), |(h, p), run| (h + run.hungry, p + run.patrol));
        assert!(
            h / seeds <= hungry,
            "{name}: {} per mille hungry",
            h / seeds
        );
        assert!(
            p / seeds <= patrolling,
            "{name}: {} per mille patrolling",
            p / seeds
        );
    }
}

#[test]
fn a_rival_that_keeps_returning_keeps_the_claim_under_pressure() {
    // The rival is in the claim for most of the run, so the bar must not read
    // as secure. Driving it off used to take off more pressure than a rest
    // put back: the Territory reading averaged 100, 99 and 78 here.
    for (name, width, crowd) in [
        (
            "flowerhorn",
            120,
            Crowd {
                goldfish: 3,
                rivals: 0,
            },
        ),
        (
            "angelfish",
            120,
            Crowd {
                goldfish: 0,
                rivals: 2,
            },
        ),
    ] {
        let runs: Vec<_> = (1..=4)
            .map(|seed| crowded_run(name, width, &crowd, seed))
            .collect();
        let territory = runs.iter().map(|run| run.territory).sum::<u64>() / 4;
        assert!(territory < 60, "{name}: Territory averaged {territory}%");
        assert!(territory > 0, "{name}: Territory averaged {territory}%");
    }
}

#[test]
fn a_fed_fish_still_drives_off_a_fresh_rival() {
    for name in TERRITORIAL {
        let (mut world, fish) = territory_tank(name);
        let rival = add_rival(&mut world, fish);
        snapshot(&mut world);
        let original = world.creature(fish).unwrap();
        let k = world.grown_kind(original).unwrap();
        let seen = world.find_intruder(&k, original).unwrap();
        assert_eq!(seen.id, rival, "{name}");
        for id in 16..48 {
            let mut c = original.clone();
            c.id = CreatureId(id);
            (c.satiety, c.needs.territory_pressure) = (FULL, 0);
            c.needs.interrupt();
            // Food sits right beside it. Being fed, it still turns on the rival.
            let food = Some((c.x + ONE, c.y, k.top));
            let seen = Some(Intruder {
                id: seen.id,
                distance: seen.distance,
            });
            let mut rng = chunk_stream(world.seed, world.tick, 99);
            let action = world.choose_need_action(&k, &mut c, food, None, seen, &mut rng);
            assert_eq!(action, Action::Patrol, "{name} {id}");
            assert_eq!(c.quarry, Some(rival), "{name} {id}");
        }
    }
}

#[test]
fn a_curious_fish_on_a_rival_free_patrol_goes_to_the_cursor() {
    for name in ["betta", "pea_puffer"] {
        let (mut world, fish) = territory_tank(name);
        let c = world.creature(fish).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        let (fx, fy) = (i64::from(c.x / ONE), i64::from(c.y / ONE));
        // Three body lengths off: past where it hovers, within its sense.
        let cursor = (fx + 3 * i64::from(k.w), fy);
        world.set_creature_cursor(Some(cursor));
        // The fish takes an interest in the cursor for part of each cycle.
        let tick = (0..2000)
            .find(|&t| super::super::super::steering::interested(world.seed, fish, t))
            .unwrap();
        world.tick = tick - tick % SENSE_EVERY + SENSE_EVERY - u64::from(fish.0);
        assert!(super::super::super::steering::interested(
            world.seed, fish, world.tick
        ));
        snapshot(&mut world);

        let mut c = c;
        c.satiety = FULL;
        c.needs.territory_pressure = 90;
        // Aim the wander target away from the cursor.
        (c.tx, c.ty, c.retarget) = (c.x - 3 * ONE, c.y, 9);
        let mut rng = chunk_stream(world.seed, world.tick, 99);
        let (x, y, speed) = world
            .steering_target(&k, &mut c, &mut None, &mut rng)
            .motion;
        assert_eq!(c.needs.action, Action::Patrol, "{name}");
        assert_eq!(c.quarry, None, "{name}");
        let (px, py) = (c.x, c.y);
        assert_eq!(speed, k.cruise, "{name}");
        assert!(x > px, "{name} heads for the cursor, not the wander target");
        assert!(dist(x - px, y - py) > 0, "{name}");
        // It still stays in the claim.
        let (hx, hy) = c.home.unwrap();
        let radius = i64::from(k.territory * ONE);
        assert!(
            dist(x - centre_of(i64::from(hx)), y - centre_of(i64::from(hy))) <= radius,
            "{name}"
        );
    }
}

#[test]
fn a_curious_fish_outside_its_claim_does_not_hover_there() {
    for name in ["betta", "pea_puffer"] {
        let (mut world, fish) = territory_tank(name);
        let k = world.grown_kind(world.creature(fish).unwrap()).unwrap();
        let (hx, hy) = world.creature(fish).unwrap().home.unwrap();
        let radius = i64::from(k.territory * ONE);
        let home = (centre_of(i64::from(hx)), centre_of(i64::from(hy)));
        let hover = |world: &mut World, cells_from_home: i64| {
            let c = world.creature_mut(fish).unwrap();
            c.x = home.0 + i32::try_from(cells_from_home * i64::from(ONE)).unwrap();
            c.y = home.1;
            let (fx, fy) = (i64::from(c.x / ONE), i64::from(c.y / ONE));
            // The cursor is a cell away, well inside where it hovers.
            world.set_creature_cursor(Some((fx + 1, fy)));
            let tick = (0..2000)
                .find(|&t| super::super::super::steering::interested(world.seed, fish, t))
                .unwrap();
            world.tick = tick - tick % SENSE_EVERY + SENSE_EVERY - u64::from(fish.0);
            snapshot(world);
            let mut c = world.creature(fish).unwrap().clone();
            c.satiety = FULL;
            c.needs.territory_pressure = 90;
            (c.tx, c.ty, c.retarget) = (c.x - 3 * ONE, c.y, 9);
            let mut rng = chunk_stream(world.seed, world.tick, 99);
            let (x, y, speed) = world
                .steering_target(&k, &mut c, &mut None, &mut rng)
                .motion;
            assert_eq!(c.needs.action, Action::Patrol, "{name}");
            ((c.x, c.y), (x, y), speed)
        };

        // Inside the claim it hovers by the cursor.
        let (_, _, speed) = hover(&mut world, radius / i64::from(ONE) / 2);
        assert_eq!(speed, 0, "{name} inside");

        // Forty cells outside, it swims back to the claim instead.
        let outside = radius / i64::from(ONE) + 40;
        let ((px, py), (x, y), speed) = hover(&mut world, outside);
        assert!(dist(px - home.0, py - home.1) > radius, "{name}");
        assert_eq!(speed, k.cruise, "{name} outside");
        assert!(dist(x - home.0, y - home.1) <= radius, "{name}");
        assert!(dist(x - px, y - py) > 0, "{name}");
    }
}
