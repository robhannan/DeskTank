//! Android touch gestures, in surface pixels and monotonic event time.
//! The recognizer emits the same tool input as the web (SPEC §3.5–3.6).

use std::time::Duration;

use desktank_render::HudInsets;
use desktank_sim::tools::Button;

pub(super) type Point = (f64, f64);
type PointerId = i32;

const LONG_PRESS: Duration = Duration::from_millis(500);
/// How long a stroke is held back after the first finger lands, so the
/// system can claim the swipe (an `ACTION_CANCEL`) before the tank changes.
/// Kotlin posts a [`TouchEvent::Tick`] this long after the first finger's
/// down time (`TOUCH_HOLD_MS` in `Native.kt`).
const COMMIT_DELAY: Duration = Duration::from_millis(100);
/// How long to hold back feedback for an edge drag and how long a flick
/// can last past the slop. The Activity posts a second tick at this delay
/// from the down time (`TOUCH_EDGE_HOLD_MS` in `Native.kt`).
const EDGE_COMMIT_DELAY: Duration = Duration::from_millis(180);
const EDGE_SWIPE_SPEED_DP_PER_SECOND: f64 = 500.0;
/// `SystemUI`'s maximum time to start a back swipe after touching a side.
const BACK_SWIPE_TIMEOUT: Duration = Duration::from_millis(250);
pub(super) const TOUCH_SLOP: f64 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchEvent {
    Down {
        id: PointerId,
        point: Point,
        density: f64,
    },
    Move {
        id: PointerId,
        point: Point,
    },
    Up {
        id: PointerId,
        point: Point,
    },
    Cancel,
    /// The hold has passed for a finger that hasn't moved since: posted on
    /// the UI thread at the first finger's down time plus the hold, so it
    /// reaches Rust after every input event Android delivered before it.
    Tick,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchAction {
    Press(Button, Point),
    Move(Point),
    PreviewStroke(Button, Point),
    BeginPlacement(Point),
    MovePlacement(Point),
    Release(Button),
    Leave,
    InspectAt(Point),
    /// Two fingers are pinching a painting tool's brush: `ratio` is how far
    /// apart they are now over how far apart they landed, `centre` where
    /// they are. It presses nothing, so a pinch never paints.
    Pinch {
        centre: Point,
        ratio: f64,
    },
}

/// How a one-finger drag with the tool in hand starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StrokeStart {
    /// Held back until the hold has passed, then pressed where it started
    /// and replayed along the finger's path.
    #[default]
    Held,
    /// Pressed as soon as it crosses the slop, against the tank as it is
    /// then (the net, so it catches the creature under the finger).
    Immediate,
    /// A placement tool: its ghost follows the finger from the first touch
    /// and it places on lift. It needs no hold, since nothing changes
    /// before the lift and a cancel only drops the ghost.
    Placement,
    /// A painting tool: held back like [`StrokeStart::Held`], and two
    /// fingers that move apart or together size its brush (a [`Pinch`])
    /// instead of scooping at once; two that move together still scoop.
    ///
    /// [`Pinch`]: TouchAction::Pinch
    Brush,
}

impl StrokeStart {
    /// Whether a drag is held back until the system has had its chance.
    fn is_held(self) -> bool {
        matches!(self, Self::Held | Self::Brush)
    }
}

#[derive(Debug, Default)]
enum Mode {
    Pending {
        start: Point,
        slop: f64,
        deadline: Duration,
    },
    /// A stroke (or scoop) that has started but not yet been pressed: the
    /// system may still take the touch until the hold has passed. `path` is
    /// where the finger (or the scoop's midpoint) has been since, in order.
    Held {
        button: Button,
        start: Point,
        path: Vec<Point>,
    },
    Placement,
    Stroke,
    Scoop,
    /// Two fingers of a painting tool, not yet a pinch or a scoop: nothing
    /// reaches the tank until they have spread or closed (a pinch), moved
    /// across the screen together (a scoop) or lifted (a tap).
    Pair {
        /// How far apart the fingers landed.
        distance: f64,
        /// Their midpoint when they landed.
        centre: Point,
    },
    /// A pinch: `distance` is how far apart the fingers landed.
    Pinch {
        distance: f64,
    },
    #[default]
    Done,
}

/// Recognizes the tank's gestures from Android's touches. Holds use input
/// event time so a cancel sent inside the hold always drops the held stroke.
/// Edge strokes can show an outline after the hold and apply on clean lift.
#[derive(Debug, Default)]
pub struct Touch {
    // In order of arrival: the first two fingers define the scoop midpoint.
    fingers: Vec<(PointerId, Point)>,
    mode: Mode,
    /// When this gesture's hold ends, for a commit or an edge preview.
    commit_at: Duration,
    /// How this gesture's one-finger drag starts, from its first finger.
    start: StrokeStart,
    edge: Option<EdgeTouch>,
    /// The density-scaled slop of this gesture's first finger.
    slop: f64,
}

impl Touch {
    /// The long-press deadline, for the render loop to wake at.
    pub fn deadline(&self) -> Option<Duration> {
        match self.mode {
            Mode::Pending { deadline, .. } => Some(deadline),
            _ => None,
        }
    }

    /// Inspects after a still long press. Only the long press runs on the
    /// render thread's clock; the hold waits for input (see [`Touch`]).
    pub fn advance(&mut self, now: Duration, mut emit: impl FnMut(TouchAction)) {
        if let Mode::Pending {
            start, deadline, ..
        } = self.mode
            && now >= deadline
        {
            self.mode = Mode::Done;
            emit(TouchAction::InspectAt(start));
        }
    }

    /// Presses a held stroke at its start and replays the finger's path.
    fn commit(&mut self, mut emit: impl FnMut(TouchAction)) {
        let mode = std::mem::take(&mut self.mode);
        let Mode::Held {
            button,
            start,
            path,
        } = mode
        else {
            self.mode = mode;
            return;
        };
        self.mode = match button {
            Button::Primary => Mode::Stroke,
            Button::Secondary => Mode::Scoop,
        };
        self.edge = None;
        emit(TouchAction::Press(button, start));
        for point in path {
            emit(TouchAction::Move(point));
        }
    }

    pub fn handle_edge(
        &mut self,
        event: TouchEvent,
        at: Duration,
        start: StrokeStart,
        edges: GestureEdges,
        emit: impl FnMut(TouchAction),
    ) {
        if self.fingers.is_empty()
            && let TouchEvent::Down { id, point, density } = event
        {
            self.edge = Some(EdgeTouch {
                edges,
                first_id: Some(id),
                start: point,
                down_at: at,
                density,
                slop_at: None,
                navigation_at: None,
            });
        }
        self.handle(event, at, start, emit);
    }

    fn can_commit(&self, at: Duration) -> bool {
        // The absence of a cancel on this sample cannot settle an edge drag.
        self.edge.is_none() && at >= self.commit_at
    }

    pub fn handle(
        &mut self,
        event: TouchEvent,
        at: Duration,
        start: StrokeStart,
        mut emit: impl FnMut(TouchAction),
    ) {
        if event == TouchEvent::Cancel {
            self.cancel(emit);
            return;
        }
        if let Some(edge) = &mut self.edge
            && let TouchEvent::Move { id, point } | TouchEvent::Up { id, point } = event
            && edge.first_id == Some(id)
        {
            edge.track(point, at);
            if matches!(event, TouchEvent::Up { .. }) {
                // Android can reuse the pointer ID while another contact is down.
                edge.first_id = None;
                if edge.quick_swipe(point, at) {
                    self.mode = Mode::Done;
                }
            }
        }
        // An input event may be queued across a deadline while the render
        // thread is busy. Resolve it in event-time order.
        self.advance(at, &mut emit);
        if self.can_commit(at) {
            self.commit(&mut emit);
        }
        match event {
            TouchEvent::Down { id, point, density } => {
                self.down(id, point, density, at, start, emit);
            }
            TouchEvent::Move { id, point } => {
                self.moved(id, point, at, &mut emit);
                self.preview_edge_stroke(at, true, emit);
            }
            TouchEvent::Up { id, point } => {
                // Some quick edge drags arrive with only a final sample.
                if self.edge.is_some()
                    && matches!(self.mode, Mode::Pending { .. } | Mode::Held { .. })
                    && self
                        .fingers
                        .iter()
                        .any(|&(finger, current)| finger == id && current != point)
                {
                    self.moved(id, point, at, &mut emit);
                }
                self.up(id, point, emit);
            }
            TouchEvent::Tick => self.preview_edge_stroke(at, false, emit),
            TouchEvent::Cancel => {}
        }
    }

    fn preview_edge_stroke(&self, at: Duration, moved: bool, mut emit: impl FnMut(TouchAction)) {
        if let Some(edge) = &self.edge
            && at >= self.commit_at
            && edge.can_preview(at, moved)
            && let Mode::Held {
                button,
                start,
                path,
            } = &self.mode
        {
            emit(TouchAction::PreviewStroke(
                *button,
                path.last().copied().unwrap_or(*start),
            ));
        }
    }

    fn down(
        &mut self,
        id: PointerId,
        point: Point,
        density: f64,
        at: Duration,
        start: StrokeStart,
        mut emit: impl FnMut(TouchAction),
    ) {
        if self.fingers.iter().any(|&(finger, _)| finger == id) {
            return;
        }
        self.fingers.push((id, point));
        match self.fingers.as_slice() {
            [_] if start == StrokeStart::Placement => {
                self.start = start;
                self.mode = Mode::Placement;
                emit(TouchAction::BeginPlacement(point));
            }
            [_] => {
                self.commit_at = at
                    + if self.edge.is_some() {
                        EDGE_COMMIT_DELAY
                    } else {
                        COMMIT_DELAY
                    };
                self.start = start;
                self.slop = TOUCH_SLOP * density;
                self.mode = Mode::Pending {
                    start: point,
                    slop: TOUCH_SLOP * density,
                    deadline: at + LONG_PRESS,
                };
            }
            [(_, a), (_, b)] => {
                let centre = midpoint(*a, *b);
                let held = !self.can_commit(at);
                match self.mode {
                    // A painting tool waits to learn whether this is a pinch.
                    Mode::Pending { .. } | Mode::Held { .. } | Mode::Stroke
                        if self.start == StrokeStart::Brush =>
                    {
                        if matches!(self.mode, Mode::Stroke) {
                            emit(TouchAction::Release(Button::Primary));
                        }
                        self.mode = Mode::Pair {
                            distance: separation(*a, *b).max(1.0),
                            centre,
                        };
                    }
                    // Hold back the scoop. Let go of an already pressed net.
                    Mode::Pending { .. } | Mode::Held { .. } | Mode::Stroke if held => {
                        if matches!(self.mode, Mode::Stroke) {
                            emit(TouchAction::Release(Button::Primary));
                        }
                        self.mode = Mode::Held {
                            button: Button::Secondary,
                            start: centre,
                            path: Vec::new(),
                        };
                    }
                    Mode::Pending { .. } | Mode::Stroke => {
                        if matches!(self.mode, Mode::Stroke) {
                            emit(TouchAction::Release(Button::Primary));
                        }
                        self.mode = Mode::Scoop;
                        self.edge = None;
                        emit(TouchAction::Press(Button::Secondary, centre));
                    }
                    _ => self.cancel_placement(&mut emit),
                }
            }
            _ => self.cancel_placement(emit),
        }
    }

    fn moved(
        &mut self,
        id: PointerId,
        point: Point,
        at: Duration,
        mut emit: impl FnMut(TouchAction),
    ) {
        let Some((_, current)) = self.fingers.iter_mut().find(|(finger, _)| *finger == id) else {
            return;
        };
        *current = point;
        if let Mode::Pending { start, slop, .. } = self.mode
            && (point.0 - start.0).hypot(point.1 - start.1) >= slop
        {
            if !self.can_commit(at) && (self.start.is_held() || self.edge.is_some()) {
                self.mode = Mode::Held {
                    button: Button::Primary,
                    start,
                    path: vec![point],
                };
                return;
            }
            self.mode = Mode::Stroke;
            self.edge = None;
            emit(TouchAction::Press(Button::Primary, start));
        }
        let centre = match self.fingers.as_slice() {
            [(_, a), (_, b), ..] => Some(midpoint(*a, *b)),
            _ => None,
        };
        if let (Mode::Pair { distance, centre }, [(_, a), (_, b), ..]) =
            (&self.mode, self.fingers.as_slice())
        {
            let (spread, middle) = (separation(*a, *b), midpoint(*a, *b));
            let (grown, drifted) = ((spread - distance).abs(), separation(middle, *centre));
            if grown >= self.slop && grown >= drifted {
                self.mode = Mode::Pinch {
                    distance: *distance,
                };
            } else if drifted >= self.slop {
                // Two fingers moving together: the scoop it would have been.
                let start = *centre;
                if self.can_commit(at) {
                    self.mode = Mode::Scoop;
                    emit(TouchAction::Press(Button::Secondary, start));
                    emit(TouchAction::Move(middle));
                } else {
                    self.mode = Mode::Held {
                        button: Button::Secondary,
                        start,
                        path: vec![middle],
                    };
                }
                return;
            }
        }
        match &mut self.mode {
            Mode::Pinch { distance } => {
                if let [(_, a), (_, b), ..] = self.fingers.as_slice() {
                    emit(TouchAction::Pinch {
                        centre: midpoint(*a, *b),
                        ratio: separation(*a, *b) / *distance,
                    });
                }
            }
            Mode::Placement => emit(TouchAction::MovePlacement(point)),
            Mode::Held { button, path, .. } => {
                let sample = match *button {
                    Button::Primary => Some(point),
                    Button::Secondary => centre,
                };
                if let Some(sample) = sample
                    && path.last() != Some(&sample)
                {
                    path.push(sample);
                }
            }
            Mode::Stroke => emit(TouchAction::Move(point)),
            Mode::Scoop => {
                if let Some(centre) = centre {
                    emit(TouchAction::Move(centre));
                }
            }
            _ => {}
        }
    }

    fn up(&mut self, id: PointerId, point: Point, mut emit: impl FnMut(TouchAction)) {
        let Some(index) = self.fingers.iter().position(|&(finger, _)| finger == id) else {
            return;
        };
        self.fingers.remove(index);
        // Android can cancel the remaining contact after a pointer lifts.
        if self.edge.is_some() && !self.fingers.is_empty() {
            // A pair that loses a finger is no longer a two-finger tap: the
            // other finger mustn't carry the scoop off to wherever it lifts.
            if matches!(self.mode, Mode::Pair { .. }) {
                self.mode = Mode::Done;
            }
            return;
        }
        match self.mode {
            Mode::Pending { start, .. } => {
                emit(TouchAction::Press(Button::Primary, start));
                emit(TouchAction::Release(Button::Primary));
            }
            Mode::Placement => {
                emit(TouchAction::MovePlacement(point));
                emit(TouchAction::Release(Button::Primary));
            }
            // Lifted before it was a pinch or a drag: a tap with two
            // fingers, which scoops where they were.
            Mode::Pair { centre, .. } => {
                emit(TouchAction::Press(Button::Secondary, centre));
                emit(TouchAction::Release(Button::Secondary));
            }
            Mode::Held { .. } | Mode::Stroke | Mode::Scoop => {
                // A clean lift applies the buffered stroke, if there is one.
                self.commit(&mut emit);
                match self.mode {
                    Mode::Stroke => emit(TouchAction::Release(Button::Primary)),
                    Mode::Scoop => emit(TouchAction::Release(Button::Secondary)),
                    _ => {}
                }
            }
            // A pinch has pressed nothing to release.
            Mode::Pinch { .. } | Mode::Done => {}
        }
        self.mode = Mode::Done;
        if self.fingers.is_empty() {
            self.edge = None;
            emit(TouchAction::Leave);
        }
    }

    /// The system or the app took the touches away (`ACTION_CANCEL`, the
    /// app losing focus or pausing). Ends the gesture with a leave alone,
    /// not the release that would finish a stroke: a netted creature isn't
    /// lifted out of the tank and a magnifier tap doesn't change its zoom.
    /// A stroke still held back is dropped unpressed, so a swipe the system
    /// claims soon after it starts leaves the tank as it was.
    pub fn cancel(&mut self, mut emit: impl FnMut(TouchAction)) {
        self.edge = None;
        if !self.fingers.is_empty() {
            self.mode = Mode::Done;
            self.fingers.clear();
            emit(TouchAction::Leave);
        }
    }

    /// An extra finger or a system swipe abandons the placement. Keep
    /// tracking the contacts until they lift so the gesture cannot restart.
    pub fn cancel_placement(&mut self, emit: impl FnOnce(TouchAction)) {
        if matches!(self.mode, Mode::Placement) {
            self.mode = Mode::Done;
            emit(TouchAction::Leave);
        }
    }
}

/// What becomes of a touch event at the system's gesture margins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Admission {
    /// The tank (or the open palette) takes it.
    #[default]
    Taken,
    /// The first finger started at an edge; the tank gives Android time to claim it.
    Edge(GestureEdges),
    /// An extra contact in the margins or a HUD touch in a top or bottom band.
    Ignored,
    /// The gesture started on the HUD inside a side margin. Android leaves a
    /// tap there to the app and claims a swipe (cancelling it), so only a
    /// tap that lifts may act on it: never a stroke, a press or a long press.
    TapOnly,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GestureEdges {
    side: bool,
    top: bool,
    bottom: bool,
}

/// The first contact's system gesture bands and movement in event time.
#[derive(Debug)]
struct EdgeTouch {
    edges: GestureEdges,
    first_id: Option<PointerId>,
    start: Point,
    down_at: Duration,
    density: f64,
    slop_at: Option<Duration>,
    navigation_at: Option<Duration>,
}

impl EdgeTouch {
    fn track(&mut self, point: Point, at: Duration) {
        let (dx, dy) = (point.0 - self.start.0, point.1 - self.start.1);
        // Android decides whether a drag is its own as it first crosses the
        // slop, so only that first direction marks a navigation shape: a
        // drag that starts along a side and then turns keeps its outline.
        if self.slop_at.is_none() && dx.hypot(dy) >= TOUCH_SLOP * self.density {
            self.slop_at = Some(at);
            if self.edges.bottom
                || (self.edges.side && dx.abs() >= dy.abs())
                || (self.edges.top && dy >= dx.abs())
            {
                self.navigation_at = Some(at);
            }
        }
    }

    fn can_preview(&self, at: Duration, moved: bool) -> bool {
        self.navigation_at
            .is_none_or(|started| moved && at.saturating_sub(started) >= EDGE_COMMIT_DELAY)
    }

    /// Discard short, fast navigation flicks that lift before Android claims
    /// them. Continued drags are accepted on lift at any speed.
    fn quick_swipe(&self, point: Point, at: Duration) -> bool {
        let Some(slop_at) = self.slop_at else {
            return false;
        };
        if at.saturating_sub(slop_at) > EDGE_COMMIT_DELAY {
            return false;
        }
        let (dx, dy) = (point.0 - self.start.0, point.1 - self.start.1);
        let horizontal = dx.abs() >= dy.abs();
        let back = self.edges.side
            && horizontal
            && slop_at.saturating_sub(self.down_at) <= BACK_SWIPE_TIMEOUT;
        let bars = self.edges.top && dy >= dx.abs();
        let launcher = self.edges.bottom && (dy <= 0.0 || horizontal);
        let travel = dx.abs().max(dy.abs());
        (back || bars || launcher)
            && travel >= TOUCH_SLOP * self.density
            && travel
                >= EDGE_SWIPE_SPEED_DP_PER_SECOND
                    * self.density
                    * at.saturating_sub(self.down_at).as_secs_f64()
    }
}

/// Routes an entire gesture according to where its first finger lands.
/// A drag can cross into a margin, but an extra edge contact cannot turn
/// an ordinary tank drag into a scoop. Side HUD targets may accept taps.
#[derive(Debug, Default)]
pub struct EdgeFilter {
    /// Every finger that is down, in arrival order.
    down: Vec<PointerId>,
    ignored: Vec<PointerId>,
    admission: Admission,
}

impl EdgeFilter {
    /// What becomes of `event` on a `size` surface whose system gesture
    /// margins are `edges`. `on_hud`: a down lands on a HUD touch target
    /// (ignored for other events).
    pub fn admit(
        &mut self,
        event: TouchEvent,
        edges: HudInsets,
        size: (u32, u32),
        on_hud: bool,
    ) -> Admission {
        let admitted = self.admission;
        match event {
            TouchEvent::Down { id, point, .. } => {
                if self.down.contains(&id) {
                    return if self.ignored.contains(&id) {
                        Admission::Ignored
                    } else {
                        admitted
                    };
                }
                let first = self.down.is_empty();
                self.down.push(id);
                let edges = gesture_edges(point, edges, size);
                let at_edge = edges != GestureEdges::default();
                if first {
                    self.admission = match (at_edge, on_hud) {
                        (false, _) => Admission::Taken,
                        (true, false) => Admission::Edge(edges),
                        (true, true) if edges.top || edges.bottom => Admission::Ignored,
                        (true, true) => Admission::TapOnly,
                    };
                    return self.admission;
                }
                if at_edge && !matches!(admitted, Admission::Edge(_)) {
                    self.ignored.push(id);
                    Admission::Ignored
                } else {
                    admitted
                }
            }
            TouchEvent::Move { id, .. } => {
                if self.ignored.contains(&id) {
                    Admission::Ignored
                } else {
                    admitted
                }
            }
            TouchEvent::Up { id, .. } => {
                let ignored = self.ignored.contains(&id);
                self.down.retain(|&finger| finger != id);
                self.ignored.retain(|&ignored| ignored != id);
                if self.down.is_empty() {
                    *self = Self::default();
                }
                if ignored {
                    Admission::Ignored
                } else {
                    admitted
                }
            }
            TouchEvent::Cancel => {
                *self = Self::default();
                admitted
            }
            // Not a finger: it only ends the hold of a gesture already admitted.
            TouchEvent::Tick => admitted,
        }
    }
}

/// The narrowest bottom band, in dp, where the system takes swipes while it
/// takes any there: some devices report a thin home-gesture inset, and a
/// swipe along the bottom to switch apps starts just above it.
const MIN_BOTTOM_GESTURE_DP: f64 = 32.0;

/// The margins where the system takes swipes, from Android's system gesture
/// insets (in surface pixels) at `density` pixels per dp.
pub fn gesture_margins(insets: HudInsets, density: f64) -> HudInsets {
    let mut margins = insets;
    if margins.bottom > 0 {
        // Bounded by the clamp, so the cast is exact.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let band = (MIN_BOTTOM_GESTURE_DP * density).ceil().clamp(0.0, 4096.0) as u32;
        margins.bottom = margins.bottom.max(band);
    }
    margins
}

/// The area the HUD's touch targets fit in: the safe area, raised above the
/// bottom band where the system takes swipes, so the edge filter never
/// swallows a tap on a visible palette slot or card.
pub fn hud_area(safe: HudInsets, gestures: HudInsets) -> HudInsets {
    HudInsets {
        bottom: safe.bottom.max(gestures.bottom),
        ..safe
    }
}

fn gesture_edges((x, y): Point, edges: HudInsets, (width, height): (u32, u32)) -> GestureEdges {
    GestureEdges {
        side: (edges.left > 0 && x < f64::from(edges.left))
            || (edges.right > 0 && x >= f64::from(width) - f64::from(edges.right)),
        top: edges.top > 0 && y < f64::from(edges.top),
        bottom: edges.bottom > 0 && y >= f64::from(height) - f64::from(edges.bottom),
    }
}

fn separation(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn midpoint(a: Point, b: Point) -> Point {
    (f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Button::{Primary, Secondary};
    use TouchAction::{InspectAt, Leave, Move, Press, PreviewStroke, Release};

    const START: Point = (20.0, 40.0);

    fn send(touch: &mut Touch, event: TouchEvent, ms: u64) -> Vec<TouchAction> {
        send_with(touch, event, ms, StrokeStart::Held)
    }

    fn send_with(
        touch: &mut Touch,
        event: TouchEvent,
        ms: u64,
        start: StrokeStart,
    ) -> Vec<TouchAction> {
        let mut actions = Vec::new();
        touch.handle(event, Duration::from_millis(ms), start, |a| actions.push(a));
        actions
    }

    fn down(id: PointerId, point: Point) -> TouchEvent {
        TouchEvent::Down {
            id,
            point,
            density: 2.0,
        }
    }

    fn up(id: PointerId) -> TouchEvent {
        TouchEvent::Up { id, point: START }
    }

    fn moved(id: PointerId, point: Point) -> TouchEvent {
        TouchEvent::Move { id, point }
    }

    #[test]
    fn a_tap_stamps_once_at_the_start_and_leaves() {
        let mut touch = Touch::default();
        assert_eq!(send(&mut touch, down(7, START), 100), []);
        assert_eq!(touch.deadline(), Some(Duration::from_millis(600)));
        assert_eq!(send(&mut touch, moved(7, (29.0, 49.0)), 200), []);
        assert_eq!(
            send(&mut touch, up(7), 300),
            [Press(Primary, START), Release(Primary), Leave]
        );
        assert_eq!(touch.deadline(), None);
    }

    #[test]
    fn crossing_the_density_scaled_slop_starts_a_stroke_at_the_start() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        assert_eq!(send(&mut touch, moved(7, (35.0, 40.0)), 200), []);
        let edge = (36.0, 40.0);
        assert_eq!(
            send(&mut touch, moved(7, edge), 599),
            [Press(Primary, START), Move(edge)]
        );
        assert_eq!(touch.deadline(), None);
        assert_eq!(send(&mut touch, moved(7, START), 700), [Move(START)]);
        assert_eq!(send(&mut touch, up(7), 750), [Release(Primary), Leave]);
    }

    #[test]
    fn long_press_inspects_once_and_suppresses_strokes_until_all_fingers_lift() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        send(&mut touch, moved(7, (22.0, 40.0)), 300);
        let mut actions = Vec::new();
        touch.advance(Duration::from_millis(599), |a| actions.push(a));
        assert_eq!(actions, []);
        touch.advance(Duration::from_millis(600), |a| actions.push(a));
        touch.advance(Duration::from_millis(601), |a| actions.push(a));
        assert_eq!(actions, [InspectAt(START)]);
        assert_eq!(touch.deadline(), None);
        assert_eq!(send(&mut touch, moved(7, (70.0, 40.0)), 650), []);
        assert_eq!(send(&mut touch, down(2, (80.0, 40.0)), 680), []);
        assert_eq!(send(&mut touch, up(7), 700), []);
        assert_eq!(send(&mut touch, up(2), 710), [Leave]);
    }

    #[test]
    fn an_up_queued_past_the_deadline_is_a_long_press() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        assert_eq!(send(&mut touch, up(7), 600), [InspectAt(START), Leave]);
    }

    #[test]
    fn a_second_finger_replaces_a_pending_gesture_or_a_stroke_with_a_scoop() {
        for dragging in [false, true] {
            let mut touch = Touch::default();
            send(&mut touch, down(7, START), 100);
            let first = if dragging { (40.0, 60.0) } else { (22.0, 40.0) };
            send(&mut touch, moved(7, first), 200);
            let second = (60.0, 80.0);
            let centre = if dragging { (50.0, 70.0) } else { (41.0, 60.0) };
            let mut expected = Vec::new();
            if dragging {
                expected.push(Release(Primary));
            }
            expected.push(Press(Secondary, centre));
            assert_eq!(send(&mut touch, down(2, second), 250), expected);
            assert_eq!(touch.deadline(), None);
            assert_eq!(
                send(&mut touch, moved(2, (70.0, 80.0)), 700),
                [Move((centre.0 + 5.0, centre.1))]
            );
            // Extra fingers don't change the midpoint. Any lift ends the scoop.
            assert_eq!(send(&mut touch, down(4, START), 725), []);
            assert_eq!(send(&mut touch, up(4), 750), [Release(Secondary)]);
            assert_eq!(send(&mut touch, moved(7, START), 775), []);
            assert_eq!(send(&mut touch, up(2), 800), []);
            assert_eq!(send(&mut touch, up(7), 850), [Leave]);
        }
    }

    use TouchAction::Pinch;

    fn brush_send(touch: &mut Touch, event: TouchEvent, ms: u64) -> Vec<TouchAction> {
        send_with(touch, event, ms, StrokeStart::Brush)
    }

    #[test]
    fn two_fingers_spreading_or_closing_on_a_painting_tool_pinch_and_press_nothing() {
        // Slop is 8 × density 2.
        for (second, ratios) in [((260.0, 100.0), [1.6, 2.0]), ((140.0, 100.0), [0.4, 0.2])] {
            let mut touch = Touch::default();
            let first = (100.0, 100.0);
            assert_eq!(brush_send(&mut touch, down(7, first), 100), []);
            // The fingers land 100 apart.
            assert_eq!(brush_send(&mut touch, down(2, (200.0, 100.0)), 150), []);
            assert_eq!(touch.deadline(), None, "the long press is over");
            // Inside the slop: nothing yet.
            assert_eq!(brush_send(&mut touch, moved(2, (210.0, 100.0)), 160), []);
            let centre = |x: f64| f64::midpoint(first.0, x);
            assert_eq!(
                brush_send(&mut touch, moved(2, second), 200),
                [Pinch {
                    centre: (centre(second.0), 100.0),
                    ratio: ratios[0]
                }]
            );
            let third = (100.0 + 100.0 * ratios[1], 100.0);
            assert_eq!(
                brush_send(&mut touch, moved(2, third), 250),
                [Pinch {
                    centre: (centre(third.0), 100.0),
                    ratio: ratios[1]
                }]
            );
            // Lifting a finger ends it without a press, a release or a scoop.
            assert_eq!(brush_send(&mut touch, up(2), 300), []);
            assert_eq!(brush_send(&mut touch, moved(7, (90.0, 100.0)), 310), []);
            assert_eq!(brush_send(&mut touch, up(7), 320), [Leave]);
        }
    }

    #[test]
    fn a_pinch_lets_go_of_a_stroke_already_pressed_and_never_paints_more() {
        let mut touch = Touch::default();
        brush_send(&mut touch, down(7, START), 100);
        assert_eq!(
            brush_send(&mut touch, moved(7, (60.0, 40.0)), 250),
            [Press(Primary, START), Move((60.0, 40.0))]
        );
        assert_eq!(
            brush_send(&mut touch, down(2, (160.0, 40.0)), 300),
            [Release(Primary)]
        );
        let actions = brush_send(&mut touch, moved(2, (260.0, 40.0)), 350);
        assert_eq!(
            actions,
            [Pinch {
                centre: (160.0, 40.0),
                ratio: 2.0
            }]
        );
        assert_eq!(brush_send(&mut touch, moved(7, (70.0, 40.0)), 360).len(), 1);
        assert_eq!(brush_send(&mut touch, up(2), 400), []);
        assert_eq!(brush_send(&mut touch, up(7), 410), [Leave]);
    }

    #[test]
    fn two_fingers_moving_together_on_a_painting_tool_still_scoop() {
        let mut touch = Touch::default();
        brush_send(&mut touch, down(7, (100.0, 100.0)), 100);
        brush_send(&mut touch, down(2, (200.0, 100.0)), 400);
        // The spread changes by less than the slop, the midpoint by more.
        assert_eq!(
            brush_send(&mut touch, moved(7, (100.0, 150.0)), 450),
            [Press(Secondary, (150.0, 100.0)), Move((150.0, 125.0))]
        );
        assert_eq!(
            brush_send(&mut touch, moved(2, (200.0, 150.0)), 500),
            [Move((150.0, 150.0))]
        );
        assert_eq!(brush_send(&mut touch, up(2), 550), [Release(Secondary)]);
        assert_eq!(brush_send(&mut touch, up(7), 560), [Leave]);
    }

    #[test]
    fn a_scoop_drag_inside_the_hold_waits_for_the_system() {
        let mut touch = Touch::default();
        brush_send(&mut touch, down(7, (100.0, 100.0)), 100);
        brush_send(&mut touch, down(2, (200.0, 100.0)), 120);
        assert_eq!(brush_send(&mut touch, moved(7, (100.0, 150.0)), 140), []);
        // A cancel in the hold leaves the tank as it was.
        let mut cancelled = Touch::default();
        brush_send(&mut cancelled, down(7, (100.0, 100.0)), 100);
        brush_send(&mut cancelled, down(2, (200.0, 100.0)), 120);
        brush_send(&mut cancelled, moved(7, (100.0, 150.0)), 140);
        assert_eq!(brush_send(&mut cancelled, TouchEvent::Cancel, 150), [Leave]);
        assert_eq!(
            brush_send(&mut touch, TouchEvent::Tick, 200),
            [Press(Secondary, (150.0, 100.0)), Move((150.0, 125.0))]
        );
    }

    #[test]
    fn two_fingers_that_tap_on_a_painting_tool_scoop_once() {
        let mut touch = Touch::default();
        brush_send(&mut touch, down(7, (100.0, 100.0)), 100);
        assert_eq!(brush_send(&mut touch, down(2, (200.0, 100.0)), 150), []);
        assert_eq!(
            brush_send(&mut touch, up(2), 200),
            [Press(Secondary, (150.0, 100.0)), Release(Secondary)]
        );
        assert_eq!(brush_send(&mut touch, up(7), 210), [Leave]);
    }

    #[test]
    fn a_cancel_mid_pinch_only_leaves() {
        let mut touch = Touch::default();
        brush_send(&mut touch, down(7, (100.0, 100.0)), 100);
        brush_send(&mut touch, down(2, (200.0, 100.0)), 150);
        brush_send(&mut touch, moved(2, (300.0, 100.0)), 200);
        assert_eq!(brush_send(&mut touch, TouchEvent::Cancel, 250), [Leave]);
        assert_eq!(brush_send(&mut touch, moved(2, (400.0, 100.0)), 260), []);
    }

    #[test]
    fn other_tools_two_fingers_scoop_at_once_as_before() {
        for start in [StrokeStart::Held, StrokeStart::Immediate] {
            let mut touch = Touch::default();
            send_with(&mut touch, down(7, (100.0, 100.0)), 100, start);
            assert_eq!(
                send_with(&mut touch, down(2, (200.0, 100.0)), 400, start),
                [Press(Secondary, (150.0, 100.0))]
            );
            assert_eq!(
                send_with(&mut touch, moved(2, (300.0, 100.0)), 450, start),
                [Move((200.0, 100.0))]
            );
        }
    }

    #[test]
    fn cancel_never_taps_and_releases_an_active_stroke() {
        let mut touch = Touch::default();
        assert_eq!(send(&mut touch, moved(7, START), 90), []);
        send(&mut touch, down(7, START), 100);
        assert_eq!(send(&mut touch, TouchEvent::Cancel, 599), [Leave]);
        assert_eq!(touch.deadline(), None);
        assert_eq!(send(&mut touch, up(7), 610), []);
    }

    #[test]
    fn cancel_mid_stroke_leaves_without_releasing() {
        // A release would finish a stroke (drop a netted creature out of
        // the tank, cycle the magnifier): a cancel only ends it.
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        assert_eq!(
            send(&mut touch, moved(7, (60.0, 40.0)), 250),
            [Press(Primary, START), Move((60.0, 40.0))]
        );
        assert_eq!(send(&mut touch, TouchEvent::Cancel, 300), [Leave]);
        assert_eq!(send(&mut touch, moved(7, (80.0, 40.0)), 250), []);
        assert_eq!(send(&mut touch, up(7), 300), []);

        send(&mut touch, down(7, START), 620);
        send(&mut touch, down(2, (60.0, 80.0)), 630);
        assert_eq!(send(&mut touch, TouchEvent::Cancel, 640), [Leave]);
        assert_eq!(send(&mut touch, up(2), 650), []);
    }

    #[test]
    fn a_quick_tap_still_stamps_when_it_lifts() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        assert_eq!(
            send(&mut touch, up(7), 140),
            [Press(Primary, START), Release(Primary), Leave]
        );
    }

    #[test]
    fn a_stroke_is_held_back_until_the_system_has_had_its_chance() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        // Past the slop but inside the hold: nothing reaches the tank yet.
        assert_eq!(send(&mut touch, moved(7, (40.0, 40.0)), 130), []);
        assert_eq!(send(&mut touch, moved(7, (60.0, 40.0)), 160), []);
        // The render thread's clock never ends the hold, and it needs no wake.
        assert_eq!(touch.deadline(), None);
        let mut actions = Vec::new();
        touch.advance(Duration::from_millis(250), |a| actions.push(a));
        assert_eq!(actions, []);
        // A tick from before the hold (a stale one) leaves it held.
        assert_eq!(send(&mut touch, TouchEvent::Tick, 199), []);
        // The finger held still: Kotlin's tick ends the hold. The press
        // lands at the start and replays the path.
        assert_eq!(
            send(&mut touch, TouchEvent::Tick, 200),
            [
                Press(Primary, START),
                Move((40.0, 40.0)),
                Move((60.0, 40.0))
            ]
        );
        assert_eq!(send(&mut touch, TouchEvent::Tick, 201), []);
        assert_eq!(
            send(&mut touch, moved(7, (70.0, 40.0)), 210),
            [Move((70.0, 40.0))]
        );
        assert_eq!(send(&mut touch, up(7), 220), [Release(Primary), Leave]);
    }

    #[test]
    fn a_cancel_timestamped_inside_the_hold_drops_the_stroke_however_late_it_arrives() {
        // The busy UI thread delivers the system's cancel (sent at 90 ms)
        // long after the hold, but before any later event: the render
        // thread's clock passing the hold changes nothing.
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        assert_eq!(send(&mut touch, moved(7, (60.0, 40.0)), 150), []);
        let mut actions = Vec::new();
        touch.advance(Duration::from_millis(400), |a| actions.push(a));
        assert_eq!(actions, []);
        assert_eq!(send(&mut touch, TouchEvent::Cancel, 190), [Leave]);
        // The tick posted for the hold comes after it and finds nothing.
        assert_eq!(send(&mut touch, TouchEvent::Tick, 200), []);
    }

    #[test]
    fn a_second_finger_timestamped_inside_the_hold_scoops_without_pouring() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        assert_eq!(send(&mut touch, moved(7, (40.0, 60.0)), 150), []);
        // Delivered late, after the render thread's clock passed the hold.
        let mut actions = Vec::new();
        touch.advance(Duration::from_millis(300), |a| actions.push(a));
        assert_eq!(actions, []);
        assert_eq!(send(&mut touch, down(2, (60.0, 80.0)), 195), []);
        // Then the hold passes: a scoop, never a pour first.
        assert_eq!(
            send(&mut touch, TouchEvent::Tick, 200),
            [Press(Secondary, (50.0, 70.0))]
        );
        assert_eq!(send(&mut touch, up(2), 250), [Release(Secondary)]);
        assert_eq!(send(&mut touch, up(7), 260), [Leave]);
    }

    #[test]
    fn a_held_l_shaped_drag_replays_its_corner() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        let corner = (60.0, 40.0);
        let end = (60.0, 90.0);
        for (point, ms) in [((40.0, 40.0), 120), (corner, 140), ((60.0, 70.0), 160)] {
            assert_eq!(send(&mut touch, moved(7, point), ms), []);
        }
        assert_eq!(
            send(&mut touch, moved(7, end), 210),
            [
                Press(Primary, START),
                Move((40.0, 40.0)),
                Move(corner),
                Move((60.0, 70.0)),
                Move(end)
            ]
        );
    }

    #[test]
    fn a_held_out_and_back_drag_keeps_its_moves() {
        // The magnifier tells a drag from a tap by the moves it sees: a
        // drag that returns to its start inside the hold still moved.
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        let out = (60.0, 40.0);
        assert_eq!(send(&mut touch, moved(7, out), 130), []);
        assert_eq!(send(&mut touch, moved(7, START), 160), []);
        assert_eq!(
            send(&mut touch, up(7), 180),
            [
                Press(Primary, START),
                Move(out),
                Move(START),
                Release(Primary),
                Leave
            ]
        );
    }

    #[test]
    fn an_immediate_drag_presses_when_it_crosses_the_slop() {
        let net = StrokeStart::Immediate;
        let mut touch = Touch::default();
        send_with(&mut touch, down(7, START), 100, net);
        let at = (60.0, 40.0);
        assert_eq!(
            send_with(&mut touch, moved(7, at), 120, net),
            [Press(Primary, START), Move(at)]
        );
        assert_eq!(send_with(&mut touch, TouchEvent::Tick, 200, net), []);
        // A cancel lets the catch go (a leave, not a release).
        assert_eq!(send_with(&mut touch, TouchEvent::Cancel, 210, net), [Leave]);

        // A second finger inside the hold lets the catch go and holds the
        // scoop back like any other.
        send_with(&mut touch, down(7, START), 300, net);
        send_with(&mut touch, moved(7, (40.0, 60.0)), 320, net);
        assert_eq!(
            send_with(&mut touch, down(2, (60.0, 80.0)), 350, net),
            [Release(Primary)]
        );
        assert_eq!(send_with(&mut touch, TouchEvent::Cancel, 360, net), [Leave]);
    }

    #[test]
    fn a_lift_exactly_at_the_end_of_the_hold_presses_once() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        send(&mut touch, moved(7, (60.0, 40.0)), 150);
        assert_eq!(
            send(&mut touch, up(7), 200),
            [
                Press(Primary, START),
                Move((60.0, 40.0)),
                Release(Primary),
                Leave
            ]
        );
        assert_eq!(send(&mut touch, TouchEvent::Tick, 200), []);
    }

    #[test]
    fn a_swipe_the_system_claims_after_it_starts_leaves_no_change() {
        // ACTION_DOWN, a move past the slop, then the system's ACTION_CANCEL.
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        assert_eq!(send(&mut touch, moved(7, (20.0, 10.0)), 150), []);
        assert_eq!(send(&mut touch, TouchEvent::Cancel, 180), [Leave]);
        assert_eq!(touch.deadline(), None);
        // A down followed straight by a cancel leaves nothing either.
        send(&mut touch, down(7, START), 300);
        assert_eq!(send(&mut touch, TouchEvent::Cancel, 310), [Leave]);
        // And a two-finger scoop that starts inside the hold.
        send(&mut touch, down(7, START), 400);
        assert_eq!(send(&mut touch, down(2, (60.0, 80.0)), 420), []);
        assert_eq!(send(&mut touch, moved(2, (70.0, 80.0)), 450), []);
        assert_eq!(send(&mut touch, TouchEvent::Cancel, 460), [Leave]);
    }

    #[test]
    fn a_flick_that_lifts_inside_the_hold_is_the_tanks() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        send(&mut touch, moved(7, (60.0, 40.0)), 140);
        assert_eq!(
            send(&mut touch, up(7), 160),
            [
                Press(Primary, START),
                Move((60.0, 40.0)),
                Release(Primary),
                Leave
            ]
        );
    }

    #[test]
    fn a_scoop_that_starts_inside_the_hold_presses_at_its_first_midpoint() {
        let mut touch = Touch::default();
        send(&mut touch, down(7, START), 100);
        send(&mut touch, moved(7, (40.0, 60.0)), 120);
        assert_eq!(send(&mut touch, down(2, (60.0, 80.0)), 150), []);
        assert_eq!(send(&mut touch, moved(2, (70.0, 80.0)), 180), []);
        assert_eq!(
            send(&mut touch, moved(2, (80.0, 80.0)), 200),
            [
                Press(Secondary, (50.0, 70.0)),
                Move((55.0, 70.0)),
                Move((60.0, 70.0))
            ]
        );
        assert_eq!(send(&mut touch, up(2), 250), [Release(Secondary)]);
        assert_eq!(send(&mut touch, up(7), 260), [Leave]);
    }

    #[test]
    fn a_thin_bottom_gesture_band_is_widened_to_32_dp() {
        let thin = HudInsets {
            left: 40,
            top: 0,
            right: 40,
            bottom: 20,
        };
        let margins = gesture_margins(thin, 2.75);
        assert_eq!(margins, HudInsets { bottom: 88, ..thin });
        // A wide band is kept, and no band (a TV, no gestures) stays none.
        assert_eq!(gesture_margins(EDGES, 1.0), EDGES);
        assert_eq!(
            gesture_margins(HudInsets::default(), 3.0),
            HudInsets::default()
        );

        // A swipe along the bottom to switch apps, 60 px up on a 20 px inset.
        let mut filter = EdgeFilter::default();
        let along_bottom = (500.0, 2340.0);
        assert!(takes(&mut filter, down(1, along_bottom), thin, SURFACE));
        filter = EdgeFilter::default();
        assert_eq!(
            filter.admit(down(1, along_bottom), margins, SURFACE, false),
            Admission::Edge(GestureEdges {
                bottom: true,
                ..GestureEdges::default()
            })
        );
        filter.admit(TouchEvent::Cancel, margins, SURFACE, false);
        assert!(takes(
            &mut filter,
            down(2, (500.0, 2311.0)),
            margins,
            SURFACE
        ));
    }

    #[test]
    fn the_palette_fits_above_the_bottom_gesture_band() {
        use desktank_render::{Layout, PaletteLayout, PaletteOrientation, PaletteShape};
        // A tall Tools column on a phone with a thin home-bar inset: the
        // safe area alone lets its last slot sit in the widened band.
        let gestures = gesture_margins(
            HudInsets {
                bottom: 20,
                ..HudInsets::default()
            },
            2.75,
        );
        let safe = HudInsets {
            top: 90,
            ..HudInsets::default()
        };
        let shape = PaletteShape {
            tabs: 6,
            subs: 4,
            items: 20,
            morphs: 0,
            settings: true,
            size: false,
        };
        let surface = (1080, 2170);
        let grid = Layout::fit((64, 140), surface);
        let fit = |insets| {
            let layout = PaletteLayout::fit_in(
                surface,
                &grid,
                shape,
                30,
                insets,
                PaletteOrientation::Vertical,
            );
            layout.origin.1 + layout.size().1
        };
        let band_top = surface.1 - gestures.bottom;
        assert!(
            fit(safe) > band_top,
            "the case this guards: {} {band_top}",
            fit(safe)
        );
        let area = hud_area(safe, gestures);
        assert_eq!(area, HudInsets { bottom: 88, ..safe });
        let bottom = fit(area);
        assert!(bottom <= band_top, "{bottom} > {band_top}");
        // So the palette's lowest pixel row takes a tap.
        let mut filter = EdgeFilter::default();
        assert!(takes(
            &mut filter,
            down(1, (500.0, f64::from(bottom - 1))),
            gestures,
            surface
        ));
        // A safe area already clear of the band is kept.
        let tall = HudInsets {
            bottom: 120,
            ..safe
        };
        assert_eq!(hud_area(tall, gestures), tall);
    }

    const SURFACE: (u32, u32) = (1080, 2400);
    const EDGES: HudInsets = HudInsets {
        left: 40,
        top: 0,
        right: 40,
        bottom: 60,
    };

    /// Whether the tank takes `event`, which doesn't land on the HUD.
    fn takes(
        filter: &mut EdgeFilter,
        event: TouchEvent,
        edges: HudInsets,
        size: (u32, u32),
    ) -> bool {
        filter.admit(event, edges, size, false) == Admission::Taken
    }

    fn admits(filter: &mut EdgeFilter, event: TouchEvent) -> bool {
        takes(filter, event, EDGES, SURFACE)
    }

    #[test]
    fn the_first_fingers_edge_is_kept_until_it_lifts() {
        let mut filter = EdgeFilter::default();
        let side = GestureEdges {
            side: true,
            ..GestureEdges::default()
        };
        let bottom = GestureEdges {
            bottom: true,
            ..GestureEdges::default()
        };
        for (id, point, edges) in [
            (1, (10.0, 500.0), side),
            (2, (1050.0, 500.0), side),
            (3, (500.0, 2350.0), bottom),
        ] {
            for event in [
                down(id, point),
                moved(id, (500.0, 1000.0)),
                TouchEvent::Up { id, point },
            ] {
                assert_eq!(
                    filter.admit(event, EDGES, SURFACE, false),
                    Admission::Edge(edges)
                );
            }
        }
        // The edge is a half-open margin: just clear of it is the tank's.
        assert!(admits(&mut filter, down(4, (40.0, 500.0))));
        assert!(admits(&mut filter, down(5, (1039.0, 500.0))));
        assert!(admits(&mut filter, down(6, (500.0, 2339.0))));
        // The top has no margin here, and a lifted finger's id is the tank's again.
        assert!(admits(&mut filter, down(7, (500.0, 0.0))));
        assert!(admits(&mut filter, down(1, (500.0, 500.0))));
    }

    #[test]
    fn a_finger_that_starts_clear_may_wander_into_an_edge_and_a_cancel_forgets_the_rest() {
        let mut filter = EdgeFilter::default();
        assert!(admits(&mut filter, down(1, (500.0, 500.0))));
        let edge_move = moved(1, (5.0, 500.0));
        assert!(admits(&mut filter, edge_move));
        assert!(admits(
            &mut filter,
            TouchEvent::Up {
                id: 1,
                point: (5.0, 500.0)
            }
        ));

        let admission = filter.admit(down(2, (5.0, 500.0)), EDGES, SURFACE, false);
        assert!(matches!(admission, Admission::Edge(_)));
        assert_eq!(
            filter.admit(TouchEvent::Cancel, EDGES, SURFACE, false),
            admission
        );
        // The cancel dropped every finger, so finger 2 starts afresh.
        assert!(admits(&mut filter, down(2, (500.0, 500.0))));
        // No margins at all (a TV or a three-button bar) filters nothing.
        assert!(takes(
            &mut filter,
            down(3, (0.0, 0.0)),
            HudInsets::default(),
            SURFACE
        ));
    }

    #[test]
    fn a_second_finger_in_an_edge_leaves_the_first_fingers_gesture_the_tanks() {
        let mut filter = EdgeFilter::default();
        assert!(admits(&mut filter, down(1, (500.0, 1000.0))));
        assert!(!admits(&mut filter, down(2, (500.0, 2350.0))));
        assert!(admits(&mut filter, moved(1, (500.0, 1100.0))));
        assert!(!admits(&mut filter, moved(2, (500.0, 2000.0))));
        assert!(!admits(
            &mut filter,
            TouchEvent::Up {
                id: 2,
                point: (500.0, 2000.0)
            }
        ));
        assert!(admits(
            &mut filter,
            TouchEvent::Up {
                id: 1,
                point: (500.0, 1100.0)
            }
        ));
    }

    /// A 24 dp back-gesture edge on each side at 2.75 px per dp.
    const BACK_EDGES: HudInsets = HudInsets {
        left: 66,
        top: 66,
        right: 66,
        bottom: 88,
    };

    #[derive(Default)]
    struct EdgeTank {
        filter: EdgeFilter,
        touch: Touch,
    }

    impl EdgeTank {
        fn send(&mut self, event: TouchEvent, ms: u64) -> Vec<TouchAction> {
            self.send_with(event, ms, StrokeStart::Held)
        }

        fn send_with(
            &mut self,
            event: TouchEvent,
            ms: u64,
            start: StrokeStart,
        ) -> Vec<TouchAction> {
            let at = Duration::from_millis(ms);
            let mut actions = Vec::new();
            match self.filter.admit(event, BACK_EDGES, SURFACE, false) {
                Admission::Edge(edge) => {
                    self.touch
                        .handle_edge(event, at, start, edge, |action| actions.push(action));
                }
                Admission::Taken => {
                    self.touch
                        .handle(event, at, start, |action| actions.push(action));
                }
                Admission::Ignored | Admission::TapOnly => unreachable!("{event:?}"),
            }
            actions
        }
    }

    #[test]
    fn a_quick_edge_tap_stamps_at_the_start() {
        let mut tank = EdgeTank::default();
        for point in [(30.0, 1000.0), (1050.0, 1000.0), (500.0, 2350.0)] {
            assert_eq!(tank.send(down(1, point), 100), []);
            assert_eq!(
                tank.send(TouchEvent::Up { id: 1, point }, 130),
                [Press(Primary, point), Release(Primary), Leave]
            );
        }
    }

    #[test]
    fn a_still_edge_long_press_inspects_without_painting() {
        let mut tank = EdgeTank::default();
        let point = (500.0, 2350.0);
        assert_eq!(tank.send(down(1, point), 100), []);
        assert_eq!(tank.send(TouchEvent::Tick, 280), []);
        let mut actions = Vec::new();
        assert_eq!(tank.touch.deadline(), Some(Duration::from_millis(600)));
        tank.touch
            .advance(Duration::from_millis(600), |action| actions.push(action));
        assert_eq!(actions, [InspectAt(point)]);
        assert_eq!(tank.send(TouchEvent::Up { id: 1, point }, 620), [Leave]);
    }

    #[test]
    fn a_stroke_along_a_side_previews_after_the_hold_and_paints_on_lift() {
        let mut tank = EdgeTank::default();
        let start = (30.0, 1000.0);
        assert_eq!(tank.send(down(1, start), 100), []);
        assert_eq!(tank.send(moved(1, (35.0, 1040.0)), 140), []);
        assert_eq!(tank.send(TouchEvent::Tick, 200), []);
        assert_eq!(tank.send(moved(1, (40.0, 1090.0)), 240), []);
        assert_eq!(
            tank.send(TouchEvent::Tick, 280),
            [PreviewStroke(Primary, (40.0, 1090.0))]
        );
        assert_eq!(
            tank.send(
                TouchEvent::Up {
                    id: 1,
                    point: (40.0, 1090.0)
                },
                300
            ),
            [
                Press(Primary, start),
                Move((35.0, 1040.0)),
                Move((40.0, 1090.0)),
                Release(Primary),
                Leave
            ]
        );
    }

    #[test]
    fn a_slow_inward_stroke_waits_for_a_clean_lift_and_replays_from_the_edge() {
        let mut tank = EdgeTank::default();
        let start = (30.0, 1000.0);
        assert_eq!(tank.send(down(1, start), 100), []);
        assert_eq!(tank.send(moved(1, (50.0, 1000.0)), 160), []);
        assert_eq!(tank.send(TouchEvent::Tick, 280), []);
        let point = (80.0, 1000.0);
        assert_eq!(
            tank.send(TouchEvent::Up { id: 1, point }, 300),
            [
                Press(Primary, start),
                Move((50.0, 1000.0)),
                Move(point),
                Release(Primary),
                Leave
            ]
        );
    }

    #[test]
    fn fast_back_home_and_quick_switch_swipes_never_press_even_if_they_lift() {
        let mut tank = EdgeTank::default();
        for (start, end) in [
            ((30.0, 1000.0), (200.0, 1000.0)),
            ((1050.0, 1000.0), (880.0, 1000.0)),
            ((500.0, 2350.0), (500.0, 2200.0)),
            ((500.0, 2350.0), (700.0, 2350.0)),
        ] {
            assert_eq!(tank.send(down(1, start), 100), []);
            assert_eq!(tank.send(moved(1, end), 140), []);
            assert_eq!(tank.send(TouchEvent::Tick, 200), []);
            assert_eq!(
                tank.send(TouchEvent::Up { id: 1, point: end }, 210),
                [Leave]
            );
            // A lift may be the first sample outside the slop.
            assert_eq!(tank.send(down(1, start), 500), []);
            assert_eq!(
                tank.send(TouchEvent::Up { id: 1, point: end }, 540),
                [Leave]
            );
        }
    }

    #[test]
    fn top_and_corner_starts_recognize_every_applicable_swipe() {
        let mut tank = EdgeTank::default();
        for (start, end) in [
            ((500.0, 40.0), (500.0, 240.0)),
            ((20.0, 40.0), (220.0, 40.0)),
            ((20.0, 40.0), (20.0, 240.0)),
        ] {
            assert_eq!(tank.send(down(1, start), 100), []);
            assert_eq!(tank.send(moved(1, end), 140), []);
            assert_eq!(
                tank.send(TouchEvent::Up { id: 1, point: end }, 160),
                [Leave]
            );
        }

        let start = (500.0, 40.0);
        let early = (500.0, 60.0);
        let end = (500.0, 85.0);
        assert_eq!(tank.send(down(1, start), 200), []);
        assert_eq!(tank.send(moved(1, early), 260), []);
        assert_eq!(tank.send(TouchEvent::Tick, 380), []);
        assert_eq!(
            tank.send(TouchEvent::Up { id: 1, point: end }, 410),
            [
                Press(Primary, start),
                Move(early),
                Move(end),
                Release(Primary),
                Leave
            ]
        );
    }

    #[test]
    fn brisk_side_and_bottom_strokes_preview_after_the_window_and_paint_on_lift() {
        let mut tank = EdgeTank::default();
        for (start, first, next, end, lift_at) in [
            (
                (20.0, 1000.0),
                (100.0, 1000.0),
                (460.0, 1000.0),
                (1020.0, 1000.0),
                700,
            ),
            (
                (100.0, 2350.0),
                (180.0, 2350.0),
                (480.0, 2350.0),
                (920.0, 2350.0),
                600,
            ),
        ] {
            assert_eq!(tank.send(down(1, start), 100), []);
            assert_eq!(tank.send(moved(1, first), 140), []);
            assert_eq!(tank.send(TouchEvent::Tick, 280), []);
            assert_eq!(
                tank.send(moved(1, next), 320),
                [PreviewStroke(Primary, next)]
            );
            assert_eq!(
                tank.send(TouchEvent::Up { id: 1, point: end }, lift_at),
                [
                    Press(Primary, start),
                    Move(first),
                    Move(next),
                    Move(end),
                    Release(Primary),
                    Leave
                ]
            );
        }
    }

    #[test]
    fn a_fast_side_drag_after_a_hold_is_paint_even_if_it_lifts_quickly() {
        let mut tank = EdgeTank::default();
        let start = (20.0, 1000.0);
        let first = (280.0, 1000.0);
        let end = (520.0, 1000.0);
        assert_eq!(tank.send(down(1, start), 100), []);
        assert_eq!(tank.send(TouchEvent::Tick, 280), []);
        assert_eq!(tank.send(moved(1, first), 410), []);
        assert_eq!(
            tank.send(TouchEvent::Up { id: 1, point: end }, 460),
            [
                Press(Primary, start),
                Move(first),
                Move(end),
                Release(Primary),
                Leave
            ]
        );
    }

    #[test]
    fn an_edge_swipe_canceled_after_the_tick_or_preview_does_not_paint() {
        let mut tank = EdgeTank::default();
        for (start, first) in [
            ((20.0, 1000.0), (40.0, 1000.0)),
            ((60.0, 1000.0), (40.0, 1000.0)),
            ((500.0, 2350.0), (500.0, 2370.0)),
        ] {
            assert_eq!(tank.send(down(1, start), 100), []);
            assert_eq!(tank.send(TouchEvent::Tick, 280), []);
            assert_eq!(tank.send(moved(1, first), 300), []);
            assert_eq!(tank.send(TouchEvent::Cancel, 310), [Leave]);
        }

        let start = (20.0, 1000.0);
        let first = (40.0, 1000.0);
        let next = (90.0, 1000.0);
        assert_eq!(tank.send(down(1, start), 400), []);
        assert_eq!(tank.send(moved(1, first), 450), []);
        assert_eq!(tank.send(TouchEvent::Tick, 580), []);
        assert_eq!(
            tank.send(moved(1, next), 630),
            [PreviewStroke(Primary, next)]
        );
        assert_eq!(tank.send(TouchEvent::Cancel, 640), [Leave]);
    }

    #[test]
    fn an_immediate_tool_at_the_edge_waits_for_a_clean_lift() {
        let mut tank = EdgeTank::default();
        let start = (20.0, 1000.0);
        let point = (20.0, 1070.0);
        let net = StrokeStart::Immediate;
        assert_eq!(tank.send_with(down(1, start), 100, net), []);
        assert_eq!(tank.send_with(moved(1, point), 130, net), []);
        assert_eq!(tank.send_with(TouchEvent::Cancel, 140, net), [Leave]);

        assert_eq!(tank.send_with(down(1, start), 200, net), []);
        assert_eq!(tank.send_with(moved(1, point), 240, net), []);
        assert_eq!(
            tank.send_with(TouchEvent::Up { id: 1, point }, 260, net),
            [Press(Primary, start), Move(point), Release(Primary), Leave]
        );
    }

    #[test]
    fn a_cancel_drops_a_navigation_shaped_edge_scoop_even_after_the_hold() {
        let mut tank = EdgeTank::default();
        assert_eq!(tank.send(down(1, (500.0, 2350.0)), 100), []);
        assert_eq!(tank.send(down(2, (600.0, 2300.0)), 125), []);
        assert_eq!(tank.send(moved(1, (500.0, 2328.0)), 200), []);
        assert_eq!(tank.send(TouchEvent::Tick, 280), []);
        assert_eq!(
            tank.send(
                TouchEvent::Up {
                    id: 2,
                    point: (600.0, 2300.0)
                },
                300
            ),
            []
        );
        assert_eq!(tank.send(TouchEvent::Cancel, 330), [Leave]);
        assert_eq!(tank.touch.deadline(), None);
    }

    #[test]
    fn two_fingers_in_the_edge_preview_then_scoop_after_both_lift() {
        let mut tank = EdgeTank::default();
        assert_eq!(tank.send(down(1, (30.0, 1000.0)), 100), []);
        assert_eq!(tank.send(down(2, (45.0, 1040.0)), 125), []);
        assert_eq!(tank.send(moved(1, (30.0, 1020.0)), 180), []);
        assert_eq!(
            tank.send(TouchEvent::Tick, 280),
            [PreviewStroke(Secondary, (37.5, 1030.0))]
        );
        assert_eq!(
            tank.send(
                TouchEvent::Up {
                    id: 1,
                    point: (30.0, 1020.0)
                },
                300
            ),
            []
        );
        assert_eq!(
            tank.send(
                TouchEvent::Up {
                    id: 2,
                    point: (45.0, 1040.0)
                },
                310
            ),
            [
                Press(Secondary, (37.5, 1020.0)),
                Move((37.5, 1030.0)),
                Release(Secondary),
                Leave
            ]
        );
    }

    #[test]
    fn a_brush_scoop_from_an_edge_waits_for_a_clean_lift() {
        let mut tank = EdgeTank::default();
        let mut actions = tank.send_with(down(1, (30.0, 1000.0)), 0, StrokeStart::Brush);
        actions.extend(tank.send_with(down(2, (300.0, 1000.0)), 50, StrokeStart::Brush));
        actions.extend(tank.send_with(moved(1, (30.0, 1100.0)), 300, StrokeStart::Brush));
        actions.extend(tank.send_with(moved(2, (300.0, 1100.0)), 300, StrokeStart::Brush));
        assert!(
            !actions.iter().any(|a| matches!(a, Press(..))),
            "pressed during the edge hold: {actions:?}"
        );
        assert_eq!(
            tank.send_with(TouchEvent::Cancel, 330, StrokeStart::Brush),
            [Leave]
        );
    }

    #[test]
    fn a_brush_pinch_from_an_edge_resizes_live_and_never_presses() {
        let mut tank = EdgeTank::default();
        let mut actions = tank.send_with(down(1, (30.0, 1000.0)), 0, StrokeStart::Brush);
        actions.extend(tank.send_with(down(2, (300.0, 1000.0)), 50, StrokeStart::Brush));
        actions.extend(tank.send_with(moved(2, (600.0, 1000.0)), 300, StrokeStart::Brush));
        assert!(
            actions.iter().any(|a| matches!(a, Pinch { .. })),
            "{actions:?}"
        );
        assert!(
            !actions.iter().any(|a| matches!(a, Press(..))),
            "{actions:?}"
        );
    }

    #[test]
    fn an_edge_pair_that_loses_a_finger_does_not_scoop_where_the_other_lifts() {
        let mut tank = EdgeTank::default();
        let mut actions = tank.send_with(down(1, (30.0, 1000.0)), 0, StrokeStart::Brush);
        actions.extend(tank.send_with(down(2, (60.0, 1000.0)), 20, StrokeStart::Brush));
        actions.extend(tank.send_with(
            TouchEvent::Up {
                id: 1,
                point: (30.0, 1000.0),
            },
            40,
            StrokeStart::Brush,
        ));
        actions.extend(tank.send_with(moved(2, (700.0, 400.0)), 400, StrokeStart::Brush));
        actions.extend(tank.send_with(
            TouchEvent::Up {
                id: 2,
                point: (700.0, 400.0),
            },
            450,
            StrokeStart::Brush,
        ));
        assert!(
            !actions.iter().any(|a| matches!(a, Press(..))),
            "{actions:?}"
        );
    }

    #[test]
    fn a_reused_pointer_id_does_not_inherit_the_edge_fingers_motion() {
        let mut tank = EdgeTank::default();
        let start = (30.0, 1000.0);
        let middle = (200.0, 1000.0);
        let next = (400.0, 1000.0);
        assert_eq!(tank.send(down(1, start), 100), []);
        assert_eq!(tank.send(down(2, middle), 120), []);
        assert_eq!(
            tank.send(
                TouchEvent::Up {
                    id: 1,
                    point: start
                },
                130
            ),
            []
        );
        assert_eq!(tank.send(down(1, next), 140), []);
        assert_eq!(tank.send(TouchEvent::Up { id: 1, point: next }, 150), []);
        assert_eq!(
            tank.send(
                TouchEvent::Up {
                    id: 2,
                    point: middle
                },
                160
            ),
            [Press(Secondary, (300.0, 1000.0)), Release(Secondary), Leave]
        );
    }

    #[test]
    fn an_edge_placement_can_lift_in_the_band_but_a_swipe_leaves_only_a_preview() {
        let mut tank = EdgeTank::default();
        let placement = StrokeStart::Placement;
        let start = (500.0, 2350.0);
        assert_eq!(
            tank.send_with(down(1, start), 100, placement),
            [TouchAction::BeginPlacement(start)]
        );
        let point = (506.0, 2350.0);
        assert_eq!(
            tank.send_with(TouchEvent::Up { id: 1, point }, 140, placement),
            [TouchAction::MovePlacement(point), Release(Primary), Leave]
        );
        assert_eq!(
            tank.send_with(down(1, start), 200, placement),
            [TouchAction::BeginPlacement(start)]
        );
        let end = (500.0, 2200.0);
        assert_eq!(
            tank.send_with(moved(1, end), 240, placement),
            [TouchAction::MovePlacement(end)]
        );
        assert_eq!(tank.send_with(TouchEvent::Cancel, 250, placement), [Leave]);

        assert_eq!(
            tank.send_with(down(1, start), 300, placement),
            [TouchAction::BeginPlacement(start)]
        );
        assert_eq!(
            tank.send_with(TouchEvent::Up { id: 1, point: end }, 340, placement),
            [Leave]
        );
    }

    #[test]
    fn a_hud_touch_in_a_side_edge_is_tap_only_and_the_bottom_band_still_ignores_it() {
        let mut filter = EdgeFilter::default();
        let slot = (30.0, 1000.0);
        let tap_only = |filter: &mut EdgeFilter, event| {
            filter.admit(event, BACK_EDGES, SURFACE, true) == Admission::TapOnly
        };
        assert!(tap_only(&mut filter, down(1, slot)));
        assert!(tap_only(&mut filter, moved(1, (32.0, 1001.0))));
        assert!(tap_only(&mut filter, TouchEvent::Tick));
        // A second finger on the tank can't pour: the gesture is the HUD's.
        assert!(tap_only(&mut filter, down(2, (500.0, 1000.0))));
        assert!(tap_only(&mut filter, TouchEvent::Up { id: 2, point: slot }));
        assert!(tap_only(&mut filter, TouchEvent::Up { id: 1, point: slot }));
        // Every finger lifted: the next gesture is judged afresh.
        assert!(admits(&mut filter, down(3, (500.0, 1000.0))));
        assert!(admits(&mut filter, TouchEvent::Cancel));

        // A system swipe from the slot cancels: the cancel is the HUD's too.
        assert!(tap_only(&mut filter, down(1, slot)));
        assert!(tap_only(&mut filter, moved(1, (300.0, 1000.0))));
        assert!(tap_only(&mut filter, TouchEvent::Cancel));
        assert!(admits(&mut filter, down(2, (500.0, 1000.0))));
        assert!(admits(&mut filter, TouchEvent::Cancel));

        // The HUD fits above the bottom band, so a touch there is the system's.
        let band = (30.0, 2350.0);
        assert_eq!(
            filter.admit(down(1, band), BACK_EDGES, SURFACE, true),
            Admission::Ignored
        );
        assert_eq!(
            filter.admit(
                TouchEvent::Up { id: 1, point: band },
                BACK_EDGES,
                SURFACE,
                true
            ),
            Admission::Ignored
        );
        // Clear of the margins the HUD's touches are simply taken.
        assert_eq!(
            filter.admit(down(1, (500.0, 1000.0)), BACK_EDGES, SURFACE, true),
            Admission::Taken
        );
    }
}
