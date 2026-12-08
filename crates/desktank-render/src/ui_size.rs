//! The "UI size" setting: how big the HUD (cards, palette, magnifier bezel)
//! is drawn compared with its usual size, separate from the tank's pixel
//! scale.
//!
//! Every HUD piece is drawn at a whole-number scale (target pixels per art
//! pixel) so its pixel art stays crisp. A UI size turns the usual scale into
//! another whole number, [`UiSize::apply`], at the one place each piece picks
//! its scale; the piece still shrinks from there until it fits the surface.

/// A step of the UI size setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UiSize {
    /// Three quarters of the usual scale.
    Small,
    /// The usual scale.
    #[default]
    Normal,
    /// One and a half times the usual scale.
    Large,
    /// Twice the usual scale.
    ExtraLarge,
}

impl UiSize {
    /// Every step, smallest first: the order of a settings choice row.
    pub const ALL: [Self; 4] = [Self::Small, Self::Normal, Self::Large, Self::ExtraLarge];

    /// `scale` (target pixels per art pixel) at this size: the product
    /// rounded to the nearest whole number, halves up, and never below 1.
    #[must_use]
    pub fn apply(self, scale: u32) -> u32 {
        let (num, den) = match self {
            Self::Small => (3, 4),
            Self::Normal => (1, 1),
            Self::Large => (3, 2),
            Self::ExtraLarge => (2, 1),
        };
        let scaled = (u64::from(scale) * num + den / 2) / den;
        u32::try_from(scaled).unwrap_or(u32::MAX).max(1)
    }

    /// The step's position in [`UiSize::ALL`]: how a host stores it as a
    /// number.
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Small => 0,
            Self::Normal => 1,
            Self::Large => 2,
            Self::ExtraLarge => 3,
        }
    }

    /// The step at `index` in [`UiSize::ALL`]; `None` past the last, so a
    /// stored value from the future reads as the default.
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// The step's name as a host stores it as text (a config file, the
    /// web's local storage).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Normal => "normal",
            Self::Large => "large",
            Self::ExtraLarge => "extra-large",
        }
    }

    /// The step named `name` ([`UiSize::name`]).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|size| size.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_is_the_default_and_leaves_every_scale_alone() {
        assert_eq!(UiSize::default(), UiSize::Normal);
        for scale in 0..64 {
            assert_eq!(UiSize::Normal.apply(scale), scale.max(1));
        }
    }

    #[test]
    fn each_step_gives_a_whole_scale_from_a_phone_palette_scale() {
        let scales = UiSize::ALL.map(|size| size.apply(12));
        assert_eq!(scales, [9, 12, 18, 24]);
    }

    #[test]
    fn each_step_gives_a_whole_scale_from_a_desktop_cell_scale() {
        let scales = UiSize::ALL.map(|size| size.apply(4));
        assert_eq!(scales, [3, 4, 6, 8]);
    }

    #[test]
    fn steps_never_go_below_one_and_grow_with_the_scale() {
        for size in UiSize::ALL {
            assert_eq!(size.apply(0), 1);
            let mut last = 0;
            for scale in 1..200 {
                let now = size.apply(scale);
                assert!(now >= last && now >= 1);
                last = now;
            }
        }
        assert_eq!(UiSize::ExtraLarge.apply(u32::MAX), u32::MAX);
    }

    #[test]
    fn names_and_indices_round_trip() {
        for (i, size) in UiSize::ALL.into_iter().enumerate() {
            assert_eq!(size.index(), i);
            assert_eq!(UiSize::from_index(i), Some(size));
            assert_eq!(UiSize::from_name(size.name()), Some(size));
        }
        assert_eq!(UiSize::from_index(4), None);
        assert_eq!(UiSize::from_name("huge"), None);
        assert_eq!(UiSize::from_name(""), None);
    }
}
