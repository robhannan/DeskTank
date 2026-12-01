use super::super::super::pursuit::SENSE_EVERY;
use super::*;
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

        // A diagonal wander aim inside the old bounding rectangle is
        // outside the radius. Patrolling steers to a point in the claim.
        c.needs.interrupt();
        c.needs.territory_pressure = 90;
        let (hx, hy) = (c.x, c.y);
        let radius = k.territory * ONE;
        (c.tx, c.ty, c.retarget) = (hx + radius, hy + radius, 9);
        let (x, y, speed) = world.steering_target(&k, &mut c, &mut None, &mut rng);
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
            let target = world.steering_target(&k, &mut c, &mut None, &mut rng);
            assert_eq!(c.needs.action, Action::Patrol, "{name} {satiety}");
            assert_eq!(c.quarry, Some(rival), "{name} {satiety}");
            assert_eq!(
                target,
                (rival_position.x, rival_position.y, k.top),
                "{name}"
            );
            assert_eq!(c.needs.territory_pressure, 8, "{name}");

            // On the next sense sample, driving the same rival reverses the loss.
            c.needs.territory_pressure = 30;
            world.observe_territory(&k, &mut c).unwrap();
            assert_eq!(c.needs.territory_pressure, 22, "{name}");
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
            ],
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
    let (x, y, _) = world.steering_target(&k, &mut c, &mut None, &mut rng);
    assert_eq!(c.needs.action, Action::Patrol);
    assert_eq!(c.quarry, Some(rival));
    assert_eq!((x, y), (rx, ry), "the skim does not delay the drive-off");

    // Without a rival the same betta does skim the surface.
    let (mut world, fish) = territory_tank("betta");
    snapshot(&mut world);
    let mut c = world.creature(fish).unwrap().clone();
    c.next_breath = world.tick + 100_000;
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    let (_, y, _) = world.steering_target(&k, &mut c, &mut None, &mut rng);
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
