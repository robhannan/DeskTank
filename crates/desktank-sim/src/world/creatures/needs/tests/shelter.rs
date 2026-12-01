use super::*;

const BED: usize = 72;
const STEM: usize = 100;
const FED_AND_SHY: &[&str] = &[
    "cherry_shrimp",
    "amano_shrimp",
    "bristlenose_pleco",
    "thai_micro_crab",
    "axolotl",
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
    let mut w = World::new(
        WorldConfig {
            width: 192,
            height: 80,
            seed: 3,
            water_level: 0.95,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap();
    w.set_easy_mode(true);
    let species = w.species().id(name).unwrap();
    let id = w.add_creature(species, to_i64(column), 39).unwrap();
    let mut c = w.creature(id).unwrap().clone();
    let k = w.grown_kind(&c).unwrap();
    w.set_build_band(Some(c.band()));
    fill(&mut w, "rock", 0..192, BED..80);
    w.set_build_band(None);
    if matches!(k.zone, Zone::Bottom | Zone::Surfaces) {
        let (x, y) = stand_on_bed(&w, &k, &c, column);
        (c.x, c.y) = (x, y);
    }
    *w.creature_mut(id).unwrap() = c;
    (w, id)
}

fn fill(w: &mut World, material: &str, x: std::ops::Range<usize>, y: std::ops::Range<usize>) {
    let material = w.materials().id(material).unwrap();
    w.fill_rect(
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

fn stand_on_bed(w: &World, k: &Kind, c: &Creature, column: usize) -> (i32, i32) {
    use super::super::super::centre_of;

    let x = centre_of(to_i64(column));
    let y = (BED - 25..BED)
        .rev()
        .map(|row| centre_of(to_i64(row)))
        .find(|&y| w.fits(k, c.turn, x, y, c.band()))
        .expect("body fits above the rock bed");
    (x, y)
}

fn choose(w: &World, c: &Creature, food: Option<(i32, i32, i32)>, seed: u64) -> Action {
    let k = w.grown_kind(c).unwrap();
    let mut c = c.clone();
    let mut rng = crate::rng::chunk_stream(seed, w.tick, 99);
    w.choose_need_action(&k, &mut c, food, None, &mut rng)
}

fn labels(w: &World, id: CreatureId) -> Vec<&'static str> {
    w.creature_card(id)
        .unwrap()
        .needs
        .iter()
        .map(|r| r.need.label())
        .collect()
}

fn shelter_by_the_bed(w: &mut World, id: CreatureId) {
    let band = w.creature(id).unwrap().band();
    w.set_build_band(Some(band.checked_sub(2).unwrap_or(band + 2)));
    fill(w, "stem", STEM..STEM + 1, 24..BED);
    w.set_build_band(None);
}

#[test]
fn all_new_hunger_species_find_food_and_their_readings_rise_when_they_feed() {
    for &name in GRAZERS
        .iter()
        .chain(&["thai_micro_crab", "axolotl", "fancy_goldfish"])
    {
        let (mut w, id) = tank(name, 48);
        let c = w.creature_mut(id).unwrap();
        c.satiety = 0;
        let c = c.clone();
        let k = w.grown_kind(&c).unwrap();
        assert_eq!(choose(&w, &c, None, 1), Action::Idle, "{name}");
        let expected = if FED_AND_SHY.contains(&name) {
            &["Hunger", "Shelter"][..]
        } else {
            &["Hunger"][..]
        };
        assert_eq!(labels(&w, id), expected, "{name}");
        assert_eq!(readings(&w, id)[0], 0, "{name}");
        let body = w.creature_body(&c);
        let x = body.x1 + k.reach + 3;
        let y = if k.zone == Zone::Mid {
            body.y0
        } else {
            BED - 1
        };
        let grazer = GRAZERS.contains(&name);
        if grazer {
            let algae = w.algae_variety("diatoms").unwrap();
            assert!(w.set_algae_variety(x, BED, algae, 12), "{name}");
        } else {
            let material = match name {
                "thai_micro_crab" => "detritus",
                "axolotl" => "sinking_pellet",
                _ => "flake_food",
            };
            let food = w.materials().id(material).unwrap();
            w.set_cell(x, y, food).unwrap();
            // Moving food enters the index on the next tick.
            w.creature_mut(id).unwrap().held_until = w.tick + 1;
            w.tick();
        }
        let food = w
            .nearest_food(&k, &c)
            .unwrap_or_else(|| panic!("{name}: real food is within sensing range"));
        let food = w.food_steering_target(&k, &c, food);
        assert_eq!(choose(&w, &c, Some(food), 1), Action::Forage, "{name}");

        let mut chose_food = false;
        let ate = (0..300).any(|_| {
            w.tick();
            let c = w.creature(id).unwrap();
            chose_food |= c.needs.action == Action::Forage;
            c.eaten() > 0
        });
        assert!(chose_food && ate, "{name} goes after the meal and eats it");
        assert!(readings(&w, id)[0] > 0, "{name}");
    }
}

#[test]
fn shelter_species_reach_cover_and_settle_when_cover_is_available() {
    for &name in FED_AND_SHY.iter().chain(LIVE) {
        let (mut w, id) = cover_tank(name);
        let c = w.creature_mut(id).unwrap();
        c.satiety = FULL;
        c.needs.exposure = 95;
        c.needs.action = Action::Wander;
        let c = c.clone();
        assert_eq!(choose(&w, &c, None, 1), Action::Idle, "{name}");
        assert_eq!(
            labels(&w, id),
            if LIVE.contains(&name) {
                &["Shelter"][..]
            } else {
                &["Hunger", "Shelter"][..]
            },
            "{name}"
        );
        shelter_by_the_bed(&mut w, id);
        let c = w.creature(id).unwrap();
        assert!(!in_cover(&w, id), "{name} starts exposed");
        assert_eq!(choose(&w, c, None, 1), Action::Cover, "{name}");
        let k = w.grown_kind(c).unwrap();
        let band = c.band();
        let before = *readings(&w, id).last().unwrap();
        let settled = (0..480).any(|_| {
            w.tick();
            let c = w.creature(id).unwrap();
            if k.zone == Zone::Surfaces {
                assert!(w.in_zone(c), "{name} stays on a surface");
                assert_eq!(c.band(), band, "{name} stays in its band");
            }
            if k.zone == Zone::Bottom {
                assert!(w.in_zone(c), "{name} stays in its bottom zone");
            }
            in_cover(&w, id) && *readings(&w, id).last().unwrap() >= before + 10
        });
        assert!(settled, "{name} reaches cover and restores Shelter");
    }
}

#[test]
fn surface_cover_across_open_water_or_behind_a_wall_is_not_an_option() {
    for name in ["bristlenose_pleco", "thai_micro_crab"] {
        let (mut w, id) = tank(name, STEM - 30);
        shelter_by_the_bed(&mut w, id);
        let c = w.creature_mut(id).unwrap();
        c.needs.exposure = 95;
        c.needs.action = Action::Wander;
        let c = c.clone();
        assert_eq!(choose(&w, &c, None, 1), Action::Cover, "{name}");

        let mut away_from_support = c.clone();
        away_from_support.y -= 20 * ONE;
        assert!(!w.in_zone(&away_from_support));
        assert_eq!(
            choose(&w, &away_from_support, None, 1),
            Action::Idle,
            "{name}"
        );

        w.set_build_band(Some(c.band()));
        fill(&mut w, "rock", STEM - 9..STEM - 8, 5..BED);
        assert_eq!(choose(&w, &c, None, 1), Action::Idle, "{name}");
    }
}

#[test]
fn same_near_tie_can_produce_different_choices() {
    for &name in FED_AND_SHY.iter().chain(LIVE) {
        let (mut w, id) = cover_tank(name);
        shelter_by_the_bed(&mut w, id);
        let mut c = w.creature(id).unwrap().clone();
        c.needs.action = Action::Wander;
        c.satiety = 3 * BITE;
        let k = w.grown_kind(&c).unwrap();
        let food = (!k.live).then_some((c.x - 8 * ONE, c.y, k.top));
        let other = if k.live {
            Action::Wander
        } else {
            Action::Forage
        };
        assert!(
            (1..95).any(|exposure| {
                c.needs.exposure = exposure;
                let outcomes = std::array::from_fn::<_, 16, _>(|i| {
                    choose(&w, &c, food, u64::try_from(i).unwrap() + 1)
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
        let (w, id) = tank(name, 24);
        let mut c = w.creature(id).unwrap().clone();
        c.satiety = 3 * BITE;
        let k = w.grown_kind(&c).unwrap();
        assert!(
            (36..=150).any(|distance| {
                let food = Some((c.x + distance * ONE, c.y, k.top));
                let outcomes = std::array::from_fn::<_, 16, _>(|i| {
                    choose(&w, &c, food, u64::try_from(i).unwrap() + 1)
                });
                outcomes.contains(&Action::Forage) && outcomes.contains(&Action::Wander)
            }),
            "{name}: a distant meal and wandering can tie"
        );
    }
}

#[test]
fn a_pleco_tolerates_more_exposure_at_night() {
    let (mut w, id) = tank("bristlenose_pleco", STEM - 18);
    shelter_by_the_bed(&mut w, id);
    let mut c = w.creature(id).unwrap().clone();
    let k = w.grown_kind(&c).unwrap();
    c.needs.action = Action::Wander;
    w.set_time_of_day(0);
    c.needs.exposure = u8::try_from(w.exposure_tolerance(&k, &c)).unwrap();
    assert_eq!(choose(&w, &c, None, 1), Action::Idle);
    w.set_time_of_day(12 * 60);
    assert_eq!(choose(&w, &c, None, 1), Action::Cover);
}

#[test]
fn hunters_lose_sight_of_hidden_live_food_and_can_still_swallow_it_on_contact() {
    for &name in LIVE {
        let (mut w, id) = tank(name, STEM - 18);
        shelter_by_the_bed(&mut w, id);
        let species = w.species().id("angelfish").unwrap();
        let hunter = w.add_creature(species, 44, 38).unwrap();
        let mut hunter = w.creature(hunter).unwrap().clone();
        hunter.satiety = 0;
        let hunter_kind = w.grown_kind(&hunter).unwrap();
        let open = w.creature(id).unwrap().clone();
        assert!(!w.creature_in_cover(&open), "{name}");
        let kind = w.grown_kind(&open).unwrap();
        let (x, y, band) = w.find_cover_within(&kind, &open, SHELTER_SENSE).unwrap();
        let mut hidden = open.clone();
        (hidden.x, hidden.y, hidden.z) = (x, y, z_of(band));
        assert!(w.creature_in_cover(&hidden), "{name}");
        let sense = super::super::super::pursuit::SENSE_EVERY;
        w.tick = 2 * sense - u64::from(hunter.id.0);
        w.snapshot_near(&[open.clone(), hunter.clone()]);
        w.pursue(&hunter_kind, &mut hunter);
        assert_eq!(hunter.quarry, Some(id), "{name}");
        w.snapshot_near(&[hidden.clone(), hunter.clone()]);
        w.pursue(&hunter_kind, &mut hunter);
        assert_eq!(hunter.quarry, None, "{name}");

        (hunter.x, hunter.y, hunter.z) = (hidden.x, hidden.y, hidden.z);
        let prey_body = w.creature_body(&hidden);
        while !w.fits(&hunter_kind, hunter.turn, hunter.x, hunter.y, hunter.band()) {
            hunter.y -= ONE;
            assert!(hunter.y > 0);
        }
        assert!(
            !w.feeding_reach(&hunter_kind, &hunter)
                .unwrap()
                .intersect(prey_body)
                .is_empty()
        );
        let mut touching = vec![hidden, hunter];
        assert!(w.eat_live_food(&mut touching), "{name}");
        assert_eq!(touching.len(), 1, "{name}");
        assert_eq!(touching[0].eaten(), 1, "{name}");
    }
}
