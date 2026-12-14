//! The endless runner game: the cat runs along a road and jumps over sprouts.
//!
//! The rules follow the Endless Game of RunCat 365 by Takuto Nakamura
//! (Apache License 2.0, https://github.com/runcat-dev/RunCat365), rewritten
//! in Rust. This module has no platform code, so it is tested on any system.

/// Road tiles shown at once, 30 px each.
pub const ROAD_TILES: usize = 20;
/// A sprout this many tiles ahead is the last moment to jump (used by autoplay).
const JUMP_THRESHOLD: usize = 17;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Road {
    Flat,
    Hill,
    Crater,
    Sprout,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cat {
    /// Frames 0 to 4.
    Running(u8),
    /// Frames 0 to 9.
    Jumping(u8),
}

impl Cat {
    /// Road tiles the cat's body covers in this frame; a sprout there ends the game.
    fn blocked(self) -> &'static [usize] {
        match self {
            Cat::Running(0) => &[5, 6, 7],
            Cat::Running(1 | 2) => &[5, 6],
            Cat::Running(3) => &[5],
            Cat::Running(4) => &[5, 7],
            Cat::Jumping(0) => &[5, 6, 7],
            Cat::Jumping(1..=4) => &[5, 6],
            Cat::Jumping(5) => &[5],
            Cat::Jumping(9) => &[7],
            _ => &[],
        }
    }

    fn next(self) -> Cat {
        match self {
            Cat::Running(f) => Cat::Running((f + 1) % 5),
            Cat::Jumping(f) => Cat::Jumping((f + 1) % 10),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    NewGame,
    Playing,
    GameOver,
}

pub struct Game {
    pub status: Status,
    pub cat: Cat,
    pub roads: Vec<Road>,
    pub score: u32,
    pub best: u32,
    counter: usize,
    limit: usize,
    jump_requested: bool,
    seed: u64,
}

impl Game {
    pub fn new(best: u32, seed: u64) -> Game {
        let mut game = Game {
            status: Status::NewGame,
            cat: Cat::Running(0),
            roads: Vec::with_capacity(ROAD_TILES + 4),
            score: 0,
            best,
            counter: JUMP_THRESHOLD,
            limit: 5,
            jump_requested: false,
            seed: seed | 1,
        };
        game.reset();
        game
    }

    fn random(&mut self, below: u64) -> u64 {
        // xorshift64*: plenty for a game, and reproducible in tests.
        self.seed ^= self.seed >> 12;
        self.seed ^= self.seed << 25;
        self.seed ^= self.seed >> 27;
        (self.seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % below
    }

    fn plain_road(&mut self) -> Road {
        [Road::Flat, Road::Hill, Road::Crater][self.random(3) as usize]
    }

    fn reset(&mut self) {
        self.counter = JUMP_THRESHOLD;
        self.jump_requested = false;
        self.score = 0;
        self.cat = Cat::Running(0);
        self.roads.retain(|r| *r != Road::Sprout);
        while self.roads.len() < ROAD_TILES {
            let road = self.plain_road();
            self.roads.push(road);
        }
    }

    /// Space, a click or the Up key: start a game, or jump while playing.
    pub fn press(&mut self) {
        match self.status {
            Status::NewGame | Status::GameOver => {
                self.reset();
                self.status = Status::Playing;
            }
            Status::Playing => self.jump_requested = true,
        }
    }

    /// One step (the window calls it every 100 ms). Returns true when the game just ended.
    pub fn tick(&mut self) -> bool {
        if self.status != Status::Playing {
            return false;
        }
        let hit = self.cat.blocked().iter().any(|&i| self.roads.get(i) == Some(&Road::Sprout));
        if hit {
            self.status = Status::GameOver;
            return true;
        }
        self.update_roads();
        self.update_cat();
        false
    }

    fn update_roads(&mut self) {
        let first = self.roads.remove(0);
        if first == Road::Sprout {
            self.score = (self.score + 1).min(999);
            self.best = self.best.max(self.score);
        }
        self.counter = if self.counter > 0 { self.counter - 1 } else { self.limit - 1 };
        if self.counter == 0 {
            let value = self.random(27);
            let sprouts = [value % 3 == 0, value % 9 == 0, value % 27 == 0].iter().filter(|&&s| s).count();
            self.roads.extend(std::iter::repeat_n(Road::Sprout, sprouts));
            self.limit = if sprouts == 0 { 5 } else { 10 };
        }
        if self.roads.len() < ROAD_TILES {
            let road = self.plain_road();
            self.roads.push(road);
        }
    }

    fn update_cat(&mut self) {
        match self.cat {
            Cat::Running(4) if self.jump_requested => {
                self.cat = Cat::Jumping(0);
                self.jump_requested = false;
            }
            Cat::Jumping(9) if self.jump_requested => {
                self.cat = Cat::Jumping(0);
                self.jump_requested = false;
            }
            Cat::Jumping(9) => self.cat = Cat::Running(0),
            cat => self.cat = cat.next(),
        }
    }

    /// Asks for a jump when a sprout is about to arrive (for tests and demos).
    pub fn autoplay(&mut self) {
        if self.roads.get(JUMP_THRESHOLD - 1) == Some(&Road::Sprout) {
            self.jump_requested = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_and_ends() {
        let mut game = Game::new(0, 7);
        assert_eq!(game.status, Status::NewGame);
        assert_eq!(game.roads.len(), ROAD_TILES);
        game.press();
        assert_eq!(game.status, Status::Playing);
        // Without jumping, a sprout reaches the cat sooner or later.
        let mut ended = false;
        for _ in 0..5_000 {
            if game.tick() {
                ended = true;
                break;
            }
        }
        assert!(ended);
        assert_eq!(game.status, Status::GameOver);
    }

    #[test]
    fn autoplay_scores() {
        let mut game = Game::new(0, 42);
        game.press();
        for _ in 0..3_000 {
            game.autoplay();
            if game.tick() {
                break;
            }
        }
        assert!(game.score > 10, "autoplay scored {}", game.score);
        assert_eq!(game.best, game.score);
    }

    #[test]
    fn jump_cycle() {
        let mut game = Game::new(0, 1);
        game.status = Status::Playing;
        game.roads = vec![Road::Flat; ROAD_TILES];
        game.cat = Cat::Running(4);
        game.jump_requested = true;
        game.update_cat();
        assert_eq!(game.cat, Cat::Jumping(0));
        for _ in 0..9 {
            game.update_cat();
        }
        assert_eq!(game.cat, Cat::Jumping(9));
        game.update_cat();
        assert_eq!(game.cat, Cat::Running(0));
    }
}
