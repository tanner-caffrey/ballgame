use serde::Deserialize;
use std::fs;
use std::path::Path;

use crate::state::PlayerStats;

/// A single player entry in a roster file.
#[derive(Debug, Clone, Deserialize)]
pub struct RosterEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub stats: PlayerStats,
}

/// A team roster loaded from YAML.
#[derive(Debug, Clone, Deserialize)]
pub struct Roster {
    pub players: Vec<RosterEntry>,
}

impl Roster {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, Box<dyn std::error::Error>> {
        let contents = fs::read_to_string(path.as_ref())?;
        let roster: Roster = serde_yaml::from_str(&contents)?;
        Ok(roster)
    }

    /// Return a defaulted roster with N players for teams that don't
    /// explicitly configure one. IDs follow `{team}_{i}` convention.
    pub fn default_for(team: &str, count: usize) -> Self {
        let players = (0..count)
            .map(|i| RosterEntry {
                id: format!("{}_{}", team, i),
                name: format!("{} #{}", team, i + 1),
                stats: PlayerStats::default(),
            })
            .collect();
        Self { players }
    }
}
