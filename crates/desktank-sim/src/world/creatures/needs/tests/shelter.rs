use super::*;

const BED: usize = 72;
const STEM: usize = 100;
const FED_AND_SHY: &[&str] = &[
    "cherry_shrimp",
    "amano_shrimp",
    "bristlenose_pleco",
    "thai_micro_crab",
    "axolotl",
    // The cheat-only medical crab: Hunger and a light Shelter.
    "medical_crab",
];
const LIVE: &[&str] = &["live_bloodworm", "live_brine_shrimp"];
const GRAZERS: &[&str] = &[
    "cherry_shrimp",
    "amano_shrimp",
    "bristlenose_pleco",
    "mystery_snail",
    "nerite",
    "ramshorn_snail",
];

fn cover_tank(name: &str) -> (World, CreatureId) {
    let distance = if matches!(name, "bristlenose_pleco" | "axolotl") {
        20
    } else {
        12
    };
    tank(name, STEM - distance)
}

fn tank(name: &str, column: usize) -> (World, CreatureId) {
    let mut world = World::new(
        WorldConfig {
            width: 192,
            height: 80,
            seed: 3,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    world.set_easy_mode(true);
    let species = world.species().id(name).unwrap();
    let id = world.add_creature(species, to_i64(column), 39).unwrap();
    let mut creature = world.creature(id).unwrap().clone();
    let kind = world.grown_kind(&creature).unwrap();
    world.set_build_band(Some(creature.band()));
    fill(&mut world, "rock", 0..192, BED..80);
    world.set_build_band(None);
    if matches!(kind.zone, Zone::Bottom | Zone::Surfaces) {
        let (x, y) = stand_on_bed(&world, &kind, &creature, column);
        (creature.x, creature.y) = (x, y);
    }
    *world.creature_mut(id).unwrap() = creature;
    (world, id)
}

/// Shelter's bar, wherever the species lists it.
fn shelter_reading(world: &World, id: CreatureId) -> u8 {
    world
        .creature_card(id)
        .unwrap()
        .needs
        .iter()
        .find(|r| r.need == Need::Shelter)
        .unwrap()
        .satisfaction
}

fn fill(world: &mut World, material: &str, x: std::ops::Range<usize>, y: std::ops::Range<usize>) {
    let material = world.materials().id(material).unwrap();
    world
        .fill_rect(
            crate::Rect {
                x0: x.start,
                x1: x.end,
                y0: y.start,
                y1: y.end,
            },
            material,
            crate::Brush::Replace,
        )
        .unwrap();
}

fn stand_on_bed(world: &World, kind: &Kind, creature: &Creature, column: usize) -> (i32, i32) {
    use super::super::super::centre_of;

    let x = centre_of(to_i64(column));
    let y = (BED - 25..BED)
        .rev()
        .map(|row| centre_of(to_i64(row)))
        .find(|&y| world.fits(kind, creature.turn, x, y, creature.band()))
        .expect("body fits above the rock bed");
    (x, y)
}

fn choose(world: &World, creature: &Creature, food: Option<(i32, i32, i32)>, seed: u64) -> Action {
    let kind = world.grown_kind(creature).unwrap();
    let mut creature = creature.clone();
    let mut rng = crate::rng::chunk_stream(seed, world.tick, 99);
    world.choose_need_action(&kind, &mut creature, food, None, None, &mut rng)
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

fn shelter_by_the_bed(world: &mut World, id: CreatureId) {
    let band = world.creature(id).unwrap().band();
    world.set_build_band(Some(band.checked_sub(2).unwrap_or(band + 2)));
    fill(world, "stem", STEM..STEM + 1, 24..BED);
    world.set_build_band(None);
}

#[test]
fn all_new_hunger_species_find_food_and_their_readings_rise_when_they_feed() {
    for &name in GRAZERS.iter().chain(&[
        "thai_micro_crab",
        "axolotl",
        "fancy_goldfish",
        "blinker",
        "medical_crab",
    ]) {
        let (mut world, id) = tank(name, 48);
        let creature = world.creature_mut(id).unwrap();
        creature.satiety = 0;
        let creature = creature.clone();
        let kind = world.grown_kind(&creature).unwrap();
        assert_eq!(choose(&world, &creature, None, 1), Action::Idle, "{name}");
        let mut expected = if name == "axolotl" || name == "honey_gourami" {
            vec!["Hunger", "Shelter", "Air"]
        } else if FED_AND_SHY.contains(&name) {
            vec!["Hunger", "Shelter"]
        } else if matches!(name, "fancy_goldfish" | "blinker") {
            vec!["Hunger", "Space"]
        } else {
            vec!["Hunger"]
        };
        // A species that breeds has the Breeding bar last.
        if kind.needs.is_some_and(|w| w.breeding > 0) {
            expected.push("Breeding");
        }
        assert_eq!(labels(&world, id), expected, "{name}");
        assert_eq!(readings(&world, id)[0], 0, "{name}");
        let body = world.creature_body(&creature);
        let x = body.x1 + kind.reach + 3;
        let y = if kind.zone == Zone::Mid {
            body.y0
        } else {
            BED - 1
        };
        let grazer = GRAZERS.contains(&name);
        if grazer {
            let algae = world.algae_variety("diatoms").unwrap();
            assert!(world.set_algae_variety(x, BED, algae, 12), "{name}");
        } else {
            let material = match name {
                "thai_micro_crab" => "detritus",
                "axolotl" => "sinking_pellet",
                _ => "flake_food",
            };
            let food = world.materials().id(material).unwrap();
            world.set_cell(x, y, food).unwrap();
            // Moving food enters the index on the next tick.
            world.creature_mut(id).unwrap().held_until = world.tick + 1;
            world.tick();
        }
        let food = world
            .nearest_food(&kind, &creature)
            .unwrap_or_else(|| panic!("{name}: real food is within sensing range"));
        let food = world.food_steering_target(&kind, &creature, food);
        assert_eq!(
            choose(&world, &creature, Some(food), 1),
            Action::Forage,
            "{name}"
        );

        let mut chose_food = false;
        let ate = (0..300).any(|_| {
            world.tick();
            let creature = world.creature(id).unwrap();
            chose_food |= creature.needs.action == Action::Forage;
            creature.eaten() > 0
        });
        assert!(chose_food && ate, "{name} goes after the meal and eats it");
        assert!(readings(&world, id)[0] > 0, "{name}");
    }
}

#[test]
fn shelter_species_reach_cover_and_settle_when_cover_is_available() {
    for &name in FED_AND_SHY.iter().chain(LIVE) {
        let (mut world, id) = cover_tank(name);
        let creature = world.creature_mut(id).unwrap();
        creature.satiety = FULL;
        creature.needs.exposure = 95;
        creature.needs.action = Action::Wander;
        let creature = creature.clone();
        assert_eq!(choose(&world, &creature, None, 1), Action::Idle, "{name}");
        let mut expected = if LIVE.contains(&name) {
            vec!["Shelter"]
        } else if name == "honey_gourami" {
            vec!["Hunger", "Shelter", "Air", "Space"]
        } else if name == "axolotl" {
            vec!["Hunger", "Shelter", "Air"]
        } else {
            vec!["Hunger", "Shelter"]
        };
        let kind = world.grown_kind(&creature).unwrap();
        if kind.needs.is_some_and(|w| w.breeding > 0) {
            expected.push("Breeding");
        }
        assert_eq!(labels(&world, id), expected, "{name}");
        shelter_by_the_bed(&mut world, id);
        let creature = world.creature(id).unwrap();
        assert!(!in_cover(&world, id), "{name} starts exposed");
        assert_eq!(choose(&world, creature, None, 1), Action::Cover, "{name}");
        let kind = world.grown_kind(creature).unwrap();
        let band = creature.band();
        let before = shelter_reading(&world, id);
        let settled = (0..480).any(|_| {
            world.tick();
            let creature = world.creature(id).unwrap();
            if kind.zone == Zone::Surfaces {
                assert!(world.in_zone(creature), "{name} stays on a surface");
                assert_eq!(creature.band(), band, "{name} stays in its band");
            }
            if kind.zone == Zone::Bottom {
                assert!(world.in_zone(creature), "{name} stays in its bottom zone");
            }
            in_cover(&world, id) && shelter_reading(&world, id) >= before + 10
        });
        assert!(settled, "{name} reaches cover and restores Shelter");
    }
}

#[test]
fn surface_cover_across_open_water_or_behind_a_wall_is_not_an_option() {
    for name in ["bristlenose_pleco", "thai_micro_crab"] {
        let (mut world, id) = tank(name, STEM - 30);
        shelter_by_the_bed(&mut world, id);
        let creature = world.creature_mut(id).unwrap();
        creature.needs.exposure = 95;
        creature.needs.action = Action::Wander;
        let creature = creature.clone();
        assert_eq!(choose(&world, &creature, None, 1), Action::Cover, "{name}");

        let mut away_from_support = creature.clone();
        away_from_support.y -= 20 * ONE;
        assert!(!world.in_zone(&away_from_support));
        assert_eq!(
            choose(&world, &away_from_support, None, 1),
            Action::Idle,
            "{name}"
        );

        world.set_build_band(Some(creature.band()));
        fill(&mut world, "rock", STEM - 9..STEM - 8, 5..BED);
        assert_eq!(choose(&world, &creature, None, 1), Action::Idle, "{name}");
    }
}

fn obstacle(world: &mut World, id: CreatureId) {
    world.set_build_band(Some(world.creature(id).unwrap().band()));
    fill(world, "rock", 83..91, 65..BED);
    world.set_build_band(None);
    assert!(world.set_anchored(world.body_at(83, 65).unwrap(), true));
}

#[test]
fn surface_species_crawl_around_rock_to_reach_food() {
    for name in [
        "bristlenose_pleco",
        "thai_micro_crab",
        "mystery_snail",
        "nerite",
        "ramshorn_snail",
    ] {
        let (mut world, id) = tank(name, 70);
        // Exercise the rock contour between scheduled trips to a pane.
        world.tick = 2_500;
        obstacle(&mut world, id);
        world.creature_mut(id).unwrap().satiety = 0;
        if GRAZERS.contains(&name) {
            let algae = world.algae_variety("diatoms").unwrap();
            assert!(world.set_algae_variety(105, BED, algae, 12));
        } else {
            let detritus = world.materials().id("detritus").unwrap();
            world.set_cell(105, BED - 1, detritus).unwrap();
        }
        let mut went_up = false;
        let ate = (0..1400).any(|_| {
            world.tick();
            let creature = world.creature(id).unwrap();
            went_up |= world.in_zone(creature) && world.creature_body(creature).y1 <= 65;
            creature.eaten() > 0
        });
        assert!(went_up && ate, "{name} climbed: {went_up}, fed: {ate}");
    }
}

#[test]
fn a_crawler_committed_to_cover_keeps_its_target_until_it_decides_again() {
    // The forage watch shares the crawler's wander fields: it must leave
    // them alone unless the crawler is foraging.
    let name = "thai_micro_crab";
    let (mut world, id) = cover_tank(name);
    shelter_by_the_bed(&mut world, id);
    let creature = world.creature_mut(id).unwrap();
    creature.satiety = FULL;
    creature.needs.exposure = 95;
    creature.needs.action = Action::Wander;
    creature.needs.remaining = 0;
    world.tick();
    let creature = world.creature(id).unwrap();
    assert_eq!(creature.needs.action, Action::Cover, "{name}");
    let (target, kept) = ((creature.tx, creature.ty), creature.needs.remaining);
    for _ in 1..kept {
        world.tick();
        let creature = world.creature(id).unwrap();
        assert_eq!(creature.needs.action, Action::Cover, "{name}");
        assert_eq!((creature.tx, creature.ty), target, "{name} kept its aim");
    }
}

#[test]
fn surface_shelter_species_follow_the_contour_to_cover() {
    for name in ["bristlenose_pleco", "thai_micro_crab"] {
        let (mut world, id) = tank(name, if name == "thai_micro_crab" { 75 } else { 70 });
        obstacle(&mut world, id);
        shelter_by_the_bed(&mut world, id);
        let creature = world.creature_mut(id).unwrap();
        creature.satiety = FULL;
        creature.needs.exposure = 95;
        creature.needs.action = Action::Wander;
        let creature = world.creature(id).unwrap();
        assert_eq!(choose(&world, creature, None, 1), Action::Cover, "{name}");
        let mut went_up = false;
        let settled = (0..900).any(|_| {
            world.tick();
            let creature = world.creature(id).unwrap();
            assert!(world.in_zone(creature), "{name} holds onto the contour");
            went_up |= world.creature_body(creature).y1 <= 65;
            in_cover(&world, id) && shelter_reading(&world, id) >= 15
        });
        assert!(
            went_up && settled,
            "{name} reaches cover around the obstacle"
        );
    }
}

#[test]
fn same_near_tie_can_produce_different_choices() {
    for &name in FED_AND_SHY.iter().chain(LIVE) {
        let (mut world, id) = cover_tank(name);
        shelter_by_the_bed(&mut world, id);
        let mut creature = world.creature(id).unwrap().clone();
        creature.needs.action = Action::Wander;
        creature.satiety = 3 * BITE;
        let kind = world.grown_kind(&creature).unwrap();
        let food = (!kind.live).then_some((creature.x - 8 * ONE, creature.y, kind.top));
        let other = if kind.live {
            Action::Wander
        } else {
            Action::Forage
        };
        assert!(
            (1..95).any(|exposure| {
                creature.needs.exposure = exposure;
                let outcomes = std::array::from_fn::<_, 16, _>(|i| {
                    choose(&world, &creature, food, u64::try_from(i).unwrap() + 1)
                });
                outcomes.contains(&other) && outcomes.contains(&Action::Cover)
            }),
            "{name}: a near tie can go either way"
        );
    }

    for name in [
        "mystery_snail",
        "nerite",
        "ramshorn_snail",
        "fancy_goldfish",
    ] {
        let (world, id) = tank(name, 24);
        let mut creature = world.creature(id).unwrap().clone();
        creature.satiety = 3 * BITE;
        let kind = world.grown_kind(&creature).unwrap();
        assert!(
            (36..=150).any(|distance| {
                let food = Some((creature.x + distance * ONE, creature.y, kind.top));
                let outcomes = std::array::from_fn::<_, 16, _>(|i| {
                    choose(&world, &creature, food, u64::try_from(i).unwrap() + 1)
                });
                outcomes.contains(&Action::Forage) && outcomes.contains(&Action::Wander)
            }),
            "{name}: a distant meal and wandering can tie"
        );
    }
}

#[test]
fn a_pleco_tolerates_more_exposure_at_night() {
    let (mut world, id) = tank("bristlenose_pleco", STEM - 18);
    shelter_by_the_bed(&mut world, id);
    let mut creature = world.creature(id).unwrap().clone();
    let kind = world.grown_kind(&creature).unwrap();
    creature.needs.action = Action::Wander;
    world.set_time_of_day(0);
    creature.needs.exposure = u8::try_from(world.exposure_tolerance(&kind, &creature)).unwrap();
    assert_eq!(choose(&world, &creature, None, 1), Action::Idle);
    world.set_time_of_day(12 * 60);
    assert_eq!(choose(&world, &creature, None, 1), Action::Cover);
}

#[test]
fn hunters_lose_sight_of_hidden_live_food_and_can_still_swallow_it_on_contact() {
    for &name in LIVE {
        let (mut world, id) = tank(name, STEM - 18);
        shelter_by_the_bed(&mut world, id);
        let species = world.species().id("angelfish").unwrap();
        let hunter = world.add_creature(species, 44, 38).unwrap();
        let mut hunter = world.creature(hunter).unwrap().clone();
        hunter.satiety = 0;
        let hunter_kind = world.grown_kind(&hunter).unwrap();
        let open = world.creature(id).unwrap().clone();
        assert!(!world.creature_in_cover(&open), "{name}");
        let kind = world.grown_kind(&open).unwrap();
        let (x, y, band) = world
            .find_cover_within(&kind, &open, SHELTER_SENSE)
            .unwrap();
        let mut hidden = open.clone();
        (hidden.x, hidden.y, hidden.z) = (x, y, z_of(band));
        assert!(world.creature_in_cover(&hidden), "{name}");
        let sense = super::super::super::pursuit::SENSE_EVERY;
        world.tick = 2 * sense - u64::from(hunter.id.0);
        world.snapshot_near(&[open.clone(), hunter.clone()]);
        world.pursue(&hunter_kind, &mut hunter);
        assert_eq!(hunter.quarry, Some(id), "{name}");
        world.snapshot_near(&[hidden.clone(), hunter.clone()]);
        world.pursue(&hunter_kind, &mut hunter);
        assert_eq!(hunter.quarry, None, "{name}");

        (hunter.x, hunter.y, hunter.z) = (hidden.x, hidden.y, hidden.z);
        let prey_body = world.creature_body(&hidden);
        while !world.fits(&hunter_kind, hunter.turn, hunter.x, hunter.y, hunter.band()) {
            hunter.y -= ONE;
            assert!(hunter.y > 0);
        }
        assert!(
            !world
                .feeding_reach(&hunter_kind, &hunter)
                .unwrap()
                .intersect(prey_body)
                .is_empty()
        );
        let mut touching = vec![hidden, hunter];
        assert!(world.eat_live_food(&mut touching), "{name}");
        assert_eq!(touching.len(), 1, "{name}");
        assert_eq!(touching[0].eaten(), 1, "{name}");
    }
}

/// A cherry shrimp on a bed with a stem 25 cells to its right, behind a wall
/// too tall to climb: cover it senses and can never reach.
fn walled_off_cover() -> (World, CreatureId) {
    let (mut world, id) = tank("cherry_shrimp", STEM - 70);
    let band = world.creature(id).unwrap().band();
    world.set_build_band(Some(band));
    fill(&mut world, "rock", STEM - 55..STEM - 51, 16..BED);
    world.set_build_band(Some(band.checked_sub(2).unwrap_or(band + 2)));
    fill(&mut world, "stem", STEM - 45..STEM - 44, 24..BED);
    world.set_build_band(None);
    let creature = world.creature_mut(id).unwrap();
    creature.satiety = FULL;
    creature.needs.exposure = PERCENT;
    (world, id)
}

/// The searches for cover a walker makes in `ticks` ticks while held at
/// `exposure` beside cover it can never reach.
fn searches_beside_unreachable_cover(exposure: u8, ticks: usize) -> u64 {
    let (mut world, id) = walled_off_cover();
    let creature = world.creature(id).unwrap().clone();
    let kind = world.grown_kind(&creature).unwrap();
    assert_eq!(
        world.find_cover_within(&kind, &creature, SHELTER_SENSE),
        None,
        "the wall keeps it from the stem"
    );
    COVER_SEARCHES.with(|n| n.set(0));
    for _ in 0..ticks {
        world.tick();
        let creature = world.creature_mut(id).unwrap();
        // Hold its exposure and place: it has found no cover in all that time.
        creature.needs.exposure = exposure;
        creature.satiety = FULL;
    }
    assert!(!in_cover(&world, id), "it never reached the stem");
    COVER_SEARCHES.with(std::cell::Cell::get)
}

#[test]
fn a_walker_that_wants_unreachable_cover_searches_in_one_window_in_three() {
    let ticks = 3000;
    let searches = searches_beside_unreachable_cover(PERCENT / 2 + 20, ticks);
    // At most three looks (every half second) in each 24-tick window, and
    // one window in three: well under the three hundred a look at every
    // decision would make.
    let windows = ticks / (24 * 3) + 1;
    assert!(searches > 0, "it does still look");
    assert!(
        u64::try_from(3 * windows).unwrap() >= searches,
        "{searches} searches in {ticks} ticks"
    );
}

#[test]
fn a_wholly_exposed_walker_with_unreachable_cover_searches_in_one_window_in_twenty_four() {
    let ticks = 3000;
    let searches = searches_beside_unreachable_cover(PERCENT, ticks);
    let windows = ticks / (24 * 24) + 1;
    assert!(searches > 0, "it does still look");
    assert!(
        u64::try_from(3 * windows).unwrap() >= searches,
        "{searches} searches in {ticks} ticks"
    );
}

#[test]
fn a_search_with_no_plant_in_reach_does_no_walking() {
    // Plants further off than a walker can walk are told apart from cover
    // it could reach before it takes a step.
    let (mut world, id) = tank("cherry_shrimp", 10);
    let band = world.creature(id).unwrap().band();
    world.set_build_band(Some(band.checked_sub(2).unwrap_or(band + 2)));
    fill(&mut world, "stem", STEM + 50..STEM + 51, 24..BED);
    world.set_build_band(None);
    let creature = world.creature(id).unwrap().clone();
    let kind = world.grown_kind(&creature).unwrap();
    let fits = || FITS_CALLS.with(std::cell::Cell::get);
    let before = fits();
    assert_eq!(
        world.find_cover_within(&kind, &creature, SHELTER_SENSE),
        None
    );
    assert_eq!(fits(), before, "no walk when no plant is within reach");

    // The same stem within reach is walked to.
    let (mut world, id) = tank("cherry_shrimp", STEM - 20);
    shelter_by_the_bed(&mut world, id);
    let creature = world.creature(id).unwrap().clone();
    let kind = world.grown_kind(&creature).unwrap();
    let before = fits();
    assert!(
        world
            .find_cover_within(&kind, &creature, SHELTER_SENSE)
            .is_some()
    );
    assert!(fits() > before);
}

/// The ticks a cherry shrimp 20 cells from where a stem will stand takes to
/// be in cover, once that stem is planted `delay` ticks into its wait in the
/// open at `exposure`. With `walled` it waits beside a wall too tall to climb
/// with a stem behind it that it can never reach, so it has walked and found
/// no cover by the time the new stem is planted.
fn ticks_to_new_cover(exposure: u8, delay: usize, walled: bool) -> (usize, usize) {
    let (mut world, id) = tank("cherry_shrimp", STEM - 20);
    if walled {
        let band = world.creature(id).unwrap().band();
        world.set_build_band(Some(band));
        fill(&mut world, "rock", STEM - 40..STEM - 36, 16..BED);
        world.set_build_band(Some(band.checked_sub(2).unwrap_or(band + 2)));
        fill(&mut world, "stem", STEM - 50..STEM - 49, 24..BED);
        world.set_build_band(None);
    }
    for _ in 0..delay {
        world.tick();
        let creature = world.creature_mut(id).unwrap();
        creature.needs.exposure = exposure;
        creature.satiety = FULL;
    }
    if walled {
        assert!(
            state(&world, id).blocked,
            "it looked and found the first stem out of reach"
        );
    }
    shelter_by_the_bed(&mut world, id);
    let mut set_off = None;
    for tick in 0..2000 {
        if set_off.is_none() && state(&world, id).action == Action::Cover {
            set_off = Some(tick);
        }
        if in_cover(&world, id) {
            return (set_off.unwrap_or(tick), tick);
        }
        world.tick();
        let creature = world.creature_mut(id).unwrap();
        creature.needs.exposure = creature.needs.exposure.max(exposure);
        creature.satiety = FULL;
    }
    panic!("never reached the new stem");
}

#[test]
fn an_exposed_walker_sets_off_for_cover_that_comes_into_reach_at_its_next_decision() {
    // The next decision comes within 24 ticks, and the walk takes about as
    // long as it takes to cover the distance. A wholly exposed walker that
    // has found none is no slower to notice than one that is only a little
    // exposed, because it has not searched and failed: nothing was in reach
    // to walk to. One that has (a wall between it and the plants it sees) is
    // no slower either: the plants in reach changed, so it walks again at
    // once instead of in its next window (which a wholly exposed one waited
    // some 500 ticks for).
    for walled in [false, true] {
        for exposure in [PERCENT / 2 + 20, PERCENT] {
            let times: Vec<_> = (0..24)
                .map(|n| ticks_to_new_cover(exposure, 120 + 29 * n, walled))
                .collect();
            let set_off = times.iter().map(|t| t.0).max().unwrap();
            let arrived = times.iter().map(|t| t.1).max().unwrap();
            assert!(
                set_off <= 24,
                "{set_off} ticks to set off for a stem that came into reach at {exposure}% exposure, walled {walled}"
            );
            assert!(
                arrived <= 300,
                "{arrived} ticks to reach it at {exposure}% exposure, walled {walled}"
            );
        }
    }
}

#[test]
fn a_walker_that_found_its_cover_unreachable_is_still_blocked_after_a_save() {
    let (mut world, id) = tank("cherry_shrimp", 10);
    let creature = world.creature_mut(id).unwrap();
    creature.needs.exposure = 63;
    creature.needs.blocked = true;
    let loaded = save::decode(&save::encode(&world), world.materials().clone()).unwrap();
    assert_eq!(state(&loaded, id), state(&world, id));
    assert!(state(&loaded, id).blocked);
    assert_eq!(loaded.state_hash(), world.state_hash());
    world.creature_mut(id).unwrap().needs.blocked = false;
    assert_ne!(loaded.state_hash(), world.state_hash());
}

#[test]
fn only_a_v24_save_of_a_walker_can_say_it_is_blocked() {
    let blocked = |observed: u8| {
        let (world, _) = tank("cherry_shrimp", 10);
        let mut snapshot = world.to_v24();
        snapshot.needs[0].observations[1] = observed;
        World::from_v24(snapshot, world.materials().clone())
    };
    assert!(blocked(40).is_ok());
    assert!(blocked(BLOCKED_BIT | 0x28).is_ok(), "a walker is blocked");
    assert!(matches!(
        blocked(BLOCKED_BIT | 0x65),
        Err(SaveError::Invalid(_))
    ));

    // A swimmer never walks to look for cover, so never saves that it was
    // blocked.
    let (world, _) = tank("live_brine_shrimp", 10);
    assert_eq!(
        world.kind(world.creatures()[0].species()).unwrap().zone,
        Zone::Mid
    );
    let mut snapshot = world.to_v24();
    assert!(
        World::from_v24(snapshot.clone(), world.materials().clone()).is_ok(),
        "unblocked it loads"
    );
    snapshot.needs[0].observations[1] = BLOCKED_BIT | 0x28;
    assert!(matches!(
        World::from_v24(snapshot, world.materials().clone()),
        Err(SaveError::Invalid(_))
    ));

    // Nor does an older save: its exposure byte reaches 100 and its other
    // bytes have no spare bits, so one that has is corrupt.
    let (world, _) = tank("cherry_shrimp", 10);
    for (bytes, loads) in [
        ([0, 0, 40], true),
        ([0, 0, BLOCKED_BIT | 0x28], false),
        ([4, 3, 40], true),
        ([4 | 0x08, 3, 40], false),
        ([4, 3 | 0x20, 40], false),
    ] {
        let mut snapshot = world.to_v20();
        snapshot.needs[0] = bytes;
        assert_eq!(
            World::from_v20(snapshot, world.materials().clone()).is_ok(),
            loads,
            "{bytes:?}"
        );
    }
}

#[test]
fn what_a_blocked_walker_saw_in_reach_is_saved_with_it() {
    let (mut world, id) = tank("cherry_shrimp", 10);
    let creature = world.creature_mut(id).unwrap();
    creature.needs.exposure = 63;
    creature.needs.remaining = 17;
    creature.needs.action = Action::Wander;
    (creature.needs.blocked, creature.needs.seen) = (true, 0b1010_0110);
    let loaded = save::decode(&save::encode(&world), world.materials().clone()).unwrap();
    assert_eq!(state(&loaded, id), state(&world, id));
    assert_eq!(loaded.state_hash(), world.state_hash());
    world.creature_mut(id).unwrap().needs.seen = 0b0010_0110;
    assert_ne!(loaded.state_hash(), world.state_hash());
}

/// A shrimp in a tank with a sponge filter 28 cells away and a plant by the
/// bed, as hungry as `satiety` and as exposed as `exposure`.
fn sponge_tank(satiety: u16, exposure: u8) -> (World, CreatureId) {
    let (mut world, id) = cover_tank("cherry_shrimp");
    shelter_by_the_bed(&mut world, id);
    world
        .add_device(crate::DeviceKind::SpongeFilter, 60, 60, false)
        .unwrap()
        .expect("the sponge filter drops onto the bed");
    let creature = world.creature_mut(id).unwrap();
    creature.satiety = satiety;
    creature.needs.exposure = exposure;
    creature.needs.action = Action::Wander;
    (world, id)
}

/// One steering decision: what the shrimp chose, and whether it still
/// grazes the sponge.
fn steer(world: &World, id: CreatureId, seed: u64) -> (Action, bool) {
    let mut creature = world.creature(id).unwrap().clone();
    let kind = world.grown_kind(&creature).unwrap();
    let mut sponge = world.sponge_graze_target(&kind, &creature, creature.hungry());
    let had_sponge = sponge.is_some();
    let mut rng = crate::rng::chunk_stream(seed, world.tick, 99);
    world.steering_target(&kind, &mut creature, &mut sponge, &mut rng);
    assert!(had_sponge, "the sponge is in reach of a hungry shrimp");
    (creature.needs.action, sponge.is_some())
}

#[test]
fn a_fully_exposed_shrimp_that_is_only_a_little_hungry_takes_cover_over_a_sponge() {
    let (world, id) = sponge_tank(FULL - BITE, 100);
    assert!(!in_cover(&world, id));
    for seed in 0..8 {
        assert_eq!(steer(&world, id, seed), (Action::Cover, false), "{seed}");
    }
}

#[test]
fn a_starving_shrimp_goes_to_the_sponge_and_eats_there() {
    let (mut world, id) = sponge_tank(0, 100);
    for seed in 0..8 {
        assert_eq!(steer(&world, id, seed), (Action::Forage, true), "{seed}");
    }
    let start = world.creature(id).unwrap().satiety;
    let ate = (0..1_200).any(|_| {
        world.tick();
        world.creature(id).unwrap().satiety > start
    });
    assert!(ate, "a hungry shrimp still grazes the sponge");
}

#[test]
fn a_cover_commitment_is_not_overridden_by_a_sponge() {
    let (mut world, id) = sponge_tank(FULL - BITE, 100);
    let creature = world.creature_mut(id).unwrap();
    creature.needs.action = Action::Cover;
    creature.needs.remaining = 30;
    creature.satiety = 0;
    for seed in 0..8 {
        assert_eq!(steer(&world, id, seed), (Action::Cover, false), "{seed}");
    }
}

#[test]
fn a_species_without_needs_still_goes_straight_to_the_sponge() {
    let (world, id) = sponge_tank(FULL - BITE, 100);
    let mut creature = world.creature(id).unwrap().clone();
    let mut kind = world.grown_kind(&creature).unwrap();
    kind.needs = None;
    let mut sponge = world.sponge_graze_target(&kind, &creature, creature.hungry());
    let (gx, gy, _) = sponge.expect("the sponge is in reach");
    let mut rng = crate::rng::chunk_stream(1, world.tick, 99);
    let (tx, ty, _) = world
        .steering_target(&kind, &mut creature, &mut sponge, &mut rng)
        .motion;
    assert_eq!((tx, ty), (gx, gy));
    assert!(sponge.is_some());
}

#[test]
fn a_medical_crab_dances_out_in_the_open_but_goes_under_cover_when_it_has_been_there_long() {
    // Shelter is a light pull (60, below Hunger's 165) for the cheat-only
    // crab: with cover in reach, a fed crab long exposed seeks it, a hungry
    // one beside a meal eats first, and with no cover to find it does
    // neither.
    let name = "medical_crab";
    let (mut world, id) = cover_tank(name);
    let creature = world.creature_mut(id).unwrap();
    creature.satiety = FULL;
    creature.needs.exposure = 95;
    creature.needs.action = Action::Wander;
    let fed = world.creature(id).unwrap().clone();
    assert_eq!(choose(&world, &fed, None, 1), Action::Idle, "no cover");
    shelter_by_the_bed(&mut world, id);
    assert_eq!(choose(&world, &fed, None, 1), Action::Cover);
    // A creature that has only just come out does not go looking.
    let mut fresh = fed.clone();
    fresh.needs.exposure = 0;
    assert_ne!(choose(&world, &fresh, None, 1), Action::Cover);
    // A hungry crab with a meal six cells off eats it.
    let mut hungry = fed.clone();
    hungry.satiety = 0;
    let kind = world.grown_kind(&hungry).unwrap();
    let food = (hungry.x - 6 * ONE, hungry.y, kind.top);
    assert_eq!(choose(&world, &hungry, Some(food), 1), Action::Forage);
    // It is no recluse: its pull is lighter than the amano shrimp's.
    let weight = |name: &str| {
        let species = world.species().id(name).unwrap();
        world.species().get(species).unwrap().needs.unwrap().shelter
    };
    assert!(weight(name) < weight("amano_shrimp"));
}
