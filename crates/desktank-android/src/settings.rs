//! The Activity's settings wire format and Android input mapping.

use std::collections::HashSet;

use desktank_render::{SettingsContent, SettingsEvent, SettingsKey, SettingsRow, SettingsRowKind};

use crate::touch::{Point, TOUCH_SLOP, TouchEvent};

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

/// Recognizes a single-finger tap. Drags, cancellation and a second
/// finger consume the gesture without activating or dismissing a window.
#[derive(Default)]
pub(super) struct ModalTouch {
    pointer: Option<i32>,
    candidate: Option<(Point, f64)>,
}

impl ModalTouch {
    pub(super) fn handle(&mut self, event: TouchEvent) -> Option<Point> {
        let inside_slop = |candidate: (Point, f64), at: Point| {
            let ((x, y), slop) = candidate;
            (at.0 - x).hypot(at.1 - y) < slop
        };
        match event {
            TouchEvent::Down { id, point, density } => {
                if self.pointer.is_none() {
                    self.pointer = Some(id);
                    self.candidate = Some((point, TOUCH_SLOP * density));
                } else {
                    self.candidate = None;
                }
            }
            TouchEvent::Move { id, point } if self.pointer == Some(id) => {
                self.candidate = self.candidate.filter(|&c| inside_slop(c, point));
            }
            TouchEvent::Up { id, point } if self.pointer == Some(id) => {
                self.pointer = None;
                return self
                    .candidate
                    .take()
                    .filter(|&c| inside_slop(c, point))
                    .map(|_| point);
            }
            TouchEvent::Cancel => *self = Self::default(),
            TouchEvent::Move { .. } | TouchEvent::Up { .. } => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_drag_or_cancel_never_becomes_a_tap() {
        let point = (20.0, 30.0);
        let down = TouchEvent::Down {
            id: 1,
            point,
            density: 2.0,
        };
        let up = TouchEvent::Up { id: 1, point };
        let mut touch = ModalTouch::default();
        assert_eq!(touch.handle(up), None);
        assert_eq!(touch.handle(down), None);
        assert_eq!(touch.handle(up), Some(point));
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
            touch.handle(down);
            touch.handle(interrupt);
            assert_eq!(touch.handle(up), None);
        }
    }
}
