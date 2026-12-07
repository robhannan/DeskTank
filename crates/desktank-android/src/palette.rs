//! The Android menu's palette, independent of when the first surface arrives.

use desktank_sim::tools::{PaletteItem, PalettePath, Tools};
use desktank_sim::{MaterialTable, World, WorldConfig};

use crate::NewWorldError;

pub(crate) struct Palette {
    pub entries: Vec<(PaletteItem, String)>,
    pub sand_index: i32,
}

impl Palette {
    pub fn builtin() -> Result<Self, NewWorldError> {
        // Both new worlds and Android saves use the built-in asset tables.
        let world = World::new(
            WorldConfig {
                width: 1,
                height: 1,
                ..WorldConfig::default()
            },
            MaterialTable::builtin()?,
        )?;
        let sand = world.materials().id("sand").map(PaletteItem::Material);
        let entries: Vec<_> = Tools::palette_with_paths(&world)
            .map(|(path, item)| (item, encode(&world, path, item)))
            .collect();
        let sand_index = entries
            .iter()
            .position(|&(item, _)| Some(item) == sand)
            .and_then(|index| i32::try_from(index).ok())
            .unwrap_or(-1);
        Ok(Self {
            entries,
            sand_index,
        })
    }

    pub fn item(&self, index: i32) -> Option<PaletteItem> {
        self.entries.get(usize::try_from(index).ok()?).map(|e| e.0)
    }
}

fn encode(world: &World, path: PalettePath, item: PaletteItem) -> String {
    let (_, name) = item.kind_and_name(world);
    let description = item.description(world).replace(['\t', '\r', '\n'], " ");
    format!(
        "{}\t{}\t{}\t{description}",
        label(name),
        path.name(),
        item.swatch(world),
    )
}

fn label(name: &str) -> String {
    match name {
        // Keep the display names in sync with LABELS in web/main.ts.
        "under_gravel_filter" => "Under-gravel filter",
        "under_gravel_panel" => "Under-gravel panel",
        "air_bubble" => "Bubbles",
        "flake_food" => "Flakes",
        "sinking_pellet" => "Pellets",
        "bloodworm" => "Frozen bloodworms",
        "live_bloodworm" => "Live bloodworms",
        "brine_shrimp" => "Frozen brine shrimp",
        "live_brine_shrimp" => "Live brine shrimp",
        "algae_wafer" => "Algae wafers",
        "root_tab" => "Root tabs",
        "co2_bubble" => "CO₂",
        "monte_carlo" => "Monte Carlo",
        _ => {
            let mut chars = name.chars();
            return chars.next().map_or_else(String::new, |first| {
                let mut label: String = first.to_uppercase().collect();
                label.push_str(&chars.as_str().replace('_', " "));
                label
            });
        }
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_labels_match_web_spelling() {
        assert_eq!(label(""), "");
        assert_eq!(label("java_fern"), "Java fern");
        assert_eq!(label("under_gravel_panel"), "Under-gravel panel");
        assert_eq!(label("co2_bubble"), "CO₂");
        assert_eq!(label("live_bloodworm"), "Live bloodworms");
        assert_eq!(label("monte_carlo"), "Monte Carlo");
    }

    #[test]
    fn rows_keep_sim_order_and_four_fields() {
        let palette = Palette::builtin().unwrap();
        let world = World::new(WorldConfig::default(), MaterialTable::builtin().unwrap()).unwrap();
        assert!(palette.item(-1).is_none());
        assert_eq!(
            palette.item(palette.sand_index),
            world.materials().id("sand").map(PaletteItem::Material)
        );
        assert_eq!(palette.entries.len(), Tools::palette(&world).len());
        for ((actual, row), (path, expected)) in palette
            .entries
            .iter()
            .zip(Tools::palette_with_paths(&world))
        {
            let fields: Vec<_> = row.split('\t').collect();
            assert_eq!(*actual, expected);
            assert_eq!(fields.len(), 4);
            assert_eq!(fields[1], path.name());
            assert_eq!(fields[2], expected.swatch(&world));
            assert_eq!(
                fields[3],
                expected
                    .description(&world)
                    .replace(['\t', '\r', '\n'], " ")
            );
        }
        assert!(
            palette
                .entries
                .iter()
                .any(|(_, row)| row == "Scoop\ttools\t\t")
        );
    }
}
