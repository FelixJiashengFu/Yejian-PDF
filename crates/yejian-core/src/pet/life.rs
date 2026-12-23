//! What grows around the pet: dew from reading, a garden to spend it on, daily wishes,
//! badges and two small games. The MolAstria care rules in `pet.rs` stay as they were.

use std::collections::BTreeSet;

use super::*;

/// Dew that pages can bring in one day. Reading more still counts for badges.
const DAILY_PAGE_DEW: u32 = 60;
const DAILY_FOCUS_MINUTES: u32 = 180;
const DAILY_GAME_DEW: u32 = 60;
const BADGE_DEW: u32 = 15;
/// Enough finished documents to recognise a second reading.
const FINISHED: usize = 400;

/// Things that stand in the garden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decor {
    Books,
    Lantern,
    Mushroom,
    Campfire,
    Pond,
    Fir,
    Windmill,
    Rainbow,
}

impl Decor {
    pub const ALL: [Self; 8] = [
        Self::Books,
        Self::Lantern,
        Self::Mushroom,
        Self::Campfire,
        Self::Pond,
        Self::Fir,
        Self::Windmill,
        Self::Rainbow,
    ];

    pub const fn price(self) -> u32 {
        match self {
            Self::Books => 20,
            Self::Lantern => 35,
            Self::Mushroom => 50,
            Self::Campfire => 65,
            Self::Pond => 80,
            Self::Fir => 100,
            Self::Windmill => 140,
            Self::Rainbow => 180,
        }
    }

    pub fn name(self, en: bool) -> &'static str {
        let (zh, english) = match self {
            Self::Books => ("书堆", "Book pile"),
            Self::Lantern => ("石灯笼", "Stone lantern"),
            Self::Mushroom => ("蘑菇屋", "Mushroom house"),
            Self::Campfire => ("篝火", "Campfire"),
            Self::Pond => ("小池塘", "Little pond"),
            Self::Fir => ("雪松", "Snowy fir"),
            Self::Windmill => ("风车", "Windmill"),
            Self::Rainbow => ("彩虹", "Rainbow"),
        };
        if en { english } else { zh }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Game {
    /// Catch falling dew for half a minute. The score counts drops.
    Catch,
    /// Find eight pairs of elements. The score counts turns, so fewer is better.
    Memory,
}

/// One small goal for the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Read(u32),
    Focus(u32),
    Pat(u32),
    Feed(u32),
    Games(u32),
}

impl Wish {
    pub const fn goal(self) -> u32 {
        match self {
            Self::Read(n) | Self::Focus(n) | Self::Pat(n) | Self::Feed(n) | Self::Games(n) => n,
        }
    }

    pub const fn reward(self) -> u32 {
        match self {
            Self::Read(n) => 4 + n / 2,
            Self::Focus(_) => 14,
            Self::Pat(_) | Self::Feed(_) => 6,
            Self::Games(_) => 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Badge {
    FirstPage,
    HundredPages,
    ThousandPages,
    FirstBook,
    TenBooks,
    FocusHour,
    FocusDay,
    Week,
    Month,
    Friend,
    Gardener,
    DewCatcher,
    SharpMemory,
    Playmate,
    Stylist,
    Gourmet,
}

impl Badge {
    pub const ALL: [Self; 16] = [
        Self::FirstPage,
        Self::HundredPages,
        Self::ThousandPages,
        Self::FirstBook,
        Self::TenBooks,
        Self::FocusHour,
        Self::FocusDay,
        Self::Week,
        Self::Month,
        Self::Friend,
        Self::Gardener,
        Self::DewCatcher,
        Self::SharpMemory,
        Self::Playmate,
        Self::Stylist,
        Self::Gourmet,
    ];

    /// Name and requirement.
    pub fn text(self, en: bool) -> (&'static str, &'static str) {
        let (zh, english) = match self {
            Self::FirstPage => (("翻开", "读完第一页"), ("First page", "Read a page")),
            Self::HundredPages => (("百页", "累计读 100 页"), ("Hundred", "Read 100 pages")),
            Self::ThousandPages => (("千页", "累计读 1000 页"), ("Thousand", "Read 1,000 pages")),
            Self::FirstBook => (("合卷", "读完一份文档"), ("The end", "Finish a document")),
            Self::TenBooks => (
                ("小书架", "读完 10 份文档"),
                ("Bookshelf", "Finish 10 documents"),
            ),
            Self::FocusHour => (
                ("静心", "累计专注 1 小时"),
                ("Quiet hour", "Focus for 1 hour"),
            ),
            Self::FocusDay => (
                ("入定", "累计专注 24 小时"),
                ("Quiet day", "Focus for 24 hours"),
            ),
            Self::Week => (
                ("七日", "连续来访 7 天"),
                ("One week", "Visit 7 days in a row"),
            ),
            Self::Month => (
                ("满月", "连续来访 30 天"),
                ("One month", "Visit 30 days in a row"),
            ),
            Self::Friend => (
                ("知己", "亲密度达到 Lv. 5"),
                ("Close friend", "Reach level 5"),
            ),
            Self::Gardener => (("园丁", "拥有 5 件装饰"), ("Gardener", "Own 5 decorations")),
            Self::DewCatcher => (
                ("接露人", "接露珠得 30 分"),
                ("Dew catcher", "Score 30 in Dew catch"),
            ),
            Self::SharpMemory => (
                ("好记性", "翻牌不超过 14 步"),
                ("Sharp memory", "Clear Element pairs in 14 turns"),
            ),
            Self::Playmate => (
                ("玩伴", "一起玩 20 局游戏"),
                ("Playmate", "Finish 20 games"),
            ),
            Self::Stylist => (
                ("衣橱", "买齐 4 件配饰"),
                ("Wardrobe", "Buy all 4 accessories"),
            ),
            Self::Gourmet => (("美食家", "喂食 50 次"), ("Gourmet", "Feed 50 snacks")),
        };
        if en { english } else { zh }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Today {
    day: String,
    pages: u32,
    minutes: u32,
    pats: u32,
    feeds: u32,
    games: u32,
    game_dew: u32,
    granted: BTreeSet<u8>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Life {
    pub dew: u32,
    pub decor: BTreeSet<Decor>,
    /// Decorations that are owned but put away.
    pub stored: BTreeSet<Decor>,
    pub wardrobe: BTreeSet<Outfit>,
    pub pages: u32,
    pub focus_minutes: u32,
    pub books: u32,
    pub games: u32,
    pub streak: u32,
    pub best_streak: u32,
    pub badges: BTreeSet<Badge>,
    pub catch_best: u32,
    /// Fewest turns; 0 before the first game.
    pub memory_best: u32,
    visited: String,
    finished: Vec<u64>,
    today: Today,
}

impl Life {
    pub(super) fn checked(&mut self) {
        self.dew = self.dew.min(9_999_999);
        self.stored.retain(|d| self.decor.contains(d));
        self.wardrobe.retain(|o| o.price() > 0);
        let extra = self.finished.len().saturating_sub(FINISHED);
        self.finished.drain(..extra);
    }

    fn on(&mut self, day: &str) -> &mut Today {
        if self.today.day != day {
            self.today = Today {
                day: day.to_owned(),
                ..Today::default()
            };
        }
        &mut self.today
    }

    fn earn(&mut self, dew: u32) -> u32 {
        self.dew = self.dew.saturating_add(dew);
        dew
    }

    /// Take the price, or leave the purse as it is.
    pub(super) fn pay(&mut self, price: u32) -> Result<(), Refusal> {
        self.dew = self.dew.checked_sub(price).ok_or(Refusal::Poor)?;
        Ok(())
    }

    pub fn shows(&self, decor: Decor) -> bool {
        self.decor.contains(&decor) && !self.stored.contains(&decor)
    }

    pub(super) fn cared(&mut self, action: Action, day: &str) {
        let today = self.on(day);
        match action {
            Action::Pat => today.pats += 1,
            Action::Feed(_) => today.feeds += 1,
            Action::Play => today.games += 1,
            Action::Sleep | Action::Wake => {}
        }
    }
}

fn seed(day: &str) -> u64 {
    // FNV-1a: the same day brings the same wishes on every device.
    day.bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
        .rotate_left(17)
}

impl Pet {
    /// First visit of the day. Returns the streak and the dew it brings.
    pub fn check_in(&mut self, day: &str) -> Option<(u32, u32)> {
        let life = &mut self.life;
        if life.visited == day {
            return None;
        }
        let follows = day
            .parse::<jiff::civil::Date>()
            .and_then(|d| d.yesterday())
            .is_ok_and(|d| d.to_string() == life.visited);
        life.streak = if follows { life.streak + 1 } else { 1 };
        life.best_streak = life.best_streak.max(life.streak);
        life.visited = day.to_owned();
        let dew = life.earn(4 + 2 * life.streak.min(7));
        Some((life.streak, dew))
    }

    /// A page that was read, not just passed. Returns dew.
    pub fn read_page(&mut self, day: &str) -> u32 {
        self.life.pages = self.life.pages.saturating_add(1);
        let today = self.life.on(day);
        today.pages += 1;
        let n = today.pages;
        if n.is_multiple_of(2) && n <= 40 {
            self.credit(1, day);
        }
        if n <= DAILY_PAGE_DEW {
            self.life.earn(1)
        } else {
            0
        }
    }

    /// The last page of a document. Each document pays once.
    pub fn finish_book(&mut self, key: u64, day: &str) -> u32 {
        if self.life.finished.contains(&key) {
            return 0;
        }
        if self.life.finished.len() >= FINISHED {
            self.life.finished.remove(0);
        }
        self.life.finished.push(key);
        self.life.books = self.life.books.saturating_add(1);
        self.joy = (self.joy + 12.).min(100.);
        self.credit(6, day);
        self.life.earn(12)
    }

    /// A finished Pomodoro or flight.
    pub fn focused(&mut self, minutes: u32, day: &str) -> u32 {
        let today = self.life.on(day);
        let counted = minutes.min(DAILY_FOCUS_MINUTES.saturating_sub(today.minutes));
        today.minutes += counted;
        self.life.focus_minutes = self.life.focus_minutes.saturating_add(minutes);
        if counted >= 5 {
            self.credit(4, day);
        }
        self.life.earn(counted.div_ceil(2))
    }

    /// Games need the same strength as playing ball.
    pub fn can_play(&self) -> Result<(), Refusal> {
        if self.asleep {
            Err(Refusal::Asleep)
        } else if self.full < 20. {
            Err(Refusal::Hungry)
        } else if self.energy < 15. {
            Err(Refusal::Tired)
        } else {
            Ok(())
        }
    }

    /// Returns dew and whether this is a new record.
    pub fn finish_game(&mut self, game: Game, score: u32, now: i64, day: &str) -> (u32, bool) {
        *self = self.at(now);
        self.full = (self.full - 4.).max(0.);
        self.energy = (self.energy - 8.).max(0.);
        self.joy = (self.joy + 14.).min(100.);
        self.life.games = self.life.games.saturating_add(1);
        let (prize, record) = match game {
            Game::Catch => {
                let record = score > self.life.catch_best;
                self.life.catch_best = self.life.catch_best.max(score);
                (score / 2, record)
            }
            Game::Memory => {
                let best = &mut self.life.memory_best;
                let record = *best == 0 || score < *best;
                if record {
                    *best = score;
                }
                (6 + 26_u32.saturating_sub(score), record)
            }
        };
        let today = self.life.on(day);
        today.games += 1;
        let prize = prize
            .min(20)
            .min(DAILY_GAME_DEW.saturating_sub(today.game_dew));
        today.game_dew += prize;
        self.credit(4, day);
        (self.life.earn(prize), record)
    }

    pub fn wishes(&self, day: &str) -> [Wish; 3] {
        // Reduce all 3 × 2 × 3 combinations before narrowing to wasm32's usize.
        let n = (seed(day) % 18) as usize;
        [
            [Wish::Read(8), Wish::Read(15), Wish::Read(25)][n % 3],
            [Wish::Pat(5), Wish::Feed(2)][(n / 3) % 2],
            [Wish::Games(1), Wish::Focus(15), Wish::Games(2)][(n / 6) % 3],
        ]
    }

    pub fn wish_progress(&self, wish: Wish, day: &str) -> u32 {
        let t = &self.life.today;
        if t.day != day {
            return 0;
        }
        let done = match wish {
            Wish::Read(_) => t.pages,
            Wish::Focus(_) => t.minutes,
            Wish::Pat(_) => t.pats,
            Wish::Feed(_) => t.feeds,
            Wish::Games(_) => t.games,
        };
        done.min(wish.goal())
    }

    pub fn wish_granted(&self, index: usize, day: &str) -> bool {
        self.life.today.day == day && self.life.today.granted.contains(&(index as u8))
    }

    /// Collect a completed wish. Returns 0 when it is not ready or already collected.
    pub fn grant(&mut self, index: usize, day: &str) -> u32 {
        let Some(&wish) = self.wishes(day).get(index) else {
            return 0;
        };
        if self.wish_progress(wish, day) < wish.goal() || self.wish_granted(index, day) {
            return 0;
        }
        self.life.on(day).granted.insert(index as u8);
        self.life.earn(wish.reward())
    }

    /// Completed wishes that wait to be collected.
    pub fn wishes_ready(&self, day: &str) -> usize {
        self.wishes(day)
            .into_iter()
            .enumerate()
            .filter(|(i, w)| self.wish_progress(*w, day) >= w.goal() && !self.wish_granted(*i, day))
            .count()
    }

    pub fn badge_progress(&self, badge: Badge) -> (u32, u32) {
        let life = &self.life;
        let (now, goal) = match badge {
            Badge::FirstPage => (life.pages, 1),
            Badge::HundredPages => (life.pages, 100),
            Badge::ThousandPages => (life.pages, 1000),
            Badge::FirstBook => (life.books, 1),
            Badge::TenBooks => (life.books, 10),
            Badge::FocusHour => (life.focus_minutes, 60),
            Badge::FocusDay => (life.focus_minutes, 1440),
            Badge::Week => (life.best_streak, 7),
            Badge::Month => (life.best_streak, 30),
            Badge::Friend => (self.level(), 5),
            Badge::Gardener => (life.decor.len() as u32, 5),
            Badge::DewCatcher => (life.catch_best, 30),
            Badge::SharpMemory => (u32::from((1..=14).contains(&life.memory_best)), 1),
            Badge::Playmate => (life.games, 20),
            Badge::Stylist => (life.wardrobe.len() as u32, 4),
            Badge::Gourmet => (self.count.feed, 50),
        };
        (now.min(goal), goal)
    }

    /// Award every badge that is due and return the new ones.
    pub fn award(&mut self) -> Vec<Badge> {
        let new: Vec<Badge> = Badge::ALL
            .into_iter()
            .filter(|b| {
                let (now, goal) = self.badge_progress(*b);
                now >= goal && !self.life.badges.contains(b)
            })
            .collect();
        self.life.badges.extend(&new);
        self.life.earn(BADGE_DEW * new.len() as u32);
        new
    }

    pub fn buy_decor(&mut self, decor: Decor) -> Result<(), Refusal> {
        if !self.life.decor.contains(&decor) {
            self.life.pay(decor.price())?;
            self.life.decor.insert(decor);
        }
        Ok(())
    }

    pub fn buy_outfit(&mut self, outfit: Outfit) -> Result<(), Refusal> {
        if outfit.price() > 0 && !self.life.wardrobe.contains(&outfit) {
            self.life.pay(outfit.price())?;
            self.life.wardrobe.insert(outfit);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: i64 = 1_794_474_000_000;

    fn fresh() -> Pet {
        Pet::new(Kind::Budi, "", false, T)
    }

    #[test]
    fn saves_from_before_the_garden_grew_still_load() {
        let old = r#"{"buddy":{"x":0.5,"y":1,"scale":1.5},"pet":{"kind":"astra","name":"星星","born":1794474000000,"t":1794474000000,"full":50,"joy":60,"energy":70,"xp":61,"day":"2026-12-01","dayXp":8,"asleep":false,"acc":"cap","lastPet":0,"count":{"pet":9,"feed":2,"play":1}},"hide_buddy":false,"hidden_on":null,"reduce_motion":false}"#;
        let pet = serde_json::from_str::<Home>(old)
            .unwrap()
            .checked()
            .pet
            .unwrap();
        assert_eq!((pet.xp, pet.acc, pet.count.pet), (61, Outfit::Cap, 9));
        assert_eq!(pet.life, Life::default());
        let mut pet = pet;
        pet.life.dew = 500;
        pet.buy_decor(Decor::Pond).unwrap();
        pet.buy_outfit(Outfit::Scarf).unwrap();
        pet.wear(Outfit::Scarf);
        pet.read_page("2026-12-22");
        pet.finish_book(7, "2026-12-22");
        let home = Home {
            pet: Some(pet),
            ..Home::default()
        };
        let text = serde_json::to_string(&home).unwrap();
        assert_eq!(serde_json::from_str::<Home>(&text).unwrap().checked(), home);
    }

    #[test]
    fn streaks_follow_the_calendar() {
        let mut p = fresh();
        assert_eq!(p.check_in("2026-12-30"), Some((1, 6)));
        assert_eq!(p.check_in("2026-12-30"), None);
        assert_eq!(p.check_in("2026-12-31"), Some((2, 8)));
        assert_eq!(p.check_in("2027-01-01"), Some((3, 10)));
        assert_eq!(p.check_in("2027-01-03"), Some((1, 6)));
        assert_eq!(p.life.best_streak, 3);
        assert_eq!(p.check_in("not a date"), Some((1, 6)));
    }

    #[test]
    fn reading_pays_once_per_book_and_has_daily_limits() {
        let mut p = fresh();
        let paid: u32 = (0..100).map(|_| p.read_page("d")).sum();
        assert_eq!((paid, p.life.pages, p.xp), (60, 100, 20));
        assert_eq!(p.read_page("e"), 1);
        assert_eq!(p.finish_book(9, "e"), 12);
        assert_eq!(p.finish_book(9, "e"), 0);
        assert_eq!(p.life.books, 1);
        assert_eq!(p.focused(25, "e"), 13);
        assert_eq!(p.focused(600, "e"), 78);
        assert_eq!(p.focused(25, "e"), 0);
        assert_eq!(p.life.focus_minutes, 650);
        for i in 0..1000 {
            p.finish_book(1000 + i, "e");
        }
        assert_eq!(p.life.finished.len(), FINISHED);
    }

    #[test]
    fn games_need_strength_and_keep_records() {
        let mut p = fresh();
        assert_eq!(p.finish_game(Game::Catch, 24, T, "d"), (12, true));
        assert_eq!(p.finish_game(Game::Catch, 99, T, "d"), (20, true));
        assert_eq!(p.finish_game(Game::Catch, 5, T, "d"), (2, false));
        assert_eq!(p.finish_game(Game::Memory, 20, T, "d"), (12, true));
        assert_eq!(p.finish_game(Game::Memory, 12, T, "d"), (14, true));
        assert_eq!(p.finish_game(Game::Memory, 12, T, "d"), (0, false));
        assert_eq!((p.life.catch_best, p.life.memory_best), (99, 12));
        p.energy = 14.;
        assert_eq!(p.can_play(), Err(Refusal::Tired));
        p.asleep = true;
        assert_eq!(p.can_play(), Err(Refusal::Asleep));
    }

    #[test]
    fn wishes_repeat_for_a_day_and_are_collected_once() {
        let mut p = fresh();
        assert_eq!(
            p.wishes("2026-12-23"),
            [Wish::Read(15), Wish::Pat(5), Wish::Focus(15)]
        );
        let mut kinds = std::collections::HashSet::new();
        for d in 1..=28 {
            let day = format!("2026-02-{d:02}");
            assert_eq!(p.wishes(&day), p.wishes(&day));
            kinds.extend(p.wishes(&day).map(|w| format!("{w:?}")));
        }
        assert_eq!(kinds.len(), 8, "every wish comes round");
        let day = "2026-02-03";
        assert_eq!(p.grant(0, day), 0);
        for _ in 0..25 {
            p.read_page(day);
        }
        assert_eq!(p.wishes_ready(day), 1);
        let dew = p.life.dew;
        let reward = p.wishes(day)[0].reward();
        assert_eq!(p.grant(0, day), reward);
        assert_eq!((p.grant(0, day), p.wishes_ready(day)), (0, 0));
        assert_eq!(p.life.dew, dew + reward);
        assert_eq!(p.grant(7, day), 0);
        assert_eq!(p.wish_progress(Wish::Read(25), "2026-02-04"), 0);
    }

    #[test]
    fn shop_charges_once_and_badges_are_awarded_once() {
        let mut p = fresh();
        assert_eq!(p.buy_decor(Decor::Books), Err(Refusal::Poor));
        assert_eq!(p.buy_outfit(Outfit::Bow), Err(Refusal::Poor));
        p.wear(Outfit::Bow);
        assert_eq!(p.acc, Outfit::None);
        assert_eq!(p.life, Life::default());
        p.life.dew = 1000;
        for d in Decor::ALL {
            p.buy_decor(d).unwrap();
            p.buy_decor(d).unwrap();
        }
        assert_eq!(
            p.life.dew,
            1000 - Decor::ALL.iter().map(|d| d.price()).sum::<u32>()
        );
        p.buy_outfit(Outfit::Bow).unwrap();
        p.wear(Outfit::Bow);
        assert_eq!(p.acc, Outfit::Bow);
        p.read_page("d");
        assert_eq!(p.award(), [Badge::FirstPage, Badge::Gardener]);
        assert_eq!(p.award(), []);
        p.life.stored.insert(Decor::Pond);
        assert!(!p.life.shows(Decor::Pond) && p.life.shows(Decor::Fir));
    }

    #[test]
    fn special_snacks_cost_dew() {
        let mut p = fresh();
        p.full = 40.;
        let before = p.clone();
        assert_eq!(p.act(Action::Feed(Snack::Cake), T, "d"), Err(Refusal::Poor));
        assert_eq!(p, before);
        p.life.dew = 10;
        assert_eq!(p.act(Action::Feed(Snack::Cake), T, "d"), Ok(3));
        assert_eq!(p.life.dew, 10 - Snack::Cake.price());
        assert_eq!(p.act(Action::Feed(Snack::Cookie), T, "d"), Ok(3));
        assert_eq!(p.life.dew, 10 - Snack::Cake.price());
    }
}
