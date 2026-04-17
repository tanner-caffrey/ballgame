mod adapter;
mod game;
mod physics;
mod roster;
mod rules;
mod server;
mod state;

use adapter::{TeamAdapter, TeamConfig};
use roster::Roster;
use rules::Rules;
use std::env;
use std::path::{Path, PathBuf};

fn resolve_roster_path(team_yaml_path: &str, roster_ref: &str) -> PathBuf {
    // Roster paths are relative to the team YAML's directory
    let team_dir = Path::new(team_yaml_path)
        .parent()
        .unwrap_or_else(|| Path::new("."));
    team_dir.join(roster_ref)
}

fn load_team_roster(
    team_name: &str,
    team_yaml_path: &str,
    config: &TeamConfig,
    default_count: usize,
) -> Roster {
    match &config.roster {
        Some(roster_path) => {
            let full_path = resolve_roster_path(team_yaml_path, roster_path);
            match Roster::load(&full_path) {
                Ok(r) => {
                    println!(
                        "  {} roster loaded from {} ({} players)",
                        team_name,
                        full_path.display(),
                        r.players.len()
                    );
                    r
                }
                Err(e) => {
                    eprintln!(
                        "  {} roster failed to load ({}), using defaults: {}",
                        team_name,
                        full_path.display(),
                        e
                    );
                    Roster::default_for(team_name, default_count)
                }
            }
        }
        None => {
            println!(
                "  {} has no roster configured — using default stats",
                team_name
            );
            Roster::default_for(team_name, default_count)
        }
    }
}

#[tokio::main]
async fn main() {
    let raw_args: Vec<String> = env::args().collect();

    // Separate flags from positional args so order doesn't matter for --fast
    let mut fast_mode = env::var("BALLGAME_FAST").ok().as_deref() == Some("1");
    let mut positional: Vec<String> = Vec::new();
    for arg in raw_args.iter().skip(1) {
        match arg.as_str() {
            "--fast" => fast_mode = true,
            _ => positional.push(arg.clone()),
        }
    }

    let rules_path = positional.get(0).cloned().unwrap_or_else(|| "../rules/default.yaml".into());
    let home_path  = positional.get(1).cloned().unwrap_or_else(|| "../teams/home.yaml".into());
    let away_path  = positional.get(2).cloned().unwrap_or_else(|| "../teams/away.yaml".into());
    let port: u16  = positional.get(3).and_then(|p| p.parse().ok()).unwrap_or(9876);

    println!("Loading rules from: {}", rules_path);
    let mut rules = Rules::load(&rules_path).expect("Failed to load rules");
    if fast_mode {
        rules.game.fast_mode = true;
        println!("⚡ Fast mode enabled — running at full speed");
    }

    println!("Loading team configs...");
    let home_config = TeamConfig::load(&home_path).expect("Failed to load home team config");
    let away_config = TeamConfig::load(&away_path).expect("Failed to load away team config");

    println!(
        "  Home: {} (agent: {})", home_config.name, home_config.agent.agent_type
    );
    println!(
        "  Away: {} (agent: {})", away_config.name, away_config.agent.agent_type
    );

    let players_per_team = rules.teams.players_per_team;
    let home_roster = load_team_roster("home", &home_path, &home_config, players_per_team);
    let away_roster = load_team_roster("away", &away_path, &away_config, players_per_team);

    println!(
        "Hex grid: {}x{} (flat-top), {} per team, {} turns, {}ms/turn",
        rules.field.cols,
        rules.field.rows,
        rules.teams.players_per_team,
        rules.game.turns,
        rules.game.turn_time_ms
    );

    let home_adapter = TeamAdapter::new(home_config);
    let away_adapter = TeamAdapter::new(away_config);

    server::run_server(rules, home_adapter, away_adapter, home_roster, away_roster, port).await;
}
