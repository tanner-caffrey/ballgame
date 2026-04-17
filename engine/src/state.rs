use serde::{Deserialize, Serialize};

/// Axial hex coordinate. s = -q - r (cube constraint).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hex {
    pub q: i32,
    pub r: i32,
}

impl Hex {
    pub fn new(q: i32, r: i32) -> Self {
        Self { q, r }
    }

    pub fn s(&self) -> i32 {
        -self.q - self.r
    }

    pub fn distance(&self, other: &Hex) -> i32 {
        let dq = (self.q - other.q).abs();
        let dr = (self.r - other.r).abs();
        let ds = (self.s() - other.s()).abs();
        (dq + dr + ds) / 2
    }

    pub fn neighbor(&self, dir: Direction) -> Self {
        let (dq, dr) = dir.delta();
        Self {
            q: self.q + dq,
            r: self.r + dr,
        }
    }

    /// If `other` is exactly one hex away (an immediate neighbor),
    /// return the Direction from self to other. Otherwise None.
    pub fn direction_to_neighbor(&self, other: &Hex) -> Option<Direction> {
        let dq = other.q - self.q;
        let dr = other.r - self.r;
        for d in Direction::all() {
            if d.delta() == (dq, dr) {
                return Some(*d);
            }
        }
        None
    }

    /// Convert offset (col, row) to axial. Flat-top, odd-q.
    pub fn from_offset(col: i32, row: i32) -> Self {
        Self {
            q: col,
            r: row - col / 2,
        }
    }

    /// Convert axial to offset (col, row). Flat-top, odd-q.
    pub fn to_offset(&self) -> (i32, i32) {
        (self.q, self.r + self.q / 2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    E,
    W,
    #[serde(rename = "ne")]
    NE,
    #[serde(rename = "nw")]
    NW,
    #[serde(rename = "se")]
    SE,
    #[serde(rename = "sw")]
    SW,
}

impl Direction {
    /// Axial deltas for flat-top hexagons.
    pub fn delta(&self) -> (i32, i32) {
        match self {
            Direction::E => (1, 0),
            Direction::W => (-1, 0),
            Direction::NE => (1, -1),
            Direction::NW => (0, -1),
            Direction::SE => (0, 1),
            Direction::SW => (-1, 1),
        }
    }

    /// All directions in their canonical "all" order.
    pub fn all() -> &'static [Direction; 6] {
        &[
            Direction::E,
            Direction::W,
            Direction::NE,
            Direction::NW,
            Direction::SE,
            Direction::SW,
        ]
    }

    /// Directions in clockwise order around a flat-top hex, starting at E.
    /// Used for adjacency / cone calculations where ordering matters.
    pub fn clockwise() -> &'static [Direction; 6] {
        &[
            Direction::E,
            Direction::SE,
            Direction::SW,
            Direction::W,
            Direction::NW,
            Direction::NE,
        ]
    }

    /// 0..5 clockwise index starting from E.
    pub fn index(&self) -> usize {
        match self {
            Direction::E => 0,
            Direction::SE => 1,
            Direction::SW => 2,
            Direction::W => 3,
            Direction::NW => 4,
            Direction::NE => 5,
        }
    }

    /// Returns true if `kick_dir` is within the 120° cone centered on `facing`.
    /// The cone covers `facing` itself plus its two clockwise neighbors (±60°).
    pub fn within_cone(facing: Direction, kick_dir: Direction) -> bool {
        let f = facing.index() as i32;
        let k = kick_dir.index() as i32;
        let diff = ((k - f).rem_euclid(6) + 6) % 6;
        diff == 0 || diff == 1 || diff == 5
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ball {
    pub pos: Hex,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PlayerStats {
    pub speed: u32,
    pub energy: u32,
    pub strength: u32,
    pub coordination: u32,
    pub intellect: u32,
}

impl Default for PlayerStats {
    fn default() -> Self {
        // Middle-of-the-road for every stat (range is 1..=5)
        Self {
            speed: 3,
            energy: 3,
            strength: 3,
            coordination: 3,
            intellect: 3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Player {
    pub id: String,
    pub team: String,
    pub name: String,
    pub pos: Hex,
    pub stats: PlayerStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Score {
    pub home: u32,
    pub away: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameState {
    pub turn: u64,
    pub ball: Ball,
    pub players: Vec<Player>,
    pub score: Score,
    pub turns_remaining: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlayerAction {
    #[serde(rename = "move")]
    Move {
        player_id: String,
        direction: Direction,
    },
    Kick {
        player_id: String,
        target: Hex,
        /// How many cells to drive the ball (1..=strength_max). If omitted,
        /// the kick uses the player's max — current behavior. Lower power
        /// lets agents make soft passes that don't overshoot teammates.
        #[serde(default)]
        power: Option<i32>,
    },
    Idle {
        player_id: String,
    },
    /// Stand still with the intent to stop the ball. If the ball passes
    /// through this player's cell during kick resolution, it is collected.
    Collect {
        player_id: String,
    },
}

impl PlayerAction {
    pub fn player_id(&self) -> &str {
        match self {
            PlayerAction::Move { player_id, .. } => player_id,
            PlayerAction::Kick { player_id, .. } => player_id,
            PlayerAction::Idle { player_id } => player_id,
            PlayerAction::Collect { player_id } => player_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    #[serde(rename = "state")]
    State(GameState),
    #[serde(rename = "goal")]
    Goal {
        team: String,
        scorer: String,
        turn: u64,
    },
    #[serde(rename = "kick_rejected")]
    KickRejected {
        player_id: String,
        reason: String,
        turn: u64,
    },
    /// Ball was intentionally stopped by a player performing a Collect action.
    #[serde(rename = "ball_collected")]
    BallCollected {
        player_id: String,
        at: Hex,
        turn: u64,
    },
    /// Ball accidentally clipped a player in its path (coordination roll hit).
    #[serde(rename = "ball_deflected")]
    BallDeflected {
        player_id: String,
        at: Hex,
        turn: u64,
    },
    /// Ball bounced off a wall and continued in a new direction.
    #[serde(rename = "ball_bounced")]
    BallBounced {
        at: Hex,
        new_direction: Direction,
        turn: u64,
    },
    #[serde(rename = "game_over")]
    GameOver {
        winner: Option<String>,
        score: Score,
    },
    #[serde(rename = "welcome")]
    Welcome {
        your_team: Option<String>,
        role: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    #[serde(rename = "join")]
    Join { team: String },
    #[serde(rename = "spectate")]
    Spectate,
    #[serde(rename = "actions")]
    Actions { actions: Vec<PlayerAction> },
}
