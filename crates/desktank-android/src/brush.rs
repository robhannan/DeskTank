//! Applies recognized touches to the shared tank's tools.
// Built on the desktop for its tests only, where the host doesn't call all of it.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use desktank_render::{BrushPreview, Inspected, Magnifier, Tank};
use desktank_sim::tools::{
    Button, DEFAULT_RADIUS, Inspection, MAX_RADIUS, MIN_RADIUS, Outcome, PaletteItem, Tool, Tools,
};
use desktank_sim::{MaterialId, World};

use crate::palette_ui::SizeStep;
use crate::touch::{StrokeStart, TouchAction};

/// The brush sizes (radius, in cells) the palette's smaller and larger
/// slots step through: fine near a single cell, coarser as it grows, so a
/// few taps reach any size up to [`MAX_RADIUS`].
const SIZE_STEPS: [u32; 10] = [MIN_RADIUS, 1, 2, 3, 4, 6, 8, 12, 16, MAX_RADIUS];

/// The radius `step` takes a brush of `radius` to, within
/// [`MIN_RADIUS`]..=[`MAX_RADIUS`]: the next size on the palette's ladder
/// (a radius between two rungs, as a pinch leaves it, moves to the nearer
/// rung in that direction), or the default for a reset.
pub(crate) fn step_radius(radius: u32, step: SizeStep) -> u32 {
    match step {
        SizeStep::Smaller => SIZE_STEPS
            .into_iter()
            .rev()
            .find(|&r| r < radius)
            .unwrap_or(MIN_RADIUS),
        SizeStep::Larger => SIZE_STEPS
            .into_iter()
            .find(|&r| r > radius)
            .unwrap_or(MAX_RADIUS),
        SizeStep::Reset => DEFAULT_RADIUS,
    }
}

/// The radius a pinch gives a brush that was `base` when the fingers landed,
/// once they are `ratio` times as far apart as then. The brush is `base + 1`
/// cells wide at its edge (a radius of 0 is one cell), and it scales with
/// the spread like the picture under a pinch does, so doubling the spread
/// doubles it; the result is held to [`MIN_RADIUS`]..=[`MAX_RADIUS`], and
/// anything that isn't a positive finite ratio leaves it as it was.
pub(crate) fn pinch_radius(base: u32, ratio: f64) -> u32 {
    if !(ratio.is_finite() && ratio > 0.0) {
        return base.clamp(MIN_RADIUS, MAX_RADIUS);
    }
    let width = f64::from(base.min(MAX_RADIUS) + 1) * ratio;
    // Clamped to the brush's limits first, so the cast is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let radius = (width.round() - 1.0).clamp(f64::from(MIN_RADIUS), f64::from(MAX_RADIUS)) as u32;
    radius
}

pub struct Brush {
    tools: Tools,
    stroke_cells: usize,
    /// The finger went down on the inspect card and turned its page: the
    /// rest of the gesture is the card's, not the tool's.
    on_card: bool,
    /// The press dismissed the inspect card by tapping empty water, so
    /// dragging on over water doesn't pin a card again.
    dismissed: bool,
    /// The radius when the fingers of a pinch in progress landed.
    pinch_base: Option<u32>,
    /// The radius last handed to the shim to save ([`Brush::radius_to_save`]).
    saved_radius: u32,
}

impl Brush {
    pub fn new(sand: MaterialId) -> Self {
        Self {
            tools: Tools::new(sand),
            stroke_cells: 0,
            on_card: false,
            dismissed: false,
            pinch_base: None,
            saved_radius: DEFAULT_RADIUS,
        }
    }

    /// Takes the radius the shim saved, held to the brush's limits.
    pub fn restore_radius(&mut self, radius: u32) {
        self.set_radius(radius);
        self.saved_radius = self.tools.radius();
    }

    /// The new radius if it has changed since the last time this was asked
    /// and no pinch is under way (so one pinch is saved once, when it ends).
    pub fn radius_to_save(&mut self) -> Option<u32> {
        let radius = self.tools.radius();
        (self.pinch_base.is_none() && radius != self.saved_radius).then(|| {
            self.saved_radius = radius;
            radius
        })
    }

    /// Steps the brush size from the palette's size row. Returns whether it
    /// changed.
    pub fn step_size(&mut self, step: SizeStep) -> bool {
        self.set_radius(step_radius(self.tools.radius(), step))
    }

    fn set_radius(&mut self, radius: u32) -> bool {
        let current = i64::from(self.tools.radius());
        let wanted = i64::from(radius.clamp(MIN_RADIUS, MAX_RADIUS));
        let steps = i32::try_from(wanted - current).unwrap_or(0);
        self.tools.resize(steps)
    }

    pub fn tools(&self) -> &Tools {
        &self.tools
    }

    /// How a drag with the tool in hand starts. The net catches at once, so
    /// it takes the creature under the finger rather than wherever that
    /// creature has swum by the end of the hold; a cancel that follows only
    /// lets it go where it is ([`TouchAction::Leave`]), so the tank keeps
    /// nothing from a swipe the system claims. A placement tool shows its
    /// ghost at once and places on lift. Every other tool is held back, and a
    /// painting tool's two-finger pinch sizes its brush.
    pub fn stroke_start(&self, world: &World) -> StrokeStart {
        if self.tools.places_on_lift(world) {
            StrokeStart::Placement
        } else if self.tools.tool() == Tool::Net {
            StrokeStart::Immediate
        } else if self.tools.uses_brush(world) {
            StrokeStart::Brush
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
            TouchAction::BeginPlacement(p) => {
                self.stroke_cells = 0;
                self.pinch_base = None;
                if let Some(cell) = self.placement_cell(tank, size, p) {
                    self.tools.begin_placement(tank.world(), cell);
                }
                Outcome::None
            }
            TouchAction::MovePlacement(p) => {
                let cell = self.placement_cell(tank, size, p);
                if self.tools.move_placement(tank.world_mut(), cell) {
                    self.sync_cursor(tank);
                }
                return false;
            }
            TouchAction::Pinch { centre, ratio } => {
                self.pinch(tank, size, centre, ratio);
                return false;
            }
            TouchAction::Press(button, p) => {
                self.stroke_cells = 0;
                self.dismissed = false;
                self.pinch_base = None;
                let cell = self.cell(tank, size, p);
                self.tools.press(tank.world_mut(), button, cell)
            }
            TouchAction::Move(p) => {
                let cell = self.cell(tank, size, p);
                self.tools.moved(tank.world_mut(), cell)
            }
            TouchAction::PreviewStroke(button, p) => {
                if button == Button::Secondary || self.tools.uses_brush(tank.world()) {
                    tank.set_cursor(Some(BrushPreview {
                        cell: self.cell(tank, size, p),
                        radius: self.tools.radius(),
                    }));
                }
                return false;
            }
            TouchAction::Release(button) => {
                self.dismissed = false;
                // Only ordinary strokes contribute to the paint log.
                if !(button == Button::Primary
                    && (self.tools.is_selected(PaletteItem::Tool(Tool::Hand))
                        || self.tools.places_on_lift(tank.world())))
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
                self.pinch_base = None;
                self.tools.leave(tank.world_mut());
                Outcome::None
            }
            TouchAction::InspectAt(p) => {
                if self.tools.places_on_lift(tank.world()) {
                    return false;
                }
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

    /// Sizes the brush for a pinch, `ratio` times as wide as when it began,
    /// and shows the brush outline at its new size where the fingers are. It
    /// paints nothing: no press ever reached the tools.
    fn pinch(&mut self, tank: &mut Tank, size: (u32, u32), centre: (f64, f64), ratio: f64) {
        if !self.tools.uses_brush(tank.world()) {
            return;
        }
        let base = *self.pinch_base.get_or_insert(self.tools.radius());
        self.set_radius(pinch_radius(base, ratio));
        let cell = self.cell(tank, size, centre);
        tank.set_cursor(Some(BrushPreview {
            cell,
            radius: self.tools.radius(),
        }));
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
            TouchAction::Press(Button::Primary, p) | TouchAction::BeginPlacement(p)
                if over_card(p) =>
            {
                let page = tank.inspect_page().turned();
                tank.set_inspect_page(page);
                self.on_card = true;
                true
            }
            TouchAction::InspectAt(p) => over_card(p),
            TouchAction::Move(_) | TouchAction::MovePlacement(_) => self.on_card,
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

    fn placement_cell(&self, tank: &Tank, size: (u32, u32), p: (f64, f64)) -> Option<(i64, i64)> {
        ((0.0..f64::from(size.0)).contains(&p.0) && (0.0..f64::from(size.1)).contains(&p.1))
            .then(|| self.cell(tank, size, p))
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
    use crate::touch::{Touch, TouchEvent};
    use TouchAction::{InspectAt, Leave, Move, Press, Release};
    use desktank_render::{InspectPage, TankConfig};
    use desktank_sim::{MaterialTable, Placeable, WorldConfig};
    use std::time::Duration;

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

    #[test]
    fn canceling_a_brush_outline_keeps_the_world_intact() {
        let (mut tank, mut brush, _) = tank();
        let before = tank.world().state_hash();
        let point = at(&tank, WATER);
        assert!(!brush.apply(
            TouchAction::PreviewStroke(Button::Primary, point),
            &mut tank,
            SIZE
        ));
        assert!(!brush.apply(Leave, &mut tank, SIZE));
        assert_eq!(tank.world().state_hash(), before);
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
    fn a_long_press_pins_the_card_with_the_pour_tool() {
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

        // The long press inspects and keeps the hand.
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

    fn down(id: i32, point: (f64, f64)) -> TouchEvent {
        TouchEvent::Down {
            id,
            point,
            density: 1.0,
        }
    }

    fn send(touch: &mut Touch, brush: &mut Brush, tank: &mut Tank, event: TouchEvent) -> bool {
        let mut edited = false;
        let start = brush.stroke_start(tank.world());
        touch.handle(event, Duration::ZERO, start, |action| {
            edited |= brush.apply(action, tank, SIZE);
        });
        edited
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
        let start = brush.stroke_start(tank.world());
        touch.handle(event, std::time::Duration::from_millis(ms), start, |a| {
            brush.apply(a, tank, SIZE);
        });
    }

    #[test]
    fn the_net_catches_the_creature_under_the_finger_as_the_drag_starts() {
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
    fn device_follows_the_finger_and_places_once_at_lift() {
        let (mut tank, mut brush, _) = tank();
        let mut touch = Touch::default();
        brush.select(
            PaletteItem::Tool(Tool::Place(Placeable::Bubbler)),
            &mut tank,
        );
        let start = at(&tank, (12, 30));
        let next = at(&tank, (32, 30));
        let end = at(&tank, WATER);
        assert!(!send(&mut touch, &mut brush, &mut tank, down(1, start)));
        let (first, fits) = brush.tools().ghost(tank.world()).unwrap();
        assert!(fits);
        assert!(!send(
            &mut touch,
            &mut brush,
            &mut tank,
            TouchEvent::Move { id: 1, point: next },
        ));
        let (moved, fits) = brush.tools().ghost(tank.world()).unwrap();
        assert!(fits);
        assert_ne!(first.x, moved.x);
        assert_eq!(tank.world().devices().count(), 0);

        assert!(send(
            &mut touch,
            &mut brush,
            &mut tank,
            TouchEvent::Up { id: 1, point: end },
        ));
        let mut devices = tank.world().devices();
        assert!(devices.next().unwrap().x > moved.x);
        assert!(devices.next().is_none());
        assert!(brush.tools().ghost(tank.world()).is_none());
    }

    #[test]
    fn a_starter_piece_previews_its_shape_and_only_places_where_it_fits() {
        let (mut tank, mut brush, _) = tank();
        let mut touch = Touch::default();
        let species = tank.world().plant_species().id("hygrophila").unwrap();
        brush.select(PaletteItem::Tool(Tool::Plant(species)), &mut tank);
        let air = at(&tank, (50, 2));
        let water = at(&tank, WATER);
        let before = tank.world().state_hash();
        assert!(!send(&mut touch, &mut brush, &mut tank, down(1, air)));
        let ghost = brush.tools().plant_ghost(tank.world()).unwrap();
        assert!(!ghost.fits);
        assert_ne!(ghost.cells, []);
        assert!(!send(
            &mut touch,
            &mut brush,
            &mut tank,
            TouchEvent::Up { id: 1, point: air },
        ));
        assert_eq!(tank.world().state_hash(), before);
        assert!(brush.tools().plant_ghost(tank.world()).is_none());

        send(&mut touch, &mut brush, &mut tank, down(1, air));
        send(
            &mut touch,
            &mut brush,
            &mut tank,
            TouchEvent::Move {
                id: 1,
                point: water,
            },
        );
        let ghost = brush.tools().plant_ghost(tank.world()).unwrap();
        assert!(ghost.fits);
        assert_eq!(tank.world().state_hash(), before);
        assert!(send(
            &mut touch,
            &mut brush,
            &mut tank,
            TouchEvent::Up {
                id: 1,
                point: water
            },
        ));
        let plant = tank.world().plant_at(ghost.base.0, ghost.base.1).unwrap();
        for cell in ghost.cells {
            assert_eq!(tank.world().plant_at(cell.x, cell.y), Some(plant));
        }
    }

    #[test]
    fn cancellation_a_second_finger_and_leaving_the_tank_abandon_placement() {
        let (mut tank, mut brush, _) = tank();
        let mut touch = Touch::default();
        brush.select(
            PaletteItem::Tool(Tool::Place(Placeable::VolcanoBubbler)),
            &mut tank,
        );
        let point = at(&tank, WATER);
        let other = at(&tank, FISH);
        let before = tank.world().state_hash();
        for event in [
            TouchEvent::Cancel,
            down(2, other),
            TouchEvent::Move {
                id: 1,
                point: (-1.0, point.1),
            },
        ] {
            send(&mut touch, &mut brush, &mut tank, down(1, point));
            assert!(brush.tools().ornament_ghost(tank.world()).is_some());
            assert!(!send(&mut touch, &mut brush, &mut tank, event));
            assert!(brush.tools().ornament_ghost(tank.world()).is_none());
            assert!(!send(
                &mut touch,
                &mut brush,
                &mut tank,
                TouchEvent::Move {
                    id: 1,
                    point: other
                },
            ));
            assert!(brush.tools().ornament_ghost(tank.world()).is_none());
            for id in [2, 1] {
                assert!(!send(
                    &mut touch,
                    &mut brush,
                    &mut tank,
                    TouchEvent::Up { id, point: other },
                ));
            }
            assert_eq!(tank.world().state_hash(), before);
        }
    }

    #[test]
    fn a_pinch_maps_the_spread_to_a_radius_within_the_limits() {
        // The brush is `radius + 1` wide, scaled by how far the fingers spread.
        assert_eq!(pinch_radius(3, 1.0), 3, "no spread, no change");
        assert_eq!(pinch_radius(3, 2.0), 7);
        assert_eq!(pinch_radius(3, 0.5), 1);
        assert_eq!(pinch_radius(0, 1.0), 0);
        assert_eq!(pinch_radius(0, 4.0), 3);
        assert_eq!(pinch_radius(24, 0.5), 12);
        // Held to the shared limits.
        assert_eq!(pinch_radius(3, 1000.0), MAX_RADIUS);
        assert_eq!(pinch_radius(3, 0.001), MIN_RADIUS);
        assert_eq!(pinch_radius(1000, 1.0), MAX_RADIUS);
        // A ratio that isn't one leaves the brush as it was.
        for ratio in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(pinch_radius(5, ratio), 5, "{ratio}");
        }
        // Spreading never shrinks it.
        let mut last = 0;
        for tenth in 1..400 {
            let radius = pinch_radius(3, f64::from(tenth) / 10.0);
            assert!(radius >= last);
            last = radius;
        }
    }

    #[test]
    fn the_size_row_steps_up_and_down_a_ladder_within_the_limits() {
        use SizeStep::{Larger, Reset, Smaller};
        assert_eq!(step_radius(DEFAULT_RADIUS, Larger), 4);
        assert_eq!(step_radius(DEFAULT_RADIUS, Smaller), 2);
        assert_eq!(step_radius(5, Larger), 6, "between rungs, the next one up");
        assert_eq!(step_radius(5, Smaller), 4, "and the next one down");
        assert_eq!(step_radius(MAX_RADIUS, Larger), MAX_RADIUS);
        assert_eq!(step_radius(MIN_RADIUS, Smaller), MIN_RADIUS);
        assert_eq!(
            step_radius(500, Smaller),
            MAX_RADIUS,
            "a stale radius is brought in"
        );
        assert_eq!(step_radius(20, Reset), DEFAULT_RADIUS);
        // Every size is reachable from either end in a handful of taps.
        let (mut up, mut taps) = (MIN_RADIUS, 0);
        while up < MAX_RADIUS {
            let next = step_radius(up, Larger);
            assert!(next > up);
            (up, taps) = (next, taps + 1);
        }
        assert!(taps <= 10, "{taps}");
        let mut down = MAX_RADIUS;
        while down > MIN_RADIUS {
            let next = step_radius(down, Smaller);
            assert!(next < down);
            down = next;
        }
    }

    #[test]
    fn a_pinch_sizes_the_brush_previews_it_and_never_paints() {
        let (mut tank, mut brush, _) = tank();
        let mut touch = Touch::default();
        let before = tank.world().state_hash();
        assert_eq!(brush.stroke_start(tank.world()), StrokeStart::Brush);
        let (a, b) = (at(&tank, (20, 20)), at(&tank, (30, 20)));
        let apart = |gap: f64| (b.0 + gap, b.1);
        drive(&mut touch, &mut brush, &mut tank, down(1, a), 0);
        drive(&mut touch, &mut brush, &mut tank, down(2, b), 10);
        // The fingers end up twice as far apart as they landed.
        let start = b.0 - a.0;
        drive(
            &mut touch,
            &mut brush,
            &mut tank,
            TouchEvent::Move {
                id: 2,
                point: apart(start),
            },
            50,
        );
        let radius = brush.tools().radius();
        assert_eq!(radius, pinch_radius(DEFAULT_RADIUS, 2.0));
        // The outline follows the fingers at its new size, with nothing poured.
        let cursor = tank.cursor().expect("the brush is previewed");
        assert_eq!(cursor.radius, radius);
        assert!(radius > DEFAULT_RADIUS);
        assert_eq!(tank.world().state_hash(), before, "a pinch paints nothing");
        // Saved once, when it ends.
        assert_eq!(brush.radius_to_save(), None, "not mid-pinch");
        drive(
            &mut touch,
            &mut brush,
            &mut tank,
            TouchEvent::Up { id: 2, point: b },
            100,
        );
        drive(
            &mut touch,
            &mut brush,
            &mut tank,
            TouchEvent::Up { id: 1, point: a },
            110,
        );
        assert_eq!(brush.radius_to_save(), Some(radius));
        assert_eq!(brush.radius_to_save(), None, "only once");
        assert_eq!(
            tank.cursor(),
            None,
            "the outline goes when the fingers lift"
        );
        assert_eq!(tank.world().state_hash(), before);
        assert_eq!(brush.tools().radius(), radius);
    }

    #[test]
    fn one_finger_still_paints_at_the_pinched_size() {
        let (mut tank, mut brush, _) = tank();
        brush.restore_radius(0);
        let sand = tank.world().materials().id("sand").unwrap();
        let count = |tank: &Tank| {
            let world = tank.world();
            (0..world.height())
                .flat_map(|y| (0..world.width()).map(move |x| (x, y)))
                .filter(|&(x, y)| world.cell(x, y).is_some_and(|c| c.material == sand))
                .count()
        };
        tap_cell(&mut brush, &mut tank, WATER);
        let small = count(&tank);
        assert!(small >= 1);
        brush.restore_radius(5);
        let other = (20, 10);
        tap_cell(&mut brush, &mut tank, other);
        assert!(count(&tank) - small > small, "a bigger brush pours more");
    }

    #[test]
    fn tools_without_a_brush_ignore_a_pinch() {
        let (mut tank, mut brush, _) = tank();
        brush.select(PaletteItem::Tool(Tool::Net), &mut tank);
        let before = tank.world().state_hash();
        let pinch = TouchAction::Pinch {
            centre: at(&tank, WATER),
            ratio: 3.0,
        };
        assert!(!brush.apply(pinch, &mut tank, SIZE));
        assert_eq!(brush.tools().radius(), DEFAULT_RADIUS);
        assert_eq!(tank.cursor(), None);
        assert_eq!(tank.world().state_hash(), before);
        assert_eq!(brush.stroke_start(tank.world()), StrokeStart::Immediate);
    }

    #[test]
    fn the_saved_radius_is_held_to_the_limits_and_saved_only_when_it_changes() {
        let (_, mut brush, _) = tank();
        assert_eq!(brush.radius_to_save(), None, "the default is not news");
        brush.restore_radius(1000);
        assert_eq!(brush.tools().radius(), MAX_RADIUS);
        assert_eq!(brush.radius_to_save(), None, "restoring is not a change");
        assert!(brush.step_size(SizeStep::Smaller));
        assert_eq!(brush.radius_to_save(), Some(16));
        assert!(brush.step_size(SizeStep::Reset));
        assert_eq!(brush.radius_to_save(), Some(DEFAULT_RADIUS));
        assert!(!brush.step_size(SizeStep::Reset), "already there");
        assert_eq!(brush.radius_to_save(), None);
    }

    #[test]
    fn holding_a_placement_ghost_never_schedules_an_inspection() {
        let (mut tank, mut brush, _) = tank();
        let mut touch = Touch::default();
        brush.select(
            PaletteItem::Tool(Tool::Place(Placeable::Bubbler)),
            &mut tank,
        );
        let point = at(&tank, FISH);
        send(&mut touch, &mut brush, &mut tank, down(1, point));
        let ghost = brush.tools().ghost(tank.world()).unwrap();
        assert_eq!(touch.deadline(), None);
        touch.advance(Duration::from_secs(1), |action| {
            brush.apply(action, &mut tank, SIZE);
        });
        assert_eq!(tank.inspected(), None);
        assert_eq!(brush.tools().ghost(tank.world()), Some(ghost));
        assert_eq!(tank.world().devices().count(), 0);
    }
}
