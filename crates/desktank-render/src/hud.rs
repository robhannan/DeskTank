//! The interact overlay (SPEC §2.5): a small pixel-art palette in the top-left
//! corner and the brush outline under the pointer.
//!
//! The palette is up to four rows of slots: the top tabs (each showing its
//! category's first item), the open tab's sub-tabs (only when it has more
//! than one sub-category, each showing its first item), the open
//! sub-category's items and, under a selected multi-morph creature, its
//! colour morphs (or, under a brush tool, the brush size's smaller, current
//! and larger slots in that last row). It is a tiny RGBA image built on the CPU when the
//! selection or the open tabs change and drawn by the tank shader at an
//! integer scale, so it adds one texture and no pipeline (WebGL2-safe, SPEC
//! §3.5). Pixels outside the rows are transparent. Hosts hit-test clicks
//! with [`PaletteLayout`], which places it exactly as it is drawn.

use desktank_sim::tools::PaletteItem;
use desktank_sim::{DeviceKinds, MaterialTable, PlantSpeciesTable, SpeciesTable};

use crate::ui_size::UiSize;
use crate::{Layout, icons};

/// Palette pixels per slot side: a 16×16 face ([`crate::icons`]) in a
/// 1-pixel frame.
#[allow(clippy::cast_possible_truncation)] // 16
const SLOT: u32 = crate::icons::SIDE as u32 + 2;
/// The side of a palette slot in palette pixels, including its frame.
pub const PALETTE_SLOT_PIXELS: u32 = SLOT;
/// Palette pixels between slots and around the rows.
const GAP: u32 = 1;
/// Palette pixels per row: its leading gap and its slots.
const ROW: u32 = GAP + SLOT;
/// Most rows: tabs, sub-tabs, items and morphs.
const MAX_ROWS: u32 = 4;
/// Largest horizontal palette image: the HUD texture's size (13 slots per
/// row, four rows).
pub const MAX_SIZE: (u32, u32) = (256, MAX_ROWS * ROW + GAP);

/// Colours, sRGB.
pub(crate) const BACKGROUND: [u8; 3] = [0x0b, 0x12, 0x1c];
pub(crate) const FRAME: [u8; 3] = [0x2a, 0x36, 0x48];
pub(crate) const SELECTED: [u8; 3] = [0xf4, 0xe9, 0xc8];
pub(crate) const OPEN: [u8; 3] = [0x6f, 0xb3, 0xe0];
/// The open tab's panel: the sub-tab and item rows sit on it, and the open
/// tab opens into it (no bottom edge), so the rows read as that tab's.
pub(crate) const PANEL: [u8; 3] = [0x2b, 0x48, 0x66];
/// The open sub-tab's frame: unlike the tabs' blue, so the two rows of
/// categories don't read as one.
const SUB_OPEN: [u8; 3] = [0x7f, 0xd6, 0xb0];
pub(crate) const ICON_BG: [u8; 3] = [0x16, 0x22, 0x34];
pub(crate) const ICON_FG: [u8; 3] = [0xd8, 0xe4, 0xf0];
/// The slot a remote's D-pad is on: a ring in the gap around it, so it
/// reads apart from the selected (cream) and open (blue, mint) frames.
const FOCUS: [u8; 3] = [0xf2, 0xa8, 0x3c];

/// A selected multi-morph creature's morph row, as the host shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteMorphs {
    /// The creature species whose morph icons the row shows.
    pub species: desktank_sim::SpeciesId,
    /// Number of morphs, one slot each.
    pub count: usize,
    /// Whether a leading slot stocks the morphs in turn (automatic).
    pub cycle: bool,
    /// The picked morph, or `None` for automatic stocking.
    pub selected: Option<u8>,
}

impl PaletteMorphs {
    /// Slots in the row: the morphs, plus the automatic slot if it cycles.
    #[must_use]
    pub fn slots(&self) -> usize {
        self.count + usize::from(self.cycle)
    }

    /// The row's selected slot.
    fn framed(&self) -> Option<usize> {
        match (self.cycle, self.selected) {
            (true, None) => Some(0),
            (true, Some(m)) => Some(usize::from(m) + 1),
            (false, m) => m.map(usize::from),
        }
    }

    /// What slot `slot` shows: `None` for the automatic slot, else its
    /// morph.
    fn morph_at(&self, slot: usize) -> Option<u8> {
        let morph = slot.checked_sub(usize::from(self.cycle))?;
        Some(u8::try_from(morph).unwrap_or(u8::MAX))
    }
}

/// The palette as the host shows it: the top tabs, the open tab's
/// sub-tabs, the open sub-category's items and the selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    /// One tab per top category, left to right: the item whose face it
    /// shows (the category's first).
    pub tabs: Vec<PaletteItem>,
    /// Index of the open tab.
    pub open: usize,
    /// One sub-tab per sub-category of the open tab (its first item's
    /// face), or none when it has only one: then no sub-tab row is drawn.
    pub subs: Vec<PaletteItem>,
    /// Index of the open sub-category within the open tab.
    pub open_sub: usize,
    /// The open sub-category's items, left to right.
    pub items: Vec<PaletteItem>,
    /// The selection: its tab, its sub-category in that tab and its index
    /// there. Framed in the item row while its sub-category is open,
    /// marked on its sub-tab or tab when not.
    pub selected: Option<(usize, usize, usize)>,
    /// The selected creature's morph row, shown under the items.
    pub morphs: Option<PaletteMorphs>,
    /// The brush radius (in cells), when the selected tool paints with the
    /// brush: a row under the items with a smaller, a current-size and a
    /// larger slot ([`PaletteHit::Smaller`]). It takes the morph row's
    /// place: a selection with morphs has no brush, so a palette that
    /// has both draws only the morphs.
    pub size: Option<u32>,
    /// Whether a Settings slot (a cog) ends the tab row: for hosts that
    /// have settings of their own to open ([`PaletteHit::Settings`]).
    pub settings: bool,
    /// The slot a remote's focus is on, ringed. `None` (a pointer host)
    /// draws no ring.
    pub focus: Option<PaletteHit>,
}

impl Palette {
    /// The palette's rows and slot counts.
    #[must_use]
    pub fn shape(&self) -> PaletteShape {
        PaletteShape {
            tabs: self.tabs.len(),
            subs: self.subs.len(),
            items: self.items.len(),
            morphs: self.morphs.map_or(0, |m| m.slots()),
            size: self.size_row().is_some(),
            settings: self.settings,
        }
    }

    /// The radius the size row shows: none where the morph row has its place.
    fn size_row(&self) -> Option<u32> {
        self.size
            .filter(|_| self.morphs.is_none_or(|m| m.slots() == 0))
    }
}

/// The brush outline to draw: centre cell and radius, as
/// [`desktank_sim::tools::Tools::preview`] gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrushPreview {
    /// Centre cell.
    pub cell: (i64, i64),
    /// Radius in cells.
    pub radius: u32,
}

/// The magnified lens to draw around the pointer: centre cell and
/// magnification factor, as [`desktank_sim::tools::Tools::magnifier`] gives
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Magnifier {
    /// Centre cell.
    pub cell: (i64, i64),
    /// Magnification factor (`2`, `4`, `6`, `8`).
    pub zoom: u32,
}

/// Where the circular magnifying glass is drawn in a target, in target pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MagnifierLayout {
    /// Centre of the circular glass lens in target pixels.
    pub centre: (u32, u32),
    /// Inner glass radius in target pixels.
    pub radius: u32,
    /// Pixel-art block size for the bezel and handle, in target pixels.
    pub step: u32,
    /// Tight bounding box of the circular glass lens (for scissoring the
    /// magnified grid and sprites).
    pub lens_origin: (u32, u32),
    /// Width and height of the glass lens bounding box.
    pub lens_size: (u32, u32),
    /// Bounding box of the full magnifying glass (bezel + handle, clamped to
    /// the target) for scissoring `fs_lens_frame`.
    pub frame_origin: (u32, u32),
    /// Width and height of the full magnifying glass bounding box.
    pub frame_size: (u32, u32),
    /// Target pixels per cell inside the lens (`grid.scale * zoom`).
    pub scale: u32,
    /// Top-left of the grid in target pixels for the magnified view.
    pub offset: (i64, i64),
}

/// Smallest and largest lens diameter in target pixels (before clamping to
/// the target itself).
const MIN_LENS_SIDE: u32 = 48;
const MAX_LENS_SIDE: u32 = 440;
/// Outer bezel width in art pixels (4 px rim + 2 px drop shadow).
const BEZEL_ART_PX: u32 = 6;
/// Handle length bounds in art pixels (matches `fs_lens_frame` in `tank.wgsl`).
const MIN_HANDLE_ART_PX: u32 = 14;
const MAX_HANDLE_ART_PX: u32 = 44;
/// A UI size raises the bezel's art-pixel size only to this fraction of the
/// target's shorter side (`min_dim / 48`).
const MAX_BEZEL_DIVISOR: u32 = 48;

impl MagnifierLayout {
    /// Places a circular magnifying glass for `m` over `grid` inside `target`
    /// pixels, its bezel and handle drawn at `ui`'s step of their usual
    /// art-pixel size. Returns `None` if `target` is empty or `m.zoom <= 1`.
    #[must_use]
    pub fn fit(target: (u32, u32), grid: &Layout, m: Magnifier, ui: UiSize) -> Option<Self> {
        if target.0 == 0 || target.1 == 0 || m.zoom <= 1 {
            return None;
        }
        let min_dim = target.0.min(target.1);
        let step = if min_dim >= 900 {
            3
        } else if min_dim >= 300 {
            2
        } else {
            1
        };
        // The step grows with the UI size only while the bezel stays a small
        // part of the surface (the lens below is clamped to the rest).
        let step = ui.apply(step).min(step.max(min_dim / MAX_BEZEL_DIVISOR));
        let pad = BEZEL_ART_PX * step;
        let max_diameter = min_dim.saturating_sub(2 * pad);
        if max_diameter < 4 {
            return None;
        }
        let raw = (min_dim * 2 / 5)
            .clamp(MIN_LENS_SIDE, MAX_LENS_SIDE)
            .min(max_diameter);
        let side = raw & !1;
        let radius = side / 2;
        if radius == 0 {
            return None;
        }
        let margin = i64::from(radius + pad);
        let gs = i64::from(grid.scale);
        let target_pt = (
            grid.offset.0 + m.cell.0 * gs + gs / 2,
            grid.offset.1 + m.cell.1 * gs + gs / 2,
        );
        let cx = target_pt.0.clamp(margin, i64::from(target.0) - margin);
        let cy = target_pt.1.clamp(margin, i64::from(target.1) - margin);
        let scale = grid.scale.saturating_mul(m.zoom);
        let ms = i64::from(scale);
        let offset = (cx - m.cell.0 * ms - ms / 2, cy - m.cell.1 * ms - ms / 2);

        let r_art = radius / step;
        let handle_art = (r_art * 72 / 100).clamp(MIN_HANDLE_ART_PX, MAX_HANDLE_ART_PX);
        // Handle extends down-right at 45° from the rim; leave room for its
        // half-width and outline.
        let reach = i64::from(radius + pad + (handle_art + 8) * step);
        let fx0 = (cx - margin).clamp(0, i64::from(target.0));
        let fy0 = (cy - margin).clamp(0, i64::from(target.1));
        let fx1 = (cx + reach).clamp(0, i64::from(target.0));
        let fy1 = (cy + reach).clamp(0, i64::from(target.1));

        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0..=target
        Some(Self {
            centre: (cx as u32, cy as u32),
            radius,
            step,
            lens_origin: (
                (cx - i64::from(radius)) as u32,
                (cy - i64::from(radius)) as u32,
            ),
            lens_size: (side, side),
            frame_origin: (fx0 as u32, fy0 as u32),
            frame_size: ((fx1 - fx0) as u32, (fy1 - fy0) as u32),
            scale,
            offset,
        })
    }
}

/// What a click on the palette hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteHit {
    /// A top tab (first row).
    Tab(usize),
    /// A sub-tab of the open tab (second row, when shown).
    Sub(usize),
    /// An item of the open sub-category.
    Item(usize),
    /// A slot of the morph row (last row, when shown): the automatic slot
    /// first if the species cycles.
    Morph(usize),
    /// The size row's first slot (a minus): a smaller brush.
    Smaller,
    /// The size row's middle slot: a disc as big as the brush, which
    /// resets it.
    Brush,
    /// The size row's last slot (a plus): a larger brush.
    Larger,
    /// The Settings slot, last in the tab row, for hosts that ask for it
    /// ([`Palette::settings`]).
    Settings,
}

/// How many slots each row of a palette has, for placing it and moving a
/// remote's focus over it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaletteShape {
    /// Number of top tabs (first row).
    pub tabs: usize,
    /// Number of sub-tabs (second row; 0: no sub-tab row).
    pub subs: usize,
    /// Number of items in the open sub-category.
    pub items: usize,
    /// Number of slots in the morph row (0: no morph row).
    pub morphs: usize,
    /// Whether the brush size row ([`SIZE_SLOTS`] slots) takes the morph
    /// row's place; `morphs` is 0 then.
    pub size: bool,
    /// Whether the Settings slot ends the tab row.
    pub settings: bool,
}

/// The edges of a target that the HUD must avoid, in target pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudInsets {
    /// Left edge.
    pub left: u32,
    /// Top edge.
    pub top: u32,
    /// Right edge.
    pub right: u32,
    /// Bottom edge.
    pub bottom: u32,
}

impl HudInsets {
    /// The size available to the HUD.
    #[must_use]
    pub fn available(self, target: (u32, u32)) -> (u32, u32) {
        (
            target
                .0
                .saturating_sub(self.left)
                .saturating_sub(self.right),
            target
                .1
                .saturating_sub(self.top)
                .saturating_sub(self.bottom),
        )
    }
}

/// The axis along which a tab's slots are arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaletteOrientation {
    /// Tabs and items run across the top of the tank.
    #[default]
    Horizontal,
    /// Tabs and items run down the left side of the tank.
    Vertical,
}

impl PaletteOrientation {
    fn axes<T>(self, (x, y): (T, T)) -> (T, T) {
        match self {
            Self::Horizontal => (x, y),
            Self::Vertical => (y, x),
        }
    }
}

/// A direction a remote's D-pad moves the focus in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteDir {
    /// Toward the left edge.
    Left,
    /// Toward the right edge.
    Right,
    /// Toward the top edge.
    Up,
    /// Toward the bottom edge.
    Down,
}

impl PaletteShape {
    /// Slots in the tab row, the Settings slot included.
    fn tab_slots(&self) -> usize {
        self.tabs + usize::from(self.settings)
    }

    /// Slots in the last row, the morphs' or the size's.
    fn last_slots(&self) -> usize {
        if self.size { SIZE_SLOTS } else { self.morphs }
    }

    /// The rows drawn, top to bottom, with their slot counts (as many as
    /// fit [`MAX_SIZE`]): the tabs, the sub-tabs if any, the items and the
    /// morphs if any.
    fn rows(&self) -> Vec<(RowKind, usize)> {
        let fit = |n: usize| n.min(MAX_SLOTS);
        [
            (RowKind::Tabs, self.tab_slots()),
            (RowKind::Subs, self.subs),
            (RowKind::Items, self.items),
            (RowKind::Morphs, self.morphs),
            (RowKind::Size, if self.size { SIZE_SLOTS } else { 0 }),
        ]
        .into_iter()
        .enumerate()
        .filter(|&(i, (_, n))| i == 0 || i == 2 || n > 0)
        .map(|(_, (kind, n))| (kind, fit(n)))
        .collect()
    }

    /// The drawn row and column of `hit`, if its slot exists.
    fn locate(&self, hit: PaletteHit) -> Option<(usize, usize)> {
        let (kind, slot) = match hit {
            PaletteHit::Tab(i) => (RowKind::Tabs, i),
            PaletteHit::Settings if self.settings => (RowKind::Tabs, self.tabs),
            PaletteHit::Settings => return None,
            PaletteHit::Sub(i) => (RowKind::Subs, i),
            PaletteHit::Item(i) => (RowKind::Items, i),
            PaletteHit::Morph(i) => (RowKind::Morphs, i),
            PaletteHit::Smaller => (RowKind::Size, 0),
            PaletteHit::Brush => (RowKind::Size, 1),
            PaletteHit::Larger => (RowKind::Size, 2),
        };
        let rows = self.rows();
        let row = rows.iter().position(|&(k, _)| k == kind)?;
        (slot < rows[row].1).then_some((row, slot))
    }

    /// The slot at drawn `row` and `col`.
    fn at(&self, row: usize, col: usize) -> PaletteHit {
        match self.rows().get(row).map(|&(kind, _)| kind) {
            Some(RowKind::Tabs) if self.settings && col == self.tabs => PaletteHit::Settings,
            Some(RowKind::Tabs) | None => PaletteHit::Tab(col),
            Some(RowKind::Subs) => PaletteHit::Sub(col),
            Some(RowKind::Items) => PaletteHit::Item(col),
            Some(RowKind::Morphs) => PaletteHit::Morph(col),
            Some(RowKind::Size) => match col {
                0 => PaletteHit::Smaller,
                1 => PaletteHit::Brush,
                _ => PaletteHit::Larger,
            },
        }
    }

    /// `hit` if its slot exists, else the nearest that does: a row that is
    /// gone (a morph row when another creature is picked) falls back to the
    /// items, a column past the end to the last.
    #[must_use]
    pub fn clamp(&self, hit: PaletteHit) -> PaletteHit {
        let rows = self.rows();
        let wanted = match hit {
            PaletteHit::Tab(i) => (RowKind::Tabs, i),
            PaletteHit::Settings => (RowKind::Tabs, self.tabs),
            PaletteHit::Sub(i) => (RowKind::Subs, i),
            PaletteHit::Item(i) => (RowKind::Items, i),
            PaletteHit::Morph(i) => (RowKind::Morphs, i),
            PaletteHit::Smaller => (RowKind::Size, 0),
            PaletteHit::Brush => (RowKind::Size, 1),
            PaletteHit::Larger => (RowKind::Size, 2),
        };
        let row = rows
            .iter()
            .position(|&(k, n)| k == wanted.0 && n > 0)
            .or_else(|| rows.iter().position(|&(k, n)| k == RowKind::Items && n > 0))
            .or_else(|| rows.iter().position(|&(_, n)| n > 0));
        let Some(row) = row else {
            return PaletteHit::Tab(0);
        };
        self.at(row, wanted.1.min(rows[row].1 - 1))
    }

    /// Steps on the palette's displayed axes, keeping the slot index when
    /// moving between rows or columns where possible.
    #[must_use]
    pub fn step_in(
        &self,
        from: PaletteHit,
        dir: PaletteDir,
        orientation: PaletteOrientation,
    ) -> PaletteHit {
        let logical = match (orientation, dir) {
            (PaletteOrientation::Vertical, PaletteDir::Left) => PaletteDir::Up,
            (PaletteOrientation::Vertical, PaletteDir::Right) => PaletteDir::Down,
            (PaletteOrientation::Vertical, PaletteDir::Up) => PaletteDir::Left,
            (PaletteOrientation::Vertical, PaletteDir::Down) => PaletteDir::Right,
            (PaletteOrientation::Horizontal, dir) => dir,
        };
        self.step(from, logical)
    }

    /// Where the focus goes from `from` when the D-pad presses `dir`. Left
    /// and right stop at the row's ends; up and down stop at the first and
    /// last row and keep the column where the row has it.
    #[must_use]
    pub fn step(&self, from: PaletteHit, dir: PaletteDir) -> PaletteHit {
        let from = self.clamp(from);
        let rows = self.rows();
        let Some((row, col)) = self.locate(from) else {
            return from;
        };
        let (row, col) = match dir {
            PaletteDir::Left => (row, col.saturating_sub(1)),
            PaletteDir::Right => (row, (col + 1).min(rows[row].1 - 1)),
            PaletteDir::Up => {
                let up = row.saturating_sub(1);
                (up, col.min(rows[up].1 - 1))
            }
            PaletteDir::Down => {
                let down = (row + 1).min(rows.len() - 1);
                (down, col.min(rows[down].1 - 1))
            }
        };
        self.at(row, col)
    }
}

/// Where the palette is drawn in a target, for hit tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteLayout {
    /// Whether the slots are arranged in rows or columns.
    pub orientation: PaletteOrientation,
    /// Top-left in target pixels.
    pub origin: (u32, u32),
    /// Target pixels per palette pixel.
    pub scale: u32,
    /// Number of top tabs (first row).
    pub tabs: usize,
    /// Number of sub-tabs (second row; 0: no sub-tab row).
    pub subs: usize,
    /// Number of items in the open sub-category.
    pub items: usize,
    /// Number of slots in the morph row (0: no morph row).
    pub morphs: usize,
    /// Whether the brush size row takes the morph row's place.
    pub size: bool,
    /// Whether the Settings slot ends the tab row.
    pub settings: bool,
}

impl PaletteLayout {
    /// Palette pixels per slot side: a 16×16 face in a 1-pixel frame.
    pub const SLOT: u32 = SLOT;
    /// Palette pixels from one slot's start to the next (a slot and the
    /// gap after it), across and down; each row and column of slots has
    /// one gap pixel in front of it.
    pub const PITCH: u32 = ROW;

    /// Places a palette of `tabs` tabs, `subs` sub-tabs (0 for none),
    /// `items` items and `morphs` morph slots (0 for none) in the top-left
    /// of `target`, at the grid's cell scale (at least 2) or smaller if it
    /// wouldn't fit.
    #[must_use]
    pub fn fit(
        target: (u32, u32),
        grid: &Layout,
        tabs: usize,
        subs: usize,
        items: usize,
        morphs: usize,
    ) -> Self {
        let shape = PaletteShape {
            tabs,
            subs,
            items,
            morphs,
            size: false,
            settings: false,
        };
        Self::fit_with(target, grid, shape, 0)
    }

    /// [`PaletteLayout::fit`] for a `shape` with the Settings slot, at
    /// `preferred` target pixels per palette pixel (0: the grid's cell
    /// scale, at least 2) or the largest below it at which the palette
    /// fits the target (1 if none does).
    #[must_use]
    pub fn fit_with(
        target: (u32, u32),
        grid: &Layout,
        shape: PaletteShape,
        preferred: u32,
    ) -> Self {
        Self::fit_in(
            target,
            grid,
            shape,
            preferred,
            HudInsets::default(),
            PaletteOrientation::Horizontal,
        )
    }

    /// [`PaletteLayout::fit_with`] that also keeps room under the palette
    /// for a species card `card` pixels tall (0: none) at scale 1 and its
    /// margin, so a short surface shrinks the palette rather than lose the
    /// card ([`crate::CardLayout`] sits the card just below it).
    #[must_use]
    pub fn fit_above(
        target: (u32, u32),
        grid: &Layout,
        shape: PaletteShape,
        preferred: u32,
        card: u32,
    ) -> Self {
        Self::place(
            target,
            grid,
            shape,
            preferred,
            card,
            HudInsets::default(),
            PaletteOrientation::Horizontal,
        )
    }

    /// Fits within the HUD's safe area. A vertical palette leaves space on its
    /// right for a species card at a minimum of one target pixel per texel.
    #[must_use]
    pub fn fit_in(
        target: (u32, u32),
        grid: &Layout,
        shape: PaletteShape,
        preferred: u32,
        insets: HudInsets,
        orientation: PaletteOrientation,
    ) -> Self {
        Self::place(target, grid, shape, preferred, 0, insets, orientation)
    }

    /// The palette at `preferred` (0: the grid's cell scale, at least 2) or
    /// the largest scale below it that fits `insets`' safe area, with room
    /// for a species card: under a horizontal palette `card` pixels tall at
    /// scale 1 (0: none), beside a vertical one at most [`crate::CARD_MAX`]
    /// wide.
    pub(crate) fn place(
        target: (u32, u32),
        grid: &Layout,
        shape: PaletteShape,
        preferred: u32,
        card: u32,
        insets: HudInsets,
        orientation: PaletteOrientation,
    ) -> Self {
        let (w, h) = orientation.axes(image_size(
            shape.tab_slots(),
            shape.subs,
            shape.items,
            shape.last_slots(),
        ));
        let available = insets.available(target);
        let mut scale = if preferred > 0 {
            preferred
        } else {
            grid.scale.max(2)
        };
        let (width, below) = match orientation {
            PaletteOrientation::Horizontal => (available.0, if card > 0 { card + 2 } else { 0 }),
            PaletteOrientation::Vertical => (available.0.saturating_sub(crate::CARD_MAX.0 + 2), 0),
        };
        let fits = |scale: u32| {
            let (width, height) = (u64::from(width), u64::from(available.1));
            let (w, h, s) = (u64::from(w), u64::from(h), u64::from(scale));
            (w + 4) * s <= width
                && (h + 4) * s <= height
                && (h + 2) * s + u64::from(below) <= height
        };
        while scale > 1 && !fits(scale) {
            scale -= 1;
        }
        let scale = scale.max(1);
        Self {
            orientation,
            origin: (
                insets.left.saturating_add(2 * scale),
                insets.top.saturating_add(2 * scale),
            ),
            scale,
            tabs: shape.tabs,
            subs: shape.subs,
            items: shape.items,
            morphs: shape.morphs,
            size: shape.size,
            settings: shape.settings,
        }
    }

    /// The palette's slot counts.
    #[must_use]
    pub fn shape(&self) -> PaletteShape {
        PaletteShape {
            tabs: self.tabs,
            subs: self.subs,
            items: self.items,
            morphs: self.morphs,
            size: self.size,
            settings: self.settings,
        }
    }

    /// Size of the image's bounding box in target pixels; parts of it
    /// right of the shorter rows are transparent.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        let (w, h) = self.image_size();
        (w * self.scale, h * self.scale)
    }

    /// The image's size in palette pixels.
    pub(crate) fn image_size(&self) -> (u32, u32) {
        let shape = self.shape();
        self.orientation.axes(image_size(
            shape.tab_slots(),
            self.subs,
            self.items,
            shape.last_slots(),
        ))
    }

    /// The target-pixel centre of `hit`'s slot, if the palette has it: for
    /// hosts that tap a slot by position.
    #[must_use]
    pub fn centre_of(&self, hit: PaletteHit) -> Option<(f64, f64)> {
        let (row, col) = self.shape().locate(hit)?;
        let (x, y) = self.orientation.axes((col, row));
        let at = |origin: u32, n: usize| {
            let n = u32::try_from(n).ok()?;
            Some(
                f64::from(origin)
                    + f64::from(self.scale) * (f64::from(GAP + n * ROW) + f64::from(SLOT) / 2.0),
            )
        };
        Some((at(self.origin.0, x)?, at(self.origin.1, y)?))
    }

    /// The palette pixel under target pixel `(px, py)`, if inside the
    /// bounding box.
    fn pixel(&self, px: f64, py: f64) -> Option<(u32, u32)> {
        let (width, height) = self.image_size();
        let scale = f64::from(self.scale);
        let (x, y) = (
            (px - f64::from(self.origin.0)) / scale,
            (py - f64::from(self.origin.1)) / scale,
        );
        let inside = x >= 0.0 && y >= 0.0 && x < f64::from(width) && y < f64::from(height);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // inside the image
        inside.then_some(self.orientation.axes((x as u32, y as u32)))
    }

    /// Whether target pixel `(px, py)` is over the drawn palette (any row,
    /// not the transparent part beside a shorter one).
    #[must_use]
    pub fn contains(&self, px: f64, py: f64) -> bool {
        self.pixel(px, py).is_some_and(|(x, y)| {
            let rows = self.shape().rows();
            let row = ((y / ROW) as usize).min(rows.len() - 1);
            x < row_width(rows[row].1)
        })
    }

    /// The tab, sub-tab, item, morph or Settings slot under target pixel
    /// `(px, py)`, if any.
    #[must_use]
    pub fn hit(&self, px: f64, py: f64) -> Option<PaletteHit> {
        let (x, y) = self.pixel(px, py)?;
        let row = (y / ROW) as usize;
        let slot = usize::try_from(x.checked_sub(GAP)? / ROW).ok()?;
        let shape = self.shape();
        let rows = shape.rows();
        let within = (x - GAP) % ROW < SLOT && y % ROW >= GAP && row < rows.len();
        if !within || slot >= rows[row].1 {
            return None;
        }
        Some(shape.at(row, slot))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Tabs,
    Subs,
    Items,
    Morphs,
    Size,
}

/// Slots in the brush size row: smaller, the current size, larger.
pub const SIZE_SLOTS: usize = 3;

/// Most slots in a row: what fits [`MAX_SIZE`].
const MAX_SLOTS: usize = ((MAX_SIZE.0 - GAP) / ROW) as usize;

/// Rows drawn: tabs and items, plus a row for sub-tabs and one for morphs
/// when there are any.
fn rows(subs: usize, morphs: usize) -> u32 {
    2 + u32::from(subs > 0) + u32::from(morphs > 0)
}

/// Width in palette pixels of a row of `slots` slots, capped at
/// [`MAX_SIZE`].
fn row_width(slots: usize) -> u32 {
    let n = u32::try_from(slots).unwrap_or(u32::MAX / ROW);
    (GAP + n.saturating_mul(ROW)).min(MAX_SIZE.0)
}

/// Palette image size in palette pixels: two rows, plus one with sub-tabs
/// (`subs` > 0) and a last one with morphs or the brush size (`morphs` > 0
/// slots), as wide as the longest. `tabs` counts the slots of the tab row.
#[must_use]
pub fn image_size(tabs: usize, subs: usize, items: usize, morphs: usize) -> (u32, u32) {
    (
        row_width(tabs.max(subs).max(items).max(morphs)),
        (rows(subs, morphs) * ROW + GAP).min(MAX_SIZE.1),
    )
}

/// One row of slots as [`build`] draws it.
struct Row<'a> {
    face: Face<'a>,
    /// The slot framed as open (tabs) or selected (items).
    framed: Option<usize>,
    /// The closed slot holding the selection, marked.
    holds: Option<usize>,
    /// The frame colour of the framed slot.
    colour: [u8; 3],
    /// The row's background.
    background: [u8; 3],
    /// A Settings slot after the face's own slots.
    gear: bool,
}

/// What a row's slots show.
#[derive(Clone, Copy)]
enum Face<'a> {
    /// A palette item each.
    Items(&'a [PaletteItem]),
    /// A creature's morph icons (and the automatic slot).
    Morphs(PaletteMorphs),
    /// The brush size row for this radius: a minus, a disc and a plus.
    Size(u32),
}

impl Face<'_> {
    fn len(&self) -> usize {
        match self {
            Face::Items(items) => items.len(),
            Face::Morphs(m) => m.slots(),
            Face::Size(_) => SIZE_SLOTS,
        }
    }
}

/// The rows [`build`] draws, top to bottom.
fn palette_rows(palette: &Palette) -> Vec<Row<'_>> {
    let sel = palette.selected;
    let in_open_tab = sel.filter(|&(t, _, _)| t == palette.open);
    let in_open_sub = in_open_tab.filter(|&(_, s, _)| s == palette.open_sub);
    let mut rows = vec![Row {
        face: Face::Items(&palette.tabs),
        framed: Some(palette.open),
        holds: sel.map(|(t, _, _)| t),
        colour: OPEN,
        background: BACKGROUND,
        gear: palette.settings,
    }];
    if !palette.subs.is_empty() {
        rows.push(Row {
            face: Face::Items(&palette.subs),
            framed: Some(palette.open_sub),
            holds: in_open_tab.map(|(_, s, _)| s),
            colour: SUB_OPEN,
            background: PANEL,
            gear: false,
        });
    }
    rows.push(Row {
        face: Face::Items(&palette.items),
        framed: in_open_sub.map(|(_, _, i)| i),
        holds: None,
        colour: SELECTED,
        background: PANEL,
        gear: false,
    });
    if let Some(m) = palette.morphs.filter(|m| m.slots() > 0) {
        rows.push(Row {
            face: Face::Morphs(m),
            framed: m.framed(),
            holds: None,
            colour: SELECTED,
            background: PANEL,
            gear: false,
        });
    } else if let Some(radius) = palette.size_row() {
        rows.push(Row {
            face: Face::Size(radius),
            framed: None,
            holds: None,
            colour: SELECTED,
            background: PANEL,
            gear: false,
        });
    }
    rows
}

#[cfg(test)]
/// Draws the palette as RGBA rows (alpha 255 = drawn, 0 = transparent).
/// Slots that don't fit [`MAX_SIZE`] are left out.
#[must_use]
pub fn build(
    palette: &Palette,
    materials: &MaterialTable,
    species: &SpeciesTable,
    plants: &PlantSpeciesTable,
    devices: &DeviceKinds,
) -> (Vec<u8>, (u32, u32)) {
    build_in(
        palette,
        materials,
        species,
        plants,
        devices,
        PaletteOrientation::Horizontal,
    )
}

/// Draws the palette in display order so the tank shader can sample it the
/// same way in either orientation within Chrome 68's register limit.
pub(crate) fn build_in(
    palette: &Palette,
    materials: &MaterialTable,
    species: &SpeciesTable,
    plants: &PlantSpeciesTable,
    devices: &DeviceKinds,
    orientation: PaletteOrientation,
) -> (Vec<u8>, (u32, u32)) {
    let shape = palette.shape();
    let (w, h) = image_size(
        shape.tab_slots(),
        shape.subs,
        shape.items,
        shape.last_slots(),
    );
    let (width, height) = orientation.axes((w, h));
    let mut img = vec![0u8; (w * h * 4) as usize];
    let mut put = |x: u32, y: u32, c: [u8; 3]| {
        if x < w && y < h {
            let (x, y) = orientation.axes((x, y));
            let offset = ((y * width + x) * 4) as usize;
            img[offset..offset + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    };
    let rows = palette_rows(palette);
    let last = rows.len() - 1;
    for (
        row,
        Row {
            face,
            framed,
            holds,
            colour: frame_colour,
            background,
            gear,
        },
    ) in rows.into_iter().enumerate()
    {
        let y0 = u32::try_from(row).unwrap_or(0) * ROW;
        // The row's background, including the gap under the last row.
        let bottom = if row == last { h - y0 } else { ROW };
        for y in 0..bottom {
            for x in 0..row_width(face.len() + usize::from(gear)) {
                put(x, y0 + y, background);
            }
        }
        for i in 0..face.len() + usize::from(gear) {
            let Ok(n) = u32::try_from(i) else { break };
            let x0 = GAP + n * ROW;
            if x0 + SLOT > w {
                break;
            }
            let top = y0 + GAP;
            let frame = if framed == Some(i) {
                frame_colour
            } else {
                FRAME
            };
            for d in 0..SLOT {
                for (x, y) in [(d, 0), (d, SLOT - 1), (0, d), (SLOT - 1, d)] {
                    put(x0 + x, top + y, frame);
                }
            }
            let art = match face {
                // Past the face's own slots: the Settings slot.
                _ if i == face.len() => icons::gear(),
                Face::Items(items) => icons::item(items[i], materials, species, plants, devices),
                Face::Morphs(m) => icons::morph(species, m.species, m.morph_at(i)),
                Face::Size(radius) => icons::size(i, radius),
            };
            for y in 0..SLOT - 2 {
                for x in 0..SLOT - 2 {
                    // The face is drawn upright whichever way the palette runs.
                    let (art_x, art_y) = orientation.axes((x, y));
                    let px = art[(art_y * (SLOT - 2) + art_x) as usize];
                    put(x0 + 1 + x, top + 1 + y, px);
                }
            }
            // The open tab opens into the panel below it, where the panel
            // reaches under it.
            let under = palette.subs.len().max(palette.items.len());
            if row == 0 && framed == Some(i) && x0 + SLOT <= row_width(under) {
                for x in 1..SLOT - 1 {
                    put(x0 + x, top + SLOT - 1, PANEL);
                }
            }
            // A closed tab or sub-tab holding the selection: a mark on its
            // bottom edge.
            if framed != Some(i) && holds == Some(i) {
                for x in 3..SLOT - 3 {
                    put(x0 + x, top + SLOT - 1, SELECTED);
                }
            }
        }
    }
    // A remote's focus: a ring in the gap around the slot, so the slot's own
    // frame (open, selected) still shows.
    if let Some((row, col)) = palette.focus.and_then(|hit| shape.locate(hit)) {
        let x0 = GAP + u32::try_from(col).unwrap_or(0) * ROW;
        let y0 = u32::try_from(row).unwrap_or(0) * ROW + GAP;
        for d in 0..=SLOT + 1 {
            for (x, y) in [(d, 0), (d, SLOT + 1), (0, d), (SLOT + 1, d)] {
                put(x0 + x - 1, y0 + y - 1, FOCUS);
            }
        }
    }
    (img, (width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktank_sim::tools::Tool;

    fn grid() -> Layout {
        Layout::fit((320, 180), (1280, 720))
    }

    #[test]
    fn the_portrait_palette_transposes_slots_and_keeps_their_icons_upright() {
        let inset = HudInsets {
            left: 23,
            top: 71,
            right: 8,
            bottom: 48,
        };
        let shape = shape(9, 3, 5, 2, true);
        let target = (540, 960);
        let layout = PaletteLayout::fit_in(
            target,
            &grid(),
            shape,
            12,
            inset,
            PaletteOrientation::Vertical,
        );
        let (width, height) = layout.size();
        assert!(width < height);
        assert_eq!(
            layout.origin,
            (inset.left + 2 * layout.scale, inset.top + 2 * layout.scale)
        );
        assert!(layout.origin.1 + height <= target.1 - inset.bottom);
        let at = |hit| layout.centre_of(hit).unwrap();
        let (tab_x, tab_y) = at(PaletteHit::Tab(0));
        let (gear_x, gear_y) = at(PaletteHit::Settings);
        let (sub_x, sub_y) = at(PaletteHit::Sub(0));
        let (item_x, item_y) = at(PaletteHit::Item(0));
        let (morph_x, morph_y) = at(PaletteHit::Morph(0));
        assert!(tab_x < sub_x && sub_x < item_x && item_x < morph_x);
        assert!((tab_x - gear_x).abs() < f64::EPSILON);
        assert!(
            [sub_y, item_y, morph_y]
                .into_iter()
                .all(|y| (y - tab_y).abs() < f64::EPSILON)
        );
        assert!(gear_y > tab_y);
        assert!(!layout.contains(item_x, gear_y));
        for hit in [
            PaletteHit::Tab(0),
            PaletteHit::Sub(2),
            PaletteHit::Item(4),
            PaletteHit::Morph(1),
            PaletteHit::Settings,
        ] {
            let (x, y) = at(hit);
            assert_eq!(layout.hit(x, y), Some(hit));
        }

        let mats = MaterialTable::builtin().unwrap();
        let species = SpeciesTable::builtin_for(&mats).unwrap();
        let plants = PlantSpeciesTable::builtin_for(&mats).unwrap();
        let kinds = DeviceKinds::builtin().unwrap();
        let scoop = PaletteItem::Tool(Tool::Scoop);
        let palette = Palette {
            tabs: vec![scoop],
            items: vec![scoop; 3],
            open: 0,
            subs: vec![],
            open_sub: 0,
            selected: None,
            morphs: None,
            settings: false,
            size: None,
            focus: None,
        };
        let (horizontal, (width, height)) = build(&palette, &mats, &species, &plants, &kinds);
        let (vertical, vertical_size) = build_in(
            &palette,
            &mats,
            &species,
            &plants,
            &kinds,
            PaletteOrientation::Vertical,
        );
        assert_eq!(vertical_size, (height, width));
        let offset = |stride, x, y| ((y * stride + x) * 4) as usize;
        for y in 0..SLOT - 2 {
            for x in 0..SLOT - 2 {
                let base = GAP + 1;
                let across = offset(width, base + 2 * ROW + x, base + ROW + y);
                let down = offset(height, base + ROW + x, base + 2 * ROW + y);
                assert_eq!(horizontal[across..across + 4], vertical[down..down + 4]);
            }
        }
    }

    #[test]
    fn the_landscape_palette_moves_by_the_insets_and_fits_the_available_width() {
        let shape = shape(9, 3, 5, 0, true);
        let inset = HudInsets {
            left: 96,
            top: 11,
            right: 31,
            bottom: 8,
        };
        let target = (700, 360);
        let p = PaletteLayout::fit_in(
            target,
            &grid(),
            shape,
            12,
            inset,
            PaletteOrientation::Horizontal,
        );
        let local = PaletteLayout::fit_with(inset.available(target), &grid(), shape, 12);
        assert_eq!(p.scale, local.scale);
        assert_eq!(
            p.origin,
            (inset.left + local.origin.0, inset.top + local.origin.1)
        );
        let (x, y) = p.centre_of(PaletteHit::Item(4)).unwrap();
        assert_eq!(p.hit(x, y), Some(PaletteHit::Item(4)));
    }

    #[test]
    fn palette_sits_top_left_at_cell_scale() {
        let p = PaletteLayout::fit((1280, 720), &grid(), 9, 0, 4, 0);
        assert_eq!(p.scale, 4);
        assert_eq!(p.origin, (8, 8));
        assert_eq!(p.size(), ((1 + 9 * 19) * 4, 39 * 4));
        // A sub-tab row adds a row.
        let p = PaletteLayout::fit((1280, 720), &grid(), 7, 3, 4, 0);
        assert_eq!(p.size(), ((1 + 7 * 19) * 4, 58 * 4));
        assert_eq!(image_size(7, 3, 4, 0).1, 58);
        // A morph row adds one too; with both the palette is MAX_SIZE tall.
        assert_eq!(image_size(7, 0, 4, 5).1, 58);
        assert_eq!(image_size(7, 3, 4, 5), (row_width(7), MAX_SIZE.1));
        assert_eq!(MAX_SIZE, (256, 77));
    }

    #[test]
    fn hit_maps_pixels_to_tabs_and_items() {
        let p = PaletteLayout::fit((1280, 720), &grid(), 9, 0, 4, 0);
        // Tab 0 spans palette x 1..19, y 1..19, i.e. target 12..84 (origin
        // 8, scale 4); item 0 is the row below, palette y 20..38.
        let at = |p: f64| 8.0 + 4.0 * p;
        assert_eq!(p.hit(12.0, 12.0), Some(PaletteHit::Tab(0)));
        assert_eq!(p.hit(at(18.9), at(18.9)), Some(PaletteHit::Tab(0)));
        assert_eq!(p.hit(at(19.25), at(5.0)), None); // gap
        assert_eq!(p.hit(at(21.0), at(5.0)), Some(PaletteHit::Tab(1)));
        assert_eq!(p.hit(at(160.0), at(5.0)), Some(PaletteHit::Tab(8)));
        assert_eq!(p.hit(at(0.25), at(5.0)), None); // leading gap
        assert_eq!(p.hit(at(5.0), at(19.5)), None); // gap between the rows
        assert_eq!(p.hit(at(5.0), at(20.0)), Some(PaletteHit::Item(0)));
        assert_eq!(p.hit(at(65.0), at(25.0)), Some(PaletteHit::Item(3)));
        assert_eq!(p.hit(at(85.0), at(25.0)), None); // past the items
        assert_eq!(p.hit(at(5.0), at(38.5)), None); // bottom gap
        assert_eq!(p.hit(at(180.0), at(5.0)), None);
        assert!(p.contains(9.0, 9.0));
        assert!(!p.contains(4.0, 20.0));
        // Beside the shorter item row the tank shows through.
        assert!(p.contains(at(85.0), at(5.0)));
        assert!(!p.contains(at(85.0), at(25.0)));
    }

    #[test]
    fn hit_maps_the_sub_tab_row() {
        let p = PaletteLayout::fit((1280, 720), &grid(), 7, 3, 5, 0);
        // The centre of slot `n` across or of row `n` down.
        let row = |r: f64| 8.0 + 4.0 * (19.0 * r + 10.0);
        assert_eq!(p.hit(20.0, row(0.0)), Some(PaletteHit::Tab(0)));
        assert_eq!(p.hit(20.0, row(1.0)), Some(PaletteHit::Sub(0)));
        assert_eq!(p.hit(row(2.0), row(1.0)), Some(PaletteHit::Sub(2)));
        assert_eq!(p.hit(row(3.0), row(1.0)), None, "past the sub-tabs");
        assert_eq!(p.hit(row(3.0), row(2.0)), Some(PaletteHit::Item(3)));
        assert_eq!(p.hit(20.0, 8.0 + 4.0 * 57.5), None, "bottom gap");
        assert!(!p.contains(row(3.0), row(1.0)));
        assert!(p.contains(row(3.0), row(2.0)));
        assert!(p.contains(20.0, 8.0 + 4.0 * 57.5), "under the item row");
    }

    #[test]
    fn shrinks_to_fit_a_narrow_target() {
        let p = PaletteLayout::fit((200, 100), &Layout::fit((50, 25), (200, 100)), 9, 0, 3, 0);
        assert_eq!(p.scale, 1);
    }

    #[test]
    fn every_default_row_fits() {
        let w = desktank_sim::World::new(
            desktank_sim::WorldConfig::default(),
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let tree = desktank_sim::tools::Tools::palette_tree(&w);
        let subs = tree.iter().map(|t| t.subs.len()).max().unwrap();
        // Plants' five sub-tabs are the widest sub-tab row. Fish has four.
        assert_eq!(subs, 5);
        assert_eq!(tree.len(), 9, "nine top tabs");
        let widest = tree
            .iter()
            .flat_map(|t| &t.subs)
            .map(|s| s.items.len())
            .max()
            .unwrap();
        let n = tree.len().max(subs).max(widest);
        assert_eq!(image_size(tree.len(), subs, widest, 0).0, row_width(n));
        assert!(GAP + u32::try_from(n).unwrap() * ROW <= MAX_SIZE.0);
        // All nine tabs fit on one row, every one clickable, from the
        // window's minimum size (192 × 108) up.
        for target in [(192, 108), (320, 180), (1280, 720), (3840, 2160)] {
            let grid = Layout::fit((320, 180), target);
            let p = PaletteLayout::fit(target, &grid, tree.len(), subs, widest, 0);
            assert!(p.origin.0 + p.size().0 <= target.0, "{target:?}");
            let centre =
                |slot: u32| f64::from(p.origin.0 + p.scale * (GAP + slot * ROW + SLOT / 2));
            let y = f64::from(p.origin.1 + p.scale * (GAP + SLOT / 2));
            for (slot, n) in (0..).zip(0..tree.len()) {
                assert_eq!(
                    p.hit(centre(slot), y),
                    Some(PaletteHit::Tab(n)),
                    "{target:?}"
                );
            }
        }
    }

    #[test]
    fn image_frames_the_open_tabs_and_the_selection() {
        let kinds = DeviceKinds::builtin().unwrap();
        let mats = MaterialTable::builtin().unwrap();
        let sand = mats.id("sand").unwrap();
        let water = mats.id("water").unwrap();
        let px = |img: &[u8], w: u32, x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [img[i], img[i + 1], img[i + 2], img[i + 3]]
        };
        let species = desktank_sim::SpeciesTable::builtin_for(&mats).unwrap();
        let plants = PlantSpeciesTable::builtin_for(&mats).unwrap();
        let mut palette = Palette {
            tabs: vec![
                PaletteItem::Tool(Tool::Scoop),
                PaletteItem::Material(sand),
                PaletteItem::Material(water),
            ],
            open: 1,
            subs: Vec::new(),
            open_sub: 0,
            items: vec![PaletteItem::Material(sand), PaletteItem::Tool(Tool::Net)],
            selected: Some((1, 0, 1)),
            morphs: None,
            settings: false,
            size: None,
            focus: None,
        };
        let (img, (w, h)) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!((w, h), (58, 39));
        let rgb = |img: &[u8], x, y| {
            let p = px(img, w, x, y);
            [p[0], p[1], p[2]]
        };
        // A slot's face, its top-left at (x, y).
        let face = |img: &[u8], x: u32, y: u32| -> Vec<[u8; 3]> {
            (0..SLOT - 2)
                .flat_map(|dy| (0..SLOT - 2).map(move |dx| (dx, dy)))
                .map(|(dx, dy)| rgb(img, x + dx, y + dy))
                .collect()
        };
        let item = |i| icons::item(i, &mats, &species, &plants, &kinds).to_vec();
        assert_eq!(rgb(&img, 1, 1), FRAME, "closed tab");
        assert_eq!(rgb(&img, 20, 1), OPEN, "open tab");
        assert_eq!(
            rgb(&img, 21, 18),
            PANEL,
            "the open tab opens into the panel"
        );
        assert_eq!(rgb(&img, 20, 18), OPEN, "its corner stays");
        assert_eq!(rgb(&img, 1, 18), FRAME, "a closed tab keeps its edge");
        assert_eq!(rgb(&img, 0, 0), BACKGROUND, "the tab row");
        assert_eq!(rgb(&img, 0, 19), PANEL, "the item row is on the panel");
        assert_eq!(rgb(&img, 1, 20), FRAME);
        assert_eq!(rgb(&img, 20, 20), SELECTED, "selected item");
        assert_eq!(face(&img, 2, 21), item(PaletteItem::Material(sand)));
        assert_eq!(face(&img, 21, 21), item(PaletteItem::Tool(Tool::Net)));
        assert_eq!(face(&img, 2, 2), item(PaletteItem::Tool(Tool::Scoop)));
        // Beside the two-item row the image is transparent.
        assert_eq!(px(&img, w, 50, 25)[3], 0);
        assert_eq!(px(&img, w, 50, 5)[3], 255);

        // Another tab open: the selection marks its tab instead.
        palette.open = 2;
        let (img, _) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!(rgb(&img, 24, 18), SELECTED, "mark on the selection's tab");
        assert_eq!(rgb(&img, 20, 20), FRAME, "nothing selected here");

        // With sub-tabs: three rows, the open sub-tab framed, and the
        // selection's closed sub-tab marked.
        palette.open = 1;
        palette.subs = vec![PaletteItem::Material(sand), PaletteItem::Material(water)];
        palette.open_sub = 1;
        let (img, (w3, h3)) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!((w3, h3), (58, 58));
        assert_eq!(rgb(&img, 20, 1), OPEN, "open tab");
        assert_eq!(rgb(&img, 20, 20), SUB_OPEN, "open sub-tab, unlike a tab");
        assert_eq!(rgb(&img, 0, 19), PANEL, "the sub-tab row is on the panel");
        assert_eq!(
            rgb(&img, 5, 37),
            SELECTED,
            "mark on the selection's sub-tab"
        );
        assert_eq!(rgb(&img, 20, 39), FRAME, "selection is in another sub-tab");
        palette.open_sub = 0;
        let (img, _) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!(rgb(&img, 20, 39), SELECTED, "selected item");

        // A plant slot shows its own species.
        palette.subs.clear();
        let slot = |palette: &Palette| {
            let (img, (w, _)) = build(palette, &mats, &species, &plants, &kinds);
            (0..SLOT - 2)
                .flat_map(|y| (0..SLOT - 2).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let p = px(&img, w, GAP + 1 + x, ROW + GAP + 1 + y);
                    [p[0], p[1], p[2]]
                })
                .collect::<Vec<_>>()
        };
        for name in ["hygrophila", "java_moss"] {
            let s = PaletteItem::Tool(Tool::Plant(plants.id(name).unwrap()));
            palette.items = vec![s];
            assert_eq!(slot(&palette), item(s), "{name}");
        }
    }

    #[test]
    fn hit_maps_the_morph_row_below_the_items() {
        // Tabs, items and morphs (no sub-tabs): the morph row is the third.
        let p = PaletteLayout::fit((1280, 720), &grid(), 7, 0, 5, 6);
        assert_eq!(p.size(), ((1 + 7 * 19) * 4, 58 * 4));
        let row = |r: f64| 8.0 + 4.0 * (19.0 * r + 10.0);
        let col = row;
        assert_eq!(p.hit(col(0.0), row(1.0)), Some(PaletteHit::Item(0)));
        assert_eq!(p.hit(col(0.0), row(2.0)), Some(PaletteHit::Morph(0)));
        assert_eq!(p.hit(col(5.0), row(2.0)), Some(PaletteHit::Morph(5)));
        assert_eq!(p.hit(col(6.0), row(2.0)), None, "past the morphs");
        assert_eq!(p.hit(col(5.0), row(1.0)), None, "past the items");
        assert_eq!(p.hit(20.0, 8.0 + 4.0 * 57.5), None, "bottom gap");
        assert!(p.contains(col(5.0), row(2.0)));
        assert!(!p.contains(col(6.5), row(2.0)));
        assert!(p.contains(col(6.0), row(0.0)), "the tab row is wider");
        assert!(p.contains(20.0, 8.0 + 4.0 * 57.5), "under the morph row");

        // With sub-tabs too it is the fourth row, as tall as MAX_SIZE.
        let p = PaletteLayout::fit((1280, 720), &grid(), 7, 3, 5, 6);
        assert_eq!(p.size(), ((1 + 7 * 19) * 4, MAX_SIZE.1 * 4));
        assert_eq!(p.hit(col(0.0), row(1.0)), Some(PaletteHit::Sub(0)));
        assert_eq!(p.hit(col(4.0), row(2.0)), Some(PaletteHit::Item(4)));
        assert_eq!(p.hit(col(5.0), row(3.0)), Some(PaletteHit::Morph(5)));
        assert_eq!(p.hit(col(5.0), row(2.0)), None);
        assert_eq!(p.hit(20.0, 8.0 + 4.0 * 76.5), None, "bottom gap");
        assert!(p.contains(20.0, 8.0 + 4.0 * 76.5));
        assert!(!p.contains(col(6.5), row(3.0)));
    }

    #[test]
    fn image_draws_the_morph_row_with_and_without_the_automatic_slot() {
        let kinds = DeviceKinds::builtin().unwrap();
        let mats = MaterialTable::builtin().unwrap();
        let sand = mats.id("sand").unwrap();
        let species = desktank_sim::SpeciesTable::builtin_for(&mats).unwrap();
        let plants = PlantSpeciesTable::builtin_for(&mats).unwrap();
        let cherry = species.id("cherry_shrimp").unwrap();
        let count = species.get(cherry).unwrap().morphs.len();
        assert!(count > 2);
        let mut palette = Palette {
            tabs: vec![PaletteItem::Material(sand), PaletteItem::Material(sand)],
            open: 0,
            subs: Vec::new(),
            open_sub: 0,
            items: vec![PaletteItem::Tool(Tool::AddCreature(cherry))],
            selected: Some((0, 0, 0)),
            morphs: Some(PaletteMorphs {
                species: cherry,
                count,
                cycle: true,
                selected: None,
            }),
            settings: false,
            size: None,
            focus: None,
        };
        let rgb = |img: &[u8], w: u32, x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [img[i], img[i + 1], img[i + 2]]
        };
        let alpha = |img: &[u8], w: u32, x: u32, y: u32| img[((y * w + x) * 4 + 3) as usize];
        // The slot at `k` in the morph row (the third row) has its frame at
        // x = GAP + k * ROW and its icon inside it, from y = 2 * ROW + GAP + 1.
        let (y0, face_y0) = (2 * ROW + GAP, 2 * ROW + GAP + 1);
        let slot_x = |k: u32| GAP + k * ROW;
        let face = |img: &[u8], w: u32, k: u32| -> Vec<[u8; 3]> {
            (0..SLOT - 2)
                .flat_map(|y| (0..SLOT - 2).map(move |x| (x, y)))
                .map(|(x, y)| rgb(img, w, slot_x(k) + 1 + x, face_y0 + y))
                .collect()
        };

        // Cycling: slot 0 is the automatic icon (framed while no morph is
        // picked), slot k the morph k - 1.
        let (img, (w, h)) = build(&palette, &mats, &species, &plants, &kinds);
        let slots = u32::try_from(count).unwrap() + 1;
        assert_eq!((w, h), (row_width(count + 1), 3 * ROW + GAP));
        assert_eq!(
            rgb(&img, w, 0, 2 * ROW),
            PANEL,
            "the morph row is on the panel"
        );
        assert_eq!(rgb(&img, w, slot_x(0), y0), SELECTED, "automatic is framed");
        assert_eq!(rgb(&img, w, slot_x(1), y0), FRAME);
        let cycle_face = face(&img, w, 0);
        assert_eq!(cycle_face, icons::morph(&species, cherry, None).to_vec());
        let ink = cycle_face.iter().filter(|&&p| p != ICON_BG).count();
        assert!(ink > 32, "a drawn icon");
        for k in 1..slots {
            let want = icons::morph(&species, cherry, Some(u8::try_from(k - 1).unwrap()));
            assert_eq!(face(&img, w, k), want.to_vec(), "morph {}", k - 1);
        }
        assert_ne!(face(&img, w, 1), face(&img, w, 2), "morphs differ");
        assert_eq!(alpha(&img, w, w - 1, h - 1), 255, "the bottom gap is drawn");

        // Picking morph 1 frames the second picture slot, not the automatic.
        palette.morphs = palette.morphs.map(|m| PaletteMorphs {
            selected: Some(1),
            ..m
        });
        let (img, (w, _)) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!(rgb(&img, w, slot_x(0), y0), FRAME);
        assert_eq!(rgb(&img, w, slot_x(1), y0), FRAME);
        assert_eq!(rgb(&img, w, slot_x(2), y0), SELECTED);

        // Not cycling: slot k is morph k, and the default morph is framed.
        palette.morphs = Some(PaletteMorphs {
            species: cherry,
            count,
            cycle: false,
            selected: Some(0),
        });
        let (img, (w, h)) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!(
            (w, h),
            (row_width(palette.tabs.len().max(count)), 3 * ROW + GAP)
        );
        assert_eq!(rgb(&img, w, slot_x(0), y0), SELECTED);
        assert_eq!(rgb(&img, w, slot_x(1), y0), FRAME);
        for k in 0..u32::try_from(count).unwrap() {
            let want = icons::morph(&species, cherry, Some(u8::try_from(k).unwrap()));
            assert_eq!(face(&img, w, k), want.to_vec(), "morph {k}");
        }

        // No morph row: back to the plain palette.
        palette.morphs = None;
        let (_, size) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!(size, (row_width(2), 2 * ROW + GAP));
    }

    #[test]
    fn the_size_row_has_a_smaller_a_current_and_a_larger_slot_under_the_items() {
        let mut shape = shape(7, 0, 5, 0, false);
        shape.size = true;
        let p = PaletteLayout::fit_with((1280, 720), &grid(), shape, 0);
        assert!(p.size);
        assert_eq!(p.size(), ((1 + 7 * 19) * 4, 58 * 4));
        let row = |r: f64| 8.0 + 4.0 * (19.0 * r + 10.0);
        let col = row;
        assert_eq!(p.hit(col(0.0), row(1.0)), Some(PaletteHit::Item(0)));
        assert_eq!(p.hit(col(0.0), row(2.0)), Some(PaletteHit::Smaller));
        assert_eq!(p.hit(col(1.0), row(2.0)), Some(PaletteHit::Brush));
        assert_eq!(p.hit(col(2.0), row(2.0)), Some(PaletteHit::Larger));
        assert_eq!(p.hit(col(3.0), row(2.0)), None, "past the size slots");
        for hit in [PaletteHit::Smaller, PaletteHit::Brush, PaletteHit::Larger] {
            let (x, y) = p.centre_of(hit).unwrap();
            assert_eq!(p.hit(x, y), Some(hit));
        }
        // A palette with no size row has none of its slots.
        let plain = PaletteLayout::fit((1280, 720), &grid(), 7, 0, 5, 0);
        assert_eq!(plain.centre_of(PaletteHit::Larger), None);
        assert_eq!(
            plain.shape().clamp(PaletteHit::Larger),
            PaletteHit::Item(2),
            "a focus on a gone row falls back to the items"
        );
    }

    #[test]
    fn the_remotes_focus_moves_onto_and_along_the_size_row() {
        let mut shape = shape(7, 0, 5, 0, false);
        shape.size = true;
        let down = shape.step(PaletteHit::Item(1), PaletteDir::Down);
        assert_eq!(down, PaletteHit::Brush, "the column is kept");
        assert_eq!(shape.step(down, PaletteDir::Left), PaletteHit::Smaller);
        assert_eq!(shape.step(down, PaletteDir::Right), PaletteHit::Larger);
        assert_eq!(
            shape.step(PaletteHit::Larger, PaletteDir::Right),
            PaletteHit::Larger,
            "stops at the row's end"
        );
        assert_eq!(
            shape.step(PaletteHit::Larger, PaletteDir::Up),
            PaletteHit::Item(2)
        );
    }

    #[test]
    fn image_draws_the_size_row_and_a_morph_row_takes_its_place() {
        let kinds = DeviceKinds::builtin().unwrap();
        let mats = MaterialTable::builtin().unwrap();
        let sand = mats.id("sand").unwrap();
        let species = desktank_sim::SpeciesTable::builtin_for(&mats).unwrap();
        let plants = PlantSpeciesTable::builtin_for(&mats).unwrap();
        let mut palette = Palette {
            tabs: vec![PaletteItem::Material(sand), PaletteItem::Material(sand)],
            open: 0,
            subs: Vec::new(),
            open_sub: 0,
            items: vec![PaletteItem::Material(sand)],
            selected: Some((0, 0, 0)),
            morphs: None,
            settings: false,
            size: Some(3),
            focus: Some(PaletteHit::Larger),
        };
        let rgb = |img: &[u8], w: u32, x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [img[i], img[i + 1], img[i + 2]]
        };
        let (img, (w, h)) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!((w, h), (row_width(SIZE_SLOTS.max(2)), 3 * ROW + GAP));
        assert_eq!(rgb(&img, w, 0, 2 * ROW), PANEL, "on the panel");
        let face = |img: &[u8], k: u32| -> Vec<[u8; 3]> {
            (0..SLOT - 2)
                .flat_map(|y| (0..SLOT - 2).map(move |x| (x, y)))
                .map(|(x, y)| rgb(img, w, GAP + k * ROW + 1 + x, 2 * ROW + GAP + 1 + y))
                .collect()
        };
        assert_eq!(face(&img, 0), icons::size(0, 3).to_vec());
        assert_eq!(face(&img, 1), icons::size(1, 3).to_vec());
        assert_eq!(face(&img, 2), icons::size(2, 3).to_vec());
        assert_eq!(
            rgb(&img, w, GAP + 2 * ROW - 1, 2 * ROW + GAP),
            FOCUS,
            "the remote's ring is on the plus"
        );
        // The disc grows with the brush.
        palette.size = Some(20);
        let (img, _) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!(face(&img, 1), icons::size(1, 20).to_vec());
        assert_ne!(icons::size(1, 3), icons::size(1, 20));

        // A palette with morphs has no size row: the morphs keep their row.
        let cherry = species.id("cherry_shrimp").unwrap();
        palette.morphs = Some(PaletteMorphs {
            species: cherry,
            count: 4,
            cycle: true,
            selected: None,
        });
        palette.focus = None;
        assert!(!palette.shape().size);
        let (_, (w, h)) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!((w, h), (row_width(5), 3 * ROW + GAP));
        palette.morphs = None;
        palette.size = None;
        assert!(!palette.shape().size);
        let (_, size) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!(size, (row_width(2), 2 * ROW + GAP));
    }

    fn shape(
        tabs: usize,
        subs: usize,
        items: usize,
        morphs: usize,
        settings: bool,
    ) -> PaletteShape {
        PaletteShape {
            tabs,
            subs,
            items,
            morphs,
            settings,
            size: false,
        }
    }

    #[test]
    fn the_settings_slot_ends_the_tab_row_only_when_asked() {
        let plain = PaletteLayout::fit((1280, 720), &grid(), 9, 0, 4, 0);
        assert!(!plain.settings);
        let with = PaletteLayout::fit_with((1280, 720), &grid(), shape(9, 0, 4, 0, true), 0);
        assert_eq!(with.size(), ((1 + 10 * 19) * 4, 39 * 4));
        let tab = |n: f64| 8.0 + 4.0 * (19.0 * n + 10.0);
        let tab_row = tab(0.0);
        assert_eq!(with.hit(tab(8.0), tab_row), Some(PaletteHit::Tab(8)));
        assert_eq!(with.hit(tab(9.0), tab_row), Some(PaletteHit::Settings));
        assert_eq!(with.hit(tab(10.0), tab_row), None, "past the gear");
        assert!(with.contains(tab(9.0), tab_row));
        // Without it the same pixel is empty, and the row is a slot shorter.
        assert_eq!(plain.hit(tab(9.0), tab_row), None);
        assert!(!plain.contains(tab(9.0), tab_row));
        assert_eq!(plain.size().0 + ROW * 4, with.size().0);
        // The gear is a tab-row slot: no gear in the item row.
        assert_eq!(with.hit(tab(9.0), tab(1.0)), None);
        for hit in [
            PaletteHit::Tab(0),
            PaletteHit::Settings,
            PaletteHit::Item(3),
        ] {
            let (x, y) = with.centre_of(hit).unwrap();
            assert_eq!(with.hit(x, y), Some(hit));
        }
        assert_eq!(plain.centre_of(PaletteHit::Settings), None);
        assert_eq!(plain.centre_of(PaletteHit::Morph(0)), None);
    }

    #[test]
    fn a_preferred_scale_shrinks_to_the_target_in_both_directions() {
        let tall = (1080, 2400);
        let grid = Layout::fit((320, 180), tall);
        let s = shape(9, 0, 6, 0, true);
        // Ten tab slots are 191 palette pixels wide: 5× fits 1080.
        assert_eq!(PaletteLayout::fit_with(tall, &grid, s, 12).scale, 5);
        assert_eq!(PaletteLayout::fit_with(tall, &grid, s, 4).scale, 4);
        let p = PaletteLayout::fit_with(tall, &grid, s, 5);
        assert_eq!(p.origin, (10, 10));
        assert!(p.origin.0 + p.size().0 <= tall.0);
        // A short, wide target limits the height too: four rows are 77 px.
        let wide = (1920, 300);
        let grid = Layout::fit((320, 180), wide);
        let s = shape(9, 3, 6, 4, true);
        let p = PaletteLayout::fit_with(wide, &grid, s, 12);
        assert!(p.origin.1 + p.size().1 <= wide.1, "{p:?}");
        // Without a preference the grid's scale rules where it fits.
        let hd = Layout::fit((480, 270), (1920, 1080));
        assert_eq!(PaletteLayout::fit_with((1920, 1080), &hd, s, 0).scale, 4);
    }

    #[test]
    fn the_default_scale_shrinks_to_a_short_window() {
        // A 640×108 desktop window with a guppy's morph row: four rows are
        // 77 palette pixels, too tall for the grid's 2×, so 1× keeps the
        // morph row in the window.
        let short = (640, 108);
        let grid = Layout::fit((320, 180), short);
        let s = shape(9, 3, 6, 5, false);
        let p = PaletteLayout::fit_with(short, &grid, s, 0);
        assert_eq!(p.scale, 1);
        assert!(p.origin.1 + p.size().1 <= short.1, "{p:?}");
        for morph in 0..5 {
            let (x, y) = p.centre_of(PaletteHit::Morph(morph)).unwrap();
            assert!(x < f64::from(short.0) && y < f64::from(short.1), "{morph}");
            assert_eq!(p.hit(x, y), Some(PaletteHit::Morph(morph)));
        }
        // A taller window keeps the grid's scale.
        let tall = (640, 360);
        let grid = Layout::fit((320, 180), tall);
        assert_eq!(PaletteLayout::fit_with(tall, &grid, s, 0).scale, 2);
    }

    #[test]
    fn a_card_below_shrinks_the_palette_to_keep_it() {
        // 480×220 with three rows (58 palette pixels) and a 123-pixel card:
        // at 2× the card would start at y 124 and not fit, so 1×.
        let target = (480, 220);
        let grid = Layout::fit((320, 180), target);
        let s = shape(9, 3, 6, 0, false);
        assert_eq!(PaletteLayout::fit_with(target, &grid, s, 0).scale, 2);
        let p = PaletteLayout::fit_above(target, &grid, s, 0, 123);
        assert_eq!(p.scale, 1);
        assert!(p.origin.1 + p.size().1 + 2 + 123 <= target.1);
        // Where the card fits under the larger palette, nothing changes.
        let roomy = (480, 400);
        let grid = Layout::fit((320, 180), roomy);
        assert_eq!(PaletteLayout::fit_above(roomy, &grid, s, 0, 123).scale, 2);
    }

    #[test]
    fn focus_moves_along_rows_and_between_them_and_stops_at_the_ends() {
        use PaletteDir::{Down, Left, Right, Up};
        use PaletteHit::{Item, Morph, Settings, Sub, Tab};
        let s = shape(9, 3, 5, 6, true);
        assert_eq!(s.step(Tab(0), Left), Tab(0));
        assert_eq!(s.step(Tab(0), Right), Tab(1));
        assert_eq!(s.step(Tab(8), Right), Settings);
        assert_eq!(s.step(Settings, Right), Settings);
        assert_eq!(s.step(Settings, Left), Tab(8));
        // Down keeps the column where the next row has it, else its last.
        assert_eq!(s.step(Tab(1), Down), Sub(1));
        assert_eq!(s.step(Tab(5), Down), Sub(2));
        assert_eq!(s.step(Settings, Down), Sub(2));
        assert_eq!(s.step(Sub(2), Down), Item(2));
        assert_eq!(s.step(Item(4), Down), Morph(4));
        assert_eq!(s.step(Morph(4), Down), Morph(4), "the last row");
        assert_eq!(s.step(Item(4), Up), Sub(2));
        assert_eq!(s.step(Tab(3), Up), Tab(3), "the first row");
        assert_eq!(s.step(Morph(5), Up), Item(4));
        // Rows that aren't drawn are skipped: tabs straight to items.
        let plain = shape(9, 0, 5, 0, false);
        assert_eq!(plain.step(Tab(6), Down), Item(4));
        assert_eq!(plain.step(Item(2), Up), Tab(2));
        assert_eq!(plain.step(Tab(8), Right), Tab(8), "no gear to reach");
        // A focus whose slot is gone lands on the nearest one.
        assert_eq!(plain.clamp(Morph(2)), Item(2));
        assert_eq!(plain.clamp(Settings), Tab(8));
        assert_eq!(plain.clamp(Sub(1)), Item(1));
        assert_eq!(plain.clamp(Item(40)), Item(4));
        assert_eq!(s.clamp(Item(2)), Item(2));
    }

    #[test]
    fn focus_never_leaves_the_slots_that_fit_the_hud_texture() {
        // 40 items: only the 13 that fit are drawn, so only those focus.
        let s = shape(9, 0, 40, 0, true);
        let mut at = PaletteHit::Item(0);
        for _ in 0..40 {
            at = s.step(at, PaletteDir::Right);
        }
        assert_eq!(at, PaletteHit::Item(12));
        assert_eq!(
            s.step(PaletteHit::Item(30), PaletteDir::Left),
            PaletteHit::Item(11)
        );
    }

    #[test]
    fn image_rings_the_focused_slot_and_draws_the_gear_only_when_asked() {
        let kinds = DeviceKinds::builtin().unwrap();
        let mats = MaterialTable::builtin().unwrap();
        let sand = mats.id("sand").unwrap();
        let species = desktank_sim::SpeciesTable::builtin_for(&mats).unwrap();
        let plants = PlantSpeciesTable::builtin_for(&mats).unwrap();
        let mut palette = Palette {
            tabs: vec![PaletteItem::Material(sand); 3],
            open: 1,
            subs: Vec::new(),
            open_sub: 0,
            items: vec![PaletteItem::Material(sand); 2],
            selected: Some((1, 0, 1)),
            morphs: None,
            settings: false,
            size: None,
            focus: None,
        };
        let rgb = |img: &[u8], w: u32, x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [img[i], img[i + 1], img[i + 2]]
        };
        let (plain, (w, h)) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!((w, h), (58, 39));

        // The gear adds a slot to the tab row, in the icon colours.
        palette.settings = true;
        let (img, (w, h)) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!((w, h), (77, 39));
        let gear_x = GAP + 3 * ROW;
        assert_eq!(rgb(&img, w, gear_x, 1), FRAME, "its frame");
        let face_side = SLOT - 2;
        let gear: Vec<_> = (0..face_side)
            .flat_map(|y| (0..face_side).map(move |x| (x, y)))
            .map(|(x, y)| rgb(&img, w, gear_x + 1 + x, 2 + y))
            .collect();
        assert_eq!(gear, icons::gear().to_vec());

        // Focus: a ring of FOCUS in the gap around the slot, and nothing
        // else changes; the open tab keeps its own frame under it.
        let unfocused = img.clone();
        palette.focus = Some(PaletteHit::Tab(1));
        let (img, _) = build(&palette, &mats, &species, &plants, &kinds);
        let x0 = GAP + ROW;
        assert_eq!(
            rgb(&img, w, x0 - 1, 0),
            FOCUS,
            "top-left corner of the ring"
        );
        assert_eq!(
            rgb(&img, w, x0 + SLOT, SLOT + 1),
            FOCUS,
            "bottom-right corner"
        );
        assert_eq!(rgb(&img, w, x0 + 4, 0), FOCUS, "above");
        assert_eq!(rgb(&img, w, x0 - 1, 5), FOCUS, "left");
        assert_eq!(rgb(&img, w, x0, 1), OPEN, "the open tab's frame stays");
        let changed = (0..w * h)
            .filter(|&i| img[(i * 4) as usize..][..4] != unfocused[(i * 4) as usize..][..4])
            .count();
        assert_eq!(
            u32::try_from(changed).unwrap(),
            4 * (SLOT + 1),
            "only the ring changed"
        );

        // A ring on the last row's slot and on the gear stays in the image.
        for hit in [
            PaletteHit::Item(1),
            PaletteHit::Settings,
            PaletteHit::Tab(0),
        ] {
            palette.focus = Some(hit);
            let (img, size) = build(&palette, &mats, &species, &plants, &kinds);
            assert_eq!(size, (w, h));
            assert!(img.chunks(4).any(|p| p[..3] == FOCUS));
        }
        // Focus on a slot that isn't there draws nothing.
        palette.focus = Some(PaletteHit::Morph(0));
        let (img, _) = build(&palette, &mats, &species, &plants, &kinds);
        assert_eq!(img, unfocused);
        palette.settings = false;
        palette.focus = None;
        assert_eq!(build(&palette, &mats, &species, &plants, &kinds).0, plain);
    }

    #[test]
    fn magnifier_layout_centres_cell_and_clamps_to_target() {
        let g = grid(); // 320×180 at scale 4 in 1280×720
        assert_eq!(
            MagnifierLayout::fit(
                (1280, 720),
                &g,
                Magnifier {
                    cell: (160, 90),
                    zoom: 1
                },
                UiSize::Normal
            ),
            None
        );
        assert_eq!(
            MagnifierLayout::fit(
                (0, 720),
                &g,
                Magnifier {
                    cell: (160, 90),
                    zoom: 2
                },
                UiSize::Normal
            ),
            None
        );

        // Centred in the middle of the tank.
        let m = MagnifierLayout::fit(
            (1280, 720),
            &g,
            Magnifier {
                cell: (160, 90),
                zoom: 2,
            },
            UiSize::Normal,
        )
        .unwrap();
        assert_eq!(m.lens_size, (288, 288));
        assert_eq!(m.radius, 144);
        assert_eq!(m.scale, 8);
        assert!(m.lens_origin.0 + m.lens_size.0 <= 1280);
        assert!(m.lens_origin.1 + m.lens_size.1 <= 720);
        assert!(m.frame_origin.0 + m.frame_size.0 <= 1280);
        assert!(m.frame_origin.1 + m.frame_size.1 <= 720);
        // The lens centre maps to the exact centre of cell (160, 90).
        let cx = i64::from(m.centre.0);
        let cy = i64::from(m.centre.1);
        assert_eq!((cx - m.offset.0) / i64::from(m.scale), 160);
        assert_eq!((cy - m.offset.1) / i64::from(m.scale), 90);
        // Even scale means exact half-cell alignment.
        assert_eq!(
            (cx - m.offset.0) % i64::from(m.scale),
            i64::from(m.scale / 2)
        );

        // Near the top-left corner: rim stays inside the target while still
        // centring cell (1, 1) at the lens centre.
        let corner = MagnifierLayout::fit(
            (1280, 720),
            &g,
            Magnifier {
                cell: (1, 1),
                zoom: 4,
            },
            UiSize::Normal,
        )
        .unwrap();
        assert_eq!(corner.frame_origin, (0, 0));
        assert_eq!(corner.scale, 16);
        let ccx = i64::from(corner.centre.0);
        let ccy = i64::from(corner.centre.1);
        assert_eq!((ccx - corner.offset.0) / i64::from(corner.scale), 1);
        assert_eq!((ccy - corner.offset.1) / i64::from(corner.scale), 1);

        // Near the bottom-right corner: lens and frame stay inside target bounds.
        let br = MagnifierLayout::fit(
            (1280, 720),
            &g,
            Magnifier {
                cell: (319, 179),
                zoom: 8,
            },
            UiSize::Normal,
        )
        .unwrap();
        assert!(br.lens_origin.0 + br.lens_size.0 <= 1280);
        assert!(br.lens_origin.1 + br.lens_size.1 <= 720);
        assert!(br.frame_origin.0 + br.frame_size.0 <= 1280);
        assert!(br.frame_origin.1 + br.frame_size.1 <= 720);
        assert_eq!(br.scale, 32);
    }

    #[test]
    fn each_ui_size_steps_the_magnifier_bezel() {
        let lens = |target: (u32, u32), ui| {
            let grid = Layout::fit((320, 180), target);
            MagnifierLayout::fit(
                target,
                &grid,
                Magnifier {
                    cell: (160, 90),
                    zoom: 2,
                },
                ui,
            )
            .unwrap()
        };
        // 1280×720 draws the bezel at 2 target pixels per art pixel, 1920×1080
        // at 3.
        assert_eq!(
            UiSize::ALL.map(|ui| lens((1280, 720), ui).step),
            [2, 2, 3, 4]
        );
        assert_eq!(
            UiSize::ALL.map(|ui| lens((1920, 1080), ui).step),
            [2, 3, 5, 6]
        );
        // The glass itself and the zoom do not change.
        for target in [(1280, 720), (1920, 1080)] {
            let normal = lens(target, UiSize::Normal);
            for ui in UiSize::ALL {
                let l = lens(target, ui);
                assert_eq!((l.radius, l.scale), (normal.radius, normal.scale), "{ui:?}");
            }
        }
    }

    #[test]
    fn a_larger_ui_size_keeps_the_magnifier_on_a_small_surface() {
        // A 60-pixel target has no room to grow its bezel; a phone's can
        // grow a little, and the frame stays inside the target.
        for (target, most) in [((60, 60), 1), ((200, 150), 3), ((360, 640), 7)] {
            let grid = Layout::fit((30, 30), target);
            for ui in UiSize::ALL {
                let Some(l) = MagnifierLayout::fit(
                    target,
                    &grid,
                    Magnifier {
                        cell: (15, 15),
                        zoom: 2,
                    },
                    ui,
                ) else {
                    continue;
                };
                assert!(l.step <= most, "{target:?} {ui:?} step {}", l.step);
                assert!(l.lens_origin.0 + l.lens_size.0 <= target.0);
                assert!(l.lens_origin.1 + l.lens_size.1 <= target.1);
                assert!(l.frame_origin.0 + l.frame_size.0 <= target.0);
                assert!(l.frame_origin.1 + l.frame_size.1 <= target.1);
            }
        }
    }
}
