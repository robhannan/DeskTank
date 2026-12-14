//! The Activity's settings wire format and Android input mapping.

use std::collections::HashSet;

use desktank_render::{
    FieldOverlay, SettingsContent, SettingsEvent, SettingsKey, SettingsRow, SettingsRowKind, Tank,
    UiSize,
};
use desktank_sim::{EcosystemMode, World};

use crate::HostKind;
use crate::touch::{Point, TOUCH_SLOP, TouchEvent};

/// Saved Activity preferences. The Dream shares the tank and always draws with both off.
#[derive(Clone, Copy, Default)]
pub(super) struct DebugOverlays {
    field: Option<FieldOverlay>,
    ruler: bool,
}

impl DebugOverlays {
    pub(super) fn from_preferences(field: &str, ruler: bool) -> Self {
        Self {
            field: FieldOverlay::from_name(field),
            ruler,
        }
    }

    pub(super) fn apply(self, tank: &mut Tank, host: HostKind) {
        let overlays = match host {
            HostKind::App => self,
            HostKind::Dream => Self::default(),
        };
        tank.set_field_overlay(overlays.field);
        tank.set_ruler(overlays.ruler);
    }
}

/// First line: `title<TAB>Title`. Following lines are
/// `heading|button|text<TAB>key<TAB>label`,
/// `toggle<TAB>key<TAB>label<TAB>0|1`, or
/// `choice<TAB>key<TAB>label<TAB>value`.
/// Fields are literal text. A paragraph may be broken across multiple text
/// rows. Keys must be nonempty and unique. Returns the malformed line number.
pub(super) fn parse(spec: &str) -> Result<SettingsContent, usize> {
    let mut lines = spec.lines();
    let Some(("title", title)) = lines.next().and_then(|line| line.split_once('\t')) else {
        return Err(1);
    };
    if title.trim().is_empty() || title.contains('\t') {
        return Err(1);
    }
    let mut keys = HashSet::new();
    let mut rows = Vec::new();
    for (index, line) in lines.enumerate() {
        let invalid = index + 2;
        let fields: Vec<_> = line.split('\t').collect();
        let (key, label, kind) = match fields.as_slice() {
            ["heading", key, label] => (key, label, SettingsRowKind::Heading),
            ["toggle", key, label, value @ ("0" | "1")] => {
                (key, label, SettingsRowKind::Toggle(*value == "1"))
            }
            ["choice", key, label, value] => (key, label, SettingsRowKind::Choice((*value).into())),
            ["button", key, label] => (key, label, SettingsRowKind::Button),
            ["text", key, label] => (key, label, SettingsRowKind::Text),
            _ => return Err(invalid),
        };
        if key.trim().is_empty() || !keys.insert(*key) {
            return Err(invalid);
        }
        rows.push(SettingsRow {
            key: (*key).into(),
            label: (*label).into(),
            kind,
        });
    }
    Ok(SettingsContent {
        title: title.into(),
        rows,
    })
}

/// The UI size the shim saved as `index` (its position among the steps,
/// small first); the usual size for anything it doesn't know, so a
/// preference from another version never breaks the HUD.
pub(super) fn ui_size(index: i32) -> UiSize {
    usize::try_from(index)
        .ok()
        .and_then(UiSize::from_index)
        .unwrap_or_default()
}

/// The saved ecosystem mode, defaulting to Simple for unknown names.
pub(super) fn ecosystem_mode(name: &str) -> EcosystemMode {
    EcosystemMode::from_name(name).unwrap_or_default()
}

/// Applies the preference and reports whether the world needs saving.
pub(super) fn apply_ecosystem_mode(world: &mut World, mode: EcosystemMode) -> bool {
    if world.ecosystem_mode() == mode {
        return false;
    }
    world.set_ecosystem_mode(mode);
    true
}

/// Android `KeyEvent` codes accepted by the window.
pub(super) fn key(code: i32) -> Option<SettingsKey> {
    match code {
        19 => Some(SettingsKey::Up),
        20 => Some(SettingsKey::Down),
        21 => Some(SettingsKey::Left),
        22 => Some(SettingsKey::Right),
        23 | 66 => Some(SettingsKey::Select), // DPAD_CENTER, ENTER
        4 | 111 => Some(SettingsKey::Back),   // BACK, ESCAPE
        _ => None,
    }
}

pub(super) fn encode(event: SettingsEvent) -> Option<String> {
    match event {
        SettingsEvent::None => None,
        SettingsEvent::Toggled(key, on) => Some(format!("toggle\t{key}\t{}", u8::from(on))),
        SettingsEvent::ChoiceStep(key, step) => Some(format!("choice\t{key}\t{step}")),
        SettingsEvent::Pressed(key) => Some(format!("press\t{key}")),
        SettingsEvent::Closed => Some("closed".into()),
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum ModalAction {
    Tap(Point),
    Scroll(f64),
}

enum Gesture {
    Pending {
        start: Point,
        slop: f64,
        scroll: bool,
    },
    Dragging {
        last_y: f64,
    },
}

/// Recognizes single-finger taps and, when enabled at touchdown, vertical
/// list drags. A second finger invalidates the gesture until all fingers lift.
#[derive(Default)]
pub(super) struct ModalTouch {
    pointer: Option<i32>,
    fingers: u32,
    gesture: Option<Gesture>,
}

impl ModalTouch {
    pub(super) fn handle(&mut self, event: TouchEvent, scroll: bool) -> Option<ModalAction> {
        match event {
            TouchEvent::Down { id, point, density } => {
                if self.fingers == 0 {
                    self.pointer = Some(id);
                    self.gesture = Some(Gesture::Pending {
                        start: point,
                        slop: TOUCH_SLOP * density,
                        scroll,
                    });
                } else {
                    self.gesture = None;
                }
                self.fingers += 1;
            }
            TouchEvent::Move { id, point } if self.pointer == Some(id) => {
                return self.sample(point, false);
            }
            TouchEvent::Up { id, point } => {
                self.fingers = self.fingers.saturating_sub(1);
                if self.pointer == Some(id) {
                    self.pointer = None;
                    let result = self.sample(point, true);
                    self.gesture = None;
                    return result;
                }
            }
            TouchEvent::Cancel => *self = Self::default(),
            TouchEvent::Move { .. } | TouchEvent::Tick => {}
        }
        None
    }

    fn sample(&mut self, point: Point, released: bool) -> Option<ModalAction> {
        match self.gesture.as_mut()? {
            Gesture::Pending {
                start,
                slop,
                scroll,
            } => {
                let dx = point.0 - start.0;
                let dy = point.1 - start.1;
                if dx.hypot(dy) < *slop {
                    return released.then_some(ModalAction::Tap(point));
                }
                if *scroll && dy.abs() > dx.abs() {
                    self.gesture = Some(Gesture::Dragging { last_y: point.1 });
                    return Some(ModalAction::Scroll(-dy));
                }
                self.gesture = None;
                None
            }
            Gesture::Dragging { last_y } => {
                let distance = *last_y - point.1;
                *last_y = point.1;
                Some(ModalAction::Scroll(distance))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecosystem_mode_uses_shared_names_and_falls_back_to_simple() {
        assert_eq!(ecosystem_mode("simple"), EcosystemMode::Simple);
        assert_eq!(ecosystem_mode("full"), EcosystemMode::Full);
        assert_eq!(ecosystem_mode("future-mode"), EcosystemMode::Simple);
        assert_eq!(ecosystem_mode(""), EcosystemMode::Simple);
    }

    #[test]
    fn ecosystem_mode_marks_only_actual_switches_as_edits() {
        let mut world = crate::new_world(crate::tv_grid(1920, 1080)).unwrap();
        assert!(!apply_ecosystem_mode(&mut world, EcosystemMode::Simple));
        assert!(apply_ecosystem_mode(&mut world, EcosystemMode::Full));
        assert_eq!(world.ecosystem_mode(), EcosystemMode::Full);
        assert!(!apply_ecosystem_mode(&mut world, EcosystemMode::Full));
        assert!(apply_ecosystem_mode(&mut world, EcosystemMode::Simple));
        assert_eq!(world.ecosystem_mode(), EcosystemMode::Simple);
    }

    #[test]
    fn debug_overlay_names_match_the_saved_choices() {
        for (name, expected) in [
            ("", None),
            (
                "nutrient",
                Some(FieldOverlay::Scalar(desktank_sim::FieldKind::Nutrient)),
            ),
            (
                "co2",
                Some(FieldOverlay::Scalar(desktank_sim::FieldKind::Co2)),
            ),
            (
                "light",
                Some(FieldOverlay::Scalar(desktank_sim::FieldKind::Light)),
            ),
            ("flow", Some(FieldOverlay::Flow)),
            ("future-field", None),
        ] {
            assert_eq!(DebugOverlays::from_preferences(name, false).field, expected);
        }
    }

    #[test]
    fn debug_overlays_follow_the_activity_on_a_shared_tank() {
        let world = crate::new_world(crate::tv_grid(1920, 1080)).unwrap();
        let mut tank = Tank::new(world, desktank_render::TankConfig::default());
        let enabled = DebugOverlays::from_preferences("flow", true);
        for (host, field, ruler) in [
            (HostKind::App, Some(FieldOverlay::Flow), true),
            (HostKind::Dream, None, false),
            (HostKind::App, Some(FieldOverlay::Flow), true),
        ] {
            enabled.apply(&mut tank, host);
            assert_eq!((tank.field_overlay(), tank.ruler()), (field, ruler));
        }
        DebugOverlays::default().apply(&mut tank, HostKind::App);
        assert_eq!((tank.field_overlay(), tank.ruler()), (None, false));
    }

    #[test]
    fn parses_main_and_confirmation_views() {
        let spec = concat!(
            "title\tSettings\r\n",
            "heading\ttank\tTank\r\n",
            "toggle\toled\tOLED mode\t1\r\n",
            "choice\tscale\tScale\t4×\r\n",
            "text\tadvice\tadb shell pm grant io.github.robhannan.desktank ",
            "android.permission.WRITE_SECURE_SETTINGS\r\n",
            "button\tdone\tDone\r\n",
        );
        let view = parse(spec).unwrap();
        assert_eq!(view.title, "Settings");
        assert_eq!(view.rows.len(), 5);
        assert_eq!(view.rows[1].key, "oled");
        assert_eq!(view.rows[1].kind, SettingsRowKind::Toggle(true));
        assert_eq!(view.rows[2].kind, SettingsRowKind::Choice("4×".into()));
        assert_eq!(view.rows[3].kind, SettingsRowKind::Text);
        assert!(view.rows[3].label.ends_with("WRITE_SECURE_SETTINGS"));

        let confirm = "title\tStart a new tank?\ntext\tmessage\tThe old tank is backed up.\nbutton\tcancel\tCancel\nbutton\tconfirm\tStart new tank";
        assert_eq!(
            parse(confirm).unwrap().rows[2].kind,
            SettingsRowKind::Button
        );
    }

    #[test]
    fn rejects_malformed_rows_and_duplicate_keys() {
        for (spec, line) in [
            ("", 1),
            ("button\tid\tDone", 1),
            ("title\tSettings\tExtra", 1),
            ("title\tSettings\nchoice\tbackend\tBackend", 2),
            ("title\tSettings\ntoggle\toled\tOLED mode\ttrue", 2),
            ("title\tSettings\nbutton\t\tDone", 2),
            (
                "title\tSettings\nbutton\tdone\tDone\ntext\tdone\tFinished",
                3,
            ),
        ] {
            assert_eq!(parse(spec), Err(line), "{spec:?}");
        }
    }

    #[test]
    fn the_saved_ui_size_index_round_trips_and_unknown_ones_read_as_normal() {
        for size in UiSize::ALL {
            let saved = i32::try_from(size.index()).unwrap();
            assert_eq!(ui_size(saved), size);
        }
        assert_eq!(ui_size(1), UiSize::Normal, "the default the shim saves");
        for unknown in [-1, 4, 99, i32::MAX, i32::MIN] {
            assert_eq!(ui_size(unknown), UiSize::Normal, "{unknown}");
        }
    }

    #[test]
    fn maps_android_keys_and_encodes_only_host_events() {
        assert_eq!(
            [19, 20, 21, 22, 23, 66, 4, 111, 82].map(key),
            [
                Some(SettingsKey::Up),
                Some(SettingsKey::Down),
                Some(SettingsKey::Left),
                Some(SettingsKey::Right),
                Some(SettingsKey::Select),
                Some(SettingsKey::Select),
                Some(SettingsKey::Back),
                Some(SettingsKey::Back),
                None,
            ]
        );
        assert_eq!(encode(SettingsEvent::None), None);
        for (event, wire) in [
            (
                SettingsEvent::Toggled("oled".into(), false),
                "toggle\toled\t0",
            ),
            (
                SettingsEvent::ChoiceStep("scale".into(), -1),
                "choice\tscale\t-1",
            ),
            (
                SettingsEvent::ChoiceStep("scale".into(), 1),
                "choice\tscale\t1",
            ),
            (SettingsEvent::Pressed("confirm".into()), "press\tconfirm"),
            (SettingsEvent::Closed, "closed"),
        ] {
            assert_eq!(encode(event).as_deref(), Some(wire));
        }
    }

    #[test]
    fn list_drag_uses_signed_deltas_and_never_activates_a_row() {
        let point = (30.0, 100.0);
        let down = TouchEvent::Down {
            id: 1,
            point,
            density: 2.0,
        };
        let moved = |point| TouchEvent::Move { id: 1, point };
        let up = TouchEvent::Up { id: 1, point };
        let mut touch = ModalTouch::default();

        assert_eq!(touch.handle(down, true), None);
        assert_eq!(touch.handle(moved((30.0, 90.0)), false), None);
        assert_eq!(
            touch.handle(moved((31.0, 76.0)), false),
            Some(ModalAction::Scroll(24.0))
        );
        assert_eq!(
            touch.handle(moved((70.0, 80.0)), false),
            Some(ModalAction::Scroll(-4.0))
        );
        assert_eq!(touch.handle(up, false), Some(ModalAction::Scroll(-20.0)));

        touch.handle(down, true);
        let up = TouchEvent::Up {
            id: 1,
            point: (30.0, 120.0),
        };
        assert_eq!(touch.handle(up, false), Some(ModalAction::Scroll(-20.0)));
    }

    #[test]
    fn interrupted_drags_cannot_scroll_or_tap_again() {
        let point = (30.0, 100.0);
        let down = |id| TouchEvent::Down {
            id,
            point,
            density: 1.0,
        };
        let up = |id| TouchEvent::Up { id, point };
        let moved = TouchEvent::Move {
            id: 1,
            point: (30.0, 60.0),
        };
        let mut touch = ModalTouch::default();
        for interrupt in [TouchEvent::Cancel, down(2)] {
            touch.handle(down(1), true);
            assert_eq!(touch.handle(moved, false), Some(ModalAction::Scroll(40.0)));
            touch.handle(interrupt, false);
            assert_eq!(touch.handle(moved, false), None);
            assert_eq!(touch.handle(up(1), false), None);
            if matches!(interrupt, TouchEvent::Down { .. }) {
                touch.handle(down(3), true);
                assert_eq!(touch.handle(up(3), false), None);
                assert_eq!(touch.handle(up(2), false), None);
            }
        }

        touch.handle(down(1), true);
        assert_eq!(touch.handle(up(1), false), Some(ModalAction::Tap(point)));
    }

    #[test]
    fn horizontal_and_non_list_drags_are_consumed() {
        let point = (30.0, 100.0);
        let down = TouchEvent::Down {
            id: 1,
            point,
            density: 1.0,
        };
        let up = TouchEvent::Up { id: 1, point };
        let mut touch = ModalTouch::default();
        for (scroll, point) in [(true, (60.0, 90.0)), (false, (30.0, 60.0))] {
            touch.handle(down, scroll);
            assert_eq!(touch.handle(TouchEvent::Move { id: 1, point }, false), None);
            assert_eq!(touch.handle(up, false), None);
        }
    }

    #[test]
    fn a_drag_or_cancel_never_becomes_a_tap() {
        let point = (20.0, 30.0);
        let down = TouchEvent::Down {
            id: 1,
            point,
            density: 2.0,
        };
        let up = TouchEvent::Up { id: 1, point };
        let mut touch = ModalTouch::default();
        assert_eq!(touch.handle(up, false), None);
        assert_eq!(touch.handle(down, false), None);
        assert_eq!(touch.handle(up, false), Some(ModalAction::Tap(point)));
        for interrupt in [
            TouchEvent::Move {
                id: 1,
                point: (40.0, 30.0),
            },
            TouchEvent::Cancel,
            TouchEvent::Down {
                id: 2,
                point,
                density: 2.0,
            },
        ] {
            touch.handle(down, false);
            touch.handle(interrupt, false);
            assert_eq!(touch.handle(up, false), None);
        }
    }
}
