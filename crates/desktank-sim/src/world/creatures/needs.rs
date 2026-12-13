//! Satisfaction describes the fish's state. Species weights and individual
//! quirks determine how much a deficit matters when choosing what to do.
//! A plant's care factors are read the same way ([`World::plant_needs`]),
//! so one meter panel serves both.

use rand_core::Rng as _;
use rand_pcg::Pcg32;

use super::breeding::Mate;
use super::pursuit::Intruder;
use super::{
    BITE, Creature, ENERGY_RESERVE, FULL, Kind, LifeStage, ONE, Pane, REACHED, RestSpot, SaveError,
    World, Zone, centre_of, dist, extent, home_span, salt, z_of,
};
use crate::TICKS_PER_SECOND;
use crate::hash::Fnv64;
use crate::save::v24::NeedState;
use crate::species::NeedWeights;

/// A need tracked by the simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// How full the creature is.
    Hunger,
    /// How much company the creature has nearby.
    Social,
    /// How hidden the creature is: full is in plant cover, empty is long
    /// exposed in open water.
    Shelter,
    /// How secure the creature's claimed territory is.
    Territory,
    /// How recently the creature breathed: full just after a breath or a
    /// gulp of air at the surface, emptying with the time since.
    Air,
    /// How near home the creature has kept: full at home, emptying with the
    /// time spent away from its home span.
    Home,
    /// How far the creature has roamed lately: full once the box of places
    /// it has visited spans the range its species wants, emptying as that
    /// extent decays.
    Space,
    /// How little an adult of a breeding species wants a mate: full while
    /// it has no urge (young, resting or just bred), emptying as the urge
    /// builds in a creature that is mature, healthy and fed, and filling
    /// again as it courts or spawns.
    Breeding,
    /// How well the light where a plant grows suits its species (a plant's
    /// care factor, [`World::plant_needs`]): full at the species' optimum,
    /// less above and below it.
    Light,
    /// How well the CO₂ around a plant suits its species.
    Co2,
    /// How well the nutrients around a plant suit its species.
    Nutrients,
}

impl Need {
    /// A short label for a meter whose empty end is the need unmet and
    /// whose full end is it satisfied ("Hunger" full is not hungry,
    /// "Social" full is in company, "Shelter" full is under cover).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hunger => "Hunger",
            Self::Social => "Social",
            Self::Shelter => "Shelter",
            Self::Territory => "Territory",
            Self::Air => "Air",
            Self::Home => "Home",
            Self::Space => "Space",
            Self::Breeding => "Breeding",
            Self::Light => "Light",
            Self::Co2 => "CO₂",
            Self::Nutrients => "Nutrients",
        }
    }
}

/// The satisfaction of one need, independent of its influence on steering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeedReading {
    /// Which need this describes.
    pub need: Need,
    /// From 0 (unsatisfied) to 100 (fully satisfied).
    pub satisfaction: u8,
}

impl NeedReading {
    /// How well the need is met, in words.
    #[must_use]
    pub const fn level(self) -> NeedLevel {
        NeedLevel::of(self.satisfaction)
    }

    /// The reading as plain text for a screen reader or summary: `Hunger 49%,
    /// low`.
    #[must_use]
    pub fn describe(self) -> String {
        format!(
            "{} {}%, {}",
            self.need.label(),
            self.satisfaction,
            self.level().name()
        )
    }
}

/// How well a need is met, from a satisfaction percentage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NeedLevel {
    /// 0 to 25: critically unmet. A fish that has just taken its first
    /// bite is still here.
    Critical,
    /// 26 to 49: low.
    Low,
    /// 50 to 74: middling.
    Middling,
    /// 75 to 100: comfortable. At 75, there is room for another bite.
    Comfortable,
}

impl NeedLevel {
    /// The level of `satisfaction` percent (values over 100 count as 100).
    #[must_use]
    pub const fn of(satisfaction: u8) -> Self {
        match satisfaction {
            0..=25 => Self::Critical,
            26..=49 => Self::Low,
            50..=74 => Self::Middling,
            _ => Self::Comfortable,
        }
    }

    /// One lower-case word for it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Low => "low",
            Self::Middling => "middling",
            Self::Comfortable => "comfortable",
        }
    }
}

pub(super) const PERCENT: u8 = 100;
/// The top bit of a saved exposure: see [`State::blocked`].
const BLOCKED_BIT: u8 = 0x80;
/// The top bit of a saved Home pressure (which only reaches [`PERCENT`]):
/// see [`State::gave_up_home`].
const GAVE_UP_HOME_BIT: u8 = 0x80;
/// Where [`State::seen`] rides in the saved action byte (whose value is at
/// most 7, `ReturnHome`: its low three bits) and the saved remaining ticks (at most
/// [`MAX_COMMITMENT`]: its low five): five bits above the action, three
/// above the remaining ticks.
const ACTION_BITS: u8 = 3;
const REMAINING_BITS: u8 = 5;
const MAX_COMMITMENT: u8 = 23;
const WANDER_SCORE: u64 = 4;
const CHOICE_JITTER: u32 = 5;
/// How much a fish values staying with a school it is already part of, in
/// the units of a deficit. It is enough to keep a fish that has just eaten
/// beside its mates when the next flake is some way off, and too little to
/// hold back a hungry one.
const COMPANY: u64 = 50;
/// Shoalers give contact less weight and are comfortable further apart.
const SHOAL_COMPANY: u64 = 20;
const SHOAL_REACH_LENGTHS: i64 = 4;
/// Ticks between looks for cover, as for any other sense.
const SHELTER_SAMPLE: u64 = super::pursuit::SENSE_EVERY;
/// How far a fish that wants cover looks for it, in cells (20 cm).
const SHELTER_SENSE: i32 = super::pursuit::HUNT_SENSE;
/// A walker or crawler that wants cover looks for it with a cheap glance for
/// plants within reach of where it could walk, at every decision, so cover
/// that newly comes into reach is found at once. A glance that finds plants
/// is followed by a long walk along the bed or a surface to them; when that
/// walk finds no cover it can reach, the walker is `blocked` and does not
/// walk again until the plants in reach change (see [`State::seen`]), it
/// sees none in reach, or it settles in cover. Meanwhile it walks only in
/// one window of
/// [`SEARCH_WINDOW`] ticks (the longest commitment, so every window holds a
/// decision) in every [`SEARCH_BACKOFF`] of them, and in every
/// [`SEARCH_BACKOFF_EXPOSED`] once it is wholly exposed: it has looked for
/// fifty seconds and found none.
const SEARCH_WINDOW: u64 = MAX_COMMITMENT as u64 + 1;
const SEARCH_BACKOFF: u64 = 3;
const SEARCH_BACKOFF_EXPOSED: u64 = 24;
/// Exposure points a look in open water adds (a 2% rise a second, so fifty
/// seconds from sheltered to wholly exposed) and a look in cover takes off
/// (five times as fast, so a hidden fish settles in at most ten seconds).
const EXPOSE_STEP: u8 = 1;
const SETTLE_STEP: u8 = 5;
/// Exposure a fish puts up with before open water sends it for cover,
/// before its own boldness scales it. A fish already hiding stays until it
/// has settled.
const EXPOSURE_TOLERANCE: u64 = 30;
/// Pressure gained per sense sample with an unchallenged intruder.
const INTRUSION_STEP: u8 = 8;
/// Pressure gained per sample while a rival lingers and the fish rests after
/// a drive. A rival that keeps returning would otherwise ratchet the bar down
/// to nothing, as a drive takes off more than the rest puts back.
const RESTING_STEP: u8 = 6;
/// Pressure a sample takes off while the fish drives a rival (a drive lasts
/// up to six samples).
const DRIVE_RELIEF: u8 = 4;
const TERRITORY_RECOVERY: u8 = 4;
const PATROL_RECOVERY: u8 = 8;
/// Investigate a clear claim while its satisfaction is low.
const PATROL_PRESSURE: u8 = 50;
/// A newly sighted intruder is worth a response even in a secure claim.
const INTRUDER_URGENCY: u8 = 60;
/// Away pressure a look outside the home span adds (8% a second, so twelve
/// and a half seconds from at home to wholly away) and a look inside takes
/// off (twice as fast, so a crab home again is settled in about six).
const AWAY_STEP: u8 = 4;
const HOME_STEP: u8 = 8;
/// Away pressure a crab puts up with before it heads back: a couple of
/// seconds out for a meal costs nothing.
const HOME_TOLERANCE: u8 = 15;
/// Ticks a crab on its way home is blocked (stepping against something in
/// the way) before it gives the walk up: 12 s, a trip's worth of patience
/// whatever the distance. It rides in the crab's retarget countdown, which
/// a walk home otherwise doesn't use.
pub(super) const HOME_PATIENCE: u32 = 12 * TICKS_PER_SECOND;
/// A crab that gave up the walk home tries again at a phase of its own
/// every 45 s, in a window of two looks, as a gulper's rise does (see
/// `breathing::GULP_RETRY`): the phase needs no state.
const HOME_RETRY: u64 = 45 * TICKS_PER_SECOND as u64;
const HOME_RETRY_WINDOW: u64 = 2 * super::pursuit::SENSE_EVERY;

/// A coarse cell of the roaming extent, in cells a side (2 cm): the box of
/// places a creature has visited is kept in these, counted from 1 so that a
/// box of zeros means none has been started.
const SPACE_CELL: i64 = 4;
/// Ticks between looks at where a creature is, for its roaming extent, at
/// a tick of its own (the pursuit sense cadence).
const SPACE_SAMPLE: u64 = super::pursuit::SENSE_EVERY;
/// The quickest the extent decays, in ticks between steps, at a look: every
/// edge of the box moves a coarse cell towards the creature, so an extent
/// left alone has shrunk to nothing in a few minutes. This is the step of a
/// species cruising at 5 cells/s or more; a slower one takes longer (see
/// [`space_decay`]).
const SPACE_DECAY: u64 = 8 * TICKS_PER_SECOND as u64;
/// The distance in cells a creature swims at cruise between steps of its
/// extent's decay: [`SPACE_DECAY`] at 5 cells/s.
const SPACE_DECAY_REACH: i64 = 40;
/// The least room, in cells, a roam must be able to add to the box on one
/// side for the creature to set out: a trip for less isn't worth the name.
const ROAM_MIN_ROOM: i64 = 3 * SPACE_CELL;
/// A new roam is a choice only once it is worth more than wandering by more
/// than the jitter, and once underway it keeps a lead of one jitter over
/// the alternatives, so a deficit just past what a creature puts up with
/// does not flip a decision every second.
const ROAM_STICK: u64 = CHOICE_JITTER as u64;
/// The score a new roam must reach to be a choice at all.
const ROAM_START: u64 = WANDER_SCORE + CHOICE_JITTER as u64;
/// A roam trip may take this many percent of the time the creature needs to
/// swim to its target at its cruising pace, and [`ROAM_SLACK`] more. Each
/// tick it makes no headway (see [`tire_roam`]) takes [`ROAM_STALL_COST`]
/// more ticks off, and one blocked outright is given up at once.
const ROAM_PATIENCE: u32 = 150;
const ROAM_SLACK: u32 = 6 * TICKS_PER_SECOND;
const ROAM_STALL_COST: u32 = 5;
/// A creature that gave up a roam tries again at a phase of its own every
/// minute and a half, in a window of two looks, as a crab does its walk home.
const ROAM_RETRY: u64 = 90 * TICKS_PER_SECOND as u64;
const ROAM_RETRY_WINDOW: u64 = 2 * SPACE_SAMPLE;
/// Where the bits of a saved Space byte are: the action is a roam (saved as
/// a wander, as the action's three bits have no room for another code) and
/// a roam was given up.
const ROAMING_BIT: u8 = 1;
const GAVE_UP_ROAM_BIT: u8 = 2;
/// A courtship is saved the same way: the action is a court (saved as a
/// wander) and a court was given up.
const COURTING_BIT: u8 = 4;
const GAVE_UP_COURT_BIT: u8 = 8;
/// Where the urge to breed rises: one point at every hundredth part of a
/// quarter of the species' rest between broods, so it is full by the time
/// the rest is a quarter over (a rest of 14 days is 2.3 hours, so the urge
/// fills in 35 minutes) and a female that is ready again is also eager.
const URGE_REST_SHARE: u32 = 4;
/// The most a fed creature may want to eat, in the units of
/// [`appetite`], and still have a mind to breed. This needs at least 17%
/// satiety, so a full fish stays fed for nearly 25 minutes of life.
const COURT_FED: u64 = 50;
/// How close a courting creature must keep to its mate to count as
/// courting, in body lengths of its own (at least [`COURT_MIN_REACH`] cells).
const COURT_LENGTHS: i32 = 3;
const COURT_MIN_REACH: i32 = 8;
/// Ticks between a point of relief while courting within reach of a mate
/// (a second), so a courtship that begins at the fullest urge lasts about
/// a minute and a half before the urge no longer outweighs wandering.
const COURT_RELIEF_EVERY: u64 = TICKS_PER_SECOND as u64;
/// A creature may court only in a window of [`COURT_WINDOW`] ticks in every
/// [`COURT_CYCLE`], at a phase of its own, so no courtship runs for ever
/// and a mate that can't be reached is tried again later. A courtship that
/// is blocked is given up at once and tried again at the start of a window.
const COURT_CYCLE: u64 = 150 * TICKS_PER_SECOND as u64;
const COURT_WINDOW: u64 = 90 * TICKS_PER_SECOND as u64;
const COURT_RETRY_WINDOW: u64 = 2 * super::pursuit::SENSE_EVERY;
/// A new courtship is a choice only once it is worth more than wandering by
/// more than the jitter, and one underway is kept (with a lead of one jitter
/// over the alternatives) until its worth falls to wandering, so a creature
/// whose urge is near that does not flip a decision every second.
const COURT_START: u64 = WANDER_SCORE + CHOICE_JITTER as u64;
const COURT_STICK: u64 = CHOICE_JITTER as u64;
/// A swimmer circles its mate round an ellipse two thirds of its reach wide
/// and half as tall (see [`World::court_orbit`]), and a walker or crawler
/// paces between a body's width from it and half of its reach further (see
/// [`World::court_pace`]). A swimmer turns round after a lap and a half
/// of it, a walker or crawler after every leg out or back, each at a
/// phase of the creature's id (a prime number of ticks per id).
const COURT_ORBIT: (i32, i32) = (2, 3);
const COURT_FLAT: i32 = 2;
const COURT_PACE: (i32, i32) = (1, 2);
const COURT_PHASE: u64 = 37;
/// The points of a circle at every sixteenth turn, as `(x, y)` in 1/256
/// (clockwise on the screen, as y grows downwards), from the right.
const ORBIT: [(i32, i32); 16] = [
    (256, 0),
    (237, 98),
    (181, 181),
    (98, 237),
    (0, 256),
    (-98, 237),
    (-181, 181),
    (-237, 98),
    (-256, 0),
    (-237, -98),
    (-181, -181),
    (-98, -237),
    (0, -256),
    (98, -237),
    (181, -181),
    (237, -98),
];

// Searches for cover begun on this thread: walks along a bed or surface,
// and scans of open water (tests bound their cost).
#[cfg(test)]
thread_local! {
    pub(super) static COVER_SEARCHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Action {
    #[default]
    Idle = 0,
    Forage = 1,
    School = 2,
    Wander = 3,
    /// Heads for plant cover, or holds still in it until settled.
    Cover = 4,
    /// Patrols the claim or drives off an intruder.
    Patrol = 5,
    /// Swims up to breathe or gulp air at the surface.
    Surface = 6,
    /// Walks back along the bed to the home span.
    ReturnHome = 7,
    /// Swims a long way to a distant target on the side that adds most to
    /// the roaming extent. Saved as a wander with a bit set in the Space
    /// byte, as the action's three saved bits are all used.
    Roam = 8,
    /// Swims to the nearest willing mate and keeps near it, easing the
    /// urge to breed. Saved as a wander with a bit set in the Space byte.
    Court = 9,
}

impl Action {
    /// The action's saved code, of three bits: a roam or a court is a
    /// wander (see [`ROAMING_BIT`], [`COURTING_BIT`]).
    const fn code(self) -> u8 {
        match self {
            Self::Roam | Self::Court => Self::Wander as u8,
            action => action as u8,
        }
    }
}

pub(super) struct ShoalCompany {
    satisfaction: u8,
    /// Squared distance and position of the closest mate, if too far away.
    pub approach: Option<(i64, i32, i32)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // independent saved bits
pub(super) struct State {
    pub action: Action,
    remaining: u8,
    /// Company seen at the last decision.
    social: u8,
    /// Exposure built up in open water.
    exposure: u8,
    /// A walker or crawler that last walked to look for cover and found
    /// none it can reach (see [`SEARCH_WINDOW`]). It rides in the top bit of
    /// the exposure byte, which only reaches [`PERCENT`].
    blocked: bool,
    /// While `blocked`, what the plants in reach looked like then (see
    /// [`World::plants_in_reach`]): a walker that finds them changed walks
    /// at once, because cover may have come within its reach. It rides in
    /// the spare high bits of the saved action and remaining ticks, and is
    /// zero when not `blocked`.
    seen: u8,
    /// Pressure built up while rivals are in the claim.
    territory_pressure: u8,
    /// How stale a gulper's last gulp of air is: 0 just after a gulp, up to
    /// 100. An obligate breather keeps no such state (its Air bar follows
    /// its breath timer).
    pub air: u8,
    /// Pressure built up while away from a claimed home: 0 at home, up to 100.
    home: u8,
    /// A crab that was blocked on its way home for [`HOME_PATIENCE`] and
    /// gave the walk up: it wanders and feeds until its next try (see
    /// [`HOME_RETRY`]) or until it is back inside its span. It rides in the
    /// top bit of the saved Home byte, which only reaches [`PERCENT`].
    gave_up_home: bool,
    /// The recent roaming extent: the box of places the creature has visited
    /// lately, as min x, max x, min y, max y in coarse cells (see
    /// [`SPACE_CELL`]); all zero until the first look. It is drawn in at a
    /// steady rate (see [`SPACE_DECAY`]) and out by where the creature goes.
    space: [u16; 4],
    /// A creature that was out on a roam too long, or blocked on it, and
    /// gave the trip up: it wanders and does the rest until its next try
    /// (see [`ROAM_RETRY`]). It rides in the Space byte.
    gave_up_roam: bool,
    /// How much an adult wants a mate, from 0 (not at all: the Breeding bar
    /// is full) to 100: it builds in a mature, healthy, fed creature with
    /// the species' breeding cadence (see [`URGE_REST_SHARE`]) and eases as
    /// it courts or spawns. Zero for a creature that isn't an adult.
    pub urge: u8,
    /// A creature that was blocked on its way to a mate and gave the
    /// courtship up: it does the rest until its next window (see
    /// [`COURT_CYCLE`]). It rides in the Space byte.
    gave_up_court: bool,
}

/// The bits of a saved state that ride in spare bits of other bytes, and the
/// roaming extent: what [`State::build`] takes besides the observations.
#[derive(Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools)] // independent saved bits
struct Spare {
    blocked: bool,
    seen: u8,
    gave_up_home: bool,
    roaming: bool,
    gave_up_roam: bool,
    courting: bool,
    gave_up_court: bool,
    space: [u16; 4],
}

impl State {
    pub(super) fn at_spawn(weights: Option<NeedWeights>) -> Self {
        Self {
            social: if weights.is_some_and(|w| w.social > 0) {
                75
            } else {
                0
            },
            ..Self::default()
        }
    }

    /// Whether the next choice reads company: a decision is due, or the
    /// creature is idle or keeping up with its mates, or the food it was
    /// foraging for has gone (`food` false) so the commitment is infeasible
    /// and is reconsidered at once.
    pub(super) fn wants_company(self, food: bool) -> bool {
        self.remaining <= 1
            || matches!(self.action, Action::Idle | Action::School)
            || (self.action == Action::Forage && !food)
    }

    /// Gives up the walk home: drops the decision and keeps off the walk
    /// until the next try (see [`HOME_RETRY`]).
    pub(super) fn give_up_home(&mut self) {
        self.interrupt();
        self.gave_up_home = true;
    }

    /// Drop the old decision while keeping the observations.
    pub(super) fn interrupt(&mut self) {
        self.remaining = 0;
        self.action = Action::Idle;
    }

    fn encode(self) -> NeedState {
        NeedState {
            action: self.action.code() | (self.seen & 0x1F) << ACTION_BITS,
            remaining: self.remaining | (self.seen >> 5) << REMAINING_BITS,
            observations: [
                self.social,
                self.exposure | if self.blocked { BLOCKED_BIT } else { 0 },
                self.territory_pressure,
                self.air,
                self.urge,
                self.home
                    | if self.gave_up_home {
                        GAVE_UP_HOME_BIT
                    } else {
                        0
                    },
                if self.action == Action::Roam {
                    ROAMING_BIT
                } else {
                    0
                } | if self.gave_up_roam {
                    GAVE_UP_ROAM_BIT
                } else {
                    0
                } | if self.action == Action::Court {
                    COURTING_BIT
                } else {
                    0
                } | if self.gave_up_court {
                    GAVE_UP_COURT_BIT
                } else {
                    0
                },
            ],
            space_bounds: self.space,
        }
    }

    /// A state saved by v24, which may be `blocked` (and have `seen` the
    /// plants then) in the spare bits of its bytes, or be roaming or
    /// courting.
    fn decode(saved: NeedState) -> Option<Self> {
        let NeedState {
            action,
            remaining,
            observations: [social, exposure, territory_pressure, air, urge, home, space],
            space_bounds,
        } = saved;
        if space & !(ROAMING_BIT | GAVE_UP_ROAM_BIT | COURTING_BIT | GAVE_UP_COURT_BIT) != 0 {
            return None;
        }
        let seen = action >> ACTION_BITS | (remaining >> REMAINING_BITS) << 5;
        Self::build(
            action & ((1 << ACTION_BITS) - 1),
            remaining & ((1 << REMAINING_BITS) - 1),
            [
                social,
                exposure & !BLOCKED_BIT,
                territory_pressure,
                air,
                urge,
                home & !GAVE_UP_HOME_BIT,
            ],
            Spare {
                blocked: exposure & BLOCKED_BIT != 0,
                seen,
                gave_up_home: home & GAVE_UP_HOME_BIT != 0,
                roaming: space & ROAMING_BIT != 0,
                gave_up_roam: space & GAVE_UP_ROAM_BIT != 0,
                courting: space & COURTING_BIT != 0,
                gave_up_court: space & GAVE_UP_COURT_BIT != 0,
                space: space_bounds,
            },
        )
    }

    fn build(
        action: u8,
        remaining: u8,
        [social, exposure, territory_pressure, air, urge, home]: [u8; 6],
        spare: Spare,
    ) -> Option<Self> {
        let Spare {
            blocked,
            seen,
            gave_up_home,
            roaming,
            gave_up_roam,
            courting,
            gave_up_court,
            space,
        } = spare;
        let action = match action {
            0 => Action::Idle,
            1 => Action::Forage,
            2 => Action::School,
            3 if roaming => Action::Roam,
            3 if courting => Action::Court,
            3 => Action::Wander,
            4 => Action::Cover,
            5 => Action::Patrol,
            6 => Action::Surface,
            7 => Action::ReturnHome,
            _ => return None,
        };
        // A box is kept in order, or not started.
        let boxed = space == [0; 4]
            || (space[0] >= 1 && space[0] <= space[1] && space[2] >= 1 && space[2] <= space[3]);
        (boxed
            && social <= PERCENT
            && exposure <= PERCENT
            && territory_pressure <= PERCENT
            && air <= PERCENT
            && urge <= PERCENT
            && home <= PERCENT
            && remaining <= MAX_COMMITMENT
            && (remaining != 0 || action == Action::Idle)
            && (blocked || seen == 0)
            && (!roaming || (action == Action::Roam && !gave_up_roam))
            && (!courting || (action == Action::Court && !gave_up_court)))
            .then_some(Self {
                action,
                remaining,
                social,
                exposure,
                blocked,
                seen,
                territory_pressure,
                air,
                home,
                gave_up_home,
                space,
                gave_up_roam,
                urge,
                gave_up_court,
            })
    }

    /// A state saved before v24: one byte held the company of a schooler or
    /// the exposure of a sheltering fish, and nothing was `blocked`, so a
    /// byte with a spare bit set is not one.
    fn decode_legacy(
        [action, remaining, observed]: [u8; 3],
        weights: Option<NeedWeights>,
    ) -> Option<Self> {
        if action >= Action::Patrol as u8 {
            return None;
        }
        // Before v24 one byte held the company of a schooler or the exposure
        // of a sheltering fish. A species that now weights neither, or that
        // took up social since, keeps what it can and starts the rest anew.
        let (social, exposure) = match weights {
            Some(w) if w.social > 0 => (observed, 0),
            Some(w) if w.shelter > 0 => (0, observed),
            _ => (0, 0),
        };
        Self::build(
            action,
            remaining,
            [social, exposure, 0, 0, 0, 0],
            Spare::default(),
        )
    }

    #[cfg(test)]
    fn encode_legacy(self) -> [u8; 3] {
        [
            // Actions after Cover (Patrol, Surface) have no legacy code.
            if self.action as u8 >= Action::Patrol as u8 {
                0
            } else {
                self.action as u8
            },
            self.remaining,
            self.social.max(self.exposure),
        ]
    }

    pub(super) fn hash(self, h: &mut Fnv64, weights: Option<NeedWeights>) {
        // Keep the old hash for species with a single observation.
        h.write(&[b'n', self.action as u8, self.remaining]);
        if weights.is_some_and(|w| w.social > 0 && w.shelter > 0) {
            h.write(&[self.social, self.exposure]);
        } else {
            h.write(&[self.social.max(self.exposure)]);
        }
        if self.blocked {
            h.write(&[b'b', self.seen]);
        }
        if weights.is_some_and(|w| w.territory > 0) {
            h.write(&[self.territory_pressure]);
        }
        if weights.is_some_and(|w| w.air > 0) {
            h.write(&[self.air]);
        }
        if weights.is_some_and(|w| w.home > 0) {
            h.write(&[self.home]);
            if self.gave_up_home {
                h.write(b"g");
            }
        }
        if weights.is_some_and(|w| w.space > 0) {
            for edge in self.space {
                h.write(&edge.to_le_bytes());
            }
            if self.gave_up_roam {
                h.write(b"r");
            }
        }
        if weights.is_some_and(|w| w.breeding > 0) {
            h.write(&[b'u', self.urge]);
            if self.gave_up_court {
                h.write(b"c");
            }
        }
    }

    /// Whether a roaming extent has been started (see [`State::space`]).
    fn has_extent(self) -> bool {
        self.space != [0; 4]
    }

    /// Whether the roaming extent, if there is one, lies inside a tank whose
    /// last coarse column and row are `(columns, rows)`.
    fn space_within(self, (columns, rows): (u16, u16)) -> bool {
        !self.has_extent() || (self.space[1] <= columns && self.space[3] <= rows)
    }

    /// Takes the extent along with a creature carried (not swimming) from
    /// cell `(x, y)` to `(to_x, to_y)`, by the same coarse cells and as far
    /// as the tank lets it, `(columns, rows)` being its last coarse column
    /// and row: being carried is not roaming, so it adds no room to the box
    /// the creature has made of its own accord.
    pub(super) fn carry_extent(
        &mut self,
        (x, y): (i32, i32),
        (to_x, to_y): (i32, i32),
        (columns, rows): (u16, u16),
    ) {
        if !self.has_extent() {
            return;
        }
        let shift = |lo: u16, hi: u16, by: i32, last: u16| {
            let by = by
                .max(1 - i32::from(lo))
                .min(i32::from(last) - i32::from(hi));
            let moved = |edge: u16| u16::try_from(i32::from(edge) + by).unwrap_or(edge);
            (moved(lo), moved(hi))
        };
        let [x0, x1, y0, y1] = self.space;
        let (x0, x1) = shift(
            x0,
            x1,
            i32::from(coarse(to_x)) - i32::from(coarse(x)),
            columns,
        );
        let (y0, y1) = shift(y0, y1, i32::from(coarse(to_y)) - i32::from(coarse(y)), rows);
        self.space = [x0, x1, y0, y1];
    }

    /// The diagonal of the roaming extent in cells.
    fn extent(self) -> i64 {
        let [x0, x1, y0, y1] = self.space.map(i64::from);
        let (w, h) = ((x1 - x0) * SPACE_CELL, (y1 - y0) * SPACE_CELL);
        (w * w + h * h).isqrt()
    }

    /// Gives up the courtship: drops the decision and keeps off courting
    /// until the next window (see [`COURT_CYCLE`]).
    pub(super) fn give_up_court(&mut self) {
        self.interrupt();
        self.gave_up_court = true;
    }

    /// Gives up the roam: drops the decision and keeps off roaming until the
    /// next try (see [`ROAM_RETRY`]).
    pub(super) fn give_up_roam(&mut self) {
        self.interrupt();
        self.gave_up_roam = true;
    }
}

/// Whether a species with `weights` (which `walks` along a bed or surface,
/// or not, and is a `gulper` or not) could have made `state`: only the
/// actions and observations of the needs it supports. Only a gulper keeps
/// an Air observation: an obligate breather's follows its breath timer.
/// Home pressure and walking home need a home to be away from.
fn allowed(
    weights: Option<NeedWeights>,
    walks: bool,
    gulper: bool,
    homed: bool,
    state: State,
) -> bool {
    let Some(w) = weights else {
        return state == State::default();
    };
    (w.hunger > 0 || state.action != Action::Forage)
        && (w.social > 0 || (state.action != Action::School && state.social == 0))
        && (w.shelter > 0 || (state.action != Action::Cover && state.exposure == 0))
        && (!state.blocked || (w.shelter > 0 && walks))
        && (w.territory > 0 || (state.action != Action::Patrol && state.territory_pressure == 0))
        && (w.air > 0 || state.action != Action::Surface)
        && (gulper || state.air == 0)
        && (w.home > 0 || (state.action != Action::ReturnHome && state.home == 0))
        && (homed || (state.action != Action::ReturnHome && state.home == 0))
        && (!state.gave_up_home || (w.home > 0 && homed))
        && (w.space > 0
            || (state.action != Action::Roam && !state.has_extent() && !state.gave_up_roam))
        && (w.breeding > 0
            || (state.action != Action::Court && state.urge == 0 && !state.gave_up_court))
}

/// Points `c` at the cover it chose, or drops the aim of one it has left.
fn commit_cover(
    k: &Kind,
    c: &mut Creature,
    action: Action,
    cover: Option<(u64, i32, i32, u8)>,
    remaining: u8,
) {
    if let (Action::Cover, Some((_, x, y, band))) = (action, cover) {
        // Cover keeps its own target: the wander target is not redrawn
        // while it holds (see `steering_target`).
        (c.tx, c.ty) = (x, y);
        if matches!(k.zone, Zone::Bottom | Zone::Surfaces) {
            c.dodging = 0;
        }
        if c.dodging == 0 {
            c.tz = z_of(band);
        }
        c.retarget = u32::from(remaining);
    } else if c.needs.action == Action::Cover {
        c.retarget = 0;
    }
}

/// Starts a fresh watch for a stall (see `World::forage_stall`) when a
/// crawler sets out for food. The watch keeps its notes in the same fields as
/// Cover's aim and countdown, so it runs only while the crawler forages.
fn commit_forage(k: &Kind, c: &mut Creature, action: Action) {
    if action == Action::Forage
        && c.needs.action != Action::Forage
        && k.zone == Zone::Surfaces
        && c.pane == Pane::Off
    {
        (c.tx, c.ty, c.retarget) = (c.x, c.y, 0);
    }
}

/// Gives a crab setting out for home its patience (see
/// `World::blocked_steering`); one already on its way keeps what it has left.
fn commit_home(c: &mut Creature, action: Action) {
    if action == Action::ReturnHome && c.needs.action != Action::ReturnHome {
        c.retarget = HOME_PATIENCE;
    } else if action != Action::ReturnHome && c.needs.action == Action::ReturnHome {
        // The walk home never redraws the wander target, so a crab that
        // changes its mind would head for a stale spot until the patience
        // ran out: wander draws a fresh target at once.
        c.retarget = 0;
    }
}

/// Whether `c` has a home and its body's centre is outside the span it
/// keeps to round it.
fn away_from_home(k: &Kind, c: &Creature) -> bool {
    let column = i64::from(c.x >> 8);
    home_span(k, c).is_some_and(|(lo, hi)| column < lo || column >= hi)
}

/// Whether walking home is a choice for `c` now: it is away from its home
/// and has been for longer than it puts up with.
fn home_available(k: &Kind, c: &Creature) -> bool {
    k.needs.is_some_and(|w| w.home > 0) && c.needs.home >= HOME_TOLERANCE && away_from_home(k, c)
}

/// Whether `c`, already walking home, carries on: until its away pressure has
/// settled (a few looks inside the span), not only until it crosses the
/// span's edge. Otherwise a crab with food just past the span would turn
/// for the food the moment it stepped in and pace on the edge, the pressure
/// never settling.
fn home_underway(k: &Kind, c: &Creature) -> bool {
    c.needs.action == Action::ReturnHome
        && c.home.is_some()
        && k.needs.is_some_and(|w| w.home > 0)
        && c.needs.home > 0
}

/// Where a crab walking home heads: its home column, along the bed.
pub(super) fn home_target(k: &Kind, c: &Creature) -> Option<(i32, i32, i32)> {
    let (hx, _) = c.home?;
    Some((centre_of(i64::from(hx)), c.y, k.cruise))
}

/// The coarse cell (counted from 1) that column or row `v` (1/256 cells) is in.
fn coarse(v: i32) -> u16 {
    u16::try_from(i64::from(v >> 8).max(0) / SPACE_CELL + 1).unwrap_or(u16::MAX)
}

/// How far `c` has roamed lately, against how far its species wants it to,
/// from 0 to 100. A creature that hasn't looked yet has no deficit.
fn space_satisfaction(k: &Kind, c: &Creature) -> u8 {
    if !c.needs.has_extent() {
        return PERCENT;
    }
    let reached = c.needs.extent() * i64::from(PERCENT) / i64::from(k.space.max(1));
    u8::try_from(reached.min(i64::from(PERCENT))).unwrap_or(PERCENT)
}

/// Ticks between steps of the extent's decay for a species that cruises at
/// `cruise` (1/256 cells a tick): the time it takes to swim
/// [`SPACE_DECAY_REACH`] cells, not under [`SPACE_DECAY`], and a whole number
/// of looks so that a step falls on one. A slow swimmer holds an extent
/// longer, since it can only add to it so fast, so what it can keep up is
/// what its pace allows and not more than it can ever swim.
fn space_decay(cruise: i32) -> u64 {
    let swim = (SPACE_DECAY_REACH * i64::from(ONE) / i64::from(cruise.max(1))).cast_unsigned();
    swim.max(SPACE_DECAY).next_multiple_of(SPACE_SAMPLE)
}

/// Takes patience off a roam that isn't getting anywhere: pressed against
/// something and sliding along it, or held up some other way, it moves
/// towards its target slower than a quarter of its cruising pace. (One that
/// can't move at all is given up by `World::blocked_steering`.)
pub(super) fn tire_roam(k: &Kind, c: &mut Creature) {
    if c.needs.action != Action::Roam {
        return;
    }
    let (dx, dy) = (c.tx - c.x, c.ty - c.y);
    let towards =
        (i64::from(c.vx) * i64::from(dx) + i64::from(c.vy) * i64::from(dy)) / dist(dx, dy).max(1);
    if towards < i64::from(k.cruise) / 4 {
        c.retarget = c.retarget.saturating_sub(ROAM_STALL_COST);
    }
}

/// What the food `distance` away is worth to a creature of `hunger` weight.
fn forage_score(c: &Creature, weights: NeedWeights, hunger: u64, distance: i64) -> u64 {
    let score = benefit(appetite(c) * hunger / 100, distance);
    // A hunt already passed the hunger and sensing checks.
    // Keep chasing prey when the only alternative is wandering.
    if weights.territory > 0 && c.quarry.is_some() && c.food.is_none() {
        score.max(WANDER_SCORE + u64::from(CHOICE_JITTER))
    } else {
        score
    }
}

/// How close a courting creature of kind `k` must keep to its mate, in
/// 1/256 cells.
pub(super) fn court_reach(k: &Kind) -> i64 {
    i64::from((COURT_LENGTHS * k.w).max(COURT_MIN_REACH)) * i64::from(ONE)
}

/// Whether `c`'s roam still has a trip to make: its target is not reached
/// and its patience (in its retarget counter) is not spent.
fn roam_underway(c: &Creature) -> bool {
    c.needs.action == Action::Roam && c.retarget > 0 && dist(c.tx - c.x, c.ty - c.y) > REACHED
}

fn satiety_percent(c: &Creature) -> u8 {
    u8::try_from(u32::from(c.satiety.min(FULL)) * u32::from(PERCENT) / u32::from(FULL))
        .unwrap_or(PERCENT)
}

/// How strongly food draws the fish, from 0 (not at all) to 100 (starving).
///
/// Satiety is a stock, but a flake is a small meal. The first bite's worth
/// of satiety counts three times as much towards feeling fed as the rest, so
/// a fish that has just eaten one flake gives the next little attention and
/// recovers its appetite over the 7½ minutes of life the bite lasts. The
/// stored satiety is enough to track this across repeated feedings.
fn appetite(c: &Creature) -> u64 {
    const {
        assert!(BITE as u64 * 4 == FULL as u64);
    }
    let satiety = u64::from(satiety_percent(c));
    let bite = u64::from(BITE) * u64::from(PERCENT) / u64::from(FULL);
    let (first, rest) = (satiety.min(bite), satiety.saturating_sub(bite));
    u64::from(PERCENT).saturating_sub(first * 3 + rest / 3)
}

/// Discount the benefit by travel distance in whole cells, with roughly
/// half the benefit remaining at 48 cells.
fn benefit(score: u64, distance: i64) -> u64 {
    score * 48 / (48 + distance.unsigned_abs() / u64::from(ONE.unsigned_abs()))
}

fn pick_action(candidates: [(Action, Option<u64>); 8], rng: &mut Pcg32) -> Action {
    // Idle uses the wander steering too, but reconsiders as soon as an
    // opportunity appears.
    let jitter = |rng: &mut Pcg32| u64::from(rng.next_u32() % CHOICE_JITTER);
    let mut best = (WANDER_SCORE + jitter(rng), Action::Idle);
    for (action, score) in candidates {
        if let Some(score) = score {
            let varied = score + jitter(rng);
            if varied > best.0 {
                best = (varied, action);
            } else if best.1 == Action::Idle {
                best.1 = Action::Wander;
            }
        }
    }
    best.1
}

impl World {
    /// The supported need readings for this creature, in display order.
    #[must_use]
    pub fn creature_needs(&self, c: &Creature) -> Vec<NeedReading> {
        let Some(weights) = self.kind(c.species).and_then(|k| k.needs) else {
            return Vec::new();
        };
        [
            Need::Hunger,
            Need::Social,
            Need::Shelter,
            Need::Territory,
            Need::Air,
            Need::Home,
            Need::Space,
            Need::Breeding,
        ]
        .into_iter()
        .filter(|&need| weights.supports(need))
        .map(|need| NeedReading {
            need,
            satisfaction: match need {
                Need::Hunger => satiety_percent(c),
                Need::Social => c.needs.social,
                Need::Shelter => PERCENT.saturating_sub(c.needs.exposure),
                Need::Territory => PERCENT.saturating_sub(c.needs.territory_pressure),
                Need::Air => self
                    .kind(c.species)
                    .map_or(PERCENT, |k| self.air_satisfaction(k, c)),
                Need::Home => PERCENT.saturating_sub(c.needs.home),
                Need::Space => self
                    .grown_kind(c)
                    .map_or(PERCENT, |k| space_satisfaction(&k, c)),
                Need::Breeding => PERCENT.saturating_sub(c.needs.urge),
                Need::Light | Need::Co2 | Need::Nutrients => 0,
            },
        })
        .collect()
    }

    /// Whether `c` is healthy, well fed, free and awake enough to court.
    /// Maturity and rest are checked separately.
    pub(super) fn fit_to_breed(&self, c: &Creature) -> bool {
        c.stress == 0
            && c.energy >= ENERGY_RESERVE / 2
            && c.held_until < self.tick
            && !c.asleep
            && appetite(c) <= COURT_FED
    }

    /// Ticks of life between points of urge for a species that rests `rest`
    /// ticks between broods: [`URGE_REST_SHARE`]th of the rest in a hundred,
    /// not under a look.
    fn urge_period(rest: u32) -> u32 {
        (rest / (URGE_REST_SHARE * u32::from(PERCENT)))
            .max(1)
            .next_multiple_of(u32::try_from(super::pursuit::SENSE_EVERY).unwrap_or(10))
    }

    /// Builds the urge to breed over `ticks` of life (the breeding clocks'
    /// own steps, so it keeps pace with the time ratio and with time away):
    /// a point at each period of the creature's age that passed, while it is
    /// an adult, healthy and fed and not carrying, and only while a mate is
    /// to be had (see [`World::mate_to_court`]: a lone fish, or a male whose
    /// females all rest, holds the urge it has); a creature that isn't an
    /// adult has none. A female's builds through her rest, so she is eager
    /// as soon as she is ready.
    pub(super) fn build_urge(&self, k: &Kind, c: &mut Creature, ticks: u32) {
        if k.needs.is_none_or(|w| w.breeding == 0) {
            return;
        }
        let Some(b) = k.breeding else { return };
        if self.life_stage(c) != LifeStage::Adult {
            c.needs.urge = 0;
            return;
        }
        if c.carrying > 0 || !self.fit_to_breed(c) || !self.mate_to_court(k, c) {
            return;
        }
        let period = Self::urge_period(b.rest);
        let crossed = c.age / period - c.age.saturating_sub(ticks) / period;
        let urge = u32::from(c.needs.urge) + crossed;
        c.needs.urge = u8::try_from(urge.min(u32::from(PERCENT))).unwrap_or(PERCENT);
    }

    /// A look at a courting creature, at a tick of its own: it eases its
    /// urge a point every [`COURT_RELIEF_EVERY`] ticks while it keeps within
    /// reach of the mate it is swimming to.
    pub(super) fn observe_breeding(&self, k: &Kind, c: &mut Creature) {
        if c.needs.action != Action::Court
            || !(self.tick + u64::from(c.id.0)).is_multiple_of(COURT_RELIEF_EVERY)
            || dist(c.tx - c.x, c.ty - c.y) > court_reach(k)
        {
            return;
        }
        c.needs.urge = c.needs.urge.saturating_sub(1);
    }

    /// Whether `c`'s window for courting is open (see [`COURT_CYCLE`]).
    fn court_open(&self, c: &Creature) -> bool {
        (self.tick + u64::from(c.id.0)) % COURT_CYCLE < COURT_WINDOW
    }

    /// A creature that gave up a courtship leaves it alone until its next
    /// window opens.
    fn retry_court(&self, c: &mut Creature) {
        if c.needs.gave_up_court
            && (self.tick + u64::from(c.id.0)) % COURT_CYCLE < COURT_RETRY_WINDOW
        {
            c.needs.gave_up_court = false;
        }
    }

    /// What the urge in `c` is worth, by its species' weight and its own
    /// (85–115%).
    fn court_score(&self, c: &Creature, weight: u8) -> u64 {
        let weight = self
            .quirks(c)
            .scale(salt::BREEDING_WEIGHT, 85, 115, u64::from(weight));
        u64::from(c.needs.urge) * weight / 100
    }

    /// Whether a mate is to be had for `c` this tick (from the tick's
    /// snapshot, so asking is cheap): a female that is ready wants a male,
    /// and a male wants a female that is ready.
    fn mate_to_court(&self, k: &Kind, c: &Creature) -> bool {
        let mates = &self.creatures.mates[usize::from(c.species.0)];
        k.breeding.is_some()
            && if c.female {
                mates.males > 0
            } else {
                mates.ready_females > 0
            }
    }

    /// The nearest mate for `c`: of the other sex, and for a male a female
    /// that is ready.
    fn nearest_mate(&self, c: &Creature) -> Option<Mate> {
        self.creatures.mates[usize::from(c.species.0)]
            .list
            .iter()
            .filter(|m| m.female != c.female && (c.female || m.ready))
            .min_by_key(|m| {
                let (dx, dy) = (i64::from(m.x - c.x), i64::from(m.y - c.y));
                (dx * dx + dy * dy, m.id)
            })
            .copied()
    }

    /// Whether a courtship is a choice for `c` now, and what it is worth:
    /// `calm` says nothing more pressing (a meal, a breath, cover, its
    /// claim) is calling it; an adult fit and ready to breed, with an urge
    /// that is worth more than wandering, in its window, with a mate to be
    /// had. One underway is kept until its worth falls to wandering.
    fn court_option(&self, k: &Kind, c: &Creature, calm: impl FnOnce() -> bool) -> Option<u64> {
        let weights = k.needs.filter(|w| w.breeding > 0)?;
        if c.needs.urge == 0
            || c.needs.gave_up_court
            || c.pane != Pane::Off
            || (c.female && (c.rest > 0 || c.carrying > 0))
            || !self.court_open(c)
            || self.life_stage(c) != LifeStage::Adult
            || !self.fit_to_breed(c)
            || !calm()
        {
            return None;
        }
        let score = self.court_score(c, weights.breeding);
        let underway = c.needs.action == Action::Court;
        let wanted = if underway {
            score >= WANDER_SCORE
        } else {
            score >= COURT_START
        };
        (wanted && self.mate_to_court(k, c)).then_some(if underway {
            score + COURT_STICK
        } else {
            score
        })
    }

    /// Points `c` at the nearest mate. Returns whether it found one.
    fn aim_court(&self, c: &mut Creature) -> bool {
        let Some(mate) = self.nearest_mate(c) else {
            return false;
        };
        (c.tx, c.ty) = (mate.x, mate.y);
        true
    }

    /// A courtship already underway keeps its aim; a new one draws it, and
    /// a courtship with nobody to go to is a wander.
    fn begin_court(&self, c: &mut Creature, action: Action) -> Action {
        if action == Action::Court && c.needs.action != Action::Court && !self.aim_court(c) {
            Action::Wander
        } else {
            action
        }
    }

    /// Where a courting creature heads: its mate (found again at every look)
    /// and, once within reach of it, around it. A swimmer circles its mate
    /// (see [`World::court_orbit`]); a walker or crawler stays on its bed or
    /// face and paces beside it (see [`World::court_pace`]).
    pub(super) fn court_target(&self, k: &Kind, c: &mut Creature) -> (i32, i32, i32) {
        if (self.tick + u64::from(c.id.0)).is_multiple_of(super::pursuit::SENSE_EVERY) {
            self.aim_court(c);
        }
        let mate = (c.tx, c.ty);
        if dist(mate.0 - c.x, mate.1 - c.y) > court_reach(k) {
            return (
                mate.0,
                if k.zone == Zone::Bottom { c.y } else { mate.1 },
                k.cruise,
            );
        }
        let (x, y, speed) = match k.zone {
            Zone::Bottom | Zone::Surfaces => self.court_pace(k, c, mate),
            Zone::Surface | Zone::Mid => self.court_orbit(k, c, mate),
        };
        // A creature that has all but arrived holds where it is, as a
        // hovering one does, rather than slowing to a stop on the spot (which
        // a walker would take for being blocked and give the courtship up).
        let arrived = dist(x - c.x, y - c.y) <= super::REACHED;
        (x, y, if arrived { 0 } else { speed })
    }

    /// Which way a courtship goes round at this tick, from the number of the
    /// stretch it is in: one of `leg` ticks, at a phase of the creature's id
    /// so a pair is not in step. Even is one way and odd the other.
    fn court_leg(&self, c: &Creature, leg: i64) -> u64 {
        (self.tick + u64::from(c.id.0) * COURT_PHASE) / u64::try_from(leg).unwrap_or(1).max(1)
            + u64::from(c.id.0)
    }

    /// The circle of a swimmer's courtship: it keeps to a point a little way
    /// round a flat ellipse about its mate, ahead of where it is on it, so it
    /// slowly circles (at half its cruising pace) and turns round after a
    /// lap and a half. A point that is out of the tank or in something solid
    /// is passed over for a nearer one, then for one the other way;
    /// with none free it holds its place (and a blocked swimmer is given up
    /// as ever). Where it is on the ellipse is read from where it is round
    /// the mate (from the tick and its id when it is on top of it), so
    /// nothing is drawn and a replay circles the same.
    fn court_orbit(&self, k: &Kind, c: &Creature, mate: (i32, i32)) -> (i32, i32, i32) {
        let reach = i32::try_from(court_reach(k)).unwrap_or(i32::MAX);
        // Never wider or taller than the room it has about its mate (a surface
        // fish has little depth, and a mate by the glass little width), so the
        // points of the ellipse are all its own to swim to.
        let (x0, y0) = self.clamp_to_swim_zone(k, c, i32::MIN / 2, i32::MIN / 2);
        let (x1, y1) = self.clamp_to_swim_zone(k, c, i32::MAX / 2, i32::MAX / 2);
        let rx = (reach * COURT_ORBIT.0 / COURT_ORBIT.1)
            .min(mate.0 - x0)
            .min(x1 - mate.0)
            .max(0);
        let ry = (rx / COURT_FLAT).min(mate.1 - y0).min(y1 - mate.1).max(0);
        let (dx, dy) = (i64::from(c.x - mate.0), i64::from(c.y - mate.1));
        // Undo the flattening to find its angle on a circle (each side in
        // radii of the ellipse): the step of the table that points most
        // the way it is.
        let here: i64 = if dist(c.x - mate.0, c.y - mate.1) < i64::from(ONE) {
            i64::try_from((self.tick + u64::from(c.id.0)) % 16).unwrap_or(0)
        } else {
            let (ux, uy) = (dx * i64::from(ry.max(1)), dy * i64::from(rx.max(1)));
            let mut best = (0, i64::MIN);
            for (i, &(ex, ey)) in (0..).zip(&ORBIT) {
                let along = i64::from(ex) * ux + i64::from(ey) * uy;
                if along > best.1 {
                    best = (i, along);
                }
            }
            best.0
        };
        // A lap is about six radii of the ellipse at its pace, and it goes
        // round a lap and a half the one way before it turns.
        let speed = (k.cruise / 2).max(1);
        let leg = i64::from(rx) * 9 / i64::from(speed);
        let way: i64 = if self.court_leg(c, leg).is_multiple_of(2) {
            1
        } else {
            -1
        };
        [2 * way, way, -2 * way, -way]
            .into_iter()
            .find_map(|lead| {
                let (ex, ey) = ORBIT[usize::try_from((here + lead).rem_euclid(16)).unwrap_or(0)];
                let (x, y) = (mate.0 + ex * rx / ONE, mate.1 + ey * ry / ONE);
                let (x, y) = self.clamp_to_swim_zone(k, c, x, y);
                self.fits(k, c.turn, x, y, c.band())
                    .then_some((x, y, speed))
            })
            .unwrap_or((c.x, c.y, 0))
    }

    /// The pacing of a walker's or crawler's courtship: on its own side of
    /// the mate, along the bed or the face it holds (so it stays on it), it
    /// walks out and back between a body's width from the mate and
    /// [`COURT_PACE`] of reach further, a leg at a time. With the end it
    /// goes to not free it goes to the other, and with neither it holds its
    /// place.
    fn court_pace(&self, k: &Kind, c: &Creature, mate: (i32, i32)) -> (i32, i32, i32) {
        // Along the face its foot is on: a bed is level, a wall is upright.
        let (fx, fy) = if k.zone == Zone::Surfaces {
            super::FEET[usize::from(c.turn)]
        } else {
            (0, 1)
        };
        let (ax, ay) = (fy.abs(), fx.abs());
        let side = match ((c.x - mate.0) * ax + (c.y - mate.1) * ay).signum() {
            0 if c.id.0.is_multiple_of(2) => 1,
            0 => -1,
            s => s,
        };
        let near = (k.w + 1) * ONE;
        let reach = i32::try_from(court_reach(k)).unwrap_or(i32::MAX);
        let far = near + reach * COURT_PACE.0 / COURT_PACE.1;
        // A leg takes the time to cover it at the speed it steps at (a
        // crawler at its cruising speed, a walker at half of it), and half
        // as long again to turn.
        let speed = if k.zone == Zone::Surfaces {
            k.cruise
        } else {
            (k.cruise / 2).max(1)
        };
        let leg = u64::try_from(i64::from(far - near) * 3 / 2 / i64::from(speed))
            .unwrap_or(1)
            .max(1);
        let outward = ((self.tick + u64::from(c.id.0) * COURT_PHASE) / leg).is_multiple_of(2);
        let ends = if outward { [far, near] } else { [near, far] };
        ends.into_iter()
            .find_map(|off| {
                let x = mate.0 + side * ax * off;
                let y = if k.zone == Zone::Bottom {
                    c.y
                } else {
                    mate.1 + side * ay * off
                };
                self.fits(k, c.turn, x, y, c.band())
                    .then_some((x, y, speed))
            })
            .unwrap_or((c.x, c.y, 0))
    }

    /// A look for cover, every [`SHELTER_SAMPLE`] ticks at a tick of the
    /// creature's own: exposure builds in the open and settles in cover.
    /// Awake creatures sample while they steer or crawl.
    pub(super) fn observe_shelter(&self, k: &Kind, c: &mut Creature) {
        if k.needs.is_none_or(|w| w.shelter == 0)
            || !(self.tick + u64::from(c.id.0)).is_multiple_of(SHELTER_SAMPLE)
        {
            return;
        }
        let (w, h) = extent(k, c.turn);
        c.needs.exposure = if self.plant_count() > 0 && self.in_cover(w, h, c.x, c.y, c.band()) {
            (c.needs.blocked, c.needs.seen) = (false, 0);
            c.needs.exposure.saturating_sub(SETTLE_STEP)
        } else {
            (c.needs.exposure + EXPOSE_STEP).min(PERCENT)
        };
    }

    /// A look at where the crab is, on the pursuit sense cadence at a tick of
    /// its own: pressure builds outside the span it keeps to round its home
    /// and settles inside it. A creature that hasn't claimed a home has
    /// nothing to be away from, so its pressure stays at nothing.
    pub(super) fn observe_home(&self, k: &Kind, c: &mut Creature) {
        if k.needs.is_none_or(|w| w.home == 0)
            || !(self.tick + u64::from(c.id.0)).is_multiple_of(super::pursuit::SENSE_EVERY)
        {
            return;
        }
        c.needs.home = if away_from_home(k, c) {
            (c.needs.home + AWAY_STEP).min(PERCENT)
        } else {
            c.needs.home.saturating_sub(HOME_STEP)
        };
    }

    /// The last coarse column and row of the tank.
    pub(super) fn coarse_limits(&self) -> (u16, u16) {
        let last = |side: usize| coarse(i32::try_from(side.saturating_sub(1) << 8).unwrap_or(0));
        (last(self.width), last(self.height))
    }

    /// A look at where the creature is, at a tick of its own: the box of
    /// places it has visited reaches out to take it in, and every
    /// [`SPACE_DECAY`] ticks draws in a coarse cell on each side towards it.
    /// A creature that hasn't looked before starts with the strip of its
    /// species' range that it is in, as full as a new creature's other
    /// needs are, drawn in as any other (and as short as the tank is, where
    /// the tank is too small for it).
    pub(super) fn observe_space(&self, k: &Kind, c: &mut Creature) {
        if k.needs.is_none_or(|w| w.space == 0)
            || !(self.tick + u64::from(c.id.0)).is_multiple_of(SPACE_SAMPLE)
        {
            return;
        }
        let (columns, rows) = self.coarse_limits();
        let (x, y) = (coarse(c.x).min(columns), coarse(c.y).min(rows));
        if !c.needs.has_extent() {
            let cells = u64::from(k.space.max(1).cast_unsigned());
            let width =
                u16::try_from(cells.div_ceil(SPACE_CELL.cast_unsigned())).unwrap_or(columns);
            let lo = x.saturating_sub(width / 2).max(1);
            let hi = (lo + width).min(columns);
            c.needs.space = [hi.saturating_sub(width).max(1), hi, y, y];
            return;
        }
        // Its own pace, not its mood's: the step must not drift.
        let pace = self.kind(c.species).map_or(k.cruise, |base| {
            let own = self.quirks(c).percent(salt::SPEED, 85, 115);
            base.cruise * i32::try_from(own).unwrap_or(100) / 100
        });
        let draw_in = (self.tick + u64::from(c.id.0)).is_multiple_of(space_decay(pace));
        let edges = |lo: u16, hi: u16, at: u16| {
            if draw_in {
                ((lo + 1).min(at), hi.saturating_sub(1).max(at))
            } else {
                (lo.min(at), hi.max(at))
            }
        };
        let [x0, x1, y0, y1] = c.needs.space;
        let ((x0, x1), (y0, y1)) = (edges(x0, x1, x), edges(y0, y1, y));
        c.needs.space = [x0, x1, y0, y1];
    }

    /// Ends a roam that is over: reached, boxed in (nowhere left to grow
    /// the extent), dropped, or out of patience short of its target, which
    /// is given up. A roam that reached its target, or ran out of room, and
    /// left the fish less than content (its deficit still worth more than
    /// wandering) got all it could from the trip: more of them one after
    /// another would only hold the bar at the edge of roaming, with the fish
    /// never off the move. So that is given up too, and the fish settles
    /// for less and roams now and then, at its next try (see
    /// [`ROAM_RETRY`]); a roam that did satisfy it is simply over.
    fn end_roam(&self, k: &Kind, c: &mut Creature) {
        if c.needs.action != Action::Roam {
            return;
        }
        let reached = dist(c.tx - c.x, c.ty - c.y) <= REACHED;
        let spent = c.retarget == 0 && !reached;
        let finished = reached || !self.has_roam_room(k, c);
        if spent || (finished && self.roam_score(k, c) >= WANDER_SCORE) {
            c.needs.give_up_roam();
        } else if finished || !roam_underway(c) {
            c.needs.interrupt();
        }
    }

    /// Whether some side of `c`'s extent has room enough to roam out to.
    fn has_roam_room(&self, k: &Kind, c: &Creature) -> bool {
        self.roam_room(k, c)
            .iter()
            .any(|&room| room >= ROAM_MIN_ROOM)
    }

    /// A creature that gave up a roam leaves it alone until its next try.
    fn retry_roam(&self, c: &mut Creature) {
        if c.needs.gave_up_roam && (self.tick + u64::from(c.id.0)) % ROAM_RETRY < ROAM_RETRY_WINDOW
        {
            c.needs.gave_up_roam = false;
        }
    }

    /// How much room each side of `c`'s extent has to grow, in cells: left,
    /// right, up and down, to the edge of where its wander targets may be. A
    /// bottom walker keeps to its row, so it has none up or down.
    fn roam_room(&self, k: &Kind, c: &Creature) -> [i64; 4] {
        let ((x0, x1), (y0, y1)) = self.wander_bounds(k, c);
        let [bx0, bx1, by0, by1] = c.needs.space.map(i64::from);
        let vertical = k.zone != Zone::Bottom;
        [
            ((bx0 - 1) * SPACE_CELL - x0).max(0),
            (x1 - bx1 * SPACE_CELL).max(0),
            if vertical {
                ((by0 - 1) * SPACE_CELL - y0).max(0)
            } else {
                0
            },
            if vertical {
                (y1 - by1 * SPACE_CELL).max(0)
            } else {
                0
            },
        ]
    }

    /// What the deficit in `c`'s Space is worth, by its species' weight and
    /// its own (85–115%).
    fn roam_score(&self, k: &Kind, c: &Creature) -> u64 {
        let Some(weights) = k.needs else { return 0 };
        let weight = self
            .quirks(c)
            .scale(salt::SPACE_WEIGHT, 85, 115, u64::from(weights.space));
        let mut score = u64::from(PERCENT - space_satisfaction(k, c)) * weight / 100;
        // A shoaler's wander targets are drawn near its mates, and a roam
        // leaves them behind: it must be worth more than their company.
        if k.shoaling && weights.social > 0 {
            score = score.saturating_sub(SHOAL_COMPANY);
        }
        score
    }

    /// What a roam is worth to `c`: the deficit in its Space, by its
    /// species' weight and its own (85–115%), if there is room to grow its
    /// extent and it isn't leaving one it gave up. Like a trip to the
    /// surface it is made whatever its length, so there is no distance
    /// discount. A new roam is a choice only once it is worth more than
    /// wandering by more than the jitter, and one underway keeps a lead
    /// over the alternatives, so a deficit near the threshold doesn't flip
    /// the decision every second.
    fn roam_option(&self, k: &Kind, c: &Creature) -> Option<u64> {
        if k.needs.is_none_or(|w| w.space == 0) || c.needs.gave_up_roam || !c.needs.has_extent() {
            return None;
        }
        let score = self.roam_score(k, c);
        let underway = roam_underway(c);
        if !underway && score < ROAM_START {
            return None;
        }
        self.has_roam_room(k, c)
            .then_some(if underway { score + ROAM_STICK } else { score })
    }

    /// [`roam_option`](Self::roam_option) for a fish deciding with
    /// `school_available` (it has mates to keep). A schooler's follower keeps
    /// with its school wherever it goes, and a roam isn't discounted by
    /// distance as the company is, so a follower far from its school would
    /// otherwise go off alone: only the lead (or a sub-lead) roams while
    /// there is a school to keep.
    fn roam_choice(&self, k: &Kind, c: &Creature, school_available: bool) -> Option<u64> {
        self.roam_option(k, c)
            .filter(|_| !(k.schooling && school_available && !self.leads_school(c)))
    }

    /// Sets `c` out on a new roam: a target on the side with the most room
    /// to grow its extent (a vertical side counts half, as a fish goes
    /// along the tank more easily than up and down it), in the far half of
    /// that room, across the rest of the range as a wander target is. Its
    /// patience is a multiple of the time the trip takes at cruise. Returns
    /// whether it found one.
    fn commit_roam(&self, k: &Kind, c: &mut Creature, rng: &mut Pcg32) -> bool {
        let room = self.roam_room(k, c);
        let sides = if rng.next_u32().is_multiple_of(2) {
            [0, 1, 2, 3]
        } else {
            [1, 0, 3, 2]
        };
        // The last of several equal sides: the order above is the tie-break.
        // Only a side with room enough is ranked, so a short one can't win
        // the weighing over a vertical side that has it.
        let Some(side) = sides
            .into_iter()
            .filter(|&i| room[i] >= ROAM_MIN_ROOM)
            .max_by_key(|&i| if i < 2 { room[i] } else { room[i] / 2 })
        else {
            return false;
        };
        let ((x0, x1), (y0, y1)) = self.wander_bounds(k, c);
        let [bx0, bx1, by0, by1] = c.needs.space.map(i64::from);
        let mut span = |lo: i64, hi: i64| {
            let n = u64::try_from(hi - lo).unwrap_or(0).max(1);
            lo + i64::try_from(u64::from(rng.next_u32()) % n).unwrap_or(0)
        };
        // How far past the edge of the extent: from half the room to all of it.
        let reach = span(room[side] / 2, room[side]);
        let (x, y) = match side {
            0 => ((bx0 - 1) * SPACE_CELL - reach, span(y0, y1)),
            1 => (bx1 * SPACE_CELL + reach, span(y0, y1)),
            2 => (span(x0, x1), (by0 - 1) * SPACE_CELL - reach),
            _ => (span(x0, x1), by1 * SPACE_CELL + reach),
        };
        let target = (
            centre_of(x.clamp(x0, (x1 - 1).max(x0))),
            centre_of(y.clamp(y0, (y1 - 1).max(y0))),
        );
        // The wander bounds are the claim's rectangle: a corner of it is
        // outside the circle, so a claim holder's target is brought in.
        (c.tx, c.ty) = self.within_claim(k, c, target.0, target.1);
        let trip = u32::try_from(dist(c.tx - c.x, c.ty - c.y) / i64::from(k.cruise.max(1)))
            .unwrap_or(u32::MAX);
        c.retarget = (trip / 100)
            .saturating_mul(ROAM_PATIENCE)
            .saturating_add(trip % 100 * ROAM_PATIENCE / 100)
            .saturating_add(ROAM_SLACK);
        true
    }

    /// A roam already underway keeps its target; a new one draws it, and a
    /// roam with nowhere to go is a wander.
    fn begin_roam(&self, k: &Kind, c: &mut Creature, action: Action, rng: &mut Pcg32) -> Action {
        if action == Action::Roam && !roam_underway(c) && !self.commit_roam(k, c, rng) {
            Action::Wander
        } else {
            action
        }
    }

    /// Whether `c` is the lead of its school (or of a part of it that has
    /// divided off), which the others follow wherever it goes.
    fn leads_school(&self, c: &Creature) -> bool {
        let all = &self.creatures.school[usize::from(c.species.0)];
        all.binary_search_by_key(&c.id, |m| m.id)
            .is_ok_and(|i| all[i].head == c.id)
    }

    /// A crab that gave up the walk home leaves it alone until its next
    /// try, or until it is back inside its span.
    fn retry_home(&self, k: &Kind, c: &mut Creature) {
        if c.needs.gave_up_home
            && (!away_from_home(k, c)
                || (self.tick + u64::from(c.id.0)) % HOME_RETRY < HOME_RETRY_WINDOW)
        {
            c.needs.gave_up_home = false;
        }
    }

    /// What getting home is worth to a crab that is away: its pressure, by
    /// its species' weight and its own (85–115%). Like surfacing for air,
    /// it is a trip made whatever its length, so there is no distance
    /// discount.
    fn home_score(&self, c: &Creature, weight: u8) -> u64 {
        let weight = self
            .quirks(c)
            .scale(salt::HOME_WEIGHT, 85, 115, u64::from(weight));
        u64::from(c.needs.home) * weight / 100
    }

    /// Sample on the pursuit sense cadence, sharing the sighting with the
    /// decision so there is only one scan of the claim.
    pub(super) fn observe_territory(&self, k: &Kind, c: &mut Creature) -> Option<Intruder> {
        if k.needs.is_none_or(|w| w.territory == 0)
            || !(self.tick + u64::from(c.id.0)).is_multiple_of(super::pursuit::SENSE_EVERY)
        {
            return None;
        }
        let intruder = self.find_intruder(k, c);
        let patrolling = c.needs.action == Action::Patrol;
        let pressure = c.needs.territory_pressure;
        c.needs.territory_pressure = if intruder.is_some() {
            if patrolling && self.driving_intruder(k, c) {
                pressure.saturating_sub(DRIVE_RELIEF)
            } else if c.quarry.is_none() && c.pursuit > 0 {
                // Resting after a chase: the fish can't drive the rival again
                // yet, so a rival that lingers adds pressure more slowly.
                (pressure + RESTING_STEP).min(PERCENT)
            } else {
                (pressure + INTRUSION_STEP).min(PERCENT)
            }
        } else {
            pressure.saturating_sub(if patrolling {
                PATROL_RECOVERY
            } else {
                TERRITORY_RECOVERY
            })
        };
        intruder
    }

    /// The target of a creature committed to cover. Crawlers, walkers and
    /// small live food check that their body has actually reached cover.
    pub(super) fn cover_target(&self, k: &Kind, c: &Creature) -> (i32, i32, i32) {
        let near = dist(c.tx - c.x, c.ty - c.y) <= REACHED;
        let arrived = near
            && (!(matches!(k.zone, Zone::Bottom | Zone::Surfaces) || k.live)
                || (self.can_hold_cover(k, c) && self.creature_in_cover(c)));
        let speed = if arrived {
            0
        } else if k.live && k.zone == Zone::Mid {
            super::live::swim_pace(k, c.id, self.tick)
        } else {
            k.cruise
        };
        (c.tx, if k.zone == Zone::Bottom { c.y } else { c.ty }, speed)
    }

    /// Walkers and crawlers can only settle where their body has support.
    pub(super) fn can_hold_cover(&self, k: &Kind, c: &Creature) -> bool {
        match k.zone {
            Zone::Bottom => !self.fits(k, c.turn, c.x, c.y + ONE, c.band()),
            Zone::Surfaces => c.pane == Pane::Off && self.on_surface(k, c.turn, c.x, c.y, c.band()),
            Zone::Mid | Zone::Surface => true,
        }
    }

    /// Whether `c` has mates to school or shoal with: a shoaler's are the
    /// ones too far away, a schooler's any other of its species.
    fn company_to_keep(&self, k: &Kind, c: &Creature, shoal: Option<&ShoalCompany>) -> bool {
        c.stray == 0
            && if let Some(shoal) = shoal {
                shoal.approach.is_some()
            } else {
                let mates = &self.creatures.school[usize::from(c.species.0)];
                k.schooling && (mates.len() > 1 || mates.first().is_some_and(|m| m.id != c.id))
            }
    }

    #[allow(clippy::too_many_lines)] // one option per need
    pub(super) fn choose_need_action(
        &self,
        k: &Kind,
        c: &mut Creature,
        food: Option<(i32, i32, i32)>,
        shoal: Option<&ShoalCompany>,
        intruder: Option<Intruder>,
        rng: &mut Pcg32,
    ) -> Action {
        let Some(weights) = k.needs else {
            return Action::Idle;
        };
        // Finish a drive that has already started. Pursuit owns the
        // timeout, rest and return home, including for a drive from an old save.
        if weights.territory > 0 && self.driving_intruder(k, c) {
            c.needs.action = Action::Patrol;
            c.needs.remaining = 1;
            return Action::Patrol;
        }
        self.retry_home(k, c);
        self.retry_roam(c);
        self.end_roam(k, c);
        self.retry_court(c);
        let food = food.filter(|_| weights.hunger > 0);
        let drive = intruder.filter(|_| c.quarry.is_some() || c.pursuit == 0);
        let patrol = weights.territory > 0 && Self::browses_claim(c);
        let school_available = weights.social > 0 && self.company_to_keep(k, c, shoal);
        let cover_due = || {
            self.tired_of_open_water(k, c)
                && (self.tick + u64::from(c.id.0)).is_multiple_of(SHELTER_SAMPLE)
        };
        let air = self.surface_option(k, c, weights.air);
        let surface = air.is_some();
        let homeward = !c.needs.gave_up_home && (home_available(k, c) || home_underway(k, c));
        let roam = self.roam_choice(k, c, school_available);
        // Nothing pressing calls it: it isn't hungry, wanting a breath or
        // cover, or pressed in its claim.
        let calm = || {
            !surface
                && drive.is_none()
                && !patrol
                && c.needs.territory_pressure < PATROL_PRESSURE
                && !self.tired_of_open_water(k, c)
        };
        let court = self.court_option(k, c, calm);
        let feasible = match c.needs.action {
            // An idle fish that has had enough of open water looks for cover
            // on its shelter-sample cadence rather than carrying on.
            Action::Idle => {
                !(food.is_some()
                    || school_available
                    || patrol
                    || surface
                    || homeward
                    || cover_due())
            }
            Action::Wander | Action::Cover => true,
            Action::Forage => food.is_some(),
            Action::School => school_available,
            Action::Patrol => patrol && c.quarry.is_none(),
            Action::Surface => surface,
            Action::ReturnHome => homeward,
            Action::Roam => roam.is_some(),
            Action::Court => court.is_some(),
        };
        if drive.is_none() && feasible && c.needs.remaining > 1 {
            c.needs.remaining -= 1;
            return c.needs.action;
        }
        let (social, nearest) = if let Some(shoal) = shoal {
            (
                shoal.satisfaction,
                shoal.approach.map(|(squared, ..)| squared.isqrt()),
            )
        } else if weights.social > 0 {
            self.social_observation(k, c)
        } else {
            (c.needs.social, None)
        };
        let q = self.quirks(c);
        let hunger = q.scale(salt::HUNGER_WEIGHT, 85, 115, u64::from(weights.hunger));
        let sociability = q.scale(salt::SOCIAL_WEIGHT, 85, 115, u64::from(weights.social));
        let forage = food.map(|(x, y, _)| forage_score(c, weights, hunger, dist(c.x - x, c.y - y)));
        // The school follows its lead wherever it roams (its followers
        // have no roam of their own, above).
        // The mate it courts is of its own school or shoal, so a creature
        // with an urge to breed does not give it up for company.
        let kept = school_available && court.is_none() && !(roam.is_some() && k.schooling);
        let school = nearest.filter(|_| kept).map(|distance| {
            // Even a satisfied fish can maintain contact with its school.
            let company = if k.shoaling { SHOAL_COMPANY } else { COMPANY };
            benefit(
                company + u64::from(PERCENT - social) * sociability / 100,
                distance,
            )
        });
        let cover = self.cover_option(k, c);
        let territory =
            self.territory_score(c, weights.territory, drive.as_ref(), patrol, food.is_some());
        let home = homeward.then(|| self.home_score(c, weights.home));
        let action = pick_action(
            [
                (Action::Forage, forage),
                (Action::School, school),
                (Action::Cover, cover.map(|(score, ..)| score)),
                (Action::Patrol, territory),
                (Action::Surface, air),
                (Action::ReturnHome, home),
                (Action::Roam, roam),
                (Action::Court, court),
            ],
            rng,
        );
        let remaining = MAX_COMMITMENT - u8::try_from(rng.next_u32() % 8).unwrap_or(0);
        // These reset the aim and patience of the action being left, so
        // they come before a new roam or court sets its own.
        commit_cover(k, c, action, cover, remaining);
        commit_forage(k, c, action);
        commit_home(c, action);
        if action != Action::Court && c.needs.action == Action::Court {
            // A court aims at its mate, not a wander target: the next wander
            // draws a fresh one at once.
            c.retarget = 0;
        }
        let action = self.begin_roam(k, c, action, rng);
        let action = self.begin_court(c, action);
        if action == Action::Patrol {
            if c.quarry.is_some() || drive.is_some() {
                c.pursuit = 0;
            }
            c.quarry = drive.map(|rival| rival.id);
        }
        c.needs = State {
            action,
            remaining,
            social,
            ..c.needs
        };
        action
    }

    /// Whether a fish may browse its claim: its home is under enough
    /// pressure, and it isn't resting from a chase (a drive or a hunt),
    /// which would keep it from food as long as a rival keeps returning.
    fn browses_claim(c: &Creature) -> bool {
        let resting = c.quarry.is_none() && c.pursuit > 0;
        c.home.is_some() && c.needs.territory_pressure >= PATROL_PRESSURE && !resting
    }

    /// What a trip to the surface is worth to a fish that can make one now
    /// (see [`World::surface_available`]), if it is a choice. A new trip is
    /// a choice only once it is worth more than wandering by more than the
    /// jitter (a gulper just past its tolerance wants a gulp by a point or
    /// two, which a re-decision every second would flip with wandering),
    /// and once chosen it stays a choice until the breath is taken.
    fn surface_option(&self, k: &Kind, c: &Creature, weight: u8) -> Option<u64> {
        self.surface_available(k, c)
            .then(|| self.air_score(k, c, weight))
            .filter(|&score| {
                c.needs.action == Action::Surface
                    || score >= WANDER_SCORE + u64::from(CHOICE_JITTER)
            })
    }

    /// What a breath is worth to a fish that wants one: its deficit in Air,
    /// by its species' weight (a gulper's, the staleness past what it puts
    /// up with). Going up is a trip the fish makes whatever its distance,
    /// so the score isn't discounted by it.
    fn air_score(&self, k: &Kind, c: &Creature, weight: u8) -> u64 {
        let weight = self
            .quirks(c)
            .scale(salt::AIR_WEIGHT, 85, 115, u64::from(weight));
        self.air_wanted(k, c) * weight / 100
    }

    fn territory_score(
        &self,
        c: &Creature,
        weight: u8,
        rival: Option<&Intruder>,
        patrol: bool,
        food_in_reach: bool,
    ) -> Option<u64> {
        if weight == 0 || (rival.is_none() && !patrol) {
            return None;
        }
        let weight = self
            .quirks(c)
            .scale(salt::TERRITORY_WEIGHT, 85, 115, u64::from(weight));
        let pressure = c.needs.territory_pressure;
        Some(if let Some(rival) = rival {
            let urgency = u64::from(pressure.max(INTRUDER_URGENCY));
            benefit(urgency * weight / 100, rival.distance)
        } else {
            // A hungry fish with food in reach doesn't browse a clear claim.
            // The more it wants to eat, the less the claim pulls: a fresh
            // rival can still cost a meal, but a crowded tank can't starve it.
            // With no food about there is nothing to give up, so it patrols.
            let pull = u64::from(pressure) * weight / 100;
            if food_in_reach {
                pull * (u64::from(PERCENT) - appetite(c)) / 100
            } else {
                pull
            }
        })
    }

    /// How much exposure a fish puts up with in the open before it wants
    /// cover: a bold fish's is larger.
    fn exposure_tolerance(&self, k: &Kind, c: &Creature) -> u64 {
        let tolerance = self
            .quirks(c)
            .scale(salt::BOLD, 70, 130, EXPOSURE_TOLERANCE);
        // Nocturnal crawlers such as plecos seek shelter earlier in daylight.
        if k.zone == Zone::Surfaces && k.rests == RestSpot::Never && !self.night_for(c) {
            tolerance / 2
        } else {
            tolerance
        }
    }

    /// Whether a fish that wants cover (see [`World::cover_option`]) is
    /// out in the open past its tolerance.
    fn tired_of_open_water(&self, k: &Kind, c: &Creature) -> bool {
        self.plant_count() > 0
            && k.needs.is_some_and(|w| w.shelter > 0)
            && u64::from(c.needs.exposure) > self.exposure_tolerance(k, c)
    }

    /// What taking cover is worth to a fish that wants it: the score, and
    /// where (its own spot if it is hidden already, else the nearest cover
    /// it senses, in the band behind it). `None` if it wants none, or none
    /// is near.
    ///
    /// A fish in the open ignores exposure up to its own tolerance (a bold
    /// fish's is larger), so it wanders out from the plants; once it has
    /// had enough, or while it is hiding and not yet settled, the whole of
    /// its exposure counts. A hungry fish with food in reach weighs that
    /// against it (see the weights in `choose_need_action`).
    #[allow(clippy::many_single_char_names)] // cell maths
    fn cover_option(&self, k: &Kind, c: &mut Creature) -> Option<(u64, i32, i32, u8)> {
        let weights = k.needs.filter(|w| w.shelter > 0)?;
        let exposure = u64::from(c.needs.exposure);
        if exposure == 0 || self.plant_count() == 0 {
            return None;
        }
        let q = self.quirks(c);
        let weight = q.scale(salt::SHELTER_WEIGHT, 85, 115, u64::from(weights.shelter));
        let (w, h) = extent(k, c.turn);
        if self.in_cover(w, h, c.x, c.y, c.band()) && self.can_hold_cover(k, c) {
            return Some((exposure * weight / 100, c.x, c.y, c.band()));
        }
        let wanted = exposure.saturating_sub(self.exposure_tolerance(k, c));
        if wanted == 0 {
            return None;
        }
        // Looking round is a sense like the others: the idle fish that
        // reconsiders every tick looks every half second, not every tick.
        // A swimmer's look is a scan of the water around it and is made at
        // every decision. A walker or crawler first glances for plants it
        // could reach (cheap, and made at every decision, so cover that
        // newly comes into reach is found at once), then walks to look. That
        // walk costs far more than a look at food, so one that has just
        // walked and found no cover it can reach is `blocked`, and walks
        // again only in one window in a few (see [`SEARCH_WINDOW`]). The
        // window follows the tick and the fish's id, so it needs no saved
        // state.
        let due = c.needs.action != Action::Idle
            || (self.tick + u64::from(c.id.0)).is_multiple_of(SHELTER_SAMPLE);
        if !due {
            return None;
        }
        let walker = matches!(k.zone, Zone::Bottom | Zone::Surfaces);
        if walker && c.needs.blocked && c.needs.action != Action::Cover {
            if self.plants_in_reach(k, c, SHELTER_SENSE) == c.needs.seen {
                let backoff = if c.needs.exposure < PERCENT {
                    SEARCH_BACKOFF
                } else {
                    SEARCH_BACKOFF_EXPOSED
                };
                let window = (self.tick + u64::from(c.id.0)) / SEARCH_WINDOW;
                if !window.is_multiple_of(backoff) {
                    return None;
                }
            } else {
                // Plants in reach have come, grown or gone since it walked:
                // cover may be in its reach now. It walks at once.
                (c.needs.blocked, c.needs.seen) = (false, 0);
            }
        }
        let found = if walker {
            if self.cover_in_reach(k, c, SHELTER_SENSE) {
                #[cfg(test)]
                COVER_SEARCHES.with(|n| n.set(n.get() + 1));
                let found = self.find_walk_cover(k, c, SHELTER_SENSE);
                c.needs.blocked = found.is_none();
                c.needs.seen = if c.needs.blocked {
                    self.plants_in_reach(k, c, SHELTER_SENSE)
                } else {
                    0
                };
                found
            } else {
                (c.needs.blocked, c.needs.seen) = (false, 0);
                None
            }
        } else {
            #[cfg(test)]
            COVER_SEARCHES.with(|n| n.set(n.get() + 1));
            self.find_cover_within(k, c, SHELTER_SENSE)
        };
        let (x, y, band) = found?;
        Some((
            benefit(wanted * weight / 100, dist(c.x - x, c.y - y)),
            x,
            y,
            band,
        ))
    }

    fn social_observation(&self, k: &Kind, c: &Creature) -> (u8, Option<i64>) {
        let mates = &self.creatures.school[usize::from(c.species.0)];
        let adult_length = self
            .kind(c.species)
            .map_or(k.w, |adult| adult.size_of(c.female).0);
        let reach_squared = super::school::align_reach(adult_length * ONE).pow(2);
        let mut nearby = 0_u8;
        let mut nearest = i64::MAX;
        for m in mates.iter().filter(|m| m.id != c.id) {
            let dx = i64::from(c.x) - i64::from(m.x);
            let dy = i64::from(c.y) - i64::from(m.y);
            let squared = dx * dx + dy * dy;
            nearby = (nearby + u8::from(squared <= reach_squared)).min(2);
            nearest = nearest.min(squared);
        }
        (
            nearby * (PERCENT / 2),
            (nearest != i64::MAX).then(|| nearest.isqrt()),
        )
    }

    /// Read the same tick snapshot as ordinary shoaling. A single pass over
    /// this species' mates supplies both the reading and the steering target.
    pub(super) fn shoal_company(&self, k: &Kind, c: &Creature) -> ShoalCompany {
        let grown = self.kind(c.species).unwrap_or(k);
        let adult = c.growth >= grown.maturity;
        let length = i64::from(grown.size_of(false).0.min(grown.size_of(true).0)) * i64::from(ONE);
        let reach_squared = (SHOAL_REACH_LENGTHS * length).pow(2);
        let mut nearby = 0_u8;
        let mut closest: Option<(i64, i32, i32)> = None;
        for mate in &self.creatures.school[usize::from(c.species.0)] {
            if mate.id == c.id || mate.adult != adult {
                continue;
            }
            let dx = i64::from(c.x) - i64::from(mate.x);
            let dy = if k.zone == Zone::Bottom {
                0
            } else {
                i64::from(c.y) - i64::from(mate.y)
            };
            let squared = dx * dx + dy * dy;
            nearby = (nearby + u8::from(squared <= reach_squared)).min(2);
            if closest.is_none_or(|(best, ..)| squared < best) {
                closest = Some((squared, mate.x, mate.y));
            }
        }
        ShoalCompany {
            satisfaction: nearby * (PERCENT / 2),
            approach: closest.filter(|&(squared, ..)| squared > reach_squared),
        }
    }

    pub(in crate::world) fn save_needs(&self) -> Vec<NeedState> {
        self.creatures
            .list
            .iter()
            .map(|c| c.needs.encode())
            .collect()
    }

    /// Clears every creature's roaming extent, as a save made before there
    /// was one has none.
    #[cfg(test)]
    pub(crate) fn forget_roaming(&mut self) {
        for c in &mut self.creatures.list {
            c.needs.space = [0; 4];
        }
    }

    #[cfg(test)]
    pub(in crate::world) fn save_legacy_needs(&self) -> Vec<[u8; 3]> {
        self.creatures
            .list
            .iter()
            .map(|c| c.needs.encode_legacy())
            .collect()
    }

    pub(in crate::world) fn load_legacy_needs(
        &mut self,
        saved: &[[u8; 3]],
    ) -> Result<(), SaveError> {
        self.load_need_states(saved, State::decode_legacy)
    }

    pub(in crate::world) fn load_needs(&mut self, saved: &[NeedState]) -> Result<(), SaveError> {
        self.load_need_states(saved, |encoded, _| State::decode(encoded))
    }

    fn load_need_states<T: Copy>(
        &mut self,
        saved: &[T],
        decode: impl Fn(T, Option<NeedWeights>) -> Option<State>,
    ) -> Result<(), SaveError> {
        if saved.len() != self.creatures.list.len() {
            return Err(SaveError::Invalid(
                "wrong number of creature need states".into(),
            ));
        }
        let limits = self.coarse_limits();
        for (c, &encoded) in self.creatures.list.iter_mut().zip(saved) {
            let kind = self.creatures.kinds[usize::from(c.species.0)];
            let weights = kind.and_then(|k| k.needs);
            let walks = kind.is_some_and(|k| matches!(k.zone, Zone::Bottom | Zone::Surfaces));
            let gulper = kind.is_some_and(|k| k.gulps_air);
            let homed = c.home.is_some();
            let state = decode(encoded, weights)
                .filter(|&state| allowed(weights, walks, gulper, homed, state))
                .filter(|&state| state.space_within(limits))
                .ok_or_else(|| SaveError::Invalid("invalid creature need state".into()))?;
            c.needs = state;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    mod air;
    mod breeding;
    mod home;
    mod mixed;
    mod shelter;
    mod space;
    mod territory;

    use super::super::{BITE, FITS_CALLS, FORAGE_GIVE_UP, SEARCH_EVERY, to_i64};
    use super::NeedLevel::{Comfortable, Critical, Low, Middling};
    use super::*;
    use crate::{CreatureId, MaterialTable, Rect, WorldConfig, save};

    fn tank(fish: &[(i64, i64)]) -> (World, Vec<CreatureId>) {
        let mut world =
            World::new(WorldConfig::default(), MaterialTable::builtin().unwrap()).unwrap();
        let tetra = world.species().id("neon_tetra").unwrap();
        let ids = fish
            .iter()
            .map(|&(x, y)| world.add_creature(tetra, x, y).unwrap())
            .collect();
        (world, ids)
    }

    fn readings(world: &World, id: CreatureId) -> Vec<u8> {
        world
            .creature_card(id)
            .unwrap()
            .needs
            .iter()
            .map(|r| r.satisfaction)
            .collect()
    }

    // Start each species in its usual depth, with enough space for even a
    // goldfish to lose contact with its shoal.
    const SOCIAL_FISH: [(&str, usize, &str); 6] = [
        ("guppy", 35, "flake_food"),
        ("corydoras", 76, "sinking_pellet"),
        ("guppy", 24, "flake_food"),
        ("common_goldfish", 35, "flake_food"),
        ("otocinclus", 77, "algae_wafer"),
        ("kuhli_loach", 76, "sinking_pellet"),
    ];

    fn social_tank(name: &str, row: usize) -> (World, CreatureId) {
        let mut world = World::new(
            WorldConfig {
                width: 240,
                height: 80,
                seed: 7,
                water_level: 0.95,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let species = world.species().id(name).unwrap();
        let fish = world.add_creature(species, 60, to_i64(row)).unwrap();
        (world, fish)
    }

    fn oto_obstacle_tank(seed: u64, rocks: &[Rect]) -> World {
        let mut world = World::new(
            WorldConfig {
                width: 160,
                height: 80,
                seed,
                water_level: 0.95,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let rock = world.materials().id("rock").unwrap();
        for &rect in rocks {
            world.fill_rect(rect, rock, crate::Brush::Replace).unwrap();
            let body = world.body_at(rect.x0, rect.y0).unwrap();
            assert!(world.set_anchored(body, true));
        }
        world
    }

    const FLOOR_ROCK: Rect = Rect {
        x0: 60,
        y0: 66,
        x1: 72,
        y1: 80,
    };

    #[test]
    fn a_hungry_otocinclus_crawls_over_rock_to_eat() {
        for seed in [1, 2, 3, 7] {
            let mut world = oto_obstacle_tank(seed, &[FLOOR_ROCK]);
            let species = world.species().id("otocinclus").unwrap();
            let fish = world.add_creature(species, 40, 77).unwrap();
            let wafer = world.materials().id("algae_wafer").unwrap();
            world.set_cell(90, 79, wafer).unwrap();
            assert!(
                (0..900).any(|_| {
                    world.tick();
                    world.creature(fish).unwrap().eaten() > 0
                }),
                "seed {seed}: wafer still uneaten"
            );
        }
    }

    #[test]
    fn a_fed_otocinclus_crawls_over_rock_to_rejoin_company() {
        for seed in [1, 2, 3, 7] {
            let mut world = oto_obstacle_tank(seed, &[FLOOR_ROCK]);
            let species = world.species().id("otocinclus").unwrap();
            let fish = world.add_creature(species, 96, 77).unwrap();
            let mate = world.add_creature(species, 30, 77).unwrap();
            world.creature_mut(fish).unwrap().satiety = FULL;
            assert!(
                (0..900).any(|_| {
                    // Keep the mate in view on the far side of the rock.
                    if world.move_creature(mate, 30, 77) {
                        world.release_creature(mate);
                    }
                    world.tick();
                    let fish = world.creature(fish).unwrap();
                    fish.x < 60 * ONE && fish.needs.social >= 50
                }),
                "seed {seed}: fish failed to rejoin its mate"
            );
        }
    }

    #[test]
    fn a_hungry_otocinclus_leaves_an_overhang_to_eat() {
        let slab = Rect {
            x0: 70,
            y0: 50,
            x1: 110,
            y1: 56,
        };
        let low_slab = Rect {
            y0: 64,
            y1: 70,
            ..slab
        };
        let pillar = Rect {
            x0: 60,
            x1: 72,
            y1: 80,
            ..slab
        };
        let shelf = Rect { x0: 72, ..slab };
        let cases: [(_, &[_], _, _); 4] = [
            ("slab", &[slab], (90, 47), 90),
            ("slab with food to the left", &[slab], (90, 47), 40),
            ("low slab", &[low_slab], (90, 61), 90),
            (
                "cave approached from the left",
                &[pillar, shelf],
                (40, 77),
                90,
            ),
        ];
        for (name, rocks, (x, y), food_x) in cases {
            for seed in [1, 2, 3, 7, 11, 13] {
                let mut world = oto_obstacle_tank(seed, rocks);
                let species = world.species().id("otocinclus").unwrap();
                let fish = world.add_creature(species, x, y).unwrap();
                let wafer = world.materials().id("algae_wafer").unwrap();
                world.set_cell(food_x, 79, wafer).unwrap();
                assert!(
                    (0..1500).any(|_| {
                        world.tick();
                        world.creature(fish).unwrap().eaten() > 0
                    }),
                    "{name}, seed {seed}: wafer still uneaten"
                );
            }
        }
    }

    /// A tank of `rocks` with a wafer at `wafer` and an otocinclus at `fish_at`.
    fn oto_ledge_tank(
        seed: u64,
        rocks: &[Rect],
        wafer: (usize, usize),
        fish_at: (i64, i64),
    ) -> (World, CreatureId) {
        let mut world = oto_obstacle_tank(seed, rocks);
        let species = world.species().id("otocinclus").unwrap();
        let fish = world.add_creature(species, fish_at.0, fish_at.1).unwrap();
        let food = world.materials().id("algae_wafer").unwrap();
        world.set_cell(wafer.0, wafer.1, food).unwrap();
        (world, fish)
    }

    #[test]
    fn a_hungry_otocinclus_gives_up_food_on_a_ledge_it_cannot_reach() {
        // A slab hanging well above the bed, far out of a swim's reach.
        let slab = Rect {
            x0: 120,
            y0: 40,
            x1: 150,
            y1: 48,
        };
        for seed in [1, 2, 3, 7] {
            let (mut world, fish) = oto_ledge_tank(seed, &[slab], (128, 39), (99, 77));
            world.creature_mut(fish).unwrap().satiety = 0;
            // Within a bounded time it drops the food and stops foraging.
            let gave_up = (0..FORAGE_GIVE_UP + 600).find(|_| {
                world.tick();
                world.creature(fish).unwrap().ignore.is_some()
            });
            assert!(gave_up.is_some(), "seed {seed}: still after the wafer");
            let c = world.creature(fish).unwrap();
            assert_ne!(c.needs.action, Action::Forage, "seed {seed}");
            assert_eq!((c.food, c.retarget), (None, 0), "seed {seed}");
            // Back to ordinary grazing: it eats what it can reach.
            let wafer = world.materials().id("algae_wafer").unwrap();
            world.set_cell(30, 79, wafer).unwrap();
            assert!(
                (0..1500).any(|_| {
                    world.tick();
                    world.creature(fish).unwrap().eaten() > 0
                }),
                "seed {seed}: ignored the wafer it could reach"
            );
        }
    }

    #[test]
    fn a_hungry_otocinclus_stalled_at_a_ledge_swims_on_or_lets_go() {
        // It climbs the first rock, then clings to its far face getting no
        // closer to the wafer on the second. A forager that has stopped
        // getting closer takes its scheduled swim (some seeds land by the
        // wafer), and one that still can't reach it lets go for good.
        let rocks = [
            Rect {
                x0: 53,
                y0: 72,
                x1: 77,
                y1: 80,
            },
            Rect {
                x0: 97,
                y0: 72,
                x1: 105,
                y1: 80,
            },
        ];
        for (seed, swims) in [(4, true), (8, true), (1, false), (3, false)] {
            let (mut world, fish) = oto_ledge_tank(seed, &rocks, (102, 71), (45, 77));
            let resolved = (0..3 * FORAGE_GIVE_UP).find(|_| {
                world.tick();
                let c = world.creature(fish).unwrap();
                c.eaten() > 0 || c.ignore.is_some()
            });
            assert!(resolved.is_some(), "seed {seed}: still after the wafer");
            let c = world.creature(fish).unwrap();
            assert!(!swims || c.eaten() > 0, "seed {seed}: let go of the wafer");
        }
    }

    #[test]
    fn a_foraging_crawler_on_a_long_way_round_is_not_given_up_on() {
        // The way round a tall rock gets no closer until the far side, but
        // it is a slow climb, not a stall.
        let tall = Rect {
            x0: 60,
            y0: 30,
            x1: 66,
            y1: 80,
        };
        let mut world = oto_obstacle_tank(3, &[tall]);
        let species = world.species().id("otocinclus").unwrap();
        let fish = world.add_creature(species, 40, 77).unwrap();
        let wafer = world.materials().id("algae_wafer").unwrap();
        world.set_cell(90, 79, wafer).unwrap();
        let mut ate = None;
        for tick in 0..3000 {
            world.tick();
            let c = world.creature(fish).unwrap();
            assert!(c.ignore.is_none(), "gave the wafer up at tick {tick}");
            if c.eaten() > 0 {
                ate = Some(tick);
                break;
            }
        }
        assert!(ate.is_some(), "wafer still uneaten");
    }

    #[test]
    fn a_hungry_otocinclus_under_food_on_a_rock_follows_the_bed_to_its_foot() {
        // The wafer sits on the rock just over its left face, which an oto
        // at the foot has almost straight above. It must not shuffle about
        // on the flat bed: it goes to the face, climbs and eats.
        for start in [40, 52, 56] {
            for seed in [1, 2, 3, 7] {
                let (mut world, fish) = oto_ledge_tank(seed, &[FLOOR_ROCK], (60, 65), (start, 77));
                let mut steps = Vec::new();
                let mut ate = false;
                for _ in 0..900 {
                    world.tick();
                    let c = world.creature(fish).unwrap();
                    if c.eaten() > 0 {
                        ate = true;
                        break;
                    }
                    // Whole-cell columns it passes on the flat bed.
                    if c.turn == 0 && c.y / ONE >= 76 && steps.last() != Some(&(c.x / ONE)) {
                        steps.push(c.x / ONE);
                    }
                }
                assert!(ate, "start {start}, seed {seed}: wafer still uneaten");
                let reversals = steps
                    .windows(3)
                    .filter(|w| (w[1] - w[0]).signum() == -(w[2] - w[1]).signum())
                    .count();
                assert!(
                    reversals <= 1,
                    "start {start}, seed {seed}: shuffled about on the bed: {steps:?}"
                );
            }
        }
    }

    #[test]
    fn a_juvenile_whose_food_vanishes_mid_forage_reads_its_shoal_and_can_school() {
        // A crawler (steered from `surface_need_target`) and a swimmer
        // (from `steering_target`).
        for (name, row, meal) in [
            ("otocinclus", 77, "algae_wafer"),
            ("guppy", 35, "flake_food"),
        ] {
            for seed in [1, 2, 3] {
                let mut world = oto_obstacle_tank(seed, &[]);
                let species = world.species().id(name).unwrap();
                let fish = world.add_creature(species, 60, to_i64(row)).unwrap();
                // An adult close by is not company for a juvenile, and
                // another juvenile is far enough to draw it.
                let adult = world.add_creature(species, 63, to_i64(row)).unwrap();
                let mate = world.add_creature(species, 140, to_i64(row)).unwrap();
                let maturity = world.kind(species).unwrap().maturity;
                world.creature_mut(adult).unwrap().growth = maturity;
                for juvenile in [fish, mate] {
                    world.creature_mut(juvenile).unwrap().growth = 0;
                }
                let meal = world.materials().id(meal).unwrap();
                let water = world.materials().id("water").unwrap();
                world.set_cell(30, row + 2, meal).unwrap();
                let mut foraging = false;
                for _ in 0..200 {
                    world.creature_mut(fish).unwrap().satiety = 0;
                    world.tick();
                    if state(&world, fish).action == Action::Forage {
                        foraging = true;
                        break;
                    }
                }
                assert!(foraging, "{name}, seed {seed}: never went for the food");
                let committed = state(&world, fish);
                assert!(
                    committed.remaining > 1,
                    "{name}, seed {seed}: {committed:?}"
                );
                // The food is gone with the commitment still running.
                let eaten = world.creature(fish).unwrap().food.unwrap() as usize;
                world.set_cell(eaten % 160, eaten / 160, water).unwrap();
                world.tick();
                let after = state(&world, fish);
                assert_eq!(
                    world.creature(fish).unwrap().food,
                    None,
                    "{name}, seed {seed}"
                );
                assert_eq!(after.social, 0, "{name}, seed {seed}: counted the adult");
                assert_eq!(
                    after.action,
                    Action::School,
                    "{name}, seed {seed}: {after:?}"
                );
            }
        }
    }

    #[test]
    fn social_species_choose_food_or_company_and_update_inspect() {
        for (name, row, meal) in SOCIAL_FISH {
            let (mut world, fish) = social_tank(name, row);
            let species = world.creature(fish).unwrap().species;
            world.tick();
            assert_eq!(state(&world, fish).action, Action::Idle, "{name}");
            assert_eq!(readings(&world, fish)[1], 0, "{name}");

            let mate = world.add_creature(species, 195, to_i64(row)).unwrap();
            let food = world.materials().id(meal).unwrap();
            world.set_cell(38, row, food).unwrap();
            world.creature_mut(fish).unwrap().satiety = 2 * BITE;
            for _ in 0..SEARCH_EVERY {
                world.tick();
            }
            // Decide again with both opportunities already in view.
            world.creature_mut(fish).unwrap().needs.interrupt();
            world.tick();
            let creature = world.creature(fish).unwrap();
            assert!(creature.food.is_some(), "{name} sensed food");
            assert_eq!(
                creature.needs.action,
                Action::School,
                "{name} stays with company"
            );

            let creature = world.creature_mut(fish).unwrap();
            creature.needs.interrupt();
            creature.satiety = 0;
            world.tick();
            assert_eq!(state(&world, fish).action, Action::Forage, "{name}");
            assert_eq!(readings(&world, fish)[0], 0, "{name}");
            assert!(
                (0..200).any(|_| {
                    world.tick();
                    world.creature(fish).unwrap().eaten() > 0
                }),
                "{name} reached and ate its food"
            );
            assert!(readings(&world, fish)[0] > 0, "{name} fed");

            let creature = world.creature(fish).unwrap();
            if matches!(name, "corydoras" | "kuhli_loach") {
                let (top, bottom) = world.zone_rows(species).unwrap();
                let body = world.creature_body(creature);
                assert!(
                    body.y0 >= top && body.y1 <= bottom,
                    "{name} fed in its zone"
                );
            }
            let (x, y) = (i64::from(creature.x / ONE), i64::from(creature.y / ONE));
            assert!(world.move_creature(mate, x + 10, y));
            world.release_creature(mate);
            world.add_creature(species, x + 20, y).unwrap();
            world.release_creature(fish);
            world.tick();
            assert!(
                matches!(state(&world, fish).action, Action::School | Action::Idle),
                "{name} has company and no food"
            );
            assert_eq!(
                readings(&world, fish)[1],
                100,
                "{name} has two nearby mates"
            );
            let inspected = world.creature_card(fish).unwrap();
            let labels: Vec<_> = inspected.needs.iter().map(|r| r.need.label()).collect();
            let mut expected = vec!["Hunger", "Social"];
            if name == "kuhli_loach" {
                expected.push("Shelter");
            }
            // Free swimmers want room to roam too, which a school or shoal
            // that is together does not need to do.
            if !matches!(name, "corydoras" | "otocinclus" | "kuhli_loach") {
                expected.push("Space");
            }
            // All of these species breed.
            expected.push("Breeding");
            assert_eq!(labels, expected, "{name}");
        }
    }

    #[test]
    fn social_species_vary_their_choice_near_a_tie() {
        // Distances in cells at which each species prefers food, can go
        // either way, and prefers company, with the same sensed mate.
        let crossovers = [
            ("harlequin_rasbora", 35, [82, 91, 100]),
            ("corydoras", 76, [107, 121, 135]),
            ("guppy", 24, [132, 150, 169]),
            ("common_goldfish", 35, [122, 138, 153]),
            ("otocinclus", 77, [142, 161, 180]),
            ("kuhli_loach", 76, [121, 137, 153]),
        ];
        for (name, row, [near, tie, far]) in crossovers {
            let (mut world, fish) = social_tank(name, row);
            world
                .add_creature(world.creature(fish).unwrap().species, 195, to_i64(row))
                .unwrap();
            world.tick();
            let mut creature = world.creature(fish).unwrap().clone();
            creature.satiety = BITE / 2;
            creature.needs.interrupt();
            let kind = world.grown_kind(&creature).unwrap();
            let shoal = kind.shoaling.then(|| world.shoal_company(&kind, &creature));
            let choose = |distance, seed| {
                let mut c = creature.clone();
                let food = Some((c.x - distance * ONE, c.y, kind.top));
                let mut rng = crate::rng::chunk_stream(seed, world.tick, 99);
                world.choose_need_action(&kind, &mut c, food, shoal.as_ref(), None, &mut rng)
            };
            for seed in 1..=12 {
                assert_eq!(choose(near, seed), Action::Forage, "{name}, seed {seed}");
                assert_eq!(choose(far, seed), Action::School, "{name}, seed {seed}");
            }
            let outcomes = std::array::from_fn::<_, 12, _>(|seed| {
                choose(tie, u64::try_from(seed).unwrap() + 1)
            });
            assert!(
                outcomes.contains(&Action::Forage) && outcomes.contains(&Action::School),
                "{name}: the same food distance should yield both choices"
            );
        }
    }

    #[test]
    fn a_common_goldfish_feeds_and_browses_in_mid_water() {
        let (mut world, fish) = social_tank("common_goldfish", 35);
        let food = world.materials().id("flake_food").unwrap();
        world.set_cell(60, 35, food).unwrap();
        world.tick();
        let c = world.creature(fish).unwrap();
        assert_eq!(c.eaten(), 1);
        let (top, bottom) = world.zone_rows(c.species).unwrap();
        let from = c.x;
        for _ in 0..100 {
            world.tick();
            let body = world.creature_body(world.creature(fish).unwrap());
            assert!(body.y0 >= top && body.y1 <= bottom);
        }
        assert!((world.creature(fish).unwrap().x - from).abs() > 3 * ONE);
    }

    #[test]
    fn an_exposed_kuhli_picks_cover_over_company_and_settles_on_the_bed() {
        let (mut world, fish) = social_tank("kuhli_loach", 76);
        let species = world.creature(fish).unwrap().species;
        world.add_creature(species, 195, 76).unwrap();
        let stem = world.materials().id("stem").unwrap();
        let band = world.creature(fish).unwrap().band();
        world.set_build_band(Some(band.checked_sub(2).unwrap_or(band + 2)));
        world
            .fill_rect(
                crate::Rect {
                    x0: 83,
                    y0: 68,
                    x1: 84,
                    y1: 80,
                },
                stem,
                crate::Brush::Replace,
            )
            .unwrap();
        world.set_build_band(None);
        let c = world.creature_mut(fish).unwrap();
        c.satiety = FULL;
        // The loach has spent a while in the open and is due for a choice.
        c.needs.exposure = 95;
        c.needs.action = Action::Wander;
        assert!(!in_cover(&world, fish));
        world.tick();
        assert_eq!(state(&world, fish).action, Action::Cover);
        let before = readings(&world, fish);
        assert!(
            (0..160).any(|_| {
                world.tick();
                in_cover(&world, fish) && readings(&world, fish)[2] >= before[2] + 10
            }),
            "shelter rises once the loach reaches the stem"
        );
        let (top, _) = world.zone_rows(species).unwrap();
        let body = world.creature_body(world.creature(fish).unwrap());
        assert!(body.y0 >= top);
        assert_eq!(body.y1, world.height());
    }

    #[test]
    fn readings_use_feeding_state_and_nearby_mates() {
        let (mut world, ids) = tank(&[(40, 160), (45, 160), (50, 160), (300, 160)]);
        world.creature_mut(ids[0]).unwrap().satiety = FULL / 2;
        world.tick();
        assert_eq!(readings(&world, ids[0]), [49, 100, 100, 100]);
        assert_eq!(readings(&world, ids[3]), [74, 0, 100, 100]);
        let betta = world.species().id("betta").unwrap();
        let betta = world.add_creature(betta, 40, 170).unwrap();
        // A new betta's first breath is a whole time between breaths away,
        // so its Air bar starts full.
        assert_eq!(readings(&world, betta), [75, 100, 100, 100, 100]);
    }

    #[test]
    fn readings_are_labelled_and_banded_for_display() {
        assert_eq!(Need::Hunger.label(), "Hunger");
        assert_eq!(Need::Social.label(), "Social");
        assert_eq!(Need::Shelter.label(), "Shelter");
        assert_eq!(Need::Territory.label(), "Territory");
        // 0 is unmet and 100 satisfied; the bands start where a fish gets
        // hungry (a bite fits at 75%).
        let bands: Vec<_> = [0, 25, 26, 49, 50, 74, 75, 100]
            .into_iter()
            .map(NeedLevel::of)
            .collect();
        assert_eq!(
            bands,
            [
                Critical,
                Critical,
                Low,
                Low,
                Middling,
                Middling,
                Comfortable,
                Comfortable
            ]
        );
        assert!(Critical < Low && Low < Middling && Middling < Comfortable);
        assert_eq!(
            NeedReading {
                need: Need::Hunger,
                satisfaction: 49
            }
            .describe(),
            "Hunger 49%, low"
        );
        // A first bite from empty is a quarter of a full stomach: still
        // critical.
        assert_eq!(u32::from(BITE) * 100 / u32::from(FULL), 25);
    }

    #[test]
    fn commitment_yields_to_danger_and_lost_opportunities() {
        let (mut world, ids) = tank(&[(40, 160), (45, 160)]);
        world.tick();
        let mut c = world.creature(ids[0]).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        assert_eq!(c.needs.action, Action::School);
        let mut rng = crate::rng::chunk_stream(world.seed, world.tick, 99);
        let food = Some((c.x, c.y, k.top));
        assert_eq!(
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng),
            Action::School
        );
        c.fear = 1;
        let flee = super::super::pursuit::flee_target(&k, &c).unwrap();
        assert_eq!(
            world
                .steering_target(&k, &mut c, &mut None, &mut rng)
                .motion,
            flee
        );
        assert_eq!(c.needs.remaining, 0);

        c.fear = 0;
        c.satiety = 0;
        assert_eq!(
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng),
            Action::Forage
        );
        assert_eq!(
            world.choose_need_action(&k, &mut c, None, None, None, &mut rng),
            Action::School
        );

        // On the next snapshot only the fish herself is left.
        assert!(world.remove_creature(ids[1]));
        world.tick();
        assert_eq!(
            world.choose_need_action(&k, &mut c, None, None, None, &mut rng),
            Action::Idle
        );
        assert_eq!(c.needs.social, 0);
        assert_eq!(
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng),
            Action::Forage
        );
    }

    #[test]
    fn travel_cost_changes_the_choice_and_seeds_vary_near_ties() {
        let (mut world, ids) = tank(&[(40, 160), (45, 160)]);
        world.tick();
        let mut c = world.creature(ids[0]).unwrap().clone();
        c.satiety = 0;
        c.needs.interrupt();
        let k = world.grown_kind(&c).unwrap();
        let choose = |distance, seed| {
            let mut c = c.clone();
            let food = Some((c.x + distance * ONE, c.y, k.top));
            let mut rng = crate::rng::chunk_stream(seed, world.tick, 99);
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng)
        };
        assert_eq!(choose(0, 1), Action::Forage);
        assert_eq!(choose(160, 1), Action::School);
        assert!((1..160).any(|d| {
            let choice = choose(d, 1);
            (2..32).any(|seed| choose(d, seed) != choice)
        }));
    }

    #[test]
    fn a_flake_takes_the_edge_off_a_starving_fish() {
        let (world, ids) = tank(&[(40, 160)]);
        let c = world.creature(ids[0]).unwrap();
        let at = |satiety| {
            appetite(&Creature {
                satiety,
                ..c.clone()
            })
        };
        assert_eq!((at(0), at(BITE), at(FULL)), (100, 25, 0));
        // Eating a flake takes three quarters off, then it comes back as the
        // bite wears off; the rest of the belly counts for less.
        assert!(at(BITE / 2) > at(BITE) && at(BITE / 2) < at(0));
        assert!(at(BITE) - at(BITE + BITE / 2) < at(BITE / 2) - at(BITE));
        assert!((0..=FULL).step_by(7).map(at).is_sorted_by(|a, b| a >= b));
    }

    #[test]
    fn a_full_meal_wears_off_over_thirty_minutes_of_life() {
        let (mut world, ids) = tank(&[(40, 160)]);
        let id = ids[0];
        let fish = world.creature_mut(id).unwrap();
        fish.satiety = 0;
        for _ in 0..4 {
            World::feed_bite(fish, BITE, 100);
        }
        assert_eq!(readings(&world, id)[0], 100);
        assert!(!world.creature(id).unwrap().hungry());

        // Use the normal life clock at 10×. Each second simulated here
        // counts for ten seconds of satiety.
        world.set_time_ratio(10.0);
        let mut advance = |from, to| {
            for _ in from..to {
                world.tick();
            }
            let fish = world.creature(id).unwrap();
            (
                readings(&world, id)[0],
                fish.hungry(),
                world.fit_to_breed(fish),
            )
        };
        assert_eq!(advance(0, 240), (93, false, true)); // 2 minutes
        assert_eq!(advance(240, 899), (75, false, true)); // Just before 7½ minutes
        assert_eq!(advance(899, 900), (75, true, true)); // One bite now fits.
        assert_eq!(advance(900, 2640), (26, true, true)); // 22 minutes
        assert_eq!(advance(2640, 3600), (0, true, false)); // 30 minutes
    }

    #[test]
    fn satiety_round_trips_up_to_a_full_stomach() {
        let (mut world, ids) = tank(&[(40, 160)]);
        let id = ids[0];
        for (saved, expected) in [(2400, 2400), (FULL, FULL), (u16::MAX, FULL)] {
            world.creature_mut(id).unwrap().satiety = saved;
            let bytes = save::encode(&world);
            let loaded = save::decode(&bytes, MaterialTable::builtin().unwrap()).unwrap();
            assert_eq!(loaded.creature(id).unwrap().satiety, expected);
        }
    }

    #[test]
    fn a_fish_that_just_ate_stays_with_its_school_while_a_hungry_one_goes() {
        let (mut world, ids) = tank(&[(40, 160), (45, 160), (50, 160)]);
        world.tick();
        let c = world.creature(ids[0]).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        let food = Some((c.x + 40 * ONE, c.y, k.top));
        let choose = |satiety, seed| {
            let mut c = c.clone();
            c.satiety = satiety;
            c.needs.interrupt();
            let mut rng = crate::rng::chunk_stream(seed, world.tick, 99);
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng)
        };
        for seed in 1..64 {
            assert_eq!(choose(0, seed), Action::Forage, "hungry, seed {seed}");
            assert_eq!(choose(BITE, seed), Action::School, "fed, seed {seed}");
            // Six minutes of life later most of the bite has worn off and
            // food that is still there draws it again.
            assert_eq!(choose(BITE / 5, seed), Action::Forage, "later, seed {seed}");
        }
    }

    #[test]
    fn needs_replay_across_save_and_keep_the_social_observation_while_away() {
        let (mut world, ids) = tank(&[(40, 160), (45, 160)]);
        world.creature_mut(ids[0]).unwrap().satiety = FULL;
        world.tick();
        let state = world.creature(ids[0]).unwrap().needs;
        assert!(state.remaining > 0);
        assert_eq!(state.social, 50);

        let mut loaded = save::decode(&save::encode(&world), world.materials().clone()).unwrap();
        assert_eq!(loaded.creature(ids[0]).unwrap().needs, state);
        assert_eq!(loaded.state_hash(), world.state_hash());
        for _ in 0..50 {
            world.tick();
            loaded.tick();
            assert_eq!(loaded.state_hash(), world.state_hash());
        }

        let before = readings(&loaded, ids[0]);
        let position = loaded.creature_body(loaded.creature(ids[0]).unwrap());
        loaded.catch_up(30);
        let after = readings(&loaded, ids[0]);
        assert!(after[0] < before[0]);
        assert_eq!(before[1], after[1]);
        let c = loaded.creature(ids[0]).unwrap();
        assert_eq!(loaded.creature_body(c), position);
        assert_eq!(c.needs.remaining, 0);
    }

    #[test]
    fn older_tanks_start_undecided_and_invalid_need_states_are_rejected() {
        let (mut world, ids) = tank(&[(40, 160), (45, 160)]);
        world.tick();
        let materials = world.materials().clone();
        let older = World::from_v19(world.to_v19(), materials.clone()).unwrap();
        assert_eq!(older.creature(ids[0]).unwrap().needs, State::default());
        assert_eq!(readings(&older, ids[0]), [74, 0, 100, 100]);

        // A tetra has no cover to take, so it can't save the action either.
        for invalid in [[5, 0, 0], [1, 0, 0], [0, 24, 0], [0, 0, 101], [4, 3, 0]] {
            let mut snapshot = world.to_v20();
            snapshot.needs[0] = invalid;
            assert!(matches!(
                World::from_v20(snapshot, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
        let mut snapshot = world.to_v20();
        snapshot.needs.clear();
        assert!(matches!(
            World::from_v20(snapshot, materials.clone()),
            Err(SaveError::Invalid(_))
        ));

        let snapshot = world.to_v24();
        for change in [
            |s: &mut NeedState| s.action = 5,
            |s: &mut NeedState| s.remaining = 0,
            |s: &mut NeedState| s.remaining = 24,
            |s: &mut NeedState| s.action = 4,
            |s: &mut NeedState| s.observations[0] = 101,
            |s: &mut NeedState| s.observations[1] = 1,
            |s: &mut NeedState| s.observations[2] = 1,
            |s: &mut NeedState| s.observations[6] = 1,
            |s: &mut NeedState| s.space_bounds[1] = 1,
        ] {
            let mut bad = snapshot.clone();
            change(&mut bad.needs[0]);
            assert!(matches!(
                World::from_v24(bad, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
        let mut bad = snapshot;
        bad.needs.clear();
        assert!(matches!(
            World::from_v24(bad, materials),
            Err(SaveError::Invalid(_))
        ));
    }

    /// A 120x64 tank with one honey gourami, over soil and with or without
    /// a stand of grown hygrophila.
    fn gourami_tank(planted: bool) -> (World, CreatureId) {
        let mut world = World::new(
            crate::WorldConfig {
                width: 120,
                height: 64,
                seed: 3,
                water_level: 0.95,
            },
            MaterialTable::builtin().unwrap(),
        )
        .unwrap();
        let soil = world.materials().id("aquasoil").unwrap();
        world
            .fill_rect(
                crate::Rect {
                    x0: 0,
                    y0: 58,
                    x1: 120,
                    y1: 64,
                },
                soil,
                crate::Brush::Replace,
            )
            .unwrap();
        if planted {
            let kind = world.plant_species().id("hygrophila").unwrap();
            let from = world.plant_species().get(kind).unwrap().default_propagule();
            for x in (30..=90).step_by(6) {
                world.paint_plant(x, 57, 0, kind, from).unwrap();
            }
            for _ in 0..6 * 60 * crate::TICKS_PER_SECOND {
                world.tick();
            }
        }
        let gourami = world.species().id("honey_gourami").unwrap();
        let id = world.add_creature(gourami, 10, 20).unwrap();
        // Let it take its first breath, so the next is a while off.
        for _ in 0..8 * crate::TICKS_PER_SECOND {
            world.tick();
        }
        world.creature_mut(id).unwrap().needs = State::default();
        (world, id)
    }

    fn state(world: &World, id: CreatureId) -> State {
        world.creature(id).unwrap().needs
    }

    fn in_cover(world: &World, id: CreatureId) -> bool {
        world.creature_in_cover(world.creature(id).unwrap())
    }

    /// Somewhere in the open that senses cover but is not in it.
    fn open_spot_near_cover(world: &mut World, id: CreatureId) -> (i64, i64) {
        for x in (10..110).step_by(2) {
            for y in (24..50).step_by(2) {
                if world.move_creature(id, x, y) {
                    let c = world.creature(id).unwrap().clone();
                    let k = world.grown_kind(&c).unwrap();
                    if !in_cover(world, id) && world.find_cover(&k, &c).is_some() {
                        return (x, y);
                    }
                }
            }
        }
        panic!("no open spot near cover");
    }

    #[test]
    fn each_species_shows_only_the_needs_it_has() {
        let (mut world, gourami) = gourami_tank(false);
        let tetra = world.species().id("neon_tetra").unwrap();
        let tetra = world.add_creature(tetra, 40, 20).unwrap();
        let labels = |world: &World, id| {
            world
                .creature_card(id)
                .unwrap()
                .needs
                .iter()
                .map(|r| r.need.label())
                .collect::<Vec<_>>()
        };
        // A solitary fish has no social need and a schooler has no shelter.
        assert_eq!(
            labels(&world, gourami),
            ["Hunger", "Shelter", "Air", "Space", "Breeding"]
        );
        assert_eq!(
            labels(&world, tetra),
            ["Hunger", "Social", "Space", "Breeding"]
        );
        let betta = world.species().id("betta").unwrap();
        let betta = world.add_creature(betta, 80, 20).unwrap();
        assert_eq!(
            labels(&world, betta),
            ["Hunger", "Territory", "Air", "Space", "Breeding"]
        );
    }

    #[test]
    fn new_creatures_start_with_comfortable_needs_and_room_for_a_bite() {
        let (mut world, ids) = tank(&[(40, 160)]);
        for (name, x) in [("honey_gourami", 75), ("betta", 110)] {
            let species = world.species().id(name).unwrap();
            world.add_creature(species, x, 160).unwrap();
        }
        // The breathers' Air bars read their breath timers: a new fish's
        // first breath is a whole time between breaths away, so they start
        // full like the rest.
        // Breeding is full too: a new fish has no urge.
        let expected = [
            vec![75, 75, 100, 100],
            vec![75, 100, 100, 100, 100],
            vec![75, 100, 100, 100, 100],
        ];
        for (c, values) in world.creatures().iter().zip(expected) {
            assert_eq!(readings(&world, c.id()), values);
            assert!(
                world
                    .creature_needs(c)
                    .iter()
                    .all(|r| r.level() == Comfortable)
            );
            assert!(c.hungry());
            assert_eq!(c.satiety, FULL - BITE);
        }
        let loaded = save::decode(&save::encode(&world), world.materials().clone()).unwrap();
        assert_eq!(loaded.state_hash(), world.state_hash());
        assert_eq!(readings(&loaded, ids[0])[..2], [75, 75]);

        let worm = world.materials().id("bloodworm").unwrap();
        world.set_cell(40, 160, worm).unwrap();
        world.tick();
        assert_eq!(world.creature(ids[0]).unwrap().eaten(), 1);
    }

    #[test]
    fn species_data_chooses_which_needs_apply() {
        let materials = MaterialTable::builtin().unwrap();
        let gourami = include_str!("../../../../../assets/species/honey_gourami.toml");
        let load = |source: &str| crate::SpeciesTable::from_toml_sources(&[source], &materials);
        assert!(load(gourami).is_ok());
        assert!(load(&gourami.replace("shelter = 120", "social = 50")).is_err());
        // Leaving out hunger would leave its food unsteered.
        assert!(load(&gourami.replace("hunger = 150", "")).is_err());
        let worm = include_str!("../../../../../assets/species/live_bloodworm.toml");
        assert!(load(worm).is_ok());
        assert!(
            load(
                &gourami
                    .replace("hunger = 150", "")
                    .replace("shelter = 120", "")
            )
            .is_err()
        );
        let tetra = include_str!("../../../../../assets/species/neon_tetra.toml");
        assert!(load(&tetra.replace("social = 100", "social = 0")).is_err());
        let both = tetra.replace("social = 100", "social = 100\nshelter = 50");
        assert!(load(&both).is_ok());
        assert!(load(&both.replace("hunger = 180", "hunger = 0")).is_err());
        assert!(load(&both.replace("\"schooling\"", "\"shoaling\"")).is_ok());
    }

    fn give_guppies_social_and_shelter(world: &mut World) -> crate::SpeciesId {
        let guppy = world.species().id("guppy").unwrap();
        world.creatures.kinds[usize::from(guppy.0)]
            .as_mut()
            .unwrap()
            .needs = Some(NeedWeights {
            hunger: 0,
            social: 100,
            shelter: 100,
            territory: 0,
            air: 0,
            home: 0,
            space: 0,
            breeding: 0,
        });
        guppy
    }

    #[test]
    fn a_shoaler_approaches_distant_company_and_leaves_room_nearby() {
        let (mut world, _) = tank(&[]);
        let guppy = give_guppies_social_and_shelter(&mut world);
        let fish = world.add_creature(guppy, 40, 160).unwrap();
        let mate = world.add_creature(guppy, 115, 160).unwrap();
        world.tick();
        assert_eq!(state(&world, fish).action, Action::School);
        assert_eq!(state(&world, fish).social, 0);
        let mut c = world.creature(fish).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        let mut rng = crate::rng::chunk_stream(1, world.tick, 99);
        let target = world
            .steering_target(&k, &mut c, &mut None, &mut rng)
            .motion;
        assert!(target.0 > c.x);
        assert_eq!(target.2, k.cruise);

        assert!(world.move_creature(mate, 52, 160));
        world.release_creature(mate);
        world.tick();
        assert_eq!(state(&world, fish).social, 50);
        assert_ne!(state(&world, fish).action, Action::School);

        let mut c = world.creature(fish).unwrap().clone();
        c.satiety = 0;
        c.needs.interrupt();
        let food = Some((c.x + ONE, c.y, k.top));
        let shoal = world.shoal_company(&k, &c);
        assert_eq!(
            world.choose_need_action(&k, &mut c, food, Some(&shoal), None, &mut rng),
            Action::Idle
        );
    }

    #[test]
    fn social_and_shelter_round_trip_as_independent_readings() {
        let (mut world, _) = tank(&[]);
        let guppy = give_guppies_social_and_shelter(&mut world);
        let fish = world.add_creature(guppy, 40, 160).unwrap();
        world.add_creature(guppy, 50, 160).unwrap();
        world.creature_mut(fish).unwrap().needs.exposure = 63;
        world.tick();
        let before = state(&world, fish);
        assert_eq!((before.social, before.exposure), (50, 63));
        assert_eq!(
            world.creature_card(fish).unwrap().needs,
            [
                NeedReading {
                    need: Need::Social,
                    satisfaction: 50
                },
                NeedReading {
                    need: Need::Shelter,
                    satisfaction: 37
                },
            ]
        );

        let bytes = save::encode(&world);
        assert_eq!(save::check(&bytes), Ok(save::FORMAT_VERSION));
        let raw = lz4_flex::block::decompress_size_prepended(&bytes[save::HEADER_LEN..]).unwrap();
        let snapshot: crate::save::v25::Save = postcard::from_bytes(&raw).unwrap();
        // The regular decoder uses the built-in species table. Restore the
        // test weights before loading the saved need states.
        let mut loaded = World::from_v19(snapshot.base.base, world.materials().clone()).unwrap();
        give_guppies_social_and_shelter(&mut loaded);
        loaded.load_needs(&snapshot.base.needs).unwrap();
        loaded.load_pitch_degrees(&snapshot.pitch_degrees).unwrap();
        assert_eq!(state(&loaded, fish), before);
        assert_eq!(loaded.state_hash(), world.state_hash());

        let mut invalid = snapshot.base.needs;
        invalid[0].action = Action::Forage as u8;
        assert!(matches!(
            loaded.load_needs(&invalid),
            Err(SaveError::Invalid(_))
        ));
    }

    #[test]
    fn exposure_builds_in_open_water_and_settles_in_cover() {
        let (mut world, id) = gourami_tank(false);
        // A fresh fish is sheltered; a sample every half second adds a point
        // of exposure while there is no cover to be in.
        assert_eq!(readings(&world, id)[1], 100);
        for _ in 0..10 * 20 {
            world.tick();
        }
        let open = readings(&world, id)[1];
        assert!((78..=82).contains(&open), "{open}");

        let (mut world, id) = gourami_tank(true);
        world.creature_mut(id).unwrap().needs.exposure = 60;
        open_spot_near_cover(&mut world, id);
        // Out in the open it keeps building; in cover it settles five times
        // as fast as it built.
        let before = state(&world, id).exposure;
        for _ in 0..2 * 20 {
            world.tick();
        }
        assert!(state(&world, id).exposure > before);
        let spot = (0..110)
            .step_by(2)
            .flat_map(|x| (24..50).step_by(2).map(move |y| (x, y)))
            .find(|&(x, y)| world.move_creature(id, x, y) && in_cover(&world, id))
            .expect("a spot in cover");
        assert!(in_cover(&world, id), "{spot:?}");
        let before = state(&world, id).exposure;
        for _ in 0..4 * 20 {
            world.tick();
        }
        assert!(state(&world, id).exposure + 12 <= before, "settles");
    }

    #[test]
    fn an_exposed_fish_goes_to_cover_and_holds_there_until_it_has_settled() {
        let (mut world, id) = gourami_tank(true);
        world.set_easy_mode(true);
        open_spot_near_cover(&mut world, id);
        {
            let c = world.creature_mut(id).unwrap();
            c.needs.exposure = 90;
            c.satiety = FULL;
        }
        let mut chose_cover = false;
        let mut arrived = None;
        for tick in 0..60 * 20 {
            world.tick();
            chose_cover |= state(&world, id).action == Action::Cover;
            if arrived.is_none() && in_cover(&world, id) {
                arrived = Some(tick);
            }
        }
        assert!(chose_cover, "it went for cover");
        assert!(arrived.is_some_and(|t| t < 30 * 20), "and got there");
        // Settled, the need is met and the fish wanders again: it is not
        // kept in the plants for good, and exposure builds once more.
        let again = (0..120 * 20).any(|_| {
            world.tick();
            !in_cover(&world, id) && state(&world, id).exposure > 0
        });
        assert!(again, "it leaves cover when settled");
    }

    #[test]
    fn without_cover_exposure_builds_and_the_fish_keeps_wandering() {
        let (mut world, id) = gourami_tank(false);
        world.set_easy_mode(true);
        world.creature_mut(id).unwrap().needs.exposure = 90;
        let mut moved = 0.0_f32;
        let mut last = world.creature(id).unwrap().centre();
        for _ in 0..30 * 20 {
            world.tick();
            assert_ne!(state(&world, id).action, Action::Cover);
            let now = world.creature(id).unwrap().centre();
            moved += (now.0 - last.0).abs() + (now.1 - last.1).abs();
            last = now;
        }
        assert!(moved > 20.0, "it wanders on: {moved}");
        assert_eq!(readings(&world, id)[1], 0, "critically unsheltered");
    }

    #[test]
    fn a_hungry_fish_weighs_food_against_cover_and_a_fed_one_hides() {
        let (mut world, id) = gourami_tank(true);
        open_spot_near_cover(&mut world, id);
        world.tick();
        let c = world.creature(id).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        let food = Some((c.x + 8 * ONE, c.y, k.top));
        let choose = |satiety, exposure, food, seed| {
            let mut c = c.clone();
            c.satiety = satiety;
            c.needs.interrupt();
            // Not idle, so that it looks for cover at once.
            c.needs.action = Action::Wander;
            c.needs.exposure = exposure;
            let mut rng = crate::rng::chunk_stream(seed, world.tick, 99);
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng)
        };
        for seed in 1..64 {
            assert_eq!(choose(0, 95, food, seed), Action::Forage, "starving {seed}");
            assert_eq!(choose(FULL, 95, food, seed), Action::Cover, "fed {seed}");
            // With no meal in reach, a hungry one still hides.
            assert_eq!(choose(0, 95, None, seed), Action::Cover, "no food {seed}");
            // Within its tolerance, open water is no reason to hide.
            assert_ne!(choose(FULL, 10, food, seed), Action::Cover, "calm {seed}");
        }
    }

    #[test]
    fn urgent_responses_interrupt_the_cover_commitment_at_once() {
        let (mut world, id) = gourami_tank(true);
        open_spot_near_cover(&mut world, id);
        world.creature_mut(id).unwrap().needs.exposure = 95;
        let mut c = world.creature(id).unwrap().clone();
        c.satiety = FULL;
        let k = world.grown_kind(&c).unwrap();
        let mut rng = crate::rng::chunk_stream(7, world.tick, 99);
        c.needs.interrupt();
        c.needs.action = Action::Wander;
        world.steering_target(&k, &mut c, &mut None, &mut rng);
        assert_eq!(c.needs.action, Action::Cover);
        let spot = (c.tx, c.ty);

        // A fright runs it off.
        let mut scared = c.clone();
        scared.fear = 1;
        let flee = super::super::pursuit::flee_target(&k, &scared).unwrap();
        assert_eq!(
            world
                .steering_target(&k, &mut scared, &mut None, &mut rng)
                .motion,
            flee
        );
        assert_eq!(scared.needs.action, Action::Idle);

        // A breath that has only just fallen due is weighed against the
        // cover it is seeking (95% exposed outweighs it), and the fish
        // keeps on for cover.
        let mut due = c.clone();
        due.next_breath = world.tick;
        let target = world
            .steering_target(&k, &mut due, &mut None, &mut rng)
            .motion;
        assert_eq!(due.needs.action, Action::Cover);
        assert_eq!((target.0, target.1), spot);
        // Once it is overdue enough that nothing outweighs it, it takes
        // the breath at once, as it would any gourami.
        let mut gasping = c.clone();
        gasping.next_breath = world.tick - super::super::breathing::URGENT;
        let (_, y, _) = world
            .steering_target(&k, &mut gasping, &mut None, &mut rng)
            .motion;
        assert!(y < gasping.y, "swims up for air");
        assert_eq!((gasping.tx, gasping.ty), spot, "then returns to its cover");
        assert_eq!(gasping.needs.action, Action::Cover);

        // The cursor too: it shies from it and forgets the commitment.
        world.set_creature_cursor(Some((i64::from((c.x - ONE) >> 8), i64::from(c.y >> 8))));
        let mut shy = c.clone();
        let target = world
            .steering_target(&k, &mut shy, &mut None, &mut rng)
            .motion;
        assert_eq!(shy.needs.action, Action::Idle);
        assert!(target.0 > c.x || target.1 != c.y);
    }

    #[test]
    fn a_solitary_fish_never_schools_and_still_rests_between_choices() {
        let (mut world, a) = gourami_tank(false);
        let gourami = world.species().id("honey_gourami").unwrap();
        let b = world.add_creature(gourami, 14, 20).unwrap();
        for _ in 0..60 * 20 {
            world.tick();
            for id in [a, b] {
                assert_ne!(state(&world, id).action, Action::School);
            }
        }
        // Idle while nothing calls it: it reconsiders as soon as food
        // appears, as a tetra does.
        let c = world.creature(a).unwrap().clone();
        let k = world.grown_kind(&c).unwrap();
        let food = Some((c.x + ONE, c.y, k.top));
        let mut c = c;
        c.satiety = 0;
        c.needs.interrupt();
        let mut rng = crate::rng::chunk_stream(1, world.tick, 99);
        assert_eq!(
            world.choose_need_action(&k, &mut c, food, None, None, &mut rng),
            Action::Forage
        );
    }

    #[test]
    fn cover_decisions_replay_across_a_save_and_the_same_seed() {
        let run = || {
            let (mut world, id) = gourami_tank(true);
            open_spot_near_cover(&mut world, id);
            world.creature_mut(id).unwrap().needs.exposure = 90;
            for _ in 0..3 * 20 {
                world.tick();
            }
            (world, id)
        };
        let ((mut a, id), (b, _)) = (run(), run());
        assert_eq!(a.state_hash(), b.state_hash());
        assert_eq!(state(&a, id).action, Action::Cover);
        let mut loaded = save::decode(&save::encode(&a), a.materials().clone()).unwrap();
        assert_eq!(state(&loaded, id), state(&a, id));
        assert_eq!(loaded.state_hash(), a.state_hash());
        for _ in 0..30 * 20 {
            a.tick();
            loaded.tick();
            assert_eq!(loaded.state_hash(), a.state_hash());
        }

        // A saved state the species couldn't have made is refused.
        let materials = a.materials().clone();
        for invalid in [[2, 5, 0], [4, 0, 0], [0, 0, 101]] {
            let mut snapshot = a.to_v20();
            let at = a.creatures().iter().position(|c| c.id() == id).unwrap();
            snapshot.needs[at] = invalid;
            assert!(matches!(
                World::from_v20(snapshot, materials.clone()),
                Err(SaveError::Invalid(_))
            ));
        }
        // Older saves, before any gourami had needs, start it sheltered.
        let older = World::from_v19(a.to_v19(), materials).unwrap();
        assert_eq!(state(&older, id), State::default());
        let [hunger, _, air, _, _] = readings(&a, id)[..] else {
            panic!("a gourami has Hunger, Shelter, Air, Space and Breeding");
        };
        // ...and with a roaming extent not yet begun, comfortable in Space,
        // and with no urge, in Breeding.
        assert_eq!(readings(&older, id), [hunger, 100, air, 100, 100]);
    }
}
