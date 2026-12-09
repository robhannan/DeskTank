//! The tank tools as the HUD palette over the tank (SPEC §3.6): which tab
//! and sub-category are open, the D-pad's focus, and what a tap or a key on
//! a slot does. The render crate draws and hit-tests the palette; this keeps
//! only the host's view state, like the desktop window's.

use std::fmt::Write as _;

use desktank_render::{
    Card, PALETTE_SLOT_PIXELS, Palette, PaletteDir, PaletteHit, PaletteMorphs, PaletteOrientation,
};
use desktank_sim::World;
use desktank_sim::tools::{MAX_RADIUS, MIN_RADIUS, PaletteItem, PaletteTab, Tool, Tools};

/// Palette pixels are this many density-independent pixels apart: a slot is
/// `SLOT_DP` wide at least where the surface has room for it.
const SLOT_DP: f64 = 44.0;

/// The palette scale (target pixels per palette pixel) that makes a slot
/// about [`SLOT_DP`] wide at `density` pixels per dp; the render crate
/// shrinks it to fit the surface.
#[must_use]
pub(crate) fn preferred_scale(density: f64) -> u32 {
    let scale = (SLOT_DP * density.max(1.0) / f64::from(PALETTE_SLOT_PIXELS)).ceil();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 1 to a few dozen
    {
        scale.clamp(1.0, 32.0) as u32
    }
}

/// What the host does after a tap or key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Only the view changed (a tab opened, the focus moved), or nothing.
    None,
    /// Make `PaletteItem` the active tool.
    Select(PaletteItem),
    /// Pick the selected creature's colour morph: `None` stocks them in turn.
    Morph(Option<u8>),
    /// Change the brush size from its row.
    Size(SizeStep),
    /// Close the palette and open Settings.
    Settings,
    /// Close the palette.
    Close,
}

/// What a slot of the brush size row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SizeStep {
    /// The next size down.
    Smaller,
    /// The next size up.
    Larger,
    /// The size a new tank starts with.
    Reset,
}

/// A key the palette takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Move(PaletteDir),
    Select,
    Back,
}

/// Maps an Android `KeyEvent` code to a palette key.
#[must_use]
pub(crate) fn key(code: i32) -> Option<Key> {
    match code {
        19 => Some(Key::Move(PaletteDir::Up)),
        20 => Some(Key::Move(PaletteDir::Down)),
        21 => Some(Key::Move(PaletteDir::Left)),
        22 => Some(Key::Move(PaletteDir::Right)),
        23 | 66 => Some(Key::Select), // DPAD_CENTER, ENTER
        4 | 111 => Some(Key::Back),   // BACK, ESCAPE
        _ => None,
    }
}

/// What the card shows beside the palette.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Preview {
    Species(Card, Option<String>),
    Label(String),
}

fn display_name(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first
            .to_uppercase()
            .chain(chars.map(|c| if c == '_' { ' ' } else { c }))
            .collect()
    })
}

/// Shared category labels come from the palette tree. Use the same names
/// as the web palette for items whose display names differ from their IDs.
pub(crate) fn item_name(item: PaletteItem, world: &World) -> String {
    let (_, name) = item.kind_and_name(world);
    match name {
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
        "hand" => "No tool",
        _ => return display_name(name),
    }
    .into()
}

/// The palette tree with the hand ("No tool") first in the Tools tab: a
/// touch screen has no pointer to rest, so it needs a way to touch nothing.
fn palette_tree(world: &World) -> Vec<PaletteTab> {
    let mut tree = Tools::palette_tree(world);
    if let Some(sub) = tree
        .iter_mut()
        .find(|tab| tab.name == "tools")
        .and_then(|tab| tab.subs.first_mut())
    {
        sub.items.insert(0, PaletteItem::Tool(Tool::Hand));
    }
    tree
}

/// What the saved selection stores for `item`: its kind and name.
pub(crate) fn item_spec(item: PaletteItem, world: &World) -> String {
    let (kind, name) = item.kind_and_name(world);
    format!("{kind}:{name}")
}

/// The palette item a saved [`item_spec`] names in `world`, if it is still
/// offered.
pub(crate) fn find_item(world: &World, spec: &str) -> Option<PaletteItem> {
    palette_tree(world)
        .into_iter()
        .flat_map(|tab| tab.subs)
        .flat_map(|sub| sub.items)
        .find(|&item| item_spec(item, world) == spec)
}

/// The palette-listener event for the active tool: its saved spec, its face
/// as hex RGB (empty for the hand, which the shim shows as the plain menu
/// icon) and whether the player just chose it (so the shim saves it). A
/// creature wears the colour morph picked for it.
pub(crate) fn tool_event(world: &World, tools: &Tools, item: PaletteItem, chosen: bool) -> String {
    let morph = match item {
        PaletteItem::Tool(Tool::AddCreature(id)) => tools.morph_for(world, id).map(|m| (id, m)),
        _ => None,
    };
    let face = if item == PaletteItem::Tool(Tool::Hand) {
        String::new()
    } else {
        match morph {
            Some((id, m)) => desktank_render::morph_face(world, id, Some(m)),
            None => desktank_render::palette_face(world, item),
        }
        .as_chunks::<4>()
        .0
        .iter()
        .fold(String::new(), |mut hex, px| {
            let _ = write!(hex, "{:02x}{:02x}{:02x}", px[0], px[1], px[2]);
            hex
        })
    };
    format!(
        "tool\t{}\t{face}\t{}",
        item_spec(item, world),
        u8::from(chosen)
    )
}

/// The palette-listener event for the brush radius, which the shim saves
/// with the other preferences.
pub(crate) fn brush_event(radius: u32) -> String {
    format!("brush\t{radius}")
}

/// The radius the shim saved as `raw` (negative: nothing saved), held to the
/// brush's limits so a preference from another version never breaks it.
pub(crate) fn saved_radius(raw: i32) -> Option<u32> {
    u32::try_from(raw)
        .ok()
        .map(|radius| radius.clamp(MIN_RADIUS, MAX_RADIUS))
}

/// The open palette.
pub(crate) struct PaletteUi {
    tree: Vec<PaletteTab>,
    open: usize,
    open_sub: usize,
    focus: PaletteHit,
    /// Whether the focus ring is drawn: for a remote, from its first key
    /// until a touch.
    focus_visible: bool,
}

impl PaletteUi {
    /// Opens on the tab and sub-category holding the selection, with the
    /// focus on its slot, ringed if `focus_visible` (a TV's remote).
    pub fn new(world: &World, tools: &Tools, focus_visible: bool) -> Self {
        let tree = palette_tree(world);
        let mut ui = Self {
            tree,
            open: 0,
            open_sub: 0,
            focus: PaletteHit::Tab(0),
            focus_visible,
        };
        if let Some((tab, sub, item)) = ui.selection(tools) {
            (ui.open, ui.open_sub) = (tab, sub);
            ui.focus = PaletteHit::Item(item);
        }
        ui
    }

    /// The selection's tab, sub-category and index there.
    fn selection(&self, tools: &Tools) -> Option<(usize, usize, usize)> {
        self.tree.iter().enumerate().find_map(|(t, tab)| {
            tab.subs.iter().enumerate().find_map(|(sub, s)| {
                let i = s.items.iter().position(|&i| tools.is_selected(i))?;
                Some((t, sub, i))
            })
        })
    }

    fn open_items(&self) -> &[PaletteItem] {
        self.tree
            .get(self.open)
            .and_then(|t| t.subs.get(self.open_sub))
            .map_or(&[], |s| &s.items)
    }

    /// The morph row for the selection: shown under the items while the
    /// selected creature's sub-category is open and it has several morphs.
    fn morphs(
        &self,
        world: &World,
        tools: &Tools,
        selected: Option<(usize, usize, usize)>,
    ) -> Option<PaletteMorphs> {
        selected.filter(|&(t, sub, _)| (t, sub) == (self.open, self.open_sub))?;
        let id = tools.selected_creature()?;
        let sp = world.species().get(id).filter(|sp| sp.morphs.len() > 1)?;
        let pick = tools.morph_for(world, id);
        Some(PaletteMorphs {
            species: id,
            count: sp.morphs.len(),
            cycle: sp.cycle_palette,
            selected: if sp.cycle_palette {
                pick
            } else {
                Some(pick.unwrap_or(sp.palette_morph))
            },
        })
    }

    /// The brush size row: shown under the items while the sub-category
    /// holding a brush tool's selection is open, as the morph row is.
    fn size(
        &self,
        world: &World,
        tools: &Tools,
        selected: Option<(usize, usize, usize)>,
    ) -> Option<u32> {
        selected.filter(|&(t, sub, _)| (t, sub) == (self.open, self.open_sub))?;
        tools.uses_brush(world).then(|| tools.radius())
    }

    /// What to draw: the palette with its Settings slot and focus, and the
    /// card of the touched or focused slot.
    pub fn view(&self, world: &World, tools: &Tools) -> (Palette, Option<Preview>) {
        let selected = self.selection(tools);
        let first = |items: &[PaletteItem]| items.first().copied();
        let open = self.tree.get(self.open);
        // A tab with one sub-category has no sub-tab row.
        let subs = open
            .filter(|t| t.subs.len() > 1)
            .map_or_else(Vec::new, |t| {
                t.subs.iter().filter_map(|s| first(&s.items)).collect()
            });
        let mut palette = Palette {
            tabs: self
                .tree
                .iter()
                .filter_map(|t| t.subs.first().and_then(|s| first(&s.items)))
                .collect(),
            open: self.open,
            subs,
            open_sub: self.open_sub,
            items: self.open_items().to_vec(),
            selected,
            morphs: self.morphs(world, tools, selected),
            size: self.size(world, tools, selected),
            settings: true,
            focus: None,
        };
        palette.focus = self
            .focus_visible
            .then(|| palette.shape().clamp(self.focus));
        let preview = self.preview(palette.shape().clamp(self.focus), &palette, world, tools);
        (palette, preview)
    }

    fn preview(
        &self,
        hit: PaletteHit,
        palette: &Palette,
        world: &World,
        tools: &Tools,
    ) -> Option<Preview> {
        let label = match hit {
            PaletteHit::Tab(i) => self.tree.get(i)?.label.into(),
            PaletteHit::Sub(i) => self.tree.get(self.open)?.subs.get(i)?.path.label().into(),
            PaletteHit::Item(i) => {
                let item = *palette.items.get(i)?;
                match Card::of(item) {
                    Some(Card::Creature(id, _)) => {
                        return Some(Preview::Species(
                            Card::Creature(id, tools.morph_for(world, id)),
                            None,
                        ));
                    }
                    Some(plant @ Card::Plant(_)) => return Some(Preview::Species(plant, None)),
                    None => item_name(item, world),
                }
            }
            PaletteHit::Morph(i) => {
                let morphs = palette.morphs?;
                let index = i.checked_sub(usize::from(morphs.cycle));
                let species = world.species().get(morphs.species)?;
                let name = match index {
                    Some(index) => display_name(species.morphs.get(index)?),
                    None => "Automatic".into(),
                };
                let card = Card::Creature(morphs.species, index.and_then(|i| u8::try_from(i).ok()));
                return Some(Preview::Species(card, Some(name)));
            }
            PaletteHit::Smaller => "Smaller brush".into(),
            PaletteHit::Brush => format!("Brush size {}", tools.radius() + 1),
            PaletteHit::Larger => "Larger brush".into(),
            PaletteHit::Settings => "Settings".into(),
        };
        Some(Preview::Label(label))
    }

    /// Opens tab `t` on the sub-category holding the selection, if it is in
    /// that tab, else on its first.
    fn open_tab(&mut self, t: usize, tools: &Tools) {
        self.open = t;
        self.open_sub = self
            .selection(tools)
            .filter(|&(st, _, _)| st == t)
            .map_or(0, |(_, sub, _)| sub);
    }

    /// A tap on slot `hit`: hides the focus ring and activates it.
    pub fn tap(&mut self, hit: PaletteHit, world: &World, tools: &Tools) -> Action {
        self.focus_visible = false;
        self.activate(hit, world, tools)
    }

    /// Activates slot `hit`, as a tap or the remote's OK does.
    fn activate(&mut self, hit: PaletteHit, world: &World, tools: &Tools) -> Action {
        match hit {
            PaletteHit::Tab(t) if t < self.tree.len() => {
                self.open_tab(t, tools);
                self.focus = hit;
                Action::None
            }
            PaletteHit::Sub(sub) if sub < self.tree.get(self.open).map_or(0, |t| t.subs.len()) => {
                self.open_sub = sub;
                self.focus = hit;
                Action::None
            }
            PaletteHit::Item(i) => {
                self.focus = hit;
                self.open_items()
                    .get(i)
                    .map_or(Action::None, |&item| Action::Select(item))
            }
            PaletteHit::Morph(slot) => {
                self.focus = hit;
                let Some(sp) = tools
                    .selected_creature()
                    .and_then(|id| world.species().get(id))
                else {
                    return Action::None;
                };
                // The automatic slot picks no morph; a slot beyond a u8 is no pick.
                match (sp.cycle_palette, slot) {
                    (true, 0) => Action::Morph(None),
                    (true, k) => {
                        u8::try_from(k - 1).map_or(Action::None, |m| Action::Morph(Some(m)))
                    }
                    (false, k) => u8::try_from(k).map_or(Action::None, |m| Action::Morph(Some(m))),
                }
            }
            PaletteHit::Smaller => self.step_size(hit, SizeStep::Smaller),
            PaletteHit::Brush => self.step_size(hit, SizeStep::Reset),
            PaletteHit::Larger => self.step_size(hit, SizeStep::Larger),
            PaletteHit::Settings => Action::Settings,
            PaletteHit::Tab(_) | PaletteHit::Sub(_) => Action::None,
        }
    }

    /// A size slot: keeps the focus on it and asks for the step.
    fn step_size(&mut self, hit: PaletteHit, step: SizeStep) -> Action {
        self.focus = hit;
        Action::Size(step)
    }

    /// Handles a key: arrows move the focus, OK activates it, Back closes.
    pub fn key(
        &mut self,
        key: Key,
        world: &World,
        tools: &Tools,
        orientation: PaletteOrientation,
    ) -> Action {
        match key {
            Key::Back => Action::Close,
            Key::Move(dir) => {
                self.focus_visible = true;
                let (palette, _) = self.view(world, tools);
                self.focus = palette.shape().step_in(self.focus, dir, orientation);
                Action::None
            }
            Key::Select => {
                self.focus_visible = true;
                let (palette, _) = self.view(world, tools);
                let focus = palette.shape().clamp(self.focus);
                self.activate(focus, world, tools)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktank_sim::tools::Tool;
    use desktank_sim::{MaterialTable, WorldConfig};

    fn setup() -> (World, Tools) {
        let world = World::new(WorldConfig::default(), MaterialTable::builtin().unwrap()).unwrap();
        let sand = world.materials().id("sand").unwrap();
        (world, Tools::new(sand))
    }

    fn apply(action: Action, world: &World, tools: &mut Tools) {
        match action {
            Action::Select(item) => tools.select(item),
            Action::Morph(m) => {
                tools.set_creature_morph(world, m);
            }
            _ => {}
        }
    }

    #[test]
    fn opens_on_the_selection_with_the_gear_and_focus() {
        let (world, tools) = setup();
        let ui = PaletteUi::new(&world, &tools, true);
        let (palette, card) = ui.view(&world, &tools);
        assert!(palette.settings);
        assert_eq!(card, Some(Preview::Label("Sand".into())));
        let (tab, sub, item) = palette.selected.unwrap();
        assert_eq!((palette.open, palette.open_sub), (tab, sub));
        assert_eq!(palette.focus, Some(PaletteHit::Item(item)));
        assert!(tools.is_selected(palette.items[item]));
        // A touch hides the ring and a key brings it back.
        let mut ui = PaletteUi::new(&world, &tools, false);
        assert_eq!(ui.view(&world, &tools).0.focus, None);
        ui.key(
            Key::Move(PaletteDir::Left),
            &world,
            &tools,
            PaletteOrientation::Horizontal,
        );
        assert!(ui.view(&world, &tools).0.focus.is_some());
        ui.tap(PaletteHit::Tab(0), &world, &tools);
        assert_eq!(ui.view(&world, &tools).0.focus, None);
    }

    #[test]
    fn the_remote_opens_a_tab_selects_an_item_and_reaches_settings() {
        let (world, mut tools) = setup();
        let mut ui = PaletteUi::new(&world, &tools, true);
        let key = |ui: &mut PaletteUi, tools: &mut Tools, k| {
            let action = ui.key(k, &world, tools, PaletteOrientation::Horizontal);
            apply(action, &world, tools);
            action
        };
        let up = Key::Move(PaletteDir::Up);
        let down = Key::Move(PaletteDir::Down);
        let left = Key::Move(PaletteDir::Left);
        let right = Key::Move(PaletteDir::Right);
        // Up through the sub-tab row (if the tab has one) to the tabs.
        for _ in 0..3 {
            key(&mut ui, &mut tools, up);
        }
        for _ in 0..30 {
            key(&mut ui, &mut tools, left);
        }
        assert_eq!(ui.focus, PaletteHit::Tab(0));
        // OK opens the tools tab (it only moves the view), down enters it.
        assert_eq!(key(&mut ui, &mut tools, Key::Select), Action::None);
        assert_eq!(ui.open, 0);
        key(&mut ui, &mut tools, down);
        // The hand ("No tool") comes first, then the scoop.
        assert_eq!(ui.focus, PaletteHit::Item(0));
        key(&mut ui, &mut tools, right);
        assert_eq!(ui.focus, PaletteHit::Item(1));
        assert_eq!(
            key(&mut ui, &mut tools, Key::Select),
            Action::Select(PaletteItem::Tool(Tool::Scoop))
        );
        assert!(tools.is_selected(PaletteItem::Tool(Tool::Scoop)));
        // Reopening starts on the scoop.
        let mut ui = PaletteUi::new(&world, &tools, true);
        assert_eq!((ui.open, ui.focus), (0, PaletteHit::Item(1)));
        // Back closes; the gear is the last tab slot.
        assert_eq!(
            ui.key(Key::Back, &world, &tools, PaletteOrientation::Horizontal),
            Action::Close
        );
        for _ in 0..3 {
            key(&mut ui, &mut tools, up);
        }
        for _ in 0..30 {
            key(&mut ui, &mut tools, right);
        }
        assert_eq!(ui.focus, PaletteHit::Settings);
        assert_eq!(
            ui.key(Key::Select, &world, &tools, PaletteOrientation::Horizontal),
            Action::Settings
        );
    }

    #[test]
    fn a_brush_tool_shows_the_size_row_under_its_items_and_other_tools_do_not() {
        let (world, mut tools) = setup();
        let ui = PaletteUi::new(&world, &tools, true);
        let (palette, _) = ui.view(&world, &tools);
        assert_eq!(palette.size, Some(tools.radius()), "pour has a brush");
        assert!(palette.shape().size);
        tools.resize(4);
        assert_eq!(ui.view(&world, &tools).0.size, Some(tools.radius()));
        for tool in [Tool::Scoop, Tool::Glue] {
            tools.select(PaletteItem::Tool(tool));
            let ui = PaletteUi::new(&world, &tools, true);
            assert!(ui.view(&world, &tools).0.size.is_some(), "{tool:?}");
        }
        for tool in [Tool::Hand, Tool::Net, Tool::Inspect, Tool::Magnify] {
            tools.select(PaletteItem::Tool(tool));
            let ui = PaletteUi::new(&world, &tools, true);
            assert_eq!(ui.view(&world, &tools).0.size, None, "{tool:?}");
        }
        // Browsing another tab shows no size row: it belongs to the selection.
        tools.select(PaletteItem::Tool(Tool::Scoop));
        let mut ui = PaletteUi::new(&world, &tools, true);
        let other = (ui.open + 1) % ui.tree.len();
        ui.open_tab(other, &tools);
        assert_eq!(ui.view(&world, &tools).0.size, None);
    }

    #[test]
    fn the_size_slots_step_the_brush_by_touch_and_by_remote() {
        let (world, mut tools) = setup();
        let mut ui = PaletteUi::new(&world, &tools, true);
        assert_eq!(
            ui.tap(PaletteHit::Smaller, &world, &tools),
            Action::Size(SizeStep::Smaller)
        );
        assert_eq!(
            ui.tap(PaletteHit::Larger, &world, &tools),
            Action::Size(SizeStep::Larger)
        );
        assert_eq!(
            ui.tap(PaletteHit::Brush, &world, &tools),
            Action::Size(SizeStep::Reset)
        );
        // The remote: down from the items onto the row, then along it. OK
        // steps and the focus stays on the slot.
        let mut ui = PaletteUi::new(&world, &tools, true);
        let key = |ui: &mut PaletteUi, k| ui.key(k, &world, &tools, PaletteOrientation::Horizontal);
        key(&mut ui, Key::Move(PaletteDir::Down));
        assert!(matches!(
            ui.focus,
            PaletteHit::Smaller | PaletteHit::Brush | PaletteHit::Larger
        ));
        for _ in 0..3 {
            key(&mut ui, Key::Move(PaletteDir::Right));
        }
        assert_eq!(ui.focus, PaletteHit::Larger);
        assert_eq!(key(&mut ui, Key::Select), Action::Size(SizeStep::Larger));
        assert_eq!(ui.focus, PaletteHit::Larger);
        key(&mut ui, Key::Move(PaletteDir::Left));
        key(&mut ui, Key::Move(PaletteDir::Left));
        assert_eq!(key(&mut ui, Key::Select), Action::Size(SizeStep::Smaller));
        // The card names the slot under the focus.
        let (_, card) = ui.view(&world, &tools);
        assert_eq!(card, Some(Preview::Label("Smaller brush".into())));
        tools.resize(2);
        ui.tap(PaletteHit::Brush, &world, &tools);
        assert_eq!(
            ui.view(&world, &tools).1,
            Some(Preview::Label(format!("Brush size {}", tools.radius() + 1)))
        );
    }

    #[test]
    fn the_brush_radius_survives_the_round_trip_through_the_shim() {
        // Rust tells the shim `brush<TAB>radius`, which saves the number; the
        // shim hands the number back as an int the next time it starts.
        for radius in MIN_RADIUS..=MAX_RADIUS {
            let event = brush_event(radius);
            let saved: i32 = event.strip_prefix("brush\t").unwrap().parse().unwrap();
            assert_eq!(saved_radius(saved), Some(radius));
        }
        assert_eq!(brush_event(7), "brush\t7");
        // Nothing saved is the shim's -1; out-of-range values are brought in.
        assert_eq!(saved_radius(-1), None);
        assert_eq!(saved_radius(1000), Some(MAX_RADIUS));
        assert_eq!(saved_radius(i32::MAX), Some(MAX_RADIUS));
    }

    #[test]
    fn portrait_keys_follow_the_columns_and_name_each_focused_slot() {
        let (world, mut tools) = setup();
        tools.select(PaletteItem::Tool(Tool::Scoop));
        let mut ui = PaletteUi::new(&world, &tools, true);
        let orientation = PaletteOrientation::Vertical;
        let down = Key::Move(PaletteDir::Down);
        let left = Key::Move(PaletteDir::Left);
        ui.key(down, &world, &tools, orientation);
        assert_eq!(ui.focus, PaletteHit::Item(2));
        assert_eq!(
            ui.view(&world, &tools).1,
            Some(Preview::Label("Net".into()))
        );
        ui.key(Key::Move(PaletteDir::Up), &world, &tools, orientation);
        assert_eq!(ui.focus, PaletteHit::Item(1));
        ui.key(left, &world, &tools, orientation);
        assert_eq!(ui.focus, PaletteHit::Tab(1));
        assert_eq!(
            ui.view(&world, &tools).1,
            Some(Preview::Label("Build".into()))
        );
        ui.key(Key::Select, &world, &tools, orientation);
        let right = Key::Move(PaletteDir::Right);
        ui.key(right, &world, &tools, orientation);
        ui.key(Key::Move(PaletteDir::Up), &world, &tools, orientation);
        ui.key(right, &world, &tools, orientation);
        assert_eq!(ui.focus, PaletteHit::Item(0));
        assert_eq!(
            ui.view(&world, &tools).1,
            Some(Preview::Label("Sand".into()))
        );
    }

    #[test]
    fn taps_open_tabs_and_sub_tabs_and_pick_items_and_morphs() {
        let (world, mut tools) = setup();
        let mut ui = PaletteUi::new(&world, &tools, true);
        let tree = Tools::palette_tree(&world);
        let fish = tree.iter().position(|t| t.name == "fish").unwrap();
        assert!(tree[fish].subs.len() > 1);
        assert_eq!(ui.tap(PaletteHit::Tab(fish), &world, &tools), Action::None);
        assert_eq!((ui.open, ui.open_sub), (fish, 0));
        let (palette, _) = ui.view(&world, &tools);
        assert_eq!(palette.subs.len(), tree[fish].subs.len());
        assert_eq!(ui.tap(PaletteHit::Sub(1), &world, &tools), Action::None);
        assert_eq!(ui.open_sub, 1);
        // A tab or slot that isn't there is no action.
        assert_eq!(ui.tap(PaletteHit::Tab(99), &world, &tools), Action::None);
        assert_eq!(ui.tap(PaletteHit::Item(99), &world, &tools), Action::None);

        // A creature with morphs: selecting it shows its card and morph row.
        let cherry = world.species().id("cherry_shrimp").unwrap();
        let item = PaletteItem::Tool(Tool::AddCreature(cherry));
        let (t, sub, i) =
            tree.iter()
                .enumerate()
                .find_map(|(t, tab)| {
                    tab.subs.iter().enumerate().find_map(|(s, sub)| {
                        Some((t, s, sub.items.iter().position(|&x| x == item)?))
                    })
                })
                .unwrap();
        ui.tap(PaletteHit::Tab(t), &world, &tools);
        ui.tap(PaletteHit::Sub(sub), &world, &tools);
        let action = ui.tap(PaletteHit::Item(i), &world, &tools);
        assert_eq!(action, Action::Select(item));
        apply(action, &world, &mut tools);
        let (palette, card) = ui.view(&world, &tools);
        assert_eq!(
            card,
            Some(Preview::Species(Card::Creature(cherry, None), None))
        );
        let morphs = palette.morphs.unwrap();
        assert!(morphs.slots() > 2);
        let first = ui.tap(PaletteHit::Morph(usize::from(morphs.cycle)), &world, &tools);
        assert_eq!(first, Action::Morph(Some(0)));
        apply(first, &world, &mut tools);
        assert_eq!(
            ui.view(&world, &tools).1,
            Some(Preview::Species(
                Card::Creature(cherry, Some(0)),
                Some(display_name(
                    &world.species().get(cherry).unwrap().morphs[0]
                ))
            ))
        );
        if morphs.cycle {
            assert_eq!(
                ui.tap(PaletteHit::Morph(0), &world, &tools),
                Action::Morph(None)
            );
        }
        // Another item's selection drops the card and the morph row.
        ui.tap(PaletteHit::Tab(0), &world, &tools);
        let scoop = ui.tap(PaletteHit::Item(1), &world, &tools);
        apply(scoop, &world, &mut tools);
        let (palette, card) = ui.view(&world, &tools);
        assert_eq!(
            (palette.morphs, card),
            (None, Some(Preview::Label("Scoop".into())))
        );
    }

    #[test]
    fn a_stale_focus_lands_on_a_slot_that_exists() {
        let (world, mut tools) = setup();
        let mut ui = PaletteUi::new(&world, &tools, true);
        ui.focus = PaletteHit::Morph(3);
        let (palette, _) = ui.view(&world, &tools);
        assert!(matches!(palette.focus, Some(PaletteHit::Item(_))));
        ui.focus = PaletteHit::Item(500);
        let (palette, _) = ui.view(&world, &tools);
        assert_eq!(
            palette.focus,
            Some(PaletteHit::Item(palette.items.len() - 1))
        );
        tools.select(PaletteItem::Tool(Tool::Net));
    }

    #[test]
    fn maps_android_keys_and_sizes_slots_from_the_density() {
        assert_eq!(
            [19, 20, 21, 22, 23, 66, 4, 111, 82].map(key),
            [
                Some(Key::Move(PaletteDir::Up)),
                Some(Key::Move(PaletteDir::Down)),
                Some(Key::Move(PaletteDir::Left)),
                Some(Key::Move(PaletteDir::Right)),
                Some(Key::Select),
                Some(Key::Select),
                Some(Key::Back),
                Some(Key::Back),
                None,
            ]
        );
        // 44 dp slots: 7× at a phone's 2.625 (48 dp), 5× at 2.0 (a 1080p
        // TV, 45 dp).
        assert_eq!(preferred_scale(2.625), 7);
        assert_eq!(preferred_scale(2.0), 5);
        assert_eq!(preferred_scale(0.0), 3);
        assert_eq!(preferred_scale(1e9), 32);
    }

    #[test]
    fn the_tools_tab_starts_with_the_hand_and_selecting_it_is_a_tool() {
        let (world, mut tools) = setup();
        let mut ui = PaletteUi::new(&world, &tools, false);
        let tools_tab = &palette_tree(&world)[0].subs[0].items;
        assert_eq!(tools_tab[0], PaletteItem::Tool(Tool::Hand));
        assert_eq!(tools_tab.len(), 6);
        // Desktop and web palettes are unchanged.
        assert!(!Tools::palette(&world).contains(&PaletteItem::Tool(Tool::Hand)));

        let hand = PaletteItem::Tool(Tool::Hand);
        ui.tap(PaletteHit::Tab(0), &world, &tools);
        assert_eq!(
            ui.tap(PaletteHit::Item(0), &world, &tools),
            Action::Select(hand)
        );
        tools.select(hand);
        // Reopened, it is on the Tools tab with the hand selected and named.
        let ui = PaletteUi::new(&world, &tools, true);
        let (palette, preview) = ui.view(&world, &tools);
        assert_eq!(palette.selected, Some((0, 0, 0)));
        assert_eq!(preview, Some(Preview::Label("No tool".into())));
        assert_eq!(item_name(hand, &world), "No tool");
    }

    #[test]
    fn a_saved_selection_round_trips_and_a_stale_one_is_dropped() {
        let (world, _) = setup();
        let sand = world.materials().id("sand").unwrap();
        let guppy = world.species().id("guppy").unwrap();
        for item in [
            PaletteItem::Tool(Tool::Hand),
            PaletteItem::Tool(Tool::Net),
            PaletteItem::Material(sand),
            PaletteItem::Tool(Tool::AddCreature(guppy)),
        ] {
            let spec = item_spec(item, &world);
            assert_eq!(find_item(&world, &spec), Some(item), "{spec}");
        }
        assert_eq!(
            item_spec(PaletteItem::Tool(Tool::Hand), &world),
            "tool:hand"
        );
        assert_eq!(find_item(&world, "material:no_such_thing"), None);
        assert_eq!(find_item(&world, "tool:pour"), None);
        assert_eq!(find_item(&world, ""), None);
    }

    #[test]
    fn the_tool_event_carries_the_spec_a_face_and_whether_it_was_chosen() {
        let (world, tools) = setup();
        let sand = world.materials().id("sand").unwrap();
        let hand = tool_event(&world, &tools, PaletteItem::Tool(Tool::Hand), true);
        assert_eq!(hand, "tool\ttool:hand\t\t1");
        let event = tool_event(&world, &tools, PaletteItem::Material(sand), false);
        let parts: Vec<_> = event.split('\t').collect();
        assert_eq!(&parts[..2], ["tool", "material:sand"]);
        // 16 × 16 pixels of six hex digits, and not chosen.
        assert_eq!(parts[2].len(), 16 * 16 * 6);
        assert!(parts[2].bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(parts[3], "0");
    }

    #[test]
    fn a_creature_tool_event_wears_the_picked_morph() {
        let (world, mut tools) = setup();
        let cherry = world.species().id("cherry_shrimp").unwrap();
        let item = PaletteItem::Tool(Tool::AddCreature(cherry));
        tools.select(item);
        let automatic = tool_event(&world, &tools, item, false);
        let default = world.species().get(cherry).unwrap().palette_morph;
        let other = u8::from(default == 0);
        assert!(tools.set_creature_morph(&world, Some(other)));
        let picked = tool_event(&world, &tools, item, false);
        assert_ne!(picked, automatic);
        let face = |event: &str| event.split('\t').nth(2).unwrap().to_owned();
        let hex = |rgba: Vec<u8>| {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .fold(String::new(), |mut hex, px| {
                    let _ = write!(hex, "{:02x}{:02x}{:02x}", px[0], px[1], px[2]);
                    hex
                })
        };
        assert_eq!(
            face(&picked),
            hex(desktank_render::morph_face(&world, cherry, Some(other)))
        );
        // Back to automatic stocking: the species' default face again.
        assert!(tools.set_creature_morph(&world, None));
        assert_eq!(tool_event(&world, &tools, item, false), automatic);
    }

    /// A portrait palette on a phone whose back gesture takes a 24 dp edge
    /// each side: its column sits in the left edge.
    struct EdgePalette {
        layout: desktank_render::PaletteLayout,
        edges: desktank_render::HudInsets,
        filter: crate::touch::EdgeFilter,
        touch: crate::settings::ModalTouch,
    }

    const SURFACE: (u32, u32) = (1080, 2400);
    const DENSITY: f64 = 2.75;

    impl EdgePalette {
        fn new(ui: &PaletteUi, world: &World, tools: &Tools) -> Self {
            use desktank_render::{HudInsets, Layout, PaletteLayout};
            // 24 dp at 2.75 px per dp.
            let edge = 66;
            let edges = crate::touch::gesture_margins(
                HudInsets {
                    left: edge,
                    top: 0,
                    right: edge,
                    bottom: edge,
                },
                DENSITY,
            );
            let safe = HudInsets {
                top: 90,
                ..HudInsets::default()
            };
            let layout = PaletteLayout::fit_in(
                SURFACE,
                &Layout::fit((64, 140), SURFACE),
                ui.view(world, tools).0.shape(),
                preferred_scale(DENSITY),
                crate::touch::hud_area(safe, edges),
                PaletteOrientation::Vertical,
            );
            Self {
                layout,
                edges,
                filter: crate::touch::EdgeFilter::default(),
                touch: crate::settings::ModalTouch::default(),
            }
        }

        /// Runs `events` as the host does with the palette open, returning
        /// what the palette did.
        fn gesture(
            &mut self,
            events: &[crate::touch::TouchEvent],
            ui: &mut PaletteUi,
            world: &World,
            tools: &Tools,
        ) -> Vec<Action> {
            use crate::settings::ModalAction;
            use crate::touch::{Admission, TouchEvent};
            let mut actions = Vec::new();
            for &event in events {
                let on_hud = if let TouchEvent::Down { point, .. } = event {
                    self.layout.contains(point.0, point.1)
                } else {
                    false
                };
                let admission = self.filter.admit(event, self.edges, SURFACE, on_hud);
                assert_eq!(admission, Admission::TapOnly, "{event:?}");
                if let Some(ModalAction::Tap((x, y))) = self.touch.handle(event, false)
                    && let Some(hit) = self.layout.hit(x, y)
                {
                    actions.push(ui.tap(hit, world, tools));
                }
            }
            actions
        }
    }

    /// A tab slot inside the left gesture edge (the portrait column's
    /// first) that isn't open yet.
    fn closed_edge_tab(
        layout: &desktank_render::PaletteLayout,
        ui: &PaletteUi,
        world: &World,
        tools: &Tools,
    ) -> ((f64, f64), usize) {
        let open = ui.view(world, tools).0.open;
        (0..66)
            .flat_map(|x| {
                (0..SURFACE.1)
                    .step_by(4)
                    .map(move |y| (f64::from(x), f64::from(y)))
            })
            .find_map(|(x, y)| match layout.hit(x, y) {
                Some(PaletteHit::Tab(t)) if t != open => Some(((x, y), t)),
                _ => None,
            })
            .expect("a closed tab slot in the left edge")
    }

    #[test]
    fn a_tap_on_a_portrait_slot_in_the_left_gesture_edge_selects_it() {
        use crate::touch::TouchEvent;
        let (world, tools) = setup();
        let mut ui = PaletteUi::new(&world, &tools, false);
        let mut palette = EdgePalette::new(&ui, &world, &tools);
        let (point, tab) = closed_edge_tab(&palette.layout, &ui, &world, &tools);
        let actions = palette.gesture(
            &[
                TouchEvent::Down {
                    id: 0,
                    point,
                    density: DENSITY,
                },
                TouchEvent::Tick,
                TouchEvent::Up { id: 0, point },
            ],
            &mut ui,
            &world,
            &tools,
        );
        assert_eq!(actions, [Action::None]);
        assert_eq!(ui.view(&world, &tools).0.open, tab);
    }

    #[test]
    fn a_swipe_from_a_portrait_slot_the_system_cancels_selects_nothing() {
        use crate::touch::TouchEvent;
        let (world, tools) = setup();
        let mut ui = PaletteUi::new(&world, &tools, false);
        let open = ui.view(&world, &tools).0.open;
        let mut palette = EdgePalette::new(&ui, &world, &tools);
        let (point, _) = closed_edge_tab(&palette.layout, &ui, &world, &tools);
        let swiped = (point.0 + 40.0, point.1);
        for end in [
            TouchEvent::Cancel,
            // A swipe the system leaves to the app is no tap either.
            TouchEvent::Up {
                id: 0,
                point: swiped,
            },
        ] {
            let actions = palette.gesture(
                &[
                    TouchEvent::Down {
                        id: 0,
                        point,
                        density: DENSITY,
                    },
                    TouchEvent::Move {
                        id: 0,
                        point: swiped,
                    },
                    end,
                ],
                &mut ui,
                &world,
                &tools,
            );
            assert_eq!(actions, [], "{end:?}");
            assert_eq!(ui.view(&world, &tools).0.open, open);
        }
    }
}
