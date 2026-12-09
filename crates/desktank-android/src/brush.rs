//! Applies recognized touches to the shared tank's tools.
// Built on the desktop for its tests only, where the host doesn't call all of it.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use desktank_render::{BrushPreview, Inspected, Magnifier, Tank};
use desktank_sim::tools::{Button, Inspection, Outcome, PaletteItem, Tool, Tools};
use desktank_sim::{MaterialId, World};

use crate::touch::{StrokeStart, TouchAction};

pub struct Brush {
    tools: Tools,
    stroke_cells: usize,
    /// The finger went down on the inspect card and turned its page: the
    /// rest of the gesture is the card's, not the tool's.
    on_card: bool,
    /// The press dismissed the inspect card by tapping empty water, so
    /// dragging on over water doesn't pin a card again.
    dismissed: bool,
}

impl Brush {
    pub fn new(sand: MaterialId) -> Self {
        Self {
            tools: Tools::new(sand),
            stroke_cells: 0,
            on_card: false,
            dismissed: false,
        }
    }

    pub fn tools(&self) -> &Tools {
        &self.tools
    }

    /// How a drag with the tool in hand starts. The net catches at once, so
    /// it takes the creature under the finger rather than wherever that
    /// creature has swum by the end of the hold; a cancel that follows only
    /// lets it go where it is ([`TouchAction::Leave`]), so the tank keeps
    /// nothing from a swipe the system claims. Every other tool is held back.
    pub fn stroke_start(&self) -> StrokeStart {
        if self.tools.tool() == Tool::Net {
            StrokeStart::Immediate
        } else {
            StrokeStart::Held
        }
    }

    /// The palette item the selection is (the material for pour).
    pub fn selected(&self) -> PaletteItem {
        match self.tools.tool() {
            Tool::Pour => PaletteItem::Material(self.tools.material()),
            tool => PaletteItem::Tool(tool),
        }
    }

    /// Picks the selected creature's colour morph (`None`: automatic) and
    /// reports whether it had several to pick from.
    pub fn pick_morph(&mut self, world: &World, morph: Option<u8>) -> bool {
        self.tools.set_creature_morph(world, morph)
    }

    pub fn select(&mut self, item: PaletteItem, tank: &mut Tank) {
        // Another tool removes the inspect card, so it can't catch that
        // tool's touches.
        if !self.tools.is_selected(item) {
            tank.set_inspected(None);
        }
        self.tools.leave(tank.world_mut());
        self.tools.select(item);
        self.sync_cursor(tank);
    }

    /// Applies an action and reports whether it changed the saved world.
    pub fn apply(&mut self, action: TouchAction, tank: &mut Tank, size: (u32, u32)) -> bool {
        if self.card_touch(action, tank, size) {
            return false;
        }
        let tapped = matches!(action, TouchAction::Press(Button::Primary, _))
            && self.tools.is_selected(PaletteItem::Tool(Tool::Inspect));
        let outcome = match action {
            TouchAction::Press(button, p) => {
                self.stroke_cells = 0;
                self.dismissed = false;
                let cell = self.cell(tank, size, p);
                self.tools.press(tank.world_mut(), button, cell)
            }
            TouchAction::Move(p) => {
                let cell = self.cell(tank, size, p);
                self.tools.moved(tank.world_mut(), cell)
            }
            TouchAction::Release(button) => {
                self.dismissed = false;
                // The hand's taps aren't strokes: nothing to report.
                if !(button == Button::Primary
                    && self.tools.is_selected(PaletteItem::Tool(Tool::Hand)))
                {
                    let verb = match button {
                        Button::Primary => "poured",
                        Button::Secondary => "scooped",
                    };
                    log::info!("touch: {verb} {} cells", self.stroke_cells);
                }
                self.tools.release(tank.world_mut(), button)
            }
            TouchAction::Leave => {
                self.on_card = false;
                self.dismissed = false;
                self.tools.leave(tank.world_mut());
                Outcome::None
            }
            TouchAction::InspectAt(p) => {
                let cell = self.cell(tank, size, p);
                // Inspect without changing the active tool or brush cursor.
                let mut inspect = self.tools.clone();
                inspect.select(PaletteItem::Tool(Tool::Inspect));
                inspect.press(tank.world_mut(), Button::Primary, cell)
            }
        };
        self.sync_cursor(tank);
        match outcome {
            Outcome::Painted(n) | Outcome::Glued(n) => {
                self.stroke_cells = self.stroke_cells.saturating_add(n);
                n > 0
            }
            Outcome::Inspected(found) => {
                self.inspect(tank, found, tapped);
                false
            }
            Outcome::Caught(_) | Outcome::Dropped(_) | Outcome::Removed(_) | Outcome::Added(_) => {
                true
            }
            Outcome::None | Outcome::AddRefused { .. } | Outcome::Zoomed(_) => false,
        }
    }

    /// Handles a touch on the inspect card, which takes its whole gesture:
    /// a press turns the page (as a click does on the web), and a long
    /// press, the moves and the release do nothing. Returns whether the
    /// card took the action.
    fn card_touch(&mut self, action: TouchAction, tank: &mut Tank, size: (u32, u32)) -> bool {
        let over_card = |p: (f64, f64)| {
            tank.inspect_layout(size)
                .is_some_and(|card| card.contains(p.0, p.1))
        };
        match action {
            TouchAction::Press(Button::Primary, p) if over_card(p) => {
                let page = tank.inspect_page().turned();
                tank.set_inspect_page(page);
                self.on_card = true;
                true
            }
            TouchAction::InspectAt(p) => over_card(p),
            TouchAction::Move(_) => self.on_card,
            TouchAction::Release(Button::Primary) if self.on_card => {
                self.on_card = false;
                true
            }
            _ => false,
        }
    }

    /// Pins the inspect card to what the touch found. Tapping empty water
    /// with the Inspect tool while a card is up dismisses it instead.
    fn inspect(&mut self, tank: &mut Tank, found: Inspection, tapped: bool) {
        let world = tank.world();
        let empty_water = matches!(
            found,
            Inspection::Cell { material, .. } if world.materials().id("water") == Some(material)
        );
        if empty_water && (self.dismissed || (tapped && tank.inspected().is_some())) {
            tank.set_inspected(None);
            self.dismissed = true;
            return;
        }
        tank.set_inspected(Some(Inspected::of(found)));
    }

    pub fn hold(&mut self, world: &mut World, ticks: u32) -> bool {
        let mut changed = 0usize;
        for _ in 0..ticks {
            changed = changed.saturating_add(self.tools.hold(world));
        }
        self.stroke_cells = self.stroke_cells.saturating_add(changed);
        changed > 0
    }

    fn cell(&self, tank: &Tank, size: (u32, u32), p: (f64, f64)) -> (i64, i64) {
        let (x, y) = if tank.camera().is_some() {
            let (x, y) = tank.screen_to_grid(size, p);
            #[allow(clippy::cast_possible_truncation)] // floor selects the cell under the touch
            (x.floor() as i64, y.floor() as i64)
        } else {
            tank.layout(size).cell_at(p.0, p.1)
        };
        // As on the web, bound the work of an off-surface drag.
        let pad = i64::from(self.tools.radius()) + 1;
        let clamp = |v: i64, len: usize| {
            let len = i64::try_from(len).unwrap_or(0);
            v.clamp(-pad, len - 1 + pad)
        };
        let world = tank.world();
        (clamp(x, world.width()), clamp(y, world.height()))
    }

    fn sync_cursor(&self, tank: &mut Tank) {
        tank.set_cursor(
            self.tools
                .preview(tank.world())
                .map(|(x, y, radius)| BrushPreview {
                    cell: (x, y),
                    radius,
                }),
        );
        tank.set_device_ghost(self.tools.ghost(tank.world()));
        tank.set_ornament_ghost(self.tools.ornament_ghost(tank.world()));
        tank.set_plant_ghost(self.tools.plant_ghost(tank.world()));
        tank.set_magnifier(
            self.tools
                .magnifier()
                .map(|(x, y, zoom)| Magnifier { cell: (x, y), zoom }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TouchAction::{InspectAt, Leave, Move, Press, Release};
    use desktank_render::{InspectPage, TankConfig};
    use desktank_sim::{MaterialTable, WorldConfig};

    const SIZE: (u32, u32) = (640, 480);
    const FISH: (usize, usize) = (16, 20);
    const WATER: (usize, usize) = (50, 30);

    fn tank() -> (Tank, Brush, desktank_sim::CreatureId) {
        let mut world = World::new(
            WorldConfig {
                width: 64,
                height: 48,
                seed: 7,
                water_level: 0.9,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let guppy = world.species().id("guppy").unwrap();
        let id = world.add_creature(guppy, 16, 20).unwrap();
        let sand = world.materials().id("sand").unwrap();
        (
            Tank::new(world, TankConfig::default()),
            Brush::new(sand),
            id,
        )
    }

    /// The surface pixel at the middle of `cell`.
    fn at(tank: &Tank, cell: (usize, usize)) -> (f64, f64) {
        let layout = tank.layout(SIZE);
        let scale = f64::from(layout.scale);
        let centre = |c: usize, offset: i64| {
            #[allow(clippy::cast_precision_loss)] // small test values
            {
                offset as f64 + (c as f64 + 0.5) * scale
            }
        };
        (
            centre(cell.0, layout.offset.0),
            centre(cell.1, layout.offset.1),
        )
    }

    fn tap_cell(brush: &mut Brush, tank: &mut Tank, cell: (usize, usize)) {
        let p = at(tank, cell);
        tap(brush, tank, p);
    }

    fn tap(brush: &mut Brush, tank: &mut Tank, p: (f64, f64)) {
        brush.apply(Press(Button::Primary, p), tank, SIZE);
        brush.apply(Release(Button::Primary), tank, SIZE);
        brush.apply(Leave, tank, SIZE);
    }

    fn card_point(tank: &Tank) -> (f64, f64) {
        let card = tank.inspect_layout(SIZE).expect("a card is drawn");
        (
            f64::from(card.origin.0) + 1.0,
            f64::from(card.origin.1) + 1.0,
        )
    }

    fn inspect_tool(brush: &mut Brush, tank: &mut Tank) {
        brush.select(PaletteItem::Tool(Tool::Inspect), tank);
    }

    #[test]
    fn tapping_a_creature_with_inspect_pins_its_card() {
        let (mut tank, mut brush, fish) = tank();
        inspect_tool(&mut brush, &mut tank);
        assert_eq!(tank.inspected(), None);
        tap_cell(&mut brush, &mut tank, FISH);
        assert_eq!(tank.inspected(), Some(Inspected::Creature(fish)));
        assert_eq!(tank.inspect_page(), InspectPage::Live);
        assert!(tank.inspect_layout(SIZE).is_some());
    }

    #[test]
    fn a_long_press_pins_the_card_with_any_tool() {
        let (mut tank, mut brush, fish) = tank();
        // The pour tool stays selected, and nothing is poured.
        let before = tank.world().cell(FISH.0, FISH.1).unwrap().material;
        assert!(!brush.apply(InspectAt(at(&tank, FISH)), &mut tank, SIZE));
        assert_eq!(tank.inspected(), Some(Inspected::Creature(fish)));
        assert!(brush.tools().is_selected(PaletteItem::Material(
            tank.world().materials().id("sand").unwrap()
        )));
        assert_eq!(tank.world().cell(FISH.0, FISH.1).unwrap().material, before);
    }

    #[test]
    fn inspecting_a_cell_pins_its_card() {
        let (mut tank, mut brush, _) = tank();
        brush.apply(InspectAt(at(&tank, WATER)), &mut tank, SIZE);
        assert_eq!(
            tank.inspected(),
            Some(Inspected::Cell {
                x: WATER.0,
                y: WATER.1
            })
        );
    }

    #[test]
    fn tapping_the_card_turns_its_page_and_keeps_the_gesture() {
        let (mut tank, mut brush, fish) = tank();
        inspect_tool(&mut brush, &mut tank);
        tap_cell(&mut brush, &mut tank, FISH);
        let card = card_point(&tank);

        tap(&mut brush, &mut tank, card);
        assert_eq!(tank.inspect_page(), InspectPage::Species);
        tap(&mut brush, &mut tank, card);
        assert_eq!(tank.inspect_page(), InspectPage::Live);

        // A drag from the card is the card's too: it neither inspects what
        // it crosses nor turns the page again.
        brush.apply(Press(Button::Primary, card), &mut tank, SIZE);
        assert_eq!(tank.inspect_page(), InspectPage::Species);
        brush.apply(Move(at(&tank, WATER)), &mut tank, SIZE);
        brush.apply(Release(Button::Primary), &mut tank, SIZE);
        brush.apply(Leave, &mut tank, SIZE);
        assert_eq!(tank.inspected(), Some(Inspected::Creature(fish)));
        assert_eq!(tank.inspect_page(), InspectPage::Species);

        // A long press on the card does nothing either.
        assert!(!brush.apply(InspectAt(card), &mut tank, SIZE));
        assert_eq!(tank.inspected(), Some(Inspected::Creature(fish)));
    }

    #[test]
    fn tapping_empty_water_with_inspect_dismisses_the_card() {
        let (mut tank, mut brush, _) = tank();
        inspect_tool(&mut brush, &mut tank);
        tap_cell(&mut brush, &mut tank, FISH);
        assert!(tank.inspected().is_some());

        // The press dismisses it; dragging on over water doesn't pin it back.
        brush.apply(Press(Button::Primary, at(&tank, WATER)), &mut tank, SIZE);
        assert_eq!(tank.inspected(), None);
        brush.apply(Move(at(&tank, (52, 30))), &mut tank, SIZE);
        assert_eq!(tank.inspected(), None);
        brush.apply(Release(Button::Primary), &mut tank, SIZE);
        brush.apply(Leave, &mut tank, SIZE);
        assert_eq!(tank.inspected(), None);

        // With nothing pinned, the next tap on water inspects it.
        tap_cell(&mut brush, &mut tank, WATER);
        assert!(matches!(tank.inspected(), Some(Inspected::Cell { .. })));
    }

    #[test]
    fn a_long_press_on_water_pins_it_even_with_a_card_up() {
        let (mut tank, mut brush, _) = tank();
        inspect_tool(&mut brush, &mut tank);
        tap_cell(&mut brush, &mut tank, FISH);
        brush.apply(InspectAt(at(&tank, WATER)), &mut tank, SIZE);
        assert_eq!(
            tank.inspected(),
            Some(Inspected::Cell {
                x: WATER.0,
                y: WATER.1
            })
        );
    }

    #[test]
    fn choosing_another_tool_removes_the_card_but_reselecting_keeps_it() {
        let (mut tank, mut brush, _) = tank();
        inspect_tool(&mut brush, &mut tank);
        tap_cell(&mut brush, &mut tank, FISH);
        inspect_tool(&mut brush, &mut tank);
        assert!(tank.inspected().is_some());
        brush.select(PaletteItem::Tool(Tool::Scoop), &mut tank);
        assert_eq!(tank.inspected(), None);
    }

    #[test]
    fn the_hand_ignores_taps_and_drags_but_a_long_press_still_inspects() {
        let (mut tank, mut brush, fish) = tank();
        brush.select(PaletteItem::Tool(Tool::Hand), &mut tank);
        assert_eq!(brush.selected(), PaletteItem::Tool(Tool::Hand));
        let before = tank.world().state_hash();

        tap_cell(&mut brush, &mut tank, WATER);
        tap_cell(&mut brush, &mut tank, FISH);
        brush.apply(Press(Button::Primary, at(&tank, WATER)), &mut tank, SIZE);
        brush.apply(Move(at(&tank, (52, 30))), &mut tank, SIZE);
        assert!(!brush.apply(Release(Button::Primary), &mut tank, SIZE));
        brush.apply(Leave, &mut tank, SIZE);
        assert_eq!(tank.world().state_hash(), before);
        assert_eq!(tank.inspected(), None);
        assert_eq!(brush.tools().preview(tank.world()), None);

        // The long press inspects as with any tool, and keeps the hand.
        brush.apply(InspectAt(at(&tank, FISH)), &mut tank, SIZE);
        assert_eq!(tank.inspected(), Some(Inspected::Creature(fish)));
        assert_eq!(brush.selected(), PaletteItem::Tool(Tool::Hand));
        assert_eq!(tank.world().state_hash(), before);
    }

    #[test]
    fn a_selected_item_is_reported_for_a_material_and_a_tool() {
        let (mut tank, mut brush, _) = tank();
        let sand = tank.world().materials().id("sand").unwrap();
        assert_eq!(brush.selected(), PaletteItem::Material(sand));
        brush.select(PaletteItem::Tool(Tool::Net), &mut tank);
        assert_eq!(brush.selected(), PaletteItem::Tool(Tool::Net));
    }

    #[test]
    fn leaving_mid_stroke_ends_it_without_applying_anything_more() {
        let (mut tank, mut brush, fish) = tank();
        brush.select(PaletteItem::Tool(Tool::Net), &mut tank);
        // Pick the fish up and carry it above the water, where a release
        // would lift it out of the tank.
        brush.apply(Press(Button::Primary, at(&tank, FISH)), &mut tank, SIZE);
        brush.apply(Move(at(&tank, (16, 2))), &mut tank, SIZE);
        // A cancel arrives as a leave: the creature stays, let go in the tank.
        brush.apply(Leave, &mut tank, SIZE);
        assert!(tank.world().creature(fish).is_some());
        // The stroke is over: later moves and the stale release do nothing.
        assert!(!brush.apply(Move(at(&tank, WATER)), &mut tank, SIZE));
        assert!(!brush.apply(Release(Button::Primary), &mut tank, SIZE));
        assert!(tank.world().creature(fish).is_some());

        // A pour stroke stops pouring too.
        brush.select(
            PaletteItem::Material(tank.world().materials().id("sand").unwrap()),
            &mut tank,
        );
        brush.apply(Press(Button::Primary, at(&tank, WATER)), &mut tank, SIZE);
        brush.apply(Leave, &mut tank, SIZE);
        assert_eq!(brush.tools().preview(tank.world()), None);
        let after = tank.world().state_hash();
        assert!(!brush.hold(tank.world_mut(), 5));
        assert!(!brush.apply(Move(at(&tank, (52, 30))), &mut tank, SIZE));
        assert_eq!(tank.world().state_hash(), after);
    }

    /// Sends `event` at `ms` through a [`Touch`] that starts drags as the
    /// brush says, applying what it emits.
    fn drive(
        touch: &mut crate::touch::Touch,
        brush: &mut Brush,
        tank: &mut Tank,
        event: crate::touch::TouchEvent,
        ms: u64,
    ) {
        let start = brush.stroke_start();
        touch.handle(event, std::time::Duration::from_millis(ms), start, |a| {
            brush.apply(a, tank, SIZE);
        });
    }

    #[test]
    fn the_net_catches_the_creature_under_the_finger_as_the_drag_starts() {
        use crate::touch::{Touch, TouchEvent};
        for net in [true, false] {
            let (mut tank, mut brush, fish) = tank();
            if net {
                brush.select(PaletteItem::Tool(Tool::Net), &mut tank);
            } else {
                // A held drag, as the net's would be if it waited.
                brush.select(PaletteItem::Tool(Tool::Inspect), &mut tank);
            }
            let mut touch = Touch::default();
            let down = TouchEvent::Down {
                id: 1,
                point: at(&tank, FISH),
                density: 1.0,
            };
            drive(&mut touch, &mut brush, &mut tank, down, 0);
            let drag = TouchEvent::Move {
                id: 1,
                point: at(&tank, (FISH.0 + 2, FISH.1)),
            };
            drive(&mut touch, &mut brush, &mut tank, drag, 20);
            // The fish swims off before the hold would end.
            tank.world_mut().move_creature(fish, 40, 10);
            drive(&mut touch, &mut brush, &mut tank, TouchEvent::Tick, 100);
            let carry = TouchEvent::Move {
                id: 1,
                point: at(&tank, WATER),
            };
            drive(&mut touch, &mut brush, &mut tank, carry, 150);
            let (x, y) = tank.world().creature(fish).unwrap().cell();
            let carried = (x - 50).abs() <= 3 && (y - 30).abs() <= 3;
            assert_eq!(carried, net, "{:?}", (x, y));
            drive(&mut touch, &mut brush, &mut tank, TouchEvent::Cancel, 160);
            assert!(tank.world().creature(fish).is_some());
        }
    }

    #[test]
    fn leaving_drops_the_ghost() {
        let (mut tank, mut brush, _) = tank();
        let heater = desktank_sim::Placeable::ALL
            .into_iter()
            .find(|p| p.device().is_some())
            .unwrap();
        brush.select(PaletteItem::Tool(Tool::Place(heater)), &mut tank);
        brush.apply(Press(Button::Primary, at(&tank, WATER)), &mut tank, SIZE);
        brush.apply(Leave, &mut tank, SIZE);
        assert_eq!(brush.tools().pointer(), None);
        assert!(brush.tools().ghost(tank.world()).is_none());
    }
}
