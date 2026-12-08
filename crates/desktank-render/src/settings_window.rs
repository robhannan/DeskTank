//! Host-supplied settings drawn in the same pixel art as the tank's HUD.

use std::ops::Range;
use std::sync::Arc;

use crate::card::{CARD_MAX, CardLayout};
use crate::font;
use crate::hud::{BACKGROUND, FRAME, ICON_BG, ICON_FG, OPEN, PANEL, SELECTED};

const MARGIN: u32 = 6;
const MIN_WIDTH: u32 = 56;
const TITLE_HEIGHT: u32 = 19;
const FOOT: u32 = 6;
const LINE: u32 = 12;
const LEFT: u32 = 10;
const RIGHT: u32 = 21;
const TRACK: u32 = 13;

/// A complete view of the window. For a confirmation, supply a message
/// ([`SettingsRowKind::Text`]) and two button rows.
#[derive(Debug, PartialEq, Eq)]
pub struct SettingsContent {
    /// The window's title.
    pub title: String,
    /// Rows in display and focus order.
    pub rows: Vec<SettingsRow>,
}

/// One row of the settings window.
#[derive(Debug, PartialEq, Eq)]
pub struct SettingsRow {
    /// A stable, unique key within the view, used for focus and events.
    pub key: String,
    /// The label or paragraph to display.
    pub label: String,
    /// How the row looks and responds to input.
    pub kind: SettingsRowKind,
}

/// The window can display passive information and interactive settings.
#[derive(Debug, PartialEq, Eq)]
pub enum SettingsRowKind {
    /// A section heading.
    Heading,
    /// A switch and its state.
    Toggle(bool),
    /// A setting with a host-supplied value label.
    Choice(String),
    /// An action.
    Button,
    /// A wrapped paragraph, with the same fixed-width glyphs as other rows.
    Text,
}

impl SettingsRowKind {
    fn focusable(&self) -> bool {
        !matches!(self, Self::Heading | Self::Text)
    }
}

/// Navigation and actions in a settings window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsKey {
    /// Previous focusable row.
    Up,
    /// Next focusable row.
    Down,
    /// Previous value of the focused choice.
    Left,
    /// Next value of the focused choice.
    Right,
    /// Activate the focused row.
    Select,
    /// Request to close the window.
    Back,
}

/// An input result for the host to apply. The host owns the values and can
/// send the updated view back to the window.
#[derive(Debug, PartialEq, Eq)]
pub enum SettingsEvent {
    /// No host action, including a focus or scroll change.
    None,
    /// A toggle's key and requested on/off value.
    Toggled(String, bool),
    /// A choice's key and requested step (-1 or +1).
    ChoiceStep(String, i8),
    /// A button's key.
    Pressed(String),
    /// Back or a tap outside the window.
    Closed,
}

/// A fitted settings image. Cloning a frame shares its pixels, and an
/// unchanged window reuses the same image across frames.
#[derive(Clone, Debug)]
pub struct SettingsFrame {
    pub(crate) layout: CardLayout,
    pub(crate) pixels: Arc<[u8]>,
}

impl SettingsFrame {
    /// The placement and integer scale in surface pixels.
    #[must_use]
    pub fn layout(&self) -> CardLayout {
        self.layout
    }
}

/// The window's content, focus and viewport. It has no platform input or
/// preferences of its own.
pub struct SettingsWindow {
    content: SettingsContent,
    focus: Option<usize>,
    target: (u32, u32),
    offset: (u32, u32),
    view: Option<View>,
    pixels: Option<Arc<[u8]>>,
}

impl SettingsWindow {
    /// Creates a window focused on its first interactive row.
    #[must_use]
    pub fn new(content: SettingsContent) -> Self {
        let focus = find_focus(&content, |_| true);
        Self {
            content,
            focus,
            target: (0, 0),
            offset: (0, 0),
            view: None,
            pixels: None,
        }
    }

    /// The key of the focused row, if any row can take focus.
    #[must_use]
    pub fn focused_key(&self) -> Option<&str> {
        self.focus.map(|i| self.content.rows[i].key.as_str())
    }

    /// Updates the view, keeping focus by row key if it is still interactive.
    pub fn update(&mut self, content: SettingsContent) {
        if self.content == content {
            return;
        }
        let key = self.focus.map(|i| &self.content.rows[i].key);
        let kept = find_focus(&content, |r| Some(&r.key) == key);
        self.focus = kept.or_else(|| find_focus(&content, |_| true));
        let old_start = self.view.as_ref().map_or(0, |view| view.start);
        self.content = content;
        self.view = View::fit(self.target, &self.content);
        if kept.is_some()
            && let Some(view) = &mut self.view
        {
            view.set_start(old_start);
        }
        self.reveal_focus();
        self.pixels = None;
    }

    /// Fits the window to the surface. A change in position or integer scale
    /// alone can keep the existing image.
    pub fn fit(&mut self, target: (u32, u32)) {
        self.fit_in(target, crate::HudInsets::default());
    }

    /// Fits to the available area inside the surface's insets.
    pub fn fit_in(&mut self, target: (u32, u32), insets: crate::HudInsets) {
        self.offset = (insets.left, insets.top);
        let target = insets.available(target);
        if self.target == target {
            return;
        }
        self.target = target;
        let Some(bounds) = Bounds::fit(target) else {
            self.view = None;
            self.pixels = None;
            return;
        };
        if let Some(view) = &mut self.view
            && view.bounds.width == bounds.width
            && view.visible == view.lines.min(bounds.lines)
        {
            view.bounds = bounds;
            return;
        }
        self.view = Some(View::new(bounds, &self.content));
        self.reveal_focus();
        self.pixels = None;
    }

    /// Returns the window to draw, building its image if the contents,
    /// focus or viewport changed. Tiny surfaces may have no room for it.
    pub fn frame(&mut self, target: (u32, u32)) -> Option<SettingsFrame> {
        self.frame_in(target, crate::HudInsets::default())
    }

    /// Returns the frame positioned inside the surface's insets.
    pub fn frame_in(
        &mut self,
        target: (u32, u32),
        insets: crate::HudInsets,
    ) -> Option<SettingsFrame> {
        self.fit_in(target, insets);
        let view = self.view.as_ref()?;
        let pixels = self
            .pixels
            .get_or_insert_with(|| view.paint(&self.content, self.focus).into());
        let mut layout = view.layout();
        layout.origin.0 += self.offset.0;
        layout.origin.1 += self.offset.1;
        Some(SettingsFrame {
            layout,
            pixels: Arc::clone(pixels),
        })
    }

    /// Handles one key. A closing event asks the host to remove the window.
    pub fn key(&mut self, key: SettingsKey) -> SettingsEvent {
        match key {
            SettingsKey::Up | SettingsKey::Down => {
                self.navigate(key == SettingsKey::Down);
                SettingsEvent::None
            }
            SettingsKey::Back => SettingsEvent::Closed,
            SettingsKey::Left | SettingsKey::Right | SettingsKey::Select => {
                let Some(i) = self.focus else {
                    return SettingsEvent::None;
                };
                if self.view.as_ref().is_some_and(|view| {
                    let lines = &view.rows[i].lines;
                    lines.end <= view.start || lines.start >= view.start + view.visible
                }) {
                    self.reveal_focus();
                    return SettingsEvent::None;
                }
                match key {
                    SettingsKey::Left => self.step(i, -1),
                    SettingsKey::Right => self.step(i, 1),
                    _ => self.activate(i),
                }
            }
        }
    }

    /// Whether a drag can begin at this surface position in the list body.
    #[must_use]
    pub fn can_drag(&self, x: f64, y: f64) -> bool {
        self.view.as_ref().is_some_and(|view| {
            view.lines > view.visible && matches!(self.hit(view, x, y), Hit::Row(_))
        })
    }

    /// Scrolls by a signed distance in surface pixels. Positive moves toward
    /// the end. Keep partial lines across samples, clamping the position at
    /// either edge so a drag can reverse immediately.
    pub fn drag_by(&mut self, pixels: f64) {
        if let Some(view) = &mut self.view {
            let lines = pixels / (f64::from(view.bounds.scale) * f64::from(LINE));
            view.drag_start =
                (view.drag_start + lines).clamp(0.0, f64::from(view.lines - view.visible));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let start = view.drag_start.round() as u32;
            if start != std::mem::replace(&mut view.start, start) {
                self.pixels = None;
            }
        }
    }

    /// Handles a tap in surface pixels, using the most recent fit.
    pub fn tap(&mut self, x: f64, y: f64) -> SettingsEvent {
        let Some(view) = &self.view else {
            return SettingsEvent::None;
        };
        match self.hit(view, x, y) {
            Hit::Outside => SettingsEvent::Closed,
            Hit::Row(i) if self.content.rows[i].kind.focusable() => {
                self.set_focus(i);
                self.activate(i)
            }
            Hit::Scroll(down) => {
                self.scroll(down);
                SettingsEvent::None
            }
            Hit::Row(_) | Hit::Frame => SettingsEvent::None,
        }
    }

    fn hit(&self, view: &View, x: f64, y: f64) -> Hit {
        view.hit(x - f64::from(self.offset.0), y - f64::from(self.offset.1))
    }

    fn activate(&self, i: usize) -> SettingsEvent {
        let row = &self.content.rows[i];
        match row.kind {
            SettingsRowKind::Toggle(on) => SettingsEvent::Toggled(row.key.clone(), !on),
            SettingsRowKind::Choice(_) => self.step(i, 1),
            SettingsRowKind::Button => SettingsEvent::Pressed(row.key.clone()),
            SettingsRowKind::Heading | SettingsRowKind::Text => SettingsEvent::None,
        }
    }

    fn step(&self, i: usize, by: i8) -> SettingsEvent {
        let row = &self.content.rows[i];
        match row.kind {
            SettingsRowKind::Choice(_) => SettingsEvent::ChoiceStep(row.key.clone(), by),
            // Left turns a toggle off and Right turns it on.
            SettingsRowKind::Toggle(on) if on != (by > 0) => {
                SettingsEvent::Toggled(row.key.clone(), by > 0)
            }
            _ => SettingsEvent::None,
        }
    }

    fn navigate(&mut self, down: bool) {
        let rows = &self.content.rows;
        let Some(i) = self.focus else {
            self.scroll(down);
            return;
        };
        let focusable = |row: &SettingsRow| row.kind.focusable();
        let next = if down {
            rows[i + 1..].iter().position(focusable).map(|n| i + 1 + n)
        } else {
            rows[..i].iter().rposition(focusable)
        };
        if let Some(next) = next {
            // Page through any long run of information between controls.
            if self.view.as_ref().is_some_and(|view| {
                let row = &view.rows[next].lines;
                if down {
                    row.start >= view.start + 2 * view.visible
                } else {
                    row.end.saturating_add(view.visible) <= view.start
                }
            }) && self.scroll(down)
            {
                return;
            }
            self.set_focus(next);
        } else if !self.scroll(down) {
            // At either end, let the user read any remaining passive
            // text before wrapping focus to the opposite end.
            let rows = &self.content.rows;
            let wrapped = if down {
                rows.iter().position(focusable)
            } else {
                rows.iter().rposition(focusable)
            };
            if let Some(wrapped) = wrapped {
                self.set_focus(wrapped);
            }
        }
    }

    fn set_focus(&mut self, i: usize) {
        if self.focus != Some(i) {
            self.focus = Some(i);
            self.pixels = None;
        }
        self.reveal_focus();
    }

    fn reveal_focus(&mut self) {
        if let (Some(view), Some(focus)) = (&mut self.view, self.focus) {
            let row = &view.rows[focus].lines;
            let start = if row.end > view.start + view.visible {
                row.end - view.visible
            } else {
                view.start
            };
            if view.set_start(start.min(row.start)) {
                self.pixels = None;
            }
        }
    }

    fn scroll(&mut self, down: bool) -> bool {
        let Some(view) = &mut self.view else {
            return false;
        };
        let page = view.visible.saturating_sub(1).max(1);
        let start = if down {
            view.start + page
        } else {
            view.start.saturating_sub(page)
        };
        let changed = view.set_start(start);
        if changed {
            self.pixels = None;
        }
        changed
    }
}

fn find_focus(content: &SettingsContent, accepts: impl Fn(&SettingsRow) -> bool) -> Option<usize> {
    content
        .rows
        .iter()
        .position(|r| r.kind.focusable() && accepts(r))
}

#[derive(Clone, Copy)]
struct Bounds {
    target: (u32, u32),
    width: u32,
    scale: u32,
    lines: u32,
}

impl Bounds {
    fn fit(target: (u32, u32)) -> Option<Self> {
        let (w, h) = target;
        // Size the font off the short edge, with room for a full-width
        // window on phones. A narrower surface at 1x wraps more of the text.
        let scale = (w / (CARD_MAX.0 + 2 * MARGIN)).min(w.min(h) / 156).max(1);
        let width = (w / scale).saturating_sub(2 * MARGIN).min(CARD_MAX.0);
        let height = (h / scale).saturating_sub(2 * MARGIN).min(CARD_MAX.1);
        let lines = height.saturating_sub(TITLE_HEIGHT + FOOT) / LINE;
        (width >= MIN_WIDTH && lines > 0).then_some(Self {
            target,
            width,
            scale,
            lines,
        })
    }
}

struct RowLayout {
    lines: Range<u32>,
    label: Vec<String>,
    value: Vec<String>,
}

struct View {
    bounds: Bounds,
    rows: Vec<RowLayout>,
    /// Total, first visible, and number of visible lines in the body.
    lines: u32,
    start: u32,
    drag_start: f64,
    visible: u32,
}

#[derive(Debug, PartialEq, Eq)]
enum Hit {
    Outside,
    Frame,
    Row(usize),
    Scroll(bool),
}

impl View {
    fn fit(target: (u32, u32), content: &SettingsContent) -> Option<Self> {
        Some(Self::new(Bounds::fit(target)?, content))
    }

    fn new(bounds: Bounds, content: &SettingsContent) -> Self {
        let inner = bounds.width - LEFT - RIGHT;
        let mut lines: u32 = 0;
        let rows = content
            .rows
            .iter()
            .map(|row| {
                let (label_width, value) = match &row.kind {
                    SettingsRowKind::Choice(value) => {
                        let label_width = inner * 3 / 5;
                        (label_width, font::wrap(value, inner - label_width - 3))
                    }
                    SettingsRowKind::Toggle(_) => (inner.saturating_sub(14), Vec::new()),
                    _ => (inner, Vec::new()),
                };
                let label = font::wrap(&row.label, label_width);
                let height = u32::try_from(label.len().max(value.len()).max(1)).unwrap_or(u32::MAX);
                let end = lines.saturating_add(height);
                let row = RowLayout {
                    lines: lines..end,
                    label,
                    value,
                };
                lines = end;
                row
            })
            .collect();
        let lines = lines.max(1);
        Self {
            bounds,
            rows,
            lines,
            start: 0,
            drag_start: 0.0,
            visible: lines.min(bounds.lines),
        }
    }

    fn layout(&self) -> CardLayout {
        let Bounds {
            target,
            width,
            scale,
            ..
        } = self.bounds;
        let height = TITLE_HEIGHT + self.visible * LINE + FOOT;
        CardLayout {
            origin: (
                (target.0 - width * scale) / 2,
                (target.1 - height * scale) / 2,
            ),
            scale,
            image: (width, height),
        }
    }

    fn set_start(&mut self, start: u32) -> bool {
        let start = start.min(self.lines - self.visible);
        self.drag_start = f64::from(start);
        start != std::mem::replace(&mut self.start, start)
    }

    fn hit(&self, x: f64, y: f64) -> Hit {
        let card = self.layout();
        if !card.contains(x, y) {
            return Hit::Outside;
        }
        let scale = f64::from(card.scale);
        let x = (x - f64::from(card.origin.0)) / scale;
        let y = (y - f64::from(card.origin.1)) / scale;
        let end = TITLE_HEIGHT + self.visible * LINE;
        if y < f64::from(TITLE_HEIGHT) || y >= f64::from(end) || x < 3.0 {
            return Hit::Frame;
        }
        if x >= f64::from(card.image.0 - TRACK) {
            return if self.lines > self.visible {
                Hit::Scroll(y >= f64::from(TITLE_HEIGHT + self.visible * LINE / 2))
            } else {
                Hit::Frame
            };
        }
        let line = (y - f64::from(TITLE_HEIGHT)) / f64::from(LINE) + f64::from(self.start);
        self.rows
            .iter()
            .position(|row| line < f64::from(row.lines.end))
            .map_or(Hit::Frame, Hit::Row)
    }

    fn paint(&self, content: &SettingsContent, focus: Option<usize>) -> Vec<u8> {
        let size = self.layout().image;
        let (w, h) = size;
        let mut art = Art {
            size,
            pixels: vec![0; (w * h * 4) as usize],
        };
        art.rect(0..w, 0..h, FRAME);
        art.rect(1..w - 1, 1..h - 1, BACKGROUND);
        art.rect(2..w - 2, 2..TITLE_HEIGHT - 2, ICON_BG);
        art.rect(2..w - 2, TITLE_HEIGHT - 2..TITLE_HEIGHT - 1, PANEL);
        let title: String = content
            .title
            .chars()
            .take(font::columns(w - 2 * LEFT) as usize)
            .collect();
        art.text(LEFT, 6, &title, SELECTED);

        for (i, (row, layout)) in content.rows.iter().zip(&self.rows).enumerate() {
            if layout.lines.start >= self.start + self.visible {
                break;
            }
            self.paint_row(&mut art, row, layout, focus == Some(i));
        }

        if self.lines > self.visible {
            self.paint_scrollbar(&mut art);
        }
        art.pixels
    }

    fn paint_row(&self, art: &mut Art, row: &SettingsRow, layout: &RowLayout, focused: bool) {
        let w = self.bounds.width;
        let right = w - RIGHT;
        let head = if focused { SELECTED } else { OPEN };
        for line in
            layout.lines.start.max(self.start)..layout.lines.end.min(self.start + self.visible)
        {
            let y = TITLE_HEIGHT + (line - self.start) * LINE;
            let index = (line - layout.lines.start) as usize;
            if focused {
                art.rect(3..w - TRACK, y..y + LINE, PANEL);
                art.rect(3..4, y..y + LINE, SELECTED);
            } else if row.kind.focusable() {
                art.rect(3..w - TRACK, y..y + LINE, ICON_BG);
            }
            if let Some(label) = layout.label.get(index) {
                let colour = match row.kind {
                    SettingsRowKind::Heading => OPEN,
                    _ if focused => SELECTED,
                    _ => ICON_FG,
                };
                art.text(LEFT, y + 3, label, colour);
            }
            if let Some(value) = layout.value.get(index) {
                art.text(right + 1 - font::width(value), y + 3, value, head);
            }
            if index == 0 {
                match row.kind {
                    SettingsRowKind::Choice(_) | SettingsRowKind::Button => {
                        art.text(right + 4, y + 3, ">", head);
                    }
                    SettingsRowKind::Toggle(on) => {
                        let colour = if on { OPEN } else { FRAME };
                        art.rect(right - 8..right + 7, y + 2..y + 10, colour);
                        let thumb = if on { right + 1 } else { right - 7 };
                        art.rect(thumb..thumb + 5, y + 3..y + 9, SELECTED);
                    }
                    SettingsRowKind::Heading | SettingsRowKind::Text => {}
                }
            }
        }
    }

    fn paint_scrollbar(&self, art: &mut Art) {
        let x = self.bounds.width - TRACK;
        let end = TITLE_HEIGHT + self.visible * LINE;
        art.rect(x + 1..x + 10, TITLE_HEIGHT..end, ICON_BG);
        let up = if self.start == 0 { FRAME } else { OPEN };
        let down = if self.start + self.visible == self.lines {
            FRAME
        } else {
            OPEN
        };
        art.text(x + 4, TITLE_HEIGHT + 1, "^", up);
        art.text(x + 4, end - 7, "v", down);
        let track = (end - TITLE_HEIGHT).saturating_sub(16);
        if track > 0 {
            let thumb = (track * self.visible / self.lines).max(2).min(track);
            let y = TITLE_HEIGHT + 8 + (track - thumb) * self.start / (self.lines - self.visible);
            art.rect(x + 4..x + 7, y..y + thumb, FRAME);
        }
    }
}

struct Art {
    size: (u32, u32),
    pixels: Vec<u8>,
}

impl Art {
    fn rect(&mut self, x: Range<u32>, y: Range<u32>, [red, green, blue]: [u8; 3]) {
        let colour = [red, green, blue, 255];
        for y in y {
            let line = y * self.size.0;
            let row =
                &mut self.pixels[((line + x.start) * 4) as usize..((line + x.end) * 4) as usize];
            row.as_chunks_mut::<4>().0.fill(colour);
        }
    }

    fn text(&mut self, x: u32, y: u32, label: &str, colour: [u8; 3]) {
        font::draw(&mut self.pixels, self.size, (x, y), label, colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str, label: &str, kind: SettingsRowKind) -> SettingsRow {
        SettingsRow {
            key: key.into(),
            label: label.into(),
            kind,
        }
    }

    fn content() -> SettingsContent {
        use SettingsRowKind::{Button, Choice, Heading, Text, Toggle};
        SettingsContent {
            title: "Settings".into(),
            rows: vec![
                row("tank", "Tank", Heading),
                row("scale", "Scale", Choice("4×".into())),
                row("note", "Applies next time the app process starts.", Text),
                row("oled", "OLED mode", Toggle(false)),
                row("done", "Done", Button),
            ],
        }
    }

    #[test]
    fn reports_the_focused_row_by_key() {
        let mut window = SettingsWindow::new(content());
        assert_eq!(window.focused_key(), Some("scale"));
        window.key(SettingsKey::Down);
        assert_eq!(window.focused_key(), Some("oled"));
        window.key(SettingsKey::Up);
        assert_eq!(window.focused_key(), Some("scale"));
        let text_only = SettingsContent {
            title: "Settings".into(),
            rows: vec![row("note", "Nothing to change.", SettingsRowKind::Text)],
        };
        assert_eq!(SettingsWindow::new(text_only).focused_key(), None);
    }

    #[test]
    fn the_window_centres_and_hit_tests_in_surface_pixels() {
        let mut window = SettingsWindow::new(content());
        let target = (1081, 2410);
        let layout = window.frame(target).unwrap().layout;
        let (x, y) = layout.origin;
        let (w, h) = layout.size();
        let scale = layout.scale;
        assert!(scale > 1);
        assert!((x * 2 + w).abs_diff(target.0) <= 1);
        assert!((y * 2 + h).abs_diff(target.1) <= 1);
        assert_eq!(window.tap(f64::from(x), f64::from(y)), SettingsEvent::None);
        let line = |n| {
            (
                f64::from(x + LEFT * scale),
                f64::from(y + (TITLE_HEIGHT + n * LINE) * scale),
            )
        };
        let (px, py) = line(0);
        assert_eq!(window.tap(px, py), SettingsEvent::None);
        let (px, py) = line(1);
        assert_eq!(
            window.tap(px, py),
            SettingsEvent::ChoiceStep("scale".into(), 1)
        );
        let (px, py) = line(4);
        assert_eq!(
            window.tap(px, py),
            SettingsEvent::Toggled("oled".into(), true)
        );
        assert_eq!(window.tap(f64::from(x + w), py), SettingsEvent::Closed);
        assert!(window.frame((32, 32)).is_none());
    }

    #[test]
    fn the_inset_frame_and_hit_testing_share_the_same_origin() {
        let mut window = SettingsWindow::new(content());
        let target = (360, 700);
        let insets = crate::HudInsets {
            left: 32,
            top: 170,
            right: 20,
            bottom: 4,
        };
        let local = window.frame(insets.available(target)).unwrap();
        let frame = window.frame_in(target, insets).unwrap();
        let (x, y) = frame.layout.origin;
        assert_eq!(
            (x, y),
            (
                local.layout.origin.0 + insets.left,
                local.layout.origin.1 + insets.top
            )
        );
        assert!(Arc::ptr_eq(&local.pixels, &frame.pixels));
        let scale = frame.layout.scale;
        let px = f64::from(x + LEFT * scale);
        let py = f64::from(y + (TITLE_HEIGHT + LINE) * scale);
        assert_eq!(
            window.tap(px, py),
            SettingsEvent::ChoiceStep("scale".into(), 1)
        );
        assert_eq!(
            window.tap(px, f64::from(insets.top - 1)),
            SettingsEvent::Closed
        );
    }

    #[test]
    fn keys_skip_passive_rows_wrap_and_emit_host_actions() {
        use SettingsKey::{Back, Down, Left, Right, Select, Up};
        let mut window = SettingsWindow::new(content());
        window.fit((1280, 720));
        assert_eq!(
            window.key(Left),
            SettingsEvent::ChoiceStep("scale".into(), -1)
        );
        assert_eq!(
            window.key(Right),
            SettingsEvent::ChoiceStep("scale".into(), 1)
        );
        assert_eq!(
            window.key(Select),
            SettingsEvent::ChoiceStep("scale".into(), 1)
        );
        assert_eq!(window.key(Up), SettingsEvent::None);
        assert_eq!(window.key(Select), SettingsEvent::Pressed("done".into()));
        assert_eq!(window.key(Down), SettingsEvent::None);
        assert_eq!(
            window.key(Select),
            SettingsEvent::ChoiceStep("scale".into(), 1)
        );
        window.key(Down);
        // Left and Right set a toggle off and on; already there, they do nothing.
        assert_eq!(window.key(Left), SettingsEvent::None);
        assert_eq!(
            window.key(Right),
            SettingsEvent::Toggled("oled".into(), true)
        );
        assert_eq!(
            window.key(Select),
            SettingsEvent::Toggled("oled".into(), true)
        );

        let mut next = content();
        next.rows[3].kind = SettingsRowKind::Toggle(true);
        next.rows.rotate_right(3);
        window.update(next);
        assert_eq!(window.key(Right), SettingsEvent::None);
        assert_eq!(
            window.key(Left),
            SettingsEvent::Toggled("oled".into(), false)
        );
        assert_eq!(
            window.key(Select),
            SettingsEvent::Toggled("oled".into(), false)
        );
        assert_eq!(window.key(Back), SettingsEvent::Closed);
    }

    #[test]
    fn overflow_scrolls_to_keep_focus_visible_and_the_gutter_pages_by_touch() {
        let mut content = content();
        content.rows.splice(
            4..4,
            (0..20).map(|i| {
                row(
                    &format!("item{i}"),
                    &format!("Action {i}"),
                    SettingsRowKind::Button,
                )
            }),
        );
        content.rows.push(row(
            "command",
            &"adb shell pm grant android.permission.WRITE_SECURE_SETTINGS ".repeat(8),
            SettingsRowKind::Text,
        ));
        let mut window = SettingsWindow::new(content);
        let layout = window.frame((640, 360)).unwrap().layout;
        let (x, y) = layout.origin;
        let (w, h) = layout.size();
        assert_eq!(window.view.as_ref().unwrap().start, 0);
        let gutter = f64::from(x + w - 6 * layout.scale);
        let bottom = f64::from(y + h - (FOOT + 1) * layout.scale);
        assert_eq!(window.tap(gutter, bottom), SettingsEvent::None);
        assert!(window.view.as_ref().unwrap().start > 0);
        assert_eq!(window.key(SettingsKey::Select), SettingsEvent::None);
        assert_eq!(window.view.as_ref().unwrap().start, 1);
        assert_eq!(
            window.key(SettingsKey::Select),
            SettingsEvent::ChoiceStep("scale".into(), 1)
        );
        window.key(SettingsKey::Up);
        window.key(SettingsKey::Up);
        assert_eq!(
            window.key(SettingsKey::Select),
            SettingsEvent::Pressed("done".into())
        );
        let view = window.view.as_ref().unwrap();
        let focus = &view.rows[window.focus.unwrap()].lines;
        assert!(focus.start >= view.start && focus.end <= view.start + view.visible);
        let before = view.start;
        window.key(SettingsKey::Down);
        assert!(
            window.view.as_ref().unwrap().start > before,
            "trailing text scrolls"
        );
        let view = window.view.as_ref().unwrap();
        assert!(
            view.rows
                .last()
                .unwrap()
                .label
                .iter()
                .all(|line| font::width(line) <= view.bounds.width - LEFT - RIGHT)
        );
    }

    #[test]
    fn list_drag_scrolls_by_distance_at_scale_and_clamps_in_both_directions() {
        let mut content = content();
        content
            .rows
            .extend((0..30).map(|i| row(&format!("item{i}"), "Action", SettingsRowKind::Button)));
        let mut window = SettingsWindow::new(content);
        let target = (640, 360);
        let frame = window.frame(target).unwrap();
        let layout = frame.layout;
        assert!(layout.scale > 1);
        let at = |x, y| {
            (
                f64::from(layout.origin.0 + x * layout.scale),
                f64::from(layout.origin.1 + y * layout.scale),
            )
        };
        let (x, y) = at(LEFT, TITLE_HEIGHT + LINE);
        assert!(window.can_drag(x, y));
        for (x, y) in [
            at(LEFT, TITLE_HEIGHT - 1),
            at(layout.image.0 - TRACK, TITLE_HEIGHT),
            at(LEFT, layout.image.1 - FOOT),
            at(layout.image.0, TITLE_HEIGHT),
        ] {
            assert!(!window.can_drag(x, y));
        }

        let line = f64::from(LINE * layout.scale);
        let start = |window: &SettingsWindow| window.view.as_ref().unwrap().start;
        window.drag_by(line / 4.0);
        assert_eq!(start(&window), 0);
        assert!(Arc::ptr_eq(
            &frame.pixels,
            &window.frame(target).unwrap().pixels
        ));
        window.drag_by(line * 2.75);
        assert_eq!(start(&window), 3);
        assert_eq!(window.focused_key(), Some("scale"));
        window.drag_by(-line);
        assert_eq!(start(&window), 2);

        let view = window.view.as_ref().unwrap();
        let last = view.lines - view.visible;
        window.drag_by(line * 100.0);
        assert_eq!(start(&window), last);
        window.drag_by(-line);
        assert_eq!(start(&window), last - 1);
        window.drag_by(-line * 100.0);
        assert_eq!(start(&window), 0);
        window.drag_by(line);
        assert_eq!(start(&window), 1);
        assert_eq!(window.tap(x, y), SettingsEvent::None); // Now on the informational row.
    }

    #[test]
    fn paints_bounded_opaque_pixels_and_reuses_unchanged_images() {
        let mut window = SettingsWindow::new(content());
        let target = (1280, 720);
        let first = window.frame(target).unwrap();
        let (w, h) = first.layout.image;
        let pixel = |x, y| -> [u8; 4] {
            let i = ((w * y + x) * 4) as usize;
            first.pixels[i..i + 4].try_into().unwrap()
        };
        assert_eq!(pixel(0_u32, 0_u32), [FRAME[0], FRAME[1], FRAME[2], 255]);
        assert_eq!(
            pixel(1, h - 2),
            [BACKGROUND[0], BACKGROUND[1], BACKGROUND[2], 255]
        );
        assert_eq!(
            pixel(3, TITLE_HEIGHT + LINE),
            [SELECTED[0], SELECTED[1], SELECTED[2], 255]
        );
        assert_eq!(first.pixels.len(), (4 * w * h) as usize);
        assert!(first.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));

        window.update(content());
        let same = window.frame((1281, 721)).unwrap();
        assert!(Arc::ptr_eq(&first.pixels, &same.pixels));
        window.key(SettingsKey::Select);
        assert!(Arc::ptr_eq(
            &same.pixels,
            &window.frame(target).unwrap().pixels
        ));
        window.key(SettingsKey::Down);
        assert!(!Arc::ptr_eq(
            &same.pixels,
            &window.frame(target).unwrap().pixels
        ));
    }

    #[test]
    fn the_english_settings_text_has_glyphs() {
        for text in [
            "Settings",
            "Scale · 4×",
            "Auto",
            "Rendering backend",
            "OpenGL ES",
            "Vulkan",
            "Applies next time the app process starts.",
            "Easy mode",
            "OLED mode",
            "Screensaver",
            "Camera tour",
            "Tour inspect card",
            "Use DeskTank as screensaver",
            "DeskTank is selected as the screensaver.",
            "Open Android screensaver settings",
            "adb shell pm grant io.github.robhannan.desktank android.permission.WRITE_SECURE_SETTINGS",
            "Start a new tank?",
            "Starts a new tank. The current one is kept as a backup.",
            "Start new tank",
            "Cancel",
        ] {
            assert!(text.chars().all(|c| font::glyph(c).is_some()), "{text}");
        }
    }
}
