use super::super::super::centre_of;
use super::*;
use crate::rng::chunk_stream;
use crate::{Brush, Rect, TICKS_PER_SECOND};

/// The species that want room: the free swimmers and the claim holders.
const SPACE_SPECIES: [&str; 10] = [
    "neon_tetra",
    "harlequin_rasbora",
    "guppy",
    "common_goldfish",
    "fancy_goldfish",
    "angelfish",
    "flowerhorn",
    "honey_gourami",
    "betta",
    "pea_puffer",
];

const TPS: u64 = TICKS_PER_SECOND as u64;

/// A tank `width` by `height` with one adult `name` in it at `(x, y)`.
fn open_tank(
    name: &str,
    (width, height): (usize, usize),
    seed: u64,
    x: i64,
    y: i64,
) -> (World, CreatureId) {
    let mut world = World::new(
        WorldConfig {
            width,
            height,
            seed,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    let species = world.species().id(name).unwrap();
    let id = world.add_creature(species, x, y).unwrap();
    (world, id)
}

fn space_reading(world: &World, id: CreatureId) -> u8 {
    world
        .creature_card(id)
        .unwrap()
        .needs
        .iter()
        .find(|r| r.need == Need::Space)
        .unwrap()
        .satisfaction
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

/// An extent `wide` by `high` cells with the creature at its top (centred
/// across).
fn extent_round(c: &Creature, wide: i64, high: i64) -> [u16; 4] {
    let (column, row) = (coarse(c.x), coarse(c.y));
    let across = u16::try_from(wide / SPACE_CELL).unwrap();
    let down = u16::try_from(high / SPACE_CELL).unwrap();
    [
        column.saturating_sub(across / 2).max(1),
        column + across - across / 2,
        row,
        row + down,
    ]
}

/// Sets the creature's extent to a box `wide` by `high` cells round where it
/// is.
fn set_extent(world: &mut World, id: CreatureId, wide: i64, high: i64) {
    let c = world.creature_mut(id).unwrap();
    c.needs.space = extent_round(c, wide, high);
}

/// The creature's wanted range, in cells.
fn wanted(world: &World, id: CreatureId) -> i64 {
    let c = world.creature(id).unwrap();
    i64::from(world.grown_kind(c).unwrap().space)
}

/// A decision for the creature as it is, with a box `wide` cells across, a
/// `satiety` and food `distance` cells to its left (none if `None`), by
/// creature id `seed_id` (so by its own quirks).
fn choose(
    world: &World,
    id: CreatureId,
    (wide, satiety): (i64, u16),
    food_distance: Option<i32>,
    seed_id: u32,
) -> Action {
    choose_boxed(world, id, (wide, 0, satiety), food_distance, seed_id)
}

/// As [`choose`], with an extent `high` cells tall too.
fn choose_boxed(
    world: &World,
    id: CreatureId,
    (wide, high, satiety): (i64, i64, u16),
    food_distance: Option<i32>,
    seed_id: u32,
) -> Action {
    let mut c = world.creature(id).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    c.id = CreatureId(seed_id);
    c.satiety = satiety;
    c.needs.interrupt();
    c.needs.space = extent_round(&c, wide, high);
    let food = food_distance.map(|d| (c.x - d * ONE, c.y, k.top));
    let mut rng = chunk_stream(world.seed, world.tick, 99);
    world.choose_need_action(&k, &mut c, food, None, None, &mut rng)
}

/// Runs the world with the creature kept fed, and returns each second its
/// Space reading and action.
fn fed_run(world: &mut World, id: CreatureId, seconds: u64) -> Vec<(u8, Action)> {
    let mut seen = vec![];
    for tick in 0..seconds * TPS {
        world.creature_mut(id).unwrap().satiety = FULL;
        world.tick();
        if tick % TPS == 0 {
            seen.push((space_reading(world, id), state(world, id).action));
        }
    }
    seen
}

fn mean(values: impl Iterator<Item = u8>) -> u64 {
    let (sum, n) = values.fold((0, 0), |(s, n), v| (s + u64::from(v), n + 1));
    sum / n.max(1)
}

#[test]
fn a_fish_in_a_small_tank_has_a_low_bar_where_an_open_tank_fills_it() {
    let (mut open, wide) = open_tank("common_goldfish", (640, 360), 3, 60, 150);
    let (mut small, cramped) = open_tank("common_goldfish", (60, 50), 3, 30, 25);
    assert!(wanted(&open, wide) > 150, "a goldfish wants a lot of room");
    let open_run = fed_run(&mut open, wide, 360);
    let small_run = fed_run(&mut small, cramped, 360);
    // Once its first minute's strip has drawn in, the goldfish in the open
    // tank has roamed enough, and the one in a tank it can't cross twice
    // over has not and can't: an honest low.
    let open_later = mean(open_run[60..].iter().map(|r| r.0));
    let small_later = mean(small_run[60..].iter().map(|r| r.0));
    assert!(open_later >= 85, "open tank: {open_later}");
    assert!(small_later <= 35, "small tank: {small_later}");
    assert!(small_run[1..].iter().all(|r| r.0 <= 35), "{small_run:?}");
    assert!(open_run[60..].iter().all(|r| r.0 >= 50), "{open_run:?}");
    // A tank with no room to grow the extent has nowhere to roam to, so the
    // fish carries on wandering and does not zip about for ever.
    let roaming = small_run.iter().filter(|r| r.1 == Action::Roam).count();
    assert!(
        roaming * 5 < small_run.len(),
        "{roaming} of {}",
        small_run.len()
    );
}

#[test]
fn fast_back_and_forth_in_a_corner_does_not_fill_the_bar() {
    let (mut world, id) = open_tank("common_goldfish", (640, 360), 4, 40, 150);
    let kind = world.grown_kind(world.creature(id).unwrap()).unwrap();
    let (mut sweeping, sweeper) = open_tank("common_goldfish", (640, 360), 4, 40, 150);
    // Both start spent, and visit a place at every look for two minutes.
    set_extent(&mut world, id, 0, 0);
    set_extent(&mut sweeping, sweeper, 0, 0);
    let mut distance = [0, 0];
    for tick in 0..120 * TPS {
        world.tick += 1;
        sweeping.tick += 1;
        let mut c = world.creature(id).unwrap().clone();
        let before = c.x;
        // Seven cells and back every tick: far more travel than the sweep.
        c.x = centre_of(40 + 7 * i64::from(tick % 2 == 0));
        distance[0] += i64::from((c.x - before).abs() / ONE);
        world.observe_space(&kind, &mut c);
        *world.creature_mut(id).unwrap() = c;
        let mut s = sweeping.creature(sweeper).unwrap().clone();
        let before = s.x;
        s.x = centre_of(40 + i64::try_from(tick).unwrap() / 2);
        distance[1] += i64::from((s.x - before).abs() / ONE);
        sweeping.observe_space(&kind, &mut s);
        *sweeping.creature_mut(sweeper).unwrap() = s;
    }
    assert!(distance[0] > 4 * distance[1], "{distance:?}");
    let (shuttle, sweep) = (space_reading(&world, id), space_reading(&sweeping, sweeper));
    assert!(shuttle <= 10, "shuttling filled it to {shuttle}");
    assert!(sweep >= 85, "sweeping the tank filled it to only {sweep}");
}

#[test]
fn the_extent_draws_in_when_a_fish_stays_put() {
    let (mut world, id) = open_tank("common_goldfish", (640, 360), 5, 320, 150);
    let kind = world.grown_kind(world.creature(id).unwrap()).unwrap();
    let range = wanted(&world, id);
    // A box of the wanted width, kept while the fish stands still: each
    // edge comes in a coarse cell every SPACE_DECAY ticks.
    set_extent(&mut world, id, range, 0);
    assert_eq!(space_reading(&world, id), 100);
    let mut readings = vec![];
    for _ in 0..90 * TPS {
        world.tick += 1;
        let mut c = world.creature(id).unwrap().clone();
        world.observe_space(&kind, &mut c);
        *world.creature_mut(id).unwrap() = c;
        readings.push(space_reading(&world, id));
    }
    assert!(
        readings.is_sorted_by(|a, b| a >= b),
        "never rises: {readings:?}"
    );
    // Two edges draw in a coarse cell (4 cells) each every 8 s: 90 s takes
    // 88 cells off 200.
    let last = *readings.last().unwrap();
    assert!((50..=62).contains(&last), "{last}");
}

#[test]
fn a_fish_short_of_room_roams_to_make_it_and_stops_when_it_has() {
    let (mut world, id) = open_tank("common_goldfish", (640, 360), 6, 320, 150);
    for seed_id in 1..=24 {
        assert_eq!(
            choose(&world, id, (0, FULL), None, seed_id),
            Action::Roam,
            "id {seed_id}"
        );
    }
    // A fish with all it wants doesn't.
    let range = wanted(&world, id);
    for seed_id in 1..=24 {
        assert_ne!(
            choose(&world, id, (range, FULL), None, seed_id),
            Action::Roam
        );
    }
    set_extent(&mut world, id, 0, 0);
    world.creature_mut(id).unwrap().satiety = FULL;
    world.tick();
    assert_eq!(space_reading(&world, id), 0);
    let c = world.creature(id).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    assert_eq!(state(&world, id).action, Action::Roam, "{c:?}");
    // It aims a long way off, past what it has covered, not at a nearby wander.
    let far = i64::from((c.tx - c.x).abs() / ONE);
    assert!(far >= 100, "roams {far} cells off");
    // The trip's patience follows its length at cruise.
    assert!(i64::from(c.retarget) > far * i64::from(ONE) / i64::from(k.cruise));
    let before = state(&world, id).extent();
    let (mut roamed, mut ended) = (0, None);
    for tick in 0..300 * TPS {
        world.creature_mut(id).unwrap().satiety = FULL;
        world.tick();
        roamed += u64::from(state(&world, id).action == Action::Roam);
        if ended.is_none() && space_reading(&world, id) >= 75 {
            ended = Some(tick);
        }
    }
    assert!(state(&world, id).extent() > before);
    let ended = ended.expect("the bar reached comfortable");
    assert!(roamed > 20 * TPS, "{roamed} ticks roaming");
    // Roaming is a bounded trip, not a way of life: once the bar is
    // comfortable the fish is wandering again for most of the time.
    assert!(roamed < 200 * TPS, "{roamed} ticks roaming of 300 s");
    assert!(ended < 200 * TPS, "{ended}");
    assert!(!state(&world, id).gave_up_roam);
}

/// A tank with a goldfish in a pocket between two full-height rock walls
/// `gap` cells apart, in the middle.
fn pocket_tank(seed: u64, gap: usize) -> (World, CreatureId) {
    let (mut world, id) = open_tank("common_goldfish", (400, 160), seed, 200, 80);
    let rock = world.materials().id("rock").unwrap();
    // A rigid body spans the depth bands its thickness covers, and leaves
    // two free unless it is built in a chosen band: built in the front
    // band, walls 32 cells thick hold a fish in every band.
    world.set_build_band(Some(0));
    for x0 in [200 - gap / 2 - 32, 200 + gap / 2] {
        let rect = Rect {
            x0,
            y0: 0,
            x1: x0 + 32,
            y1: 160,
        };
        world.fill_rect(rect, rock, Brush::Replace).unwrap();
        let body = world.body_at(rect.x0, rect.y0).unwrap();
        assert!(world.set_anchored(body, true));
    }
    world.tick();
    assert_eq!(world.rigid_bands(80 * 400 + 160), Some((0, 7)));
    (world, id)
}

#[test]
fn a_roam_that_is_blocked_gives_up_and_tries_again_later() {
    for seed in [1, 2, 3] {
        let (mut world, id) = pocket_tank(seed, 60);
        set_extent(&mut world, id, 0, 0);
        let mut actions = vec![];
        let mut gave_up = vec![];
        for _ in 0..480 * TPS {
            world.creature_mut(id).unwrap().satiety = FULL;
            // Starting spent as it does, and kept so: the fish may go
            // nowhere, however it tries.
            world.tick();
            let c = world.creature(id).unwrap();
            actions.push(c.needs.action);
            gave_up.push(c.needs.gave_up_roam);
            let body = world.creature_body(c);
            assert!(
                (170..=230 - 26).contains(&i64::try_from(body.x0).unwrap()),
                "seed {seed}: escaped"
            );
        }
        let roaming = actions.iter().filter(|&&a| a == Action::Roam).count();
        assert!(roaming > 0, "seed {seed}: never tried");
        // It gave up inside a minute of starting, and tried again after
        // that: not one trip for ever.
        let first = gave_up.iter().position(|&g| g).expect("gave up");
        assert!(
            first < usize::try_from(60 * TPS).unwrap(),
            "seed {seed}: gave up at {first}"
        );
        let tries = actions
            .windows(2)
            .filter(|w| w[0] != Action::Roam && w[1] == Action::Roam)
            .count();
        assert!(tries >= 3, "seed {seed}: {tries} tries in eight minutes");
        // And while it has given up it doesn't roam at all.
        assert!(
            actions
                .iter()
                .zip(&gave_up)
                .all(|(&action, &given)| !(given && action == Action::Roam)),
            "seed {seed}"
        );
        // Most of the time it wanders instead (and the pocket holds it).
        assert!(
            roaming * 5 < actions.len() * 2,
            "seed {seed}: {roaming} of {}",
            actions.len()
        );
    }
}

#[test]
fn a_betta_is_content_in_a_small_tank_where_a_goldfish_is_not() {
    let (mut betta_tank, betta) = open_tank("betta", (120, 64), 8, 60, 16);
    let (mut gold_tank, gold) = open_tank("common_goldfish", (120, 64), 8, 60, 30);
    let (bettas, goldfish) = (
        fed_run(&mut betta_tank, betta, 300),
        fed_run(&mut gold_tank, gold, 300),
    );
    let betta_bar = mean(bettas[60..].iter().map(|r| r.0));
    let gold_bar = mean(goldfish[60..].iter().map(|r| r.0));
    assert!(betta_bar >= 75, "betta {betta_bar}");
    assert!(gold_bar <= 60, "goldfish {gold_bar}");
    assert!(betta_bar > gold_bar + 25, "{betta_bar} against {gold_bar}");
    // The same tank, the same fed fish: what differs is only how much room
    // each wants.
    assert!(wanted(&betta_tank, betta) < wanted(&gold_tank, gold) / 4);
}

/// What a roam is worth to creature id `who` with an extent `wide` by `high`
/// cells, if it is one.
fn roam_score(world: &World, id: CreatureId, (wide, high): (i64, i64), who: u32) -> Option<u64> {
    let mut c = world.creature(id).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    c.id = CreatureId(who);
    c.needs.action = Action::Idle;
    c.needs.space = extent_round(&c, wide, high);
    world.roam_option(&k, &c)
}

#[test]
fn species_cross_over_from_wandering_to_roaming_at_their_own_level_and_individuals_vary() {
    // For each species, the widest extent (as a share of its range) at
    // which anyone still roams.
    let mut crossovers = vec![];
    for name in SPACE_SPECIES {
        let (world, id) = open_tank(name, (640, 360), 9, 320, 120);
        let range = wanted(&world, id);
        let roams = |wide: i64, high: i64| {
            (1..=24)
                .filter(|&who| {
                    choose_boxed(&world, id, (wide, high, FULL), None, who) == Action::Roam
                })
                .count()
        };
        assert_eq!(roams(range, 0), 0, "{name} content with all it wants");
        // Nearly spent, a fish roams: wanting little is not wanting nothing.
        assert_eq!(roams(0, 0), 24, "{name}");
        // Each individual's weight is its own (85-115% of the species'), so
        // what a roam is worth at one extent differs between them...
        let scores: std::collections::BTreeSet<_> = (1..=24)
            .map(|who| roam_score(&world, id, (0, 0), who).unwrap())
            .collect();
        assert!(scores.len() >= 4, "{name}: {scores:?}");
        // ...so where a species can resolve it (its range is more than a few
        // coarse cells), they split between wandering and roaming near
        // their species' tie.
        let counts: Vec<_> = (0..=range)
            .step_by(4)
            .flat_map(|w| (0..=16).step_by(4).map(move |h| (w, h)))
            .map(|(w, h)| ((w * w + h * h).isqrt(), roams(w, h)))
            .collect();
        if range >= 40 {
            assert!(
                counts.iter().any(|&(_, n)| 0 < n && n < 24),
                "{name}: no spread {counts:?}"
            );
        }
        let anyone = counts
            .iter()
            .filter(|&&(_, n)| n > 0)
            .map(|&(e, _)| e)
            .max()
            .unwrap();
        crossovers.push((name, anyone * 100 / range));
    }
    // A shoaler asks more of a roam than a free swimmer (its mates' company
    // is worth something), and the weights differ: the species do not all
    // cross at one level.
    let levels: std::collections::BTreeSet<_> = crossovers.iter().map(|c| c.1).collect();
    assert!(levels.len() >= 3, "{crossovers:?}");
}

#[test]
fn hunger_hiding_and_defence_outweigh_roaming() {
    // A hungry goldfish with food near still eats, however spent its extent.
    let (world, id) = open_tank("common_goldfish", (640, 360), 10, 320, 150);
    for who in 1..=24 {
        assert_eq!(choose(&world, id, (0, 0), Some(8), who), Action::Forage);
        assert_eq!(choose(&world, id, (0, FULL), None, who), Action::Roam);
    }
    // A betta with a rival in its claim still drives it out.
    let (mut world, fish) = open_tank("betta", (220, 96), 7, 80, 18);
    let c = world.creature_mut(fish).unwrap();
    c.home = Some((80, 18));
    c.next_breath = 200;
    world.tick = super::super::super::pursuit::SENSE_EVERY - u64::from(fish.0);
    let rival = world.species().id("common_goldfish").unwrap();
    world.add_creature(rival, 85, 18).unwrap();
    let list = std::mem::take(&mut world.creatures.list);
    world.snapshot_near(&list);
    world.creatures.list = list;
    set_extent(&mut world, fish, 0, 0);
    let mut c = world.creature(fish).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    for who in 1..=24 {
        c.id = CreatureId(who);
        c.needs.interrupt();
        let intruder = world
            .find_intruder(&k, &c)
            .expect("the rival is in the claim");
        let mut rng = chunk_stream(world.seed, world.tick, 99);
        let action = world.choose_need_action(&k, &mut c, None, None, Some(intruder), &mut rng);
        assert_eq!(action, Action::Patrol, "id {who}");
    }
}

#[test]
fn an_exposed_gourami_hides_before_it_roams() {
    let (mut world, gourami) = gourami_tank(true);
    open_spot_near_cover(&mut world, gourami);
    world.release_creature(gourami);
    set_extent(&mut world, gourami, 0, 0);
    let c = world.creature_mut(gourami).unwrap();
    c.satiety = FULL;
    c.needs.exposure = 95;
    c.needs.action = Action::Wander;
    c.next_breath = 400;
    let mut c = world.creature(gourami).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    assert!(!in_cover(&world, gourami));
    for who in 1..=24 {
        c.id = CreatureId(who);
        c.needs.interrupt();
        // Having just been out in the open (an idle fish looks for cover
        // only on its shelter-sample cadence).
        c.needs.action = Action::Wander;
        let mut rng = chunk_stream(world.seed, world.tick, 99);
        let action = world.choose_need_action(&k, &mut c, None, None, None, &mut rng);
        assert_eq!(action, Action::Cover, "id {who}");
    }
}

#[test]
fn a_roam_underway_is_kept_where_a_new_one_would_not_start() {
    let (mut world, id) = open_tank("common_goldfish", (640, 360), 11, 320, 150);
    let range = wanted(&world, id);
    let mut c = world.creature(id).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    // The widest extent a fish is still just worth a new roam at, and one
    // cell-step wider.
    let mut roam_at = |wide: i64| {
        set_extent(&mut world, id, wide, 0);
        c.needs.space = world.creature(id).unwrap().needs.space;
        c.needs.action = Action::Idle;
        world.roam_option(&k, &c)
    };
    let widest = (0..=range)
        .step_by(4)
        .take_while(|&w| roam_at(w).is_some())
        .last()
        .unwrap();
    assert!(roam_at(widest + 4).is_none());
    // The same creature already on its way is still worth going on with.
    c.needs.action = Action::Roam;
    (c.tx, c.ty, c.retarget) = (c.x + 100 * ONE, c.y, 400);
    assert!(world.roam_option(&k, &c).is_some());
    // It stays a choice by more than the jitter the alternatives get.
    let now = world.roam_option(&k, &c).unwrap();
    c.needs.action = Action::Idle;
    let was = world.roam_option(&k, &c).unwrap_or(0);
    assert!(was == 0 && now >= ROAM_STICK, "{was} then {now}");
    // One whose target is reached, or whose patience is spent, is not
    // underway: it has to be worth a new trip again.
    c.needs.action = Action::Roam;
    c.retarget = 0;
    assert_eq!(world.roam_option(&k, &c), None);
    c.retarget = 400;
    (c.tx, c.ty) = (c.x, c.y);
    assert_eq!(world.roam_option(&k, &c), None);
}

#[test]
fn space_species_start_comfortable_and_show_the_bar_last() {
    for name in SPACE_SPECIES {
        for age in [None, Some(0)] {
            let mut world = World::new(
                WorldConfig {
                    width: 640,
                    height: 360,
                    seed: 12,
                    water_level: 0.95,
                },
                MaterialTable::builtin().unwrap(),
            )
            .unwrap();
            let species = world.species().id(name).unwrap();
            let id = match age {
                None => world.add_creature(species, 200, 120).unwrap(),
                Some(age) => world.add_creature_aged(species, 200, 120, age).unwrap(),
            };
            let who = format!("{name} {age:?}");
            // Space is listed before Breeding, which all but the flowerhorn
            // (which doesn't breed in a tank) have.
            let labels = labels(&world, id);
            let space = labels.iter().position(|&l| l == "Space").unwrap();
            let after: &[&str] = if name == "flowerhorn" {
                &[]
            } else {
                &["Breeding"]
            };
            assert_eq!(labels[space + 1..], *after, "{who}");
            // Before it has looked, and after it has, the bar is full.
            assert_eq!(space_reading(&world, id), 100, "{who}");
            for _ in 0..2 * TPS {
                world.creature_mut(id).unwrap().satiety = FULL;
                world.tick();
                assert!(space_reading(&world, id) >= 75, "{who}");
            }
            let reading = world
                .creature_needs(world.creature(id).unwrap())
                .into_iter()
                .find(|r| r.need == Need::Space)
                .unwrap();
            assert_eq!(reading.level(), Comfortable, "{who}");
        }
    }
    // Species that don't want room have no bar.
    let (world, crab) = open_tank("home_owning_crab", (200, 96), 1, 100, 80);
    assert!(!labels(&world, crab).contains(&"Space"));
    let (world, loach) = open_tank("corydoras", (200, 96), 1, 100, 90);
    assert!(!labels(&world, loach).contains(&"Space"));
}

#[test]
fn a_young_fish_wants_the_range_its_body_does() {
    let (mut world, adult) = open_tank("common_goldfish", (640, 360), 13, 200, 120);
    let species = world.creature(adult).unwrap().species;
    let young = world.add_creature_aged(species, 300, 120, 0).unwrap();
    let (grown, small) = (wanted(&world, adult), wanted(&world, young));
    assert!(small < grown / 2 && small > grown / 5, "{small} of {grown}");
}

/// A planted tank with three gouramis, five tetras and two bettas, with the
/// species' Space weights or without them.
fn mixed_tank(space: bool) -> (World, Vec<CreatureId>) {
    let (mut world, gourami) = gourami_tank(true);
    let mut ids = vec![gourami];
    for (name, x, y) in [
        ("honey_gourami", 45, 24),
        ("honey_gourami", 80, 22),
        ("neon_tetra", 20, 20),
        ("neon_tetra", 24, 22),
        ("neon_tetra", 28, 20),
        ("neon_tetra", 22, 26),
        ("neon_tetra", 26, 24),
        ("betta", 90, 8),
        ("betta", 60, 10),
    ] {
        let species = world.species().id(name).unwrap();
        ids.push(world.add_creature(species, x, y).unwrap());
    }
    if !space {
        for kind in world.creatures.kinds.iter_mut().flatten() {
            if let Some(w) = kind.needs.as_mut() {
                w.space = 0;
            }
        }
    }
    (world, ids)
}

#[derive(Debug, Default)]
struct Mix {
    school: u64,
    tetra_ticks: u64,
    together: u64,
    cover: u64,
    gourami_ticks: u64,
    patrol: u64,
    betta_ticks: u64,
}

fn run_mix(space: bool, seconds: u64) -> Mix {
    let (mut world, ids) = mixed_tank(space);
    let mut mix = Mix::default();
    for tick in 0..seconds * TPS {
        for &id in &ids {
            world.creature_mut(id).unwrap().satiety = FULL;
        }
        world.tick();
        if tick < 60 * TPS {
            continue;
        }
        for &id in &ids {
            let c = world.creature(id).unwrap();
            match world.species().get(c.species()).unwrap().name.as_str() {
                "honey_gourami" => {
                    mix.gourami_ticks += 1;
                    mix.cover += u64::from(world.creature_in_cover(c));
                }
                "neon_tetra" => {
                    mix.tetra_ticks += 1;
                    mix.school += u64::from(c.needs.action == Action::School);
                    mix.together += u64::from(c.needs.social >= 50);
                }
                _ => {
                    mix.betta_ticks += 1;
                    mix.patrol += u64::from(c.needs.action == Action::Patrol);
                }
            }
        }
    }
    mix
}

#[test]
fn schooling_sheltering_and_defending_are_still_recognisable_with_space() {
    let (with, without) = (run_mix(true, 420), run_mix(false, 420));
    // Tetras stay with their school about as much as they did.
    let (a, b) = (
        with.together * 100 / with.tetra_ticks,
        without.together * 100 / without.tetra_ticks,
    );
    assert!(
        a + 10 >= b && a >= 60,
        "tetras in company {a}% against {b}%"
    );
    let (a, b) = (
        with.school * 100 / with.tetra_ticks,
        without.school * 100 / without.tetra_ticks,
    );
    assert!(a * 5 >= b * 4, "tetras schooling {a}% against {b}%");
    // The gourami still spends time in the plants.
    let (a, b) = (
        with.cover * 100 / with.gourami_ticks,
        without.cover * 100 / without.gourami_ticks,
    );
    assert!(
        a * 3 >= b * 2 && a >= 10,
        "gourami in cover {a}% against {b}%"
    );
    // And the bettas still drive each other off.
    let (a, b) = (
        with.patrol * 1000 / with.betta_ticks,
        without.patrol * 1000 / without.betta_ticks,
    );
    assert!(
        a * 3 >= b * 2 && a >= 5,
        "bettas patrolling {a}‰ against {b}‰"
    );
}

#[test]
fn the_extent_and_a_roam_survive_a_save_and_replay_the_same() {
    let build = || {
        let (mut world, ids) = mixed_tank(true);
        let species = world.species().id("common_goldfish").unwrap();
        let goldfish = world.add_creature(species, 40, 30).unwrap();
        (world, goldfish, ids)
    };
    let (mut world, goldfish, ids) = build();
    // The goldfish is short of room in a tank this small: it roams.
    let mut roaming = false;
    for tick in 0..600 * TPS {
        world.tick();
        if tick > 20 * TPS && state(&world, goldfish).action == Action::Roam {
            roaming = true;
            break;
        }
    }
    assert!(roaming, "a goldfish roams in a small tank");
    let snapshot = world.to_v24();
    let at = |id: CreatureId| world.creatures().iter().position(|c| c.id() == id).unwrap();
    // A roam is saved as a wander with a bit set in the Space byte, and the
    // extent in the four bounds.
    let saved = &snapshot.needs[at(goldfish)];
    assert_eq!(saved.action & 7, Action::Wander as u8);
    assert_eq!(saved.observations[6] & ROAMING_BIT, ROAMING_BIT);
    assert!(saved.space_bounds.iter().all(|&b| b > 0));
    assert!(
        ids.iter()
            .all(|&id| snapshot.needs[at(id)].space_bounds[1] > 0)
    );
    let bytes = save::encode(&world);
    let mut loaded = save::decode(&bytes, world.materials().clone()).unwrap();
    assert_eq!(loaded.state_hash(), world.state_hash());
    assert_eq!(save::encode(&loaded), bytes);
    assert_eq!(state(&loaded, goldfish), state(&world, goldfish));
    assert_eq!(
        space_reading(&loaded, goldfish),
        space_reading(&world, goldfish)
    );
    let tick = world.tick;
    for step in 0..1200 {
        world.tick();
        loaded.tick();
        assert_eq!(loaded.state_hash(), world.state_hash(), "loaded, {step}");
    }
    // The same seed from the start does the same.
    let (mut replay, _, _) = build();
    while replay.tick < tick + 1200 {
        replay.tick();
    }
    assert_eq!(replay.state_hash(), world.state_hash());
}

#[test]
fn only_a_species_with_space_can_save_a_roaming_extent_and_it_must_be_in_order() {
    let (mut world, goldfish) = open_tank("common_goldfish", (400, 160), 14, 100, 80);
    let crab_species = world.species().id("home_owning_crab").unwrap();
    let crab = world.add_creature(crab_species, 40, 150).unwrap();
    world.tick();
    set_extent(&mut world, goldfish, 40, 12);
    let materials = world.materials().clone();
    let snapshot = world.to_v24();
    let at = |id: CreatureId| world.creatures().iter().position(|c| c.id() == id).unwrap();
    let load = |change: &dyn Fn(&mut NeedState), id: CreatureId| {
        let mut bad = snapshot.clone();
        change(&mut bad.needs[at(id)]);
        World::from_v24(bad, materials.clone())
    };
    assert!(load(&|_| {}, goldfish).is_ok());
    // An extent in order, inside the tank.
    let bounds = |b: [u16; 4]| move |s: &mut NeedState| s.space_bounds = b;
    assert!(load(&bounds([3, 9, 5, 8]), goldfish).is_ok());
    assert!(load(&bounds([0; 4]), goldfish).is_ok());
    assert!(
        load(&bounds([9, 3, 5, 8]), goldfish).is_err(),
        "min over max"
    );
    assert!(
        load(&bounds([3, 9, 8, 5]), goldfish).is_err(),
        "min over max"
    );
    assert!(
        load(&bounds([0, 9, 5, 8]), goldfish).is_err(),
        "cells count from 1"
    );
    assert!(
        load(&bounds([3, 200, 5, 8]), goldfish).is_err(),
        "past the tank's side"
    );
    assert!(
        load(&bounds([3, 9, 5, 200]), goldfish).is_err(),
        "past the tank's bottom"
    );
    // The Space byte holds two flags.
    let flags = |value: u8| move |s: &mut NeedState| s.observations[6] = value;
    assert!(load(&flags(GAVE_UP_ROAM_BIT), goldfish).is_ok());
    assert!(load(&flags(4), goldfish).is_err());
    assert!(load(&flags(100), goldfish).is_err());
    // A roam is a wander with its bit, and only that: the bit alone, with
    // some other action, is refused, as is a roam that is also given up.
    let roaming = |s: &mut NeedState| {
        (s.action, s.remaining) = (Action::Wander as u8, 5);
        s.observations[6] = ROAMING_BIT;
    };
    assert!(load(&roaming, goldfish).is_ok());
    assert!(
        load(
            &|s| {
                roaming(s);
                s.observations[6] |= GAVE_UP_ROAM_BIT;
            },
            goldfish
        )
        .is_err()
    );
    assert!(
        load(
            &|s| {
                (s.action, s.remaining) = (Action::Forage as u8, 5);
                s.observations[6] = ROAMING_BIT;
            },
            goldfish
        )
        .is_err()
    );
    // A species without the need has none of it saved.
    assert!(load(&bounds([3, 9, 5, 8]), crab).is_err());
    assert!(load(&flags(GAVE_UP_ROAM_BIT), crab).is_err());
    assert!(load(&roaming, crab).is_err());
    // Observation 4 is the urge to breed, which only a species with the
    // Breeding need may hold, and which can't pass 100; a court is saved as
    // a wander with its own bit, and not in the same state as a roam.
    assert!(load(&|s| s.observations[4] = 101, goldfish).is_err());
    assert!(
        load(
            &|s| {
                (s.action, s.remaining) = (Action::Wander as u8, 5);
                s.observations[6] = COURTING_BIT;
            },
            crab
        )
        .is_err()
    );
}

#[test]
fn a_space_weight_needs_a_range_and_a_range_a_weight() {
    let materials = MaterialTable::builtin().unwrap();
    let load = |source: &str| crate::SpeciesTable::from_toml_sources(&[source], &materials);
    let goldfish = include_str!("../../../../../../../assets/species/common_goldfish.toml");
    let (range, weight) = (
        goldfish
            .lines()
            .find(|l| l.starts_with("space_cm"))
            .unwrap()
            .trim_end(),
        goldfish
            .lines()
            .find(|l| l.starts_with("space ="))
            .unwrap()
            .trim_end(),
    );
    assert!(load(goldfish).is_ok());
    // Space may be left out, and then the goldfish only wanders and feeds.
    assert!(load(&goldfish.replace(range, "").replace(weight, "")).is_ok());
    assert!(load(&goldfish.replace(weight, "space = 0").replace(range, "")).is_ok());
    // A weight with no range to want, or a range nothing weighs, isn't.
    assert!(load(&goldfish.replace(range, "")).is_err());
    assert!(load(&goldfish.replace(weight, "")).is_err());
    assert!(load(&goldfish.replace(weight, "space = 0")).is_err());
    // The range is a few cm to a few metres.
    for bad in [
        "space_cm = 0",
        "space_cm = 3",
        "space_cm = 401",
        "space_cm = -5",
    ] {
        assert!(load(&goldfish.replace(range, bad)).is_err(), "{bad}");
    }
    assert!(load(&goldfish.replace(range, "space_cm = 400")).is_ok());
}

/// How a fed `name` alone in a tank spends `seconds`: the share of them
/// roaming, in per cent, and its mean Space reading.
fn roaming_and_bar(name: &str, tank: (usize, usize), seed: u64, seconds: u64) -> (usize, u64) {
    let (mut world, id) = open_tank(name, tank, seed, 40, 40);
    let run = fed_run(&mut world, id, seconds);
    let roaming = run.iter().filter(|r| r.1 == Action::Roam).count();
    (roaming * 100 / run.len(), mean(run.iter().map(|r| r.0)))
}

#[test]
fn a_fish_that_cannot_keep_up_its_range_roams_only_now_and_then() {
    // A goldfish wants 70 or 100 cm of range, and a 640 x 360 window gives
    // it a tank of 160 x 90 cells (80 x 45 cm). The fancy one swims too
    // slowly to hold what it wants even in 240 x 120, and the common one has
    // not the room for it in 160 x 90. Neither can fill its bar, and neither
    // is on the move for ever for trying: it settles for less.
    for name in ["fancy_goldfish", "common_goldfish"] {
        for tank in [(160, 90), (240, 120)] {
            for seed in 1..=4 {
                let (roaming, bar) = roaming_and_bar(name, tank, seed, 900);
                assert!(
                    roaming <= 30,
                    "{name} in {tank:?}, seed {seed}: roaming {roaming}%"
                );
                // Still honest: the tank is too small for it.
                if tank == (160, 90) {
                    assert!(bar <= 65, "{name}, seed {seed}: bar {bar}");
                }
            }
        }
    }
    // A free swimmer in a roomy tank barely roams at all.
    for name in ["fancy_goldfish", "common_goldfish"] {
        for seed in 1..=3 {
            let (roaming, bar) = roaming_and_bar(name, (640, 360), seed, 900);
            assert!(roaming <= 10, "{name}, seed {seed}: roaming {roaming}%");
            assert!(bar >= 80, "{name}, seed {seed}: bar {bar}");
        }
    }
}

#[test]
fn a_slow_swimmer_keeps_its_extent_longer_than_a_quick_one() {
    // The extent draws in a coarse cell for every 40 cells a fish swims at
    // cruise (5 cells/s: 8 s) and no faster than that.
    let step = |speed: f32| space_decay(super::super::super::speed_per_tick(speed));
    assert_eq!(step(5.0), 8 * TPS);
    assert_eq!(step(9.0), 8 * TPS);
    assert_eq!(step(4.0), 10 * TPS);
    // A whole number of looks, so that a step falls on one.
    assert_eq!(step(2.8) % SPACE_SAMPLE, 0);
    assert!(
        step(2.8) > 14 * TPS && step(2.8) < 16 * TPS,
        "{}",
        step(2.8)
    );
}

#[test]
fn being_carried_does_not_fill_the_bar() {
    let (mut world, id) = open_tank("common_goldfish", (640, 360), 7, 60, 150);
    set_extent(&mut world, id, 40, 0);
    let before = space_reading(&world, id);
    assert!((15..=25).contains(&before), "{before}");
    // Netted, carried 200 cells and set down.
    assert!(world.move_creature(id, 260, 150));
    for tick in 0..20 {
        world.creature_mut(id).unwrap().satiety = FULL;
        world.hold_creature(id);
        world.tick();
        assert!(space_reading(&world, id) <= before, "held, tick {tick}");
    }
    world.release_creature(id);
    for _ in 0..2 * TPS {
        world.creature_mut(id).unwrap().satiety = FULL;
        world.tick();
    }
    let after = space_reading(&world, id);
    assert!(after < 50, "{after} after being carried from {before}");
    // The box went with it: it holds the fish still.
    let c = world.creature(id).unwrap();
    let [x0, x1, ..] = c.needs.space;
    assert!(x0 <= coarse(c.x) && coarse(c.x) <= x1, "{x0}..{x1}");
}

#[test]
fn an_angelfish_wants_clearly_more_room_than_a_betta() {
    let (mut betta_tank, betta) = open_tank("betta", (120, 64), 8, 60, 16);
    let (mut angel_tank, angel) = open_tank("angelfish", (120, 64), 8, 60, 30);
    // Large cichlids want a lot of room, bettas little: the range an
    // angelfish wants (and the claim it patrols) is a good deal more.
    let (wanted_betta, wanted_angel) = (wanted(&betta_tank, betta), wanted(&angel_tank, angel));
    assert!(
        wanted_angel >= wanted_betta * 5 / 2,
        "angelfish {wanted_angel} against betta {wanted_betta}"
    );
    let claim = |world: &World, id| {
        let c = world.creature(id).unwrap();
        i64::from(world.grown_kind(c).unwrap().territory)
    };
    assert!(claim(&angel_tank, angel) >= claim(&betta_tank, betta) * 2);
    // The same tank, the same fed fish: the angelfish reads less content.
    let (bettas, angels) = (
        fed_run(&mut betta_tank, betta, 300),
        fed_run(&mut angel_tank, angel, 300),
    );
    let (betta_bar, angel_bar) = (
        mean(bettas[60..].iter().map(|r| r.0)),
        mean(angels[60..].iter().map(|r| r.0)),
    );
    assert!(betta_bar >= 75, "betta {betta_bar}");
    assert!(angel_bar < betta_bar, "{angel_bar} against {betta_bar}");
}

#[test]
fn a_fish_with_room_only_up_or_down_roams_there() {
    // Ten cells of room along the tank and sixteen up it: the sixteen
    // count as eight against the ten, but are the only side that is enough.
    let (world, id) = open_tank("common_goldfish", (160, 96), 12, 80, 40);
    let c = world.creature(id).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    let (columns, rows) = world.coarse_limits();
    // An extent that fills the tank but for a gap to the left (short of
    // enough) and a longer one above it (enough, but only half as much by
    // the weighting).
    let mut found = None;
    for x0 in 1..=columns {
        for y0 in 1..=rows {
            let mut probe = c.clone();
            probe.needs.space = [x0, columns, y0, rows];
            let [left, right, up, down] = world.roam_room(&k, &probe);
            if (7..ROAM_MIN_ROOM).contains(&left)
                && right < ROAM_MIN_ROOM
                && down < ROAM_MIN_ROOM
                && up >= ROAM_MIN_ROOM
                && up / 2 < left
            {
                found = Some(([x0, columns, y0, rows], left, up));
            }
        }
    }
    let (extent, left, up) = found.expect("an extent with room only on two sides");
    let mut c = c;
    c.needs.space = extent;
    assert_eq!(world.roam_room(&k, &c)[0], left);
    assert!(world.has_roam_room(&k, &c), "{left} left, {up} up");
    for tick in 0..24 {
        let mut c = c.clone();
        let mut rng = chunk_stream(world.seed, tick, 99);
        assert!(world.commit_roam(&k, &mut c, &mut rng), "try {tick}");
        // The target is above the extent, where there is room, not along it.
        let top = (i64::from(extent[2]) - 1) * SPACE_CELL;
        assert!(
            i64::from(c.ty >> 8) < top,
            "try {tick}: {} vs {top}",
            c.ty >> 8
        );
    }
}

/// A territorial fish in a tank wider than its claim, claiming a patch round
/// column 80 with its extent spent, so it wants to roam.
fn claim_tank(name: &str) -> (World, CreatureId, (i32, i32), i64) {
    let row = if name == "betta" { 18 } else { 42 };
    let (mut world, id) = open_tank(name, (220, 96), 7, 80, row);
    let c = world.creature_mut(id).unwrap();
    c.home = Some((80, u32::try_from(row).unwrap()));
    c.satiety = FULL;
    set_extent(&mut world, id, 0, 0);
    let c = world.creature(id).unwrap();
    let k = world.grown_kind(c).unwrap();
    let (hx, hy) = c.home.unwrap();
    let home = (centre_of(i64::from(hx)), centre_of(i64::from(hy)));
    (world, id, home, i64::from(k.territory * ONE))
}

#[test]
fn a_roam_target_stays_inside_a_circular_claim() {
    // The claim is a circle but the wander bounds are its rectangle, which
    // in a wide tank has corners far outside it.
    for name in ["angelfish", "flowerhorn"] {
        let (world, id, home, radius) = claim_tank(name);
        let c = world.creature(id).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        let ((x0, x1), _) = world.wander_bounds(&k, &c);
        assert!(
            x1 - x0 > 2 * radius / i64::from(ONE),
            "{name}: the tank is wider than the claim"
        );
        let mut farthest = 0;
        for tick in 0..120 {
            let mut c = c.clone();
            let mut rng = chunk_stream(world.seed, tick, 99);
            assert!(world.commit_roam(&k, &mut c, &mut rng), "{name} try {tick}");
            let away = dist(c.tx - home.0, c.ty - home.1);
            farthest = farthest.max(away);
            assert!(away <= radius, "{name} try {tick}: {away} of {radius}");
            // The patience is for the trip it takes, not the one it set out on.
            assert!(c.retarget > ROAM_SLACK, "{name}");
        }
        // Many of the draws are on the far side of the claim's edge.
        assert!(farthest > radius / 2, "{name}: {farthest} of {radius}");
    }
}

#[test]
fn a_curious_claim_holder_on_a_roam_keeps_the_cursor_inside_its_claim() {
    for name in ["betta", "pea_puffer"] {
        let (mut world, fish, home, radius) = claim_tank(name);
        let k = world.grown_kind(world.creature(fish).unwrap()).unwrap();
        // Out past the edge of its claim, with the cursor a cell from it.
        let outside = radius / i64::from(ONE) + 40;
        let c = world.creature_mut(fish).unwrap();
        c.x = home.0 + i32::try_from(outside * i64::from(ONE)).unwrap();
        c.y = home.1;
        set_extent(&mut world, fish, 0, 0);
        let (fx, fy) = {
            let c = world.creature(fish).unwrap();
            (i64::from(c.x / ONE), i64::from(c.y / ONE))
        };
        world.set_creature_cursor(Some((fx + 1, fy)));
        let tick = (0..2000)
            .find(|&t| super::super::super::steering::interested(world.seed, fish, t))
            .unwrap();
        world.tick = tick - tick % 8 + 8 - u64::from(fish.0);
        let list = std::mem::take(&mut world.creatures.list);
        world.snapshot_near(&list);
        world.creatures.list = list;
        // Part-way through a roam, with its patience left.
        let mut c = world.creature(fish).unwrap().clone();
        c.needs.action = Action::Roam;
        c.needs.remaining = 9;
        (c.tx, c.ty, c.retarget) = (c.x + 20 * ONE, c.y, 400);
        let mut rng = chunk_stream(world.seed, world.tick, 99);
        let (x, y, speed) = world
            .steering_target(&k, &mut c, &mut None, &mut rng)
            .motion;
        assert_eq!(c.needs.action, Action::Roam, "{name}");
        assert!(dist(c.x - home.0, c.y - home.1) > radius, "{name}");
        assert!(
            dist(x - home.0, y - home.1) <= radius,
            "{name} aims outside"
        );
        assert_eq!(speed, k.cruise, "{name}");
    }
}

#[test]
fn a_far_follower_rejoins_its_school_rather_than_roaming() {
    let (mut world, first) = open_tank("neon_tetra", (640, 120), 13, 20, 40);
    let species = world.species().id("neon_tetra").unwrap();
    let second = world.add_creature(species, 600, 40).unwrap();
    // One tick gathers the school.
    world.tick();
    let (lead, follower) = if world.leads_school(world.creature(first).unwrap()) {
        (first, second)
    } else {
        (second, first)
    };
    assert!(!world.leads_school(world.creature(follower).unwrap()));
    for (who, wants) in [(lead, true), (follower, false)] {
        let mut c = world.creature(who).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        c.satiety = FULL;
        c.needs.space = extent_round(&c, 0, 0);
        c.needs.action = Action::Idle;
        // Fed, with nothing in the way and no room in its Space: it roams
        // if it may, and 290 cells from its only mate that is the lead's
        // own business.
        assert!(world.roam_option(&k, &c).is_some(), "{who:?} could roam");
        let mut rng = chunk_stream(world.seed, world.tick, 99);
        let action = world.choose_need_action(&k, &mut c, None, None, None, &mut rng);
        assert_eq!(action == Action::Roam, wants, "{who:?}: {action:?}");
        if !wants {
            assert_eq!(action, Action::School);
        }
    }
}

#[test]
fn a_gourami_that_goes_from_cover_to_roam_keeps_its_patience() {
    let (mut world, gourami) = gourami_tank(true);
    open_spot_near_cover(&mut world, gourami);
    world.release_creature(gourami);
    set_extent(&mut world, gourami, 0, 0);
    let c = world.creature_mut(gourami).unwrap();
    c.satiety = FULL;
    c.next_breath = 400;
    let mut c = world.creature(gourami).unwrap().clone();
    let k = world.grown_kind(&c).unwrap();
    let mut roamed = 0;
    for who in 1..=24 {
        c.id = CreatureId(who);
        c.needs.interrupt();
        c.needs.exposure = 0;
        // Out of the cover it was holding, with the countdown of that hold
        // still running.
        c.needs.action = Action::Cover;
        c.needs.remaining = 1;
        c.retarget = 7;
        let mut rng = chunk_stream(world.seed, world.tick, 99);
        let action = world.choose_need_action(&k, &mut c, None, None, None, &mut rng);
        if action == Action::Roam {
            roamed += 1;
            assert!(c.retarget > ROAM_SLACK, "id {who}: patience {}", c.retarget);
            assert!(roam_underway_after(&c), "id {who}");
        }
    }
    assert!(roamed >= 12, "{roamed} of 24 left cover for a roam");
}

/// Whether `c` has the roam it was just given still to make, as the next
/// tick's decision sees it (its action is committed to the state by then).
fn roam_underway_after(c: &Creature) -> bool {
    let mut c = c.clone();
    c.needs.action = Action::Roam;
    roam_underway(&c)
}

#[test]
fn a_blinker_roams_for_room_like_a_goldfish_but_a_meal_comes_first() {
    // The cheat-only blinker has Hunger and Space, and nothing else: it is a
    // lone mutant, so no Social, Shelter or Breeding.
    let (world, id) = open_tank("blinker", (640, 360), 9, 320, 150);
    assert_eq!(labels(&world, id), ["Hunger", "Space"]);
    // A 15 cm mutant wants more room than a 13 cm goldfish.
    let (gold, goldfish) = open_tank("common_goldfish", (640, 360), 9, 320, 150);
    assert!(wanted(&world, id) > wanted(&gold, goldfish));
    // Short of room it roams; with all it wants it does not.
    let range = wanted(&world, id);
    for who in 1..=24 {
        assert_eq!(choose(&world, id, (0, FULL), None, who), Action::Roam);
        assert_ne!(choose(&world, id, (range, FULL), None, who), Action::Roam);
        // Hungry with a meal near, it eats, however spent its extent.
        assert_eq!(choose(&world, id, (0, 0), Some(8), who), Action::Forage);
    }
    // Individuals differ in what a roam is worth.
    let scores: std::collections::BTreeSet<_> = (1..=24)
        .map(|who| roam_score(&world, id, (0, 0), who).unwrap())
        .collect();
    assert!(scores.len() >= 4, "{scores:?}");
    // Its night glow is the species' own and untouched by its needs.
    let species = world.species().id("blinker").unwrap();
    let blinker = world.species().get(species).unwrap();
    assert!(blinker.glow.is_some() && blinker.cheat_only);
}
