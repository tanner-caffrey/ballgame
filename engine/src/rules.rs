use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rules {
    pub field: FieldRules,
    pub teams: TeamRules,
    pub game: GameRules,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldRules {
    pub cols: i32,
    pub rows: i32,
    pub goal_width: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamRules {
    pub players_per_team: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameRules {
    pub turns: u64,
    pub turn_time_ms: u64,
    pub action_timeout_ms: u64,
    pub kick_distance: i32,
    pub points_per_goal: u32,
    /// If true, the engine runs at full speed:
    /// - The action-wait ends as soon as both teams have submitted actions
    ///   (with `action_timeout_ms` as a safety cap).
    /// - The turn pacing (`turn_time_ms`) is skipped — next turn starts immediately.
    /// Useful for offline simulation / stats gathering.
    #[serde(default)]
    pub fast_mode: bool,
    /// Optional seed for the game's RNG (used by coordination-based clip rolls
    /// during ball slides). Unset = entropy-seeded; set = deterministic replays.
    #[serde(default)]
    pub random_seed: Option<u64>,
}

impl Rules {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, Box<dyn std::error::Error>> {
        let contents = fs::read_to_string(path.as_ref())?;
        let rules: Rules = serde_yaml::from_str(&contents)?;
        Ok(rules)
    }
}
