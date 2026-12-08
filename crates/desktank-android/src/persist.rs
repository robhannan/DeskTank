//! The Android hosts' shared tank (SPEC §3.6), using the desktop save store and format.

use std::io;
use std::path::Path;
#[cfg(any(target_os = "android", test))]
use std::path::PathBuf;
use std::time::{Duration, Instant};

use desktank_platform::SaveStore;
use desktank_sim::{MaterialTable, World, save};

#[cfg(any(target_os = "android", test))]
use crate::{Grid, NewWorldError, SEED, new_world};
#[cfg(any(target_os = "android", test))]
use desktank_sim::{NewTankConfig, TankPreset, WorldConfig, WorldError};

/// Time between autosaves while a tank is drawing.
pub const AUTOSAVE: Duration = Duration::from_mins(5);
const TANK: &str = "main";
#[cfg(any(target_os = "android", test))]
pub(crate) const BEFORE_SHAPE_CHANGE: &str = "before-shape-change";
#[cfg(any(target_os = "android", test))]
pub(crate) const BEFORE_SCALE_CHANGE: &str = "before-scale-change";

#[cfg(any(target_os = "android", test))]
pub(crate) const BEFORE_PRESET_CHANGE: &str = "before-preset-change";

/// Saved tank, ownership lock and autosave deadline.
pub struct Persistence {
    store: SaveStore,
    saved_tick: Option<u64>,
    next_autosave: Duration,
}

impl Persistence {
    /// Opens the app's tank store at `files_dir/tanks` and tries to take ownership.
    /// Times are measured from the render thread's monotonic clock origin.
    ///
    /// # Errors
    ///
    /// Returns an error if the store cannot be opened or taking the lock fails.
    pub fn open(files_dir: &Path, now: Duration) -> io::Result<Self> {
        let mut store = SaveStore::open(files_dir.join("tanks"), TANK)?;
        if !store.try_lock()? {
            log::warn!(
                "another process owns the tank in {}; loading read-only",
                store.dir().display()
            );
        }
        Ok(Self {
            store,
            saved_tick: None,
            next_autosave: now + AUTOSAVE,
        })
    }

    /// Loads the newest decodable save and logs any rejected files.
    pub fn load(&mut self) -> Option<World> {
        let loaded = match self.store.load(decode) {
            Ok(loaded) => loaded,
            Err(e) => {
                log::warn!(
                    "could not list saves in {}: {e}",
                    self.store.dir().display()
                );
                return None;
            }
        };
        for (path, error) in loaded.damaged {
            log::warn!("could not load save {}: {error}", path.display());
        }
        let (world, path) = loaded.value?;
        self.saved_tick = Some(world.tick_count());
        log::debug!("loaded save {}", path.display());
        Some(world)
    }

    /// Keeps a snapshot outside the active tank's save rotation. The caller
    /// leaves the active tank in place if the backup fails.
    ///
    /// # Errors
    ///
    /// Returns a lock or write error if the backup cannot be saved.
    #[cfg(any(target_os = "android", test))]
    pub(crate) fn backup_for_change(&self, world: &World, name: &str) -> io::Result<PathBuf> {
        if !self.store.owns() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "another process owns the active tank",
            ));
        }
        let mut backup = SaveStore::open(self.store.dir(), name)?;
        backup.try_lock()?;
        backup.write(&save::encode(world))
    }

    /// A tool edited the world without advancing the simulation tick.
    pub fn mark_edited(&mut self) {
        self.saved_tick = None;
    }

    /// Saves if the autosave is due and the world has changed.
    pub fn autosave(&mut self, world: &World, now: Duration) {
        if now >= self.next_autosave {
            self.save(world, "autosave", now);
        }
    }

    /// Saves a changed world if this process owns the tank, and resets the deadline.
    pub fn save(&mut self, world: &World, why: &str, now: Duration) {
        self.next_autosave = now + AUTOSAVE;
        if !self.store.owns() || self.saved_tick == Some(world.tick_count()) {
            return;
        }
        if let Err(e) = self.write(world, why) {
            log::warn!("{why} failed in {}: {e}", self.store.dir().display());
        }
    }

    /// Commits the replacement before the live tank is swapped, even if both
    /// worlds are at the same tick.
    #[cfg(any(target_os = "android", test))]
    pub(crate) fn save_replacement(&mut self, world: &World, now: Duration) -> io::Result<()> {
        self.write(world, "new tank")?;
        self.next_autosave = now + AUTOSAVE;
        Ok(())
    }

    fn write(&mut self, world: &World, why: &str) -> io::Result<()> {
        let started = Instant::now();
        let bytes = save::encode(world);
        let path = self.store.write(&bytes)?;
        self.saved_tick = Some(world.tick_count());
        log::info!(
            "{why}: {} ({} KiB, {:.1} ms)",
            path.display(),
            bytes.len().div_ceil(1024),
            started.elapsed().as_secs_f64() * 1e3,
        );
        Ok(())
    }
}

fn decode(bytes: &[u8]) -> Result<World, String> {
    let materials = MaterialTable::builtin().map_err(|e| e.to_string())?;
    save::decode(bytes, materials).map_err(|e| e.to_string())
}

/// Restores the shared tank with its saved grid or stocks a new tank for `grid`.
///
/// # Errors
///
/// Returns an error if a new world is needed and cannot be created.
#[cfg(any(target_os = "android", test))]
pub(crate) fn start_world(saved: Option<World>, grid: Grid) -> Result<World, NewWorldError> {
    if let Some(world) = saved {
        log::info!(
            "loaded tank {}x{} cells, tick {}",
            world.width(),
            world.height(),
            world.tick_count()
        );
        return Ok(world);
    }
    let world = new_world(grid)?;
    log::info!(
        "new tank {}x{} cells, tick {}",
        world.width(),
        world.height(),
        world.tick_count()
    );
    Ok(world)
}

#[cfg(any(target_os = "android", test))]
pub(crate) fn preset_world(
    preset: TankPreset,
    (width, height): (usize, usize),
    current: Option<&World>,
    easy_mode: Option<bool>,
) -> Result<World, WorldError> {
    let mut config = NewTankConfig {
        world: WorldConfig {
            width,
            height,
            seed: SEED,
            ..WorldConfig::default()
        },
        preset,
        easy_mode: easy_mode
            .or_else(|| current.map(World::easy_mode))
            .unwrap_or_default(),
        ..NewTankConfig::default()
    };
    if let Some(world) = current {
        config.population_cap = u16::try_from(world.creature_cap()).unwrap_or(u16::MAX);
        config.time_ratio = world.time_ratio();
    }
    config.build()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use desktank_sim::{WorldConfig, scene};

    use super::*;
    use crate::tv_grid;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "desktank-android-persist-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn falls_back_to_the_stocked_tank_without_a_valid_save() {
        let dir = TempDir::new("fallback");
        let grid = tv_grid(640, 360);
        let expected = new_world(grid).unwrap().state_hash();
        let mut persist = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        assert_eq!(
            start_world(persist.load(), grid).unwrap().state_hash(),
            expected,
        );

        persist.store.write(b"damaged").unwrap();
        assert_eq!(
            start_world(persist.load(), grid).unwrap().state_hash(),
            expected,
        );
    }

    #[test]
    fn loads_the_newest_valid_desktop_save_with_its_original_grid() {
        let dir = TempDir::new("desktop");
        let config = WorldConfig {
            width: 96,
            height: 64,
            seed: 42,
            ..WorldConfig::default()
        };
        let mut world = World::new(config, MaterialTable::builtin().unwrap()).unwrap();
        scene::starter(&mut world, 42).unwrap();

        let mut store = SaveStore::open(dir.0.join("tanks"), "main").unwrap();
        assert!(store.try_lock().unwrap());
        store.write(&save::encode(&world)).unwrap();
        world.tick();
        store.write(&save::encode(&world)).unwrap();
        store.write(b"damaged").unwrap();
        drop(store);

        let mut persist = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        let loaded = start_world(persist.load(), tv_grid(1920, 1080)).unwrap();
        assert_eq!((loaded.width(), loaded.height()), (96, 64));
        assert_eq!(loaded.state_hash(), world.state_hash());
        persist.save(&loaded, "unchanged after loading", Duration::ZERO);
        assert!(!dir.0.join("tanks/main-0000000004.dtank").exists());
    }

    #[test]
    fn a_shape_change_backup_preserves_the_live_world_through_main_save_rotation() {
        let dir = TempDir::new("shape-change");
        let mut persist = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        let mut wide = new_world(tv_grid(640, 360)).unwrap();
        persist.save(&wide, "before changing shape", Duration::ZERO);
        wide.tick();
        let backup = persist
            .backup_for_change(&wide, BEFORE_SHAPE_CHANGE)
            .unwrap();
        assert!(backup.ends_with("before-shape-change-0000000001.dtank"));
        assert_eq!(persist.load().unwrap().tick_count(), 0);

        let mut tall =
            new_world(crate::TankShape::Tall.phone_grid((240, 480), crate::CellScale::Auto))
                .unwrap();
        persist.mark_edited();
        persist.save(&tall, "new tank", Duration::ZERO);
        for _ in 0..3 {
            tall.tick();
            persist.save(&tall, "after changing shape", Duration::ZERO);
        }
        assert_eq!(persist.load().unwrap().state_hash(), tall.state_hash());
        assert_eq!(
            decode(&fs::read(backup).unwrap()).unwrap().state_hash(),
            wide.state_hash()
        );
    }

    #[test]
    fn replacement_saves_at_the_same_tick_and_scale_backups_keep_three() {
        use crate::CellScale;

        let dir = TempDir::new("scale-change");
        let mut persist = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        let mut world = new_world(tv_grid(640, 360)).unwrap();
        persist.save(&world, "first tank", Duration::ZERO);
        let first = persist
            .backup_for_change(&world, BEFORE_SCALE_CHANGE)
            .unwrap();
        for scale in [4, 6, 8] {
            let replacement = new_world(CellScale::Fixed(scale).tv_grid((640, 360))).unwrap();
            assert_eq!(replacement.tick_count(), world.tick_count());
            let backup = persist
                .backup_for_change(&world, BEFORE_SCALE_CHANGE)
                .unwrap();
            assert_eq!(
                decode(&fs::read(backup).unwrap()).unwrap().state_hash(),
                world.state_hash()
            );
            persist
                .save_replacement(&replacement, Duration::ZERO)
                .unwrap();
            assert_eq!(
                persist.load().unwrap().state_hash(),
                replacement.state_hash()
            );
            world = replacement;
        }
        assert!(!first.exists());
    }

    #[test]
    fn saves_tool_edits_even_when_the_tick_has_not_advanced() {
        use desktank_sim::tools::{Button, Outcome, Tools};

        let dir = TempDir::new("edited");
        let mut persist = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        let mut world = new_world(tv_grid(640, 360)).unwrap();
        persist.save(&world, "before editing", Duration::ZERO);
        let mut tools = Tools::new(scene::material(&world, "sand").unwrap());
        let tick = world.tick_count();
        let changed = tools.press(&mut world, Button::Primary, (160, 60));
        assert!(matches!(changed, Outcome::Painted(n) if n > 0));
        tools.release(&mut world, Button::Primary);
        assert_eq!(world.tick_count(), tick);

        persist.mark_edited();
        persist.save(&world, "stopped after editing", Duration::ZERO);
        assert_eq!(persist.load().unwrap().state_hash(), world.state_hash());
    }

    #[test]
    fn saves_changed_ticks_in_the_shared_format_and_autosaves_when_due() {
        let dir = TempDir::new("autosave");
        let mut persist = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        let mut world = new_world(tv_grid(640, 360)).unwrap();
        world.tick();
        let tanks = dir.0.join("tanks");
        let first = tanks.join("main-0000000001.dtank");
        let second = tanks.join("main-0000000002.dtank");
        let third = tanks.join("main-0000000003.dtank");

        persist.autosave(
            &world,
            AUTOSAVE.checked_sub(Duration::from_secs(1)).unwrap(),
        );
        assert!(!first.exists());
        persist.autosave(&world, AUTOSAVE);
        let bytes = fs::read(first).unwrap();
        let decoded = save::decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
        assert_eq!(decoded.state_hash(), world.state_hash());

        persist.save(&world, "stopped", AUTOSAVE);
        assert!(!second.exists());
        world.tick();
        persist.autosave(&world, AUTOSAVE * 2 + Duration::from_secs(1));
        assert!(second.exists());
        persist.autosave(&world, AUTOSAVE * 4);
        assert!(!third.exists());

        drop(persist);
        let mut reopened = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        assert_eq!(reopened.load().unwrap().state_hash(), world.state_hash());
    }

    #[test]
    fn preset_world_builds_every_layout_preserving_dimensions_and_settings() {
        let mut current = new_world(tv_grid(640, 360)).unwrap();
        current.set_easy_mode(true);
        current.set_creature_cap(42);
        current.set_time_ratio(3.5);

        for &preset in TankPreset::ALL {
            let built = preset_world(preset, (200, 120), Some(&current), None).unwrap();
            assert_eq!((built.width(), built.height()), (200, 120));
            assert!(built.easy_mode());
            assert_eq!(built.creature_cap(), 42);
            assert!((built.time_ratio() - 3.5).abs() < f32::EPSILON);

            let override_easy =
                preset_world(preset, (120, 200), Some(&current), Some(false)).unwrap();
            assert_eq!((override_easy.width(), override_easy.height()), (120, 200));
            assert!(!override_easy.easy_mode());

            match preset {
                TankPreset::Empty => {
                    assert_eq!(built.bodies().count(), 0);
                    assert_eq!(built.devices().count(), 0);
                    assert_eq!(built.plants().count(), 0);
                }
                TankPreset::Nature | TankPreset::Iwagumi | TankPreset::Dutch => {
                    assert!(built.plants().count() > 0, "{preset:?} should have plants");
                }
                TankPreset::Artificial => {
                    assert!(built.bodies().count() > 0);
                    assert!(built.devices().count() > 0);
                }
            }
        }
    }

    #[test]
    fn preset_change_backs_up_prior_tank_and_keeps_it_if_backup_fails() {
        let dir = TempDir::new("preset-change");
        let mut persist = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        let initial = new_world(tv_grid(640, 360)).unwrap();
        persist.save(&initial, "initial tank", Duration::ZERO);

        let nature = preset_world(
            TankPreset::Nature,
            (initial.width(), initial.height()),
            Some(&initial),
            Some(true),
        )
        .unwrap();
        let backup = persist
            .backup_for_change(&initial, BEFORE_PRESET_CHANGE)
            .unwrap();
        assert!(backup.ends_with("before-preset-change-0000000001.dtank"));
        persist.save_replacement(&nature, Duration::ZERO).unwrap();

        let mut reopened = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        assert_eq!(reopened.load().unwrap().state_hash(), nature.state_hash());
        assert_eq!(
            decode(&fs::read(backup).unwrap()).unwrap().state_hash(),
            initial.state_hash()
        );

        // If another process holds the lock, backup fails and the saved Nature tank stays intact.
        let non_owner = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        assert!(
            non_owner
                .backup_for_change(&nature, BEFORE_PRESET_CHANGE)
                .is_err()
        );
        drop(reopened);
        let mut check = Persistence::open(&dir.0, Duration::ZERO).unwrap();
        assert_eq!(check.load().unwrap().state_hash(), nature.state_hash());
    }
}
