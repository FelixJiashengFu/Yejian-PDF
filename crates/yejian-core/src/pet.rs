//! MolAstria pet-core.js rules. Time is Unix milliseconds. The caller supplies
//! the local calendar day so the same actions can be replayed on desktop and web.
use serde::{Deserialize, Serialize};

mod life;
pub use life::{Badge, Decor, Game, Life, Wish};

const HOUR: f64 = 3_600_000.0;
pub const DAILY_LIMIT: u32 = 60;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    #[default]
    Budi,
    BudiPlain,
    BudiMidnight,
    BudiRose,
    Astra,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Budi,
        Self::BudiPlain,
        Self::BudiMidnight,
        Self::BudiRose,
        Self::Astra,
    ];
    pub fn name(self, en: bool) -> &'static str {
        let (zh, english) = match self {
            Self::Budi => ("苞苞", "Budi"),
            Self::BudiPlain => ("苞苞 · 简色", "Budi · Simple"),
            Self::BudiMidnight => ("苞苞 · 午夜金", "Budi · Midnight Gold"),
            Self::BudiRose => ("苞苞 · 胭脂", "Budi · Rose"),
            Self::Astra => ("星环", "Astra"),
        };
        if en { english } else { zh }
    }
}

#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Outfit {
    #[default]
    #[serde(alias = "")]
    None,
    Goggles,
    Cap,
    Halo,
    Bow,
    Scarf,
    Headphones,
    Santa,
}

impl Outfit {
    pub const ALL: [Self; 8] = [
        Self::None,
        Self::Goggles,
        Self::Cap,
        Self::Halo,
        Self::Bow,
        Self::Scarf,
        Self::Headphones,
        Self::Santa,
    ];

    /// Dew in the shop. The first four come with the bond instead.
    pub const fn price(self) -> u32 {
        match self {
            Self::None | Self::Goggles | Self::Cap | Self::Halo => 0,
            Self::Bow => 30,
            Self::Scarf => 45,
            Self::Headphones => 70,
            Self::Santa => 90,
        }
    }

    pub fn unlock_at(self) -> u32 {
        match self {
            Self::None | Self::Bow | Self::Scarf | Self::Headphones | Self::Santa => 1,
            Self::Goggles => 2,
            Self::Cap => 3,
            Self::Halo => 5,
        }
    }

    pub fn name(self, en: bool) -> &'static str {
        let (zh, english) = match self {
            Self::None => ("不戴", "None"),
            Self::Goggles => ("护目镜", "Goggles"),
            Self::Cap => ("学位帽", "Graduation cap"),
            Self::Halo => ("星光环", "Star halo"),
            Self::Bow => ("领结", "Bow tie"),
            Self::Scarf => ("围巾", "Scarf"),
            Self::Headphones => ("耳机", "Headphones"),
            Self::Santa => ("圣诞帽", "Santa hat"),
        };
        if en { english } else { zh }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Mood {
    Sleeping,
    Hungry,
    Tired,
    Sad,
    Happy,
    Ok,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snack {
    Cookie,
    Jelly,
    Candy,
    Cake,
    Cocoa,
    Star,
}

impl Snack {
    pub const ALL: [Self; 6] = [
        Self::Cookie,
        Self::Jelly,
        Self::Candy,
        Self::Cake,
        Self::Cocoa,
        Self::Star,
    ];

    pub fn name(self, en: bool) -> &'static str {
        let (zh, english) = match self {
            Self::Cookie => ("苯环饼干", "Benzene cookie"),
            Self::Jelly => ("水分子果冻", "Water jelly"),
            Self::Candy => ("富勒烯糖球", "Buckyball candy"),
            Self::Cake => ("草莓蛋糕", "Strawberry cake"),
            Self::Cocoa => ("热可可", "Hot cocoa"),
            Self::Star => ("星星糖", "Star candy"),
        };
        if en { english } else { zh }
    }

    /// Dew for one serving. The three MolAstria snacks are free.
    pub const fn price(self) -> u32 {
        match self {
            Self::Cookie | Self::Jelly | Self::Candy => 0,
            Self::Cake => 3,
            Self::Cocoa => 4,
            Self::Star => 6,
        }
    }

    pub fn benefits(self) -> (f64, f64, f64) {
        match self {
            Self::Cookie => (24., 4., 0.),
            Self::Jelly => (14., 6., 6.),
            Self::Candy => (10., 14., 0.),
            Self::Cake => (34., 10., 0.),
            Self::Cocoa => (8., 8., 26.),
            Self::Star => (6., 28., 6.),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Pat,
    Feed(Snack),
    Play,
    Sleep,
    Wake,
}

impl Action {
    pub fn name(self, en: bool) -> &'static str {
        let (zh, english) = match self {
            Self::Pat => ("摸摸", "Pat"),
            Self::Feed(snack) => return snack.name(en),
            Self::Play => ("玩耍", "Play"),
            Self::Sleep => ("睡觉", "Sleep"),
            Self::Wake => ("叫醒", "Wake"),
        };
        if en { english } else { zh }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Asleep,
    Full,
    Tired,
    Hungry,
    Awake,
    /// Not enough dew.
    Poor,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    pub pet: u32,
    pub feed: u32,
    pub play: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pet {
    pub kind: Kind,
    pub name: String,
    pub born: i64,
    t: i64,
    pub full: f64,
    pub joy: f64,
    pub energy: f64,
    pub xp: u32,
    day: String,
    day_xp: u32,
    pub asleep: bool,
    pub acc: Outfit,
    last_pet: i64,
    pub count: Counts,
    #[serde(default)]
    pub life: Life,
}

/// Relative position in the available travel range, independent of DPI and window size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuddyLayout {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

impl Default for BuddyLayout {
    fn default() -> Self {
        Self {
            x: 1.,
            y: 1.,
            scale: 1.,
        }
    }
}

impl BuddyLayout {
    pub const MIN_SCALE: f32 = 0.6;
    pub const MAX_SCALE: f32 = 4.;

    pub fn checked(self) -> Self {
        let finite = |v: f32| if v.is_finite() { v } else { 1. };
        Self {
            x: finite(self.x).clamp(0., 1.),
            y: finite(self.y).clamp(0., 1.),
            scale: finite(self.scale).clamp(Self::MIN_SCALE, Self::MAX_SCALE),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Home {
    pub buddy: BuddyLayout,
    pub pet: Option<Pet>,
    pub hide_buddy: bool,
    pub hidden_on: Option<String>,
    pub reduce_motion: bool,
}

impl Home {
    pub fn checked(mut self) -> Self {
        self.buddy = self.buddy.checked();
        if let Some(s) = &mut self.pet {
            if s.born <= 0 {
                self.pet = None;
                return self;
            }
            let name = std::mem::take(&mut s.name);
            s.rename(&name, false);
            s.t = s.t.max(s.born);
            s.full = s.full.clamp(0., 100.);
            s.joy = s.joy.clamp(0., 100.);
            s.energy = s.energy.clamp(0., 100.);
            s.day_xp = s.day_xp.min(DAILY_LIMIT);
            s.life.checked();
            if !s.can_wear(s.acc) {
                s.acc = Outfit::None;
            }
        }
        self
    }

    pub fn is_hidden_today(&self, now: i64) -> bool {
        self.hidden_on
            .as_ref()
            .is_some_and(|day| *day == local_day(now))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(dir: &std::path::Path) -> Self {
        crate::storage::JsonFileStore::<Self>::new(dir, "pet.json")
            .load()
            .checked()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&self, dir: &std::path::Path) -> crate::error::Result<()> {
        crate::storage::JsonFileStore::new(dir, "pet.json").save(self)
    }
}

fn local(now: i64) -> jiff::ZonedDateTime {
    jiff::Timestamp::from_millisecond(now)
        .unwrap_or_default()
        .to_zoned_datetime(jiff::tz::TimeZone::system())
}

pub fn local_day(now: i64) -> String {
    local(now).date().to_string()
}

/// Local month (1 to 12) and hour of the day (0.0 to 24.0) for the garden's sky.
pub fn local_season(now: i64) -> (i8, f32) {
    let z = local(now);
    (
        z.month(),
        f32::from(z.hour()) + f32::from(z.minute()) / 60.,
    )
}

/// A stable, opaque name for a document. FNV-1a, so saves agree between releases.
pub fn book_key(name: &str, pages: u32) -> u64 {
    name.bytes()
        .chain(pages.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
}

impl Pet {
    pub fn new(kind: Kind, name: &str, en: bool, now: i64) -> Self {
        let mut pet = Self {
            kind,
            name: String::new(),
            born: now,
            t: now,
            full: 80.,
            joy: 80.,
            energy: 90.,
            xp: 0,
            day: String::new(),
            day_xp: 0,
            asleep: false,
            acc: Outfit::None,
            last_pet: 0,
            count: Counts::default(),
            life: Life::default(),
        };
        pet.rename(name, en);
        pet
    }

    pub fn rename(&mut self, raw: &str, en: bool) {
        // Official English names can exceed the nickname limit. Preserve them
        // when loading a save, including after switching to another mascot.
        if Kind::ALL.iter().any(|kind| raw == kind.name(true)) {
            self.name = raw.to_owned();
            return;
        }
        let name: String = raw.split_whitespace().collect::<Vec<_>>().join(" ").chars()
            .filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
            .take(12).collect();
        self.name = if name.trim().is_empty() {
            self.kind.name(en).to_owned()
        } else {
            name.trim().to_owned()
        };
    }

    pub fn days(&self, now: i64) -> i64 {
        1 + now.saturating_sub(self.born).max(0) / 86_400_000
    }

    pub fn today(&self, day: &str) -> u32 {
        if day == self.day { self.day_xp } else { 0 }
    }

    pub fn level(&self) -> u32 {
        // Invert 10*n*(n-1) without looping over an untrusted save.
        (0.5 + (0.25 + self.xp as f64 / 10.).sqrt()).floor() as u32
    }

    pub fn thresholds(&self) -> (u64, u64) {
        let n = self.level() as u64;
        (10 * n * (n - 1), 10 * n * (n + 1))
    }

    pub fn can_wear(&self, outfit: Outfit) -> bool {
        self.level() >= outfit.unlock_at()
            && (outfit.price() == 0 || self.life.wardrobe.contains(&outfit))
    }

    pub fn wear(&mut self, outfit: Outfit) {
        if self.can_wear(outfit) {
            self.acc = outfit;
        }
    }

    pub fn mood(&self) -> Mood {
        if self.asleep {
            Mood::Sleeping
        } else if self.full < 30. {
            Mood::Hungry
        } else if self.energy < 20. {
            Mood::Tired
        } else if self.joy < 30. {
            Mood::Sad
        } else if self.joy >= 70. && self.full >= 50. {
            Mood::Happy
        } else {
            Mood::Ok
        }
    }

    /// Derive from the last action on each read. Never compound drift per frame.
    pub fn at(&self, now: i64) -> Self {
        fn lower(v: f64, amount: f64, floor: f64) -> f64 {
            (v - amount).max(floor.min(v))
        }
        let mut s = self.clone();
        let mut h = (now.saturating_sub(s.t) as f64 / HOUR).clamp(0., 60. * 24.);
        if s.asleep {
            let need = (100. - s.energy) / 18.;
            let slept = h.min(need);
            s.energy = (s.energy + 18. * slept).min(100.);
            s.full = lower(s.full, 2. * slept, 10.);
            s.asleep = h < need;
            h -= slept;
        }
        s.full = lower(s.full, 4. * h, 10.);
        s.joy = lower(s.joy, if s.full < 30. { 4.5 * h } else { 3. * h }, 10.);
        s.energy = lower(s.energy, 2.5 * h, 5.);
        s.t = s.t.max(now);
        s
    }

    /// Returns the credited bond points. Refused actions leave the save untouched.
    pub fn act(&mut self, action: Action, now: i64, day: &str) -> Result<u32, Refusal> {
        let mut s = self.at(now);
        let points = match action {
            Action::Pat => {
                s.joy += if s.asleep { 2. } else { 6. };
                s.count.pet = s.count.pet.saturating_add(1);
                if now.saturating_sub(s.last_pet) >= 8000 {
                    s.last_pet = now;
                    1
                } else {
                    0
                }
            }
            Action::Wake if !s.asleep => return Err(Refusal::Awake),
            Action::Wake => {
                s.asleep = false;
                0
            }
            _ if s.asleep => return Err(Refusal::Asleep),
            Action::Sleep => {
                s.asleep = true;
                0
            }
            Action::Feed(_) if s.full >= 92. => return Err(Refusal::Full),
            Action::Feed(snack) => {
                s.life.pay(snack.price())?;
                let (food, fun, rest) = snack.benefits();
                s.full += food;
                s.joy += fun;
                s.energy += rest;
                s.count.feed = s.count.feed.saturating_add(1);
                3
            }
            Action::Play if s.full < 20. => return Err(Refusal::Hungry),
            Action::Play if s.energy < 15. => return Err(Refusal::Tired),
            Action::Play => {
                s.full -= 5.;
                s.energy -= 10.;
                s.joy += 15.;
                s.count.play = s.count.play.saturating_add(1);
                4
            }
        };
        s.full = s.full.min(100.);
        s.joy = s.joy.min(100.);
        s.energy = s.energy.min(100.);
        s.life.cared(action, day);
        let credit = s.credit(points, day);
        *self = s;
        Ok(credit)
    }

    /// Add bond points up to the daily limit and return what was added.
    fn credit(&mut self, points: u32, day: &str) -> u32 {
        let credit = points.min(DAILY_LIMIT.saturating_sub(self.today(day)));
        if points > 0 {
            self.day_xp = self.today(day) + credit;
            self.day = day.to_owned();
            self.xp = self.xp.saturating_add(credit);
        }
        credit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: i64 = 1_794_474_000_000;
    const H: i64 = 3_600_000;
    fn fresh() -> Pet {
        Pet::new(Kind::Budi, "", false, T)
    }

    #[test]
    fn previous_pet_saves_default_to_original_corner_and_invalid_layout_is_bounded() {
        let pet = fresh();
        let legacy = serde_json::json!({"pet":pet, "reduce_motion":true});
        let home = serde_json::from_value::<Home>(legacy).unwrap().checked();
        assert_eq!(home.pet, Some(pet));
        assert!(home.reduce_motion);
        assert_eq!(home.buddy, BuddyLayout::default());
        let invalid = BuddyLayout {
            x: -2.,
            y: 3.,
            scale: f32::NAN,
        };
        assert_eq!(
            invalid.checked(),
            BuddyLayout {
                x: 0.,
                y: 1.,
                scale: 1.
            }
        );
    }

    #[test]
    fn names_and_file_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        for kind in Kind::ALL {
            let mut s = Pet::new(kind, "  小\u{200b}星\n星\u{202e} ", false, T);
            assert_eq!(s.name, "小星 星");
            s.rename("一二三四五六七八九十甲乙丙", false);
            assert_eq!(s.name.chars().count(), 12);
            let home = Home {
                buddy: BuddyLayout {
                    x: 0.2,
                    y: 0.75,
                    scale: 2.5,
                },
                pet: Some(s),
                hide_buddy: true,
                hidden_on: Some(local_day(T)),
                reduce_motion: true,
            };
            home.save(dir.path()).unwrap();
            assert_eq!(home, Home::load(dir.path()));
        }
        std::fs::write(dir.path().join("pet.json"), b"bad JSON").unwrap();
        assert_eq!(Home::load(dir.path()), Home::default());
        let mut s = fresh();
        s.joy = -2.;
        s.full = 555.;
        s.acc = Outfit::Halo;
        let s = Home {
            pet: Some(s),
            ..Default::default()
        }
        .checked()
        .pet
        .unwrap();
        assert_eq!((s.joy, s.full, s.acc), (0., 100., Outfit::None));
    }

    #[test]
    fn default_english_names_survive_restore_and_mascot_changes() {
        for kind in Kind::ALL {
            let mut pet = Pet::new(kind, "", true, T);
            pet.kind = Kind::Astra;
            let home = Home {
                pet: Some(pet),
                ..Home::default()
            };
            assert_eq!(home.checked().pet.unwrap().name, kind.name(true));
        }
    }

    #[test]
    fn offline_drift_sleep_and_time_reversal() {
        let mut s = fresh();
        assert_eq!(s.at(T - H), s);
        let five = s.at(T + 5 * H);
        assert_eq!((five.full, five.joy, five.energy), (60., 65., 77.5));
        let away = s.at(T + 90 * 24 * H);
        assert_eq!(
            (away.full, away.joy, away.energy, away.mood()),
            (10., 10., 5., Mood::Hungry)
        );
        s.energy = 30.;
        s.act(Action::Sleep, T, "a").unwrap();
        assert_eq!(
            s.act(Action::Feed(Snack::Cookie), T, "a"),
            Err(Refusal::Asleep)
        );
        assert_eq!(s.act(Action::Play, T, "a"), Err(Refusal::Asleep));
        let two = s.at(T + 2 * H);
        assert_eq!(
            (two.full, two.energy, two.mood()),
            (76., 66., Mood::Sleeping)
        );
        let ten = s.at(T + 10 * H);
        assert!(!ten.asleep);
        assert!((ten.energy - (100. - 2.5 * (10. - 70. / 18.))).abs() < 1e-8);
        assert_eq!(s.act(Action::Pat, T, "a"), Ok(1));
        assert_eq!(s.act(Action::Wake, T, "a"), Ok(0));
        assert_eq!(s.act(Action::Wake, T, "a"), Err(Refusal::Awake));
    }

    #[test]
    fn snacks_and_play_match_molastria() {
        for (snack, expected) in [
            (Snack::Cookie, (100., 84., 90.)),
            (Snack::Jelly, (94., 86., 96.)),
            (Snack::Candy, (90., 94., 90.)),
        ] {
            let mut s = fresh();
            assert_eq!(s.act(Action::Feed(snack), T, "d"), Ok(3));
            assert_eq!((s.full, s.joy, s.energy), expected);
        }
        let mut s = fresh();
        assert_eq!(s.act(Action::Play, T, "d"), Ok(4));
        assert_eq!((s.full, s.joy, s.energy), (75., 95., 80.));
        s.full = 92.;
        assert_eq!(
            s.act(Action::Feed(Snack::Jelly), T, "d"),
            Err(Refusal::Full)
        );
        s.full = 19.;
        assert_eq!(s.act(Action::Play, T, "d"), Err(Refusal::Hungry));
        s.full = 20.;
        s.energy = 14.;
        assert_eq!(s.act(Action::Play, T, "d"), Err(Refusal::Tired));
    }

    #[test]
    fn bond_cooldown_daily_limit_and_unlocks() {
        let mut s = fresh();
        s.wear(Outfit::Cap);
        assert_eq!(s.acc, Outfit::None);
        assert_eq!(s.act(Action::Pat, T, "d"), Ok(1));
        assert_eq!(s.act(Action::Pat, T + 7999, "d"), Ok(0));
        for i in 1..=64 {
            s.act(Action::Pat, T + i * 8000, "d").unwrap();
            if i == 19 {
                assert_eq!(s.level(), 2);
                s.wear(Outfit::Goggles);
                assert_eq!(s.acc, Outfit::Goggles);
            }
        }
        assert_eq!((s.count.pet, s.xp, s.level()), (66, 60, 3));
        s.wear(Outfit::Cap);
        s.kind = Kind::Astra;
        s.rename("星星", false);
        assert_eq!(s.act(Action::Pat, T + 24 * H, "next"), Ok(1));
        assert_eq!(
            (s.today("next"), s.xp, s.acc, s.days(T + 24 * H)),
            (1, 61, Outfit::Cap, 2)
        );
        s.xp = 200;
        s.wear(Outfit::Halo);
        assert_eq!(
            (s.acc, s.level(), s.thresholds()),
            (Outfit::Halo, 5, (200, 300))
        );
        s.xp = u32::MAX;
        assert!(s.thresholds().1 > s.xp as u64);
    }

    #[test]
    fn home_is_hidden_today_matches_local_day() {
        let mut home = Home::default();
        assert!(!home.is_hidden_today(T));

        home.hidden_on = Some(local_day(T));
        assert!(home.is_hidden_today(T));
        assert!(!home.is_hidden_today(T + 24 * H));

        home.hidden_on = Some(local_day(T - 24 * H));
        assert!(!home.is_hidden_today(T));
    }

    #[test]
    fn bilingual_outfit_snack_and_action_names() {
        for (outfit, zh, en) in [
            (Outfit::None, "不戴", "None"),
            (Outfit::Goggles, "护目镜", "Goggles"),
            (Outfit::Cap, "学位帽", "Graduation cap"),
            (Outfit::Halo, "星光环", "Star halo"),
            (Outfit::Bow, "领结", "Bow tie"),
            (Outfit::Scarf, "围巾", "Scarf"),
            (Outfit::Headphones, "耳机", "Headphones"),
            (Outfit::Santa, "圣诞帽", "Santa hat"),
        ] {
            assert_eq!(outfit.name(false), zh);
            assert_eq!(outfit.name(true), en);
        }

        for (snack, zh, en) in [
            (Snack::Cookie, "苯环饼干", "Benzene cookie"),
            (Snack::Jelly, "水分子果冻", "Water jelly"),
            (Snack::Candy, "富勒烯糖球", "Buckyball candy"),
            (Snack::Cake, "草莓蛋糕", "Strawberry cake"),
            (Snack::Cocoa, "热可可", "Hot cocoa"),
            (Snack::Star, "星星糖", "Star candy"),
        ] {
            assert_eq!(snack.name(false), zh);
            assert_eq!(snack.name(true), en);
            assert_eq!(Action::Feed(snack).name(false), zh);
            assert_eq!(Action::Feed(snack).name(true), en);
        }

        for (action, zh, en) in [
            (Action::Pat, "摸摸", "Pat"),
            (Action::Play, "玩耍", "Play"),
            (Action::Sleep, "睡觉", "Sleep"),
            (Action::Wake, "叫醒", "Wake"),
        ] {
            assert_eq!(action.name(false), zh);
            assert_eq!(action.name(true), en);
        }
    }
}
