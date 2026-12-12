use desktank_sim::{
    Device, DeviceId, DeviceKind, FilterSize, MaterialTable, World, WorldConfig, save,
};

fn world() -> World {
    World::new(
        WorldConfig {
            width: 144,
            height: 112,
            seed: 21,
            water_level: 1.0,
        },
        MaterialTable::builtin().unwrap(),
    )
    .unwrap()
}

fn add(w: &mut World, kind: DeviceKind, size: FilterSize, x: i64, flip: bool) -> DeviceId {
    w.add_device_sized(kind, size, x, 48, flip)
        .unwrap()
        .expect("filter fits")
}

#[test]
fn larger_filters_drive_a_stronger_jet_and_support_more_bacteria() {
    // The nozzle samples the projected 8×8-block field. Resizing moves
    // intakes and changes which blocks are open. In this tank the measured
    // ratios differ from the ratings by up to 9.3% (HOB Large/Medium).
    const FLOW_RATIO_TOLERANCE: f32 = 0.12;

    for kind in [
        DeviceKind::InternalFilter,
        DeviceKind::SpongeFilter,
        DeviceKind::HobFilter,
    ] {
        let flows = [FilterSize::Small, FilterSize::Medium, FilterSize::Large].map(|size| {
            let mut w = world();
            let id = add(&mut w, kind, size, 52, false);
            assert!(w.set_device_maturity(id, 0.3));
            w.tick();
            let status = w.device_status(id).unwrap();
            assert_eq!(status.size, size);
            assert!(status.sizeable);
            assert!(status.flow > 0.0 && status.rated_flow > 0.0);
            (status, w.filter_bio_capacity())
        });
        for [(smaller, smaller_bio), (larger, larger_bio)] in flows.array_windows() {
            let measured_ratio = larger.flow / smaller.flow;
            let rated_ratio = larger.rated_flow / smaller.rated_flow;
            assert!(rated_ratio > 1.0);
            assert!(
                (measured_ratio / rated_ratio - 1.0).abs() <= FLOW_RATIO_TOLERANCE,
                "{kind:?} {:?}/{:?}: measured nozzle ratio {measured_ratio:.3}, rated {rated_ratio:.3}",
                larger.size,
                smaller.size,
            );
            assert!(
                larger_bio > smaller_bio,
                "{kind:?} biological capacity: {smaller_bio} -> {larger_bio}"
            );
        }
    }
}

#[test]
fn large_filter_clears_particles_faster_with_less_load_per_particle() {
    const CLEARING_TICKS: u32 = 70;

    let [small_captured, large_captured] = [FilterSize::Small, FilterSize::Large].map(|size| {
        let mut w = world();
        let id = add(&mut w, DeviceKind::SpongeFilter, size, 72, false);
        let detritus = w.materials().id("detritus").unwrap();
        let water = w.materials().id("water").unwrap();

        // Both sponges have intakes at x=65 and x=79. Start the same
        // detritus cloud above and at least three columns away from them.
        // As the particles sink, current can carry them into intake range.
        for x in (57..=62).chain(82..=87) {
            for y in (42..=72).step_by(2) {
                assert_eq!(w.cell(x, y).unwrap().material, water);
                w.set_cell(x, y, detritus).unwrap();
            }
        }
        let remaining = |w: &World| w.material_counts()[usize::from(detritus.0)];
        let before = remaining(&w);
        w.tick();
        assert_eq!(remaining(&w), before, "{size:?} captured on tick one");
        for _ in 1..CLEARING_TICKS {
            w.tick();
        }

        let captured = u16::try_from(before - remaining(&w)).unwrap();
        let status = w.device_status(id).unwrap();
        let medium_flow = w
            .device_kinds()
            .art(DeviceKind::SpongeFilter, FilterSize::Medium)
            .rated_flow;
        // Media load accounts for every lost cell and scales inversely
        // with the rated flow, so settling and decay cannot count as capture.
        let capacity = w.ecology().filtration.capacity * (status.rated_flow / medium_flow);
        let expected_load = f32::from(captured) / capacity;
        assert!(
            (status.media_load - expected_load).abs() < 1e-6,
            "{size:?}: {captured} cells gone, media load {} (expected {expected_load})",
            status.media_load
        );
        captured
    });

    assert!(small_captured >= 4, "Small captured only {small_captured}");
    assert!(
        large_captured >= 2 * small_captured,
        "after {CLEARING_TICKS} ticks, Large captured {large_captured} and Small {small_captured}",
    );
}

fn assert_footprint(w: &World, d: &Device) {
    let art = w.device_kinds().for_device(d);
    let owned = (0..w.height())
        .flat_map(|y| (0..w.width()).map(move |x| (x, y)))
        .filter(|&(x, y)| w.device_at(x, y) == Some(d.id));
    assert!(owned.eq(d.cells(art)));
}

#[test]
fn resize_keeps_side_mount_and_filter_state_and_is_atomic_when_blocked() {
    let mut w = world();
    w.set_build_band(Some(2));
    let id = add(
        &mut w,
        DeviceKind::InternalFilter,
        FilterSize::Medium,
        128,
        false,
    );
    let old = *w.device(id).unwrap();
    assert!(old.facing_left);
    assert!(w.set_device_media_load(id, 0.4));
    assert!(w.set_device_maturity(id, 0.6));
    assert!(w.set_device_intake_guard(id, true));
    w.tick();
    let before = *w.device(id).unwrap();
    let rebuilds = w.device_rebuilds();
    assert!(w.set_device_size(id, FilterSize::Large));
    let large = *w.device(id).unwrap();
    assert_eq!((large.x, large.y), (before.x, before.y));
    assert_eq!(large.bands, before.bands);
    assert_eq!(large.facing_left, before.facing_left);
    assert_eq!(large.media_load.to_bits(), before.media_load.to_bits());
    assert_eq!(large.maturity.to_bits(), before.maturity.to_bits());
    assert!(large.intake_guard);
    assert_footprint(&w, &large);
    w.tick();
    assert!(w.device_rebuilds() > rebuilds);

    assert!(w.set_device_size(id, FilterSize::Small));
    let small = *w.device(id).unwrap();
    assert_eq!(small.y, before.y);
    assert_footprint(&w, &small);
    let art = w.device_kinds().for_device(&large);
    let obstacle = large
        .cells(art)
        .find(|&(x, y)| w.device_at(x, y).is_none())
        .unwrap();
    let rock = w.materials().id("rock").unwrap();
    w.set_cell(obstacle.0, obstacle.1, rock).unwrap();
    let hash = w.state_hash();
    assert!(!w.set_device_size(id, FilterSize::Large));
    assert_eq!(w.state_hash(), hash);
    assert_eq!(w.device(id), Some(&small));
}

#[test]
fn resize_keeps_a_sponge_on_its_bed_and_a_hob_on_the_rim() {
    let mut w = world();
    let rock = w.materials().id("rock").unwrap();
    for x in 50..70 {
        w.set_cell(x, 93, rock).unwrap();
    }
    let sponge = add(
        &mut w,
        DeviceKind::SpongeFilter,
        FilterSize::Small,
        60,
        false,
    );
    let old = *w.device(sponge).unwrap();
    assert_eq!(old.y + old.height, 93);
    assert!(w.set_device_size(sponge, FilterSize::Large));
    let new = w.device(sponge).unwrap();
    assert_eq!(new.y + new.height, 93);
    assert_eq!(new.x, old.x);
    assert_footprint(&w, new);

    let hob = add(&mut w, DeviceKind::HobFilter, FilterSize::Small, 105, true);
    let old = *w.device(hob).unwrap();
    assert!(w.set_device_size(hob, FilterSize::Large));
    let new = *w.device(hob).unwrap();
    // It widens about its centre (Small 18 → Large 31 cells wide), so one
    // hung near the right glass still fits.
    let width = |d: &Device| w.device_kinds().for_device(d).size.0;
    let centre2 = |d: &Device| 2 * d.x + width(d);
    assert!(centre2(&new).abs_diff(centre2(&old)) <= 1);
    assert!(new.x + width(&new) <= w.width());
    assert_eq!((new.y, new.bands), (0, old.bands));
    assert!(new.facing_left);
    assert_footprint(&w, &new);

    let loaded = save::decode(&save::encode(&w), w.materials().clone()).unwrap();
    assert_eq!(loaded.device(hob), Some(&new));
}

#[test]
fn fixed_size_devices_always_use_medium() {
    for kind in [
        DeviceKind::Bubbler,
        DeviceKind::UnderGravelFilter,
        DeviceKind::UnderGravelPanel,
    ] {
        let mut w = world();
        let id = add(&mut w, kind, FilterSize::Large, 70, false);
        let status = w.device_status(id).unwrap();
        assert_eq!(status.size, FilterSize::Medium);
        assert!(!status.sizeable);
        assert_eq!(status.rated_flow > 0.0, status.is_filter);
        let hash = w.state_hash();
        assert!(!w.set_device_size(id, FilterSize::Small));
        assert_eq!(w.state_hash(), hash);
    }
}
