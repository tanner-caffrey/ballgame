use crate::physics;
use crate::roster::Roster;
use crate::rules::Rules;
use crate::state::*;
use rand::{SeedableRng, rngs::StdRng};

pub struct Game {
    pub state: GameState,
    pub rules: Rules,
    pub finished: bool,
    home_actions: Vec<PlayerAction>,
    away_actions: Vec<PlayerAction>,
    /// RNG used for physics rolls (currently: coordination-based ball clips
    /// during slides). Seeded from `rules.game.random_seed` if present,
    /// otherwise from OS entropy.
    rng: StdRng,
}

impl Game {
    pub fn new(rules: Rules, home_roster: Roster, away_roster: Roster) -> Self {
        let state = Self::initial_state(&rules, &home_roster, &away_roster);
        let rng = match rules.game.random_seed {
            Some(seed) => StdRng::seed_from_u64(seed),
            None => StdRng::from_os_rng(),
        };
        Self {
            state,
            rules,
            finished: false,
            home_actions: Vec::new(),
            away_actions: Vec::new(),
            rng,
        }
    }

    fn initial_state(rules: &Rules, home: &Roster, away: &Roster) -> GameState {
        let center_col = rules.field.cols / 2;
        let center_row = rules.field.rows / 2;
        let n = rules.teams.players_per_team as i32;
        let spacing = rules.field.rows / (n + 1);

        let mut players = Vec::new();

        // Home players — left half
        for i in 0..n {
            let entry = home.players.get(i as usize);
            let id = entry
                .map(|e| e.id.clone())
                .unwrap_or_else(|| format!("home_{}", i));
            let name = entry
                .map(|e| e.name.clone())
                .unwrap_or_else(|| format!("Home #{}", i + 1));
            let stats = entry.map(|e| e.stats).unwrap_or_default();
            let col = center_col / 2;
            let row = spacing * (i + 1);
            players.push(Player {
                id,
                team: "home".to_string(),
                name,
                pos: Hex::from_offset(col, row),
                stats,
            });
        }

        // Away players — right half
        for i in 0..n {
            let entry = away.players.get(i as usize);
            let id = entry
                .map(|e| e.id.clone())
                .unwrap_or_else(|| format!("away_{}", i));
            let name = entry
                .map(|e| e.name.clone())
                .unwrap_or_else(|| format!("Away #{}", i + 1));
            let stats = entry.map(|e| e.stats).unwrap_or_default();
            let col = center_col + center_col / 2;
            let row = spacing * (i + 1);
            players.push(Player {
                id,
                team: "away".to_string(),
                name,
                pos: Hex::from_offset(col, row),
                stats,
            });
        }

        GameState {
            turn: 0,
            ball: Ball {
                pos: Hex::from_offset(center_col, center_row),
            },
            players,
            score: Score { home: 0, away: 0 },
            turns_remaining: rules.game.turns,
        }
    }

    pub fn set_actions(&mut self, team: &str, actions: Vec<PlayerAction>) {
        match team {
            "home" => self.home_actions = actions,
            "away" => self.away_actions = actions,
            _ => {}
        }
    }

    pub fn tick(&mut self) -> Vec<ServerMessage> {
        if self.finished {
            return vec![];
        }

        let mut all_actions: Vec<PlayerAction> = Vec::new();
        all_actions.extend(self.home_actions.drain(..));
        all_actions.extend(self.away_actions.drain(..));

        let mut events = physics::resolve_turn(
            &mut self.state,
            &all_actions,
            &self.rules,
            &mut self.rng,
        );

        if self.state.turns_remaining == 0 {
            self.finished = true;
            let winner = match self.state.score.home.cmp(&self.state.score.away) {
                std::cmp::Ordering::Greater => Some("home".to_string()),
                std::cmp::Ordering::Less => Some("away".to_string()),
                std::cmp::Ordering::Equal => None,
            };
            events.push(ServerMessage::GameOver {
                winner,
                score: self.state.score.clone(),
            });
        }

        events
    }
}
