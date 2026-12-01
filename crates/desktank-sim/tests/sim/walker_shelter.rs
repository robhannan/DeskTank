//! Bottom walkers in a layered planted tank (#437): a stepped bed drops
//! away towards the front glass and can't be climbed back, so walkers that
//! wandered off their terrace used to end up on the front band's bed, where
//! few plants give cover. They keep to their terrace and find cover there.

use desktank_sim::{
    Need, NeedLevel, NewTankConfig, SpeciesId, TICKS_PER_SECOND, TankPreset, World, WorldConfig,
};

const SHRIMP: usize = 16;

fn dutch(layered: bool, seed: u64) -> (World, SpeciesId) {
    let config = NewTankConfig {
        world: WorldConfig {
            width: 320,
            height: 180,
            seed,
            ..WorldConfig::default()
        },
        preset: TankPreset::Dutch,
        layered,
        ..NewTankConfig::default()
    };
    let mut world = config.build().unwrap();
    let cherry = world.species().id("cherry_shrimp").unwrap();
    let mut placed = 0_usize;
    'spots: for n in 0..2000_i64 {
        let (x, y) = (12 + (n * 37) % 296, 30 + (n * 53) % 140);
        if world.add_creature(cherry, x, y).is_ok() {
            placed += 1;
            if placed == SHRIMP {
                break 'spots;
            }
        }
    }
    assert_eq!(placed, SHRIMP, "room for every shrimp");
    (world, cherry)
}

/// The share of looks, each shrimp every half second for a minute after a
/// settling period, at which its Shelter bar was comfortable, and the
/// number of shrimp that were not on the front band at the end.
fn shelter(layered: bool) -> (f64, usize) {
    let (mut world, cherry) = dutch(layered, 1);
    for _ in 0..120 * TICKS_PER_SECOND {
        world.tick();
    }
    let (mut comfortable, mut looks) = (0_u32, 0_u32);
    for tick in 0..60 * TICKS_PER_SECOND {
        world.tick();
        if tick % 10 != 0 {
            continue;
        }
        for c in world.creatures().iter().filter(|c| c.species() == cherry) {
            let card = world.creature_card(c.id()).unwrap();
            let bar = card.needs.iter().find(|r| r.need == Need::Shelter).unwrap();
            looks += 1;
            comfortable += u32::from(bar.level() == NeedLevel::Comfortable);
        }
    }
    let behind = world
        .creatures()
        .iter()
        .filter(|c| c.species() == cherry && c.band() > 0)
        .count();
    (f64::from(comfortable) / f64::from(looks), behind)
}

#[test]
fn cherry_shrimp_shelter_most_of_the_time_in_a_layered_planted_tank() {
    let (share, behind) = shelter(true);
    assert!(share > 0.7, "a layered Dutch tank shelters them {share:.2}");
    assert!(
        behind > 0,
        "walkers stay on the terraces they are on, not all on the front band"
    );
}

#[test]
fn an_unlayered_planted_tank_still_shelters_them_too() {
    let (share, _) = shelter(false);
    assert!(
        share > 0.7,
        "an unlayered Dutch tank shelters them {share:.2}"
    );
}

/// Feeds every 90 s (the tray's Feed) for `minutes` and returns, for each
/// minute, the share of the shrimp whose Shelter bar was comfortable and the
/// share on the front band, each looked at every half second.
fn fed(seed: u64, minutes: u64) -> Vec<(f64, f64)> {
    let (mut world, cherry) = dutch(true, seed);
    let second = u64::from(TICKS_PER_SECOND);
    let mut shares = Vec::new();
    for minute in 0..minutes {
        let (mut comfortable, mut front, mut looks) = (0_u32, 0_u32, 0_u32);
        for tick in minute * 60 * second..(minute + 1) * 60 * second {
            if tick % (90 * second) == 0 {
                desktank_sim::cheats::feed(&mut world);
            }
            world.tick();
            if tick % 10 != 0 {
                continue;
            }
            for c in world.creatures().iter().filter(|c| c.species() == cherry) {
                let card = world.creature_card(c.id()).unwrap();
                let bar = card.needs.iter().find(|r| r.need == Need::Shelter).unwrap();
                looks += 1;
                comfortable += u32::from(bar.level() == NeedLevel::Comfortable);
                front += u32::from(c.band() == 0);
            }
        }
        shares.push((
            f64::from(comfortable) / f64::from(looks),
            f64::from(front) / f64::from(looks),
        ));
    }
    shares
}

#[test]
fn fed_shrimp_in_a_layered_planted_tank_keep_to_their_terraces_and_stay_sheltered() {
    // Every feeding takes some shrimp forward to food. A stepped bed drops
    // away towards the front glass, so unless they can climb back up the
    // step to their terrace each feeding leaves some of them on the front
    // band, where there are few plants, and over half an hour most of them
    // go: this fell to half sheltered by minute 15 and a third by 30.
    for seed in 1..=3 {
        let shares = fed(seed, 30);
        let last = &shares[15..];
        let mean = |pick: fn(&(f64, f64)) -> f64| {
            last.iter().map(pick).sum::<f64>() / f64::from(u32::try_from(last.len()).unwrap())
        };
        let (sheltered, front) = (mean(|s| s.0), mean(|s| s.1));
        assert!(
            sheltered > 0.6,
            "seed {seed}: fed for 30 minutes, minutes 16 to 30 shelter them {sheltered:.2}"
        );
        assert!(
            front < 0.3,
            "seed {seed}: fed for 30 minutes, minutes 16 to 30 have {front:.2} on the front band"
        );
    }
}
