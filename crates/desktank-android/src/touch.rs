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
const COMMIT_DELAY: Duration = Duration::from_millis(100);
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
}

impl TouchEvent {
    pub fn in_system_edge(self, edges: HudInsets, size: (u32, u32)) -> bool {
        match self {
            Self::Down { point, .. } | Self::Move { point, .. } | Self::Up { point, .. } => {
                inside_edges(point, edges, size)
            }
            Self::Cancel => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchAction {
    Press(Button, Point),
    Move(Point),
    BeginPlacement(Point),
    MovePlacement(Point),
    Release(Button),
    Leave,
    InspectAt(Point),
}

#[derive(Debug, Default)]
enum Mode {
    Pending {
        start: Point,
        slop: f64,
        deadline: Duration,
        commit_at: Duration,
    },
    /// A stroke (or scoop) that has started but not yet been pressed: the
    /// system may still take the touch until `commit_at`.
    Held {
        button: Button,
        start: Point,
        latest: Point,
        commit_at: Duration,
    },
    Placement,
    Stroke,
    Scoop,
    #[default]
    Done,
}

#[derive(Debug, Default)]
pub struct Touch {
    // In order of arrival: the first two fingers define the scoop midpoint.
    fingers: Vec<(PointerId, Point)>,
    mode: Mode,
}

impl Touch {
    pub fn deadline(&self) -> Option<Duration> {
        match self.mode {
            Mode::Pending { deadline, .. } => Some(deadline),
            Mode::Held { commit_at, .. } => Some(commit_at),
            _ => None,
        }
    }

    pub fn advance(&mut self, now: Duration, mut emit: impl FnMut(TouchAction)) {
        match self.mode {
            Mode::Pending {
                start, deadline, ..
            } if now >= deadline => {
                self.mode = Mode::Done;
                emit(TouchAction::InspectAt(start));
            }
            Mode::Held { commit_at, .. } if now >= commit_at => self.commit(emit),
            _ => {}
        }
    }

    /// Presses a held stroke at its start and catches up with the finger.
    fn commit(&mut self, mut emit: impl FnMut(TouchAction)) {
        if let Mode::Held {
            button,
            start,
            latest,
            ..
        } = self.mode
        {
            self.mode = match button {
                Button::Primary => Mode::Stroke,
                Button::Secondary => Mode::Scoop,
            };
            emit(TouchAction::Press(button, start));
            if latest != start {
                emit(TouchAction::Move(latest));
            }
        }
    }

    pub fn handle(
        &mut self,
        event: TouchEvent,
        at: Duration,
        placement: bool,
        mut emit: impl FnMut(TouchAction),
    ) {
        if event == TouchEvent::Cancel {
            self.cancel(emit);
            return;
        }
        // An input event may be queued across the deadline while the render
        // thread is busy. Resolve it in event-time order.
        self.advance(at, &mut emit);
        match event {
            TouchEvent::Down { id, point, density } => {
                self.down(id, point, density, at, placement, emit);
            }
            TouchEvent::Move { id, point } => self.moved(id, point, at, emit),
            TouchEvent::Up { id, point } => self.up(id, point, emit),
            TouchEvent::Cancel => {}
        }
    }

    fn down(
        &mut self,
        id: PointerId,
        point: Point,
        density: f64,
        at: Duration,
        placement: bool,
        mut emit: impl FnMut(TouchAction),
    ) {
        if self.fingers.iter().any(|&(finger, _)| finger == id) {
            return;
        }
        self.fingers.push((id, point));
        match self.fingers.as_slice() {
            [_] if placement => {
                self.mode = Mode::Placement;
                emit(TouchAction::BeginPlacement(point));
            }
            [_] => {
                self.mode = Mode::Pending {
                    start: point,
                    slop: TOUCH_SLOP * density,
                    deadline: at + LONG_PRESS,
                    commit_at: at + COMMIT_DELAY,
                };
            }
            [(_, a), (_, b)] => {
                let centre = midpoint(*a, *b);
                match self.mode {
                    // Nothing pressed yet: the scoop is held back in its place.
                    Mode::Pending { commit_at, .. } | Mode::Held { commit_at, .. }
                        if at < commit_at =>
                    {
                        self.mode = Mode::Held {
                            button: Button::Secondary,
                            start: centre,
                            latest: centre,
                            commit_at,
                        };
                    }
                    Mode::Pending { .. } | Mode::Stroke => {
                        if matches!(self.mode, Mode::Stroke) {
                            emit(TouchAction::Release(Button::Primary));
                        }
                        self.mode = Mode::Scoop;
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
        if let Mode::Pending {
            start,
            slop,
            commit_at,
            ..
        } = self.mode
            && (point.0 - start.0).hypot(point.1 - start.1) >= slop
        {
            if at < commit_at {
                self.mode = Mode::Held {
                    button: Button::Primary,
                    start,
                    latest: point,
                    commit_at,
                };
                return;
            }
            self.mode = Mode::Stroke;
            emit(TouchAction::Press(Button::Primary, start));
        }
        let centre = match self.fingers.as_slice() {
            [(_, a), (_, b), ..] => Some(midpoint(*a, *b)),
            _ => None,
        };
        match &mut self.mode {
            Mode::Placement => emit(TouchAction::MovePlacement(point)),
            Mode::Held {
                button: Button::Primary,
                latest,
                ..
            } => *latest = point,
            Mode::Held {
                button: Button::Secondary,
                latest,
                ..
            } => *latest = centre.unwrap_or(*latest),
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
        match self.mode {
            Mode::Pending { start, .. } => {
                emit(TouchAction::Press(Button::Primary, start));
                emit(TouchAction::Release(Button::Primary));
            }
            Mode::Placement => {
                emit(TouchAction::MovePlacement(point));
                emit(TouchAction::Release(Button::Primary));
            }
            Mode::Held { .. } | Mode::Stroke | Mode::Scoop => {
                // The system didn't claim a quick flick before it lifted: it's the tank's.
                self.commit(&mut emit);
                match self.mode {
                    Mode::Stroke => emit(TouchAction::Release(Button::Primary)),
                    Mode::Scoop => emit(TouchAction::Release(Button::Secondary)),
                    _ => {}
                }
            }
            Mode::Done => {}
        }
        self.mode = Mode::Done;
        if self.fingers.is_empty() {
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
        if !self.fingers.is_empty() {
            self.mode = Mode::Done;
            self.fingers.clear();
            emit(TouchAction::Leave);
        }
    }

    /// An extra finger or a system margin abandons the placement. Keep
    /// tracking the contacts until they lift so the gesture cannot restart.
    pub fn cancel_placement(&mut self, emit: impl FnOnce(TouchAction)) {
        if matches!(self.mode, Mode::Placement) {
            self.mode = Mode::Done;
            emit(TouchAction::Leave);
        }
    }
}

/// Drops the touches that start where the system takes swipes (the back,
/// home and recents gestures), so a swipe between apps never edits the tank.
/// A finger that starts clear of the margins is the tank's even if it
/// wanders into them, and one that starts inside them is ignored until it
/// lifts. A gesture whose first finger starts inside them is the system's
/// whole: every other finger that lands before they have all lifted is
/// ignored too, so a second finger can't pour while the swipe is under way.
#[derive(Debug, Default)]
pub struct EdgeFilter {
    /// Every finger that is down, in arrival order.
    down: Vec<PointerId>,
    ignored: Vec<PointerId>,
    /// The first finger of this gesture started inside the margins.
    system_gesture: bool,
}

impl EdgeFilter {
    /// Whether the tank takes `event` on a `size` surface whose system
    /// gesture margins are `edges`.
    pub fn admits(&mut self, event: TouchEvent, edges: HudInsets, size: (u32, u32)) -> bool {
        match event {
            TouchEvent::Down { id, point, .. } => {
                if self.down.contains(&id) {
                    return !self.ignored.contains(&id);
                }
                let first = self.down.is_empty();
                self.down.push(id);
                let inside = inside_edges(point, edges, size);
                if first {
                    self.system_gesture = inside;
                }
                let ignore = inside || self.system_gesture;
                if ignore {
                    self.ignored.push(id);
                }
                !ignore
            }
            TouchEvent::Move { id, .. } => !self.system_gesture && !self.ignored.contains(&id),
            TouchEvent::Up { id, .. } => {
                let admitted = !self.system_gesture && !self.ignored.contains(&id);
                self.down.retain(|&finger| finger != id);
                self.ignored.retain(|&ignored| ignored != id);
                if self.down.is_empty() {
                    *self = Self::default();
                }
                admitted
            }
            TouchEvent::Cancel => {
                *self = Self::default();
                true
            }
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

fn inside_edges(point: Point, edges: HudInsets, size: (u32, u32)) -> bool {
    let (x, y) = point;
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    (edges.left > 0 && x < f64::from(edges.left))
        || (edges.right > 0 && x >= width - f64::from(edges.right))
        || (edges.top > 0 && y < f64::from(edges.top))
        || (edges.bottom > 0 && y >= height - f64::from(edges.bottom))
}

fn midpoint(a: Point, b: Point) -> Point {
    (f64::midpoint(a.0, b.0), f64::midpoint(a.1, b.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Button::{Primary, Secondary};
    use TouchAction::{InspectAt, Leave, Move, Press, Release};

    const START: Point = (20.0, 40.0);

    fn send(touch: &mut Touch, event: TouchEvent, ms: u64) -> Vec<TouchAction> {
        let mut actions = Vec::new();
        touch.handle(event, Duration::from_millis(ms), false, |a| actions.push(a));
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
        assert_eq!(touch.deadline(), Some(Duration::from_millis(200)));
        let mut actions = Vec::new();
        touch.advance(Duration::from_millis(199), |a| actions.push(a));
        assert_eq!(actions, []);
        // Then the press lands at the start and catches up with the finger.
        touch.advance(Duration::from_millis(200), |a| actions.push(a));
        assert_eq!(actions, [Press(Primary, START), Move((60.0, 40.0))]);
        assert_eq!(touch.deadline(), None);
        assert_eq!(
            send(&mut touch, moved(7, (70.0, 40.0)), 210),
            [Move((70.0, 40.0))]
        );
        assert_eq!(send(&mut touch, up(7), 220), [Release(Primary), Leave]);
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
        assert!(filter.admits(down(1, along_bottom), thin, SURFACE));
        filter = EdgeFilter::default();
        assert!(!filter.admits(down(1, along_bottom), margins, SURFACE));
        assert!(!filter.admits(moved(1, (900.0, 2340.0)), margins, SURFACE));
        assert!(!filter.admits(
            TouchEvent::Up {
                id: 1,
                point: (900.0, 2340.0)
            },
            margins,
            SURFACE
        ));
        assert!(filter.admits(down(2, (500.0, 2311.0)), margins, SURFACE));
    }

    const SURFACE: (u32, u32) = (1080, 2400);
    const EDGES: HudInsets = HudInsets {
        left: 40,
        top: 0,
        right: 40,
        bottom: 60,
    };

    fn admits(filter: &mut EdgeFilter, event: TouchEvent) -> bool {
        filter.admits(event, EDGES, SURFACE)
    }

    #[test]
    fn a_touch_starting_in_a_system_gesture_edge_is_ignored_until_it_lifts() {
        let mut filter = EdgeFilter::default();
        // The back gesture's left edge, the right edge and the home bar.
        for (id, point) in [
            (1, (10.0, 500.0)),
            (2, (1050.0, 500.0)),
            (3, (500.0, 2350.0)),
        ] {
            assert!(!admits(&mut filter, down(id, point)), "{point:?}");
            assert!(!admits(&mut filter, moved(id, (500.0, 1000.0))));
            assert!(!admits(&mut filter, TouchEvent::Up { id, point }));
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
        assert!(edge_move.in_system_edge(EDGES, SURFACE));
        assert!(admits(&mut filter, edge_move));
        assert!(admits(
            &mut filter,
            TouchEvent::Up {
                id: 1,
                point: (5.0, 500.0)
            }
        ));

        assert!(!admits(&mut filter, down(2, (5.0, 500.0))));
        assert!(admits(&mut filter, TouchEvent::Cancel));
        // The cancel dropped every finger, so finger 2 starts afresh.
        assert!(admits(&mut filter, down(2, (500.0, 500.0))));
        // No margins at all (a TV or a three-button bar) filters nothing.
        assert!(filter.admits(down(3, (0.0, 0.0)), HudInsets::default(), SURFACE));
    }

    #[test]
    fn a_gesture_that_starts_in_an_edge_stays_the_systems_until_every_finger_lifts() {
        let mut filter = EdgeFilter::default();
        let home_bar = (500.0, 2350.0);
        let tank = (500.0, 1000.0);
        assert!(!admits(&mut filter, down(1, home_bar)));
        // A second finger taps the tank while the first is still down.
        assert!(!admits(&mut filter, down(2, tank)));
        assert!(!admits(&mut filter, moved(2, (520.0, 1010.0))));
        assert!(!admits(&mut filter, TouchEvent::Up { id: 2, point: tank }));
        // And a third, after the second lifted: the first is still down.
        assert!(!admits(&mut filter, down(3, tank)));
        assert!(!admits(&mut filter, moved(1, (500.0, 1500.0))));
        assert!(!admits(&mut filter, TouchEvent::Up { id: 1, point: tank }));
        // The third is still down, so the gesture isn't over.
        assert!(!admits(&mut filter, down(4, tank)));
        assert!(!admits(&mut filter, TouchEvent::Up { id: 3, point: tank }));
        assert!(!admits(&mut filter, TouchEvent::Up { id: 4, point: tank }));
        // Every finger is up: the next touch is the tank's.
        assert!(admits(&mut filter, down(5, tank)));
        assert!(admits(&mut filter, moved(5, (510.0, 1000.0))));
        assert!(admits(&mut filter, TouchEvent::Up { id: 5, point: tank }));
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
}
