use std::collections::{HashMap, HashSet};

use rand::Rng;
use rand::rngs::StdRng;

use crate::rules::Rules;
use crate::state::{Direction, GameState, Hex, PlayerAction, ServerMessage};

pub fn resolve_turn(
    state: &mut GameState,
    actions: &[PlayerAction],
    rules: &Rules,
    rng: &mut StdRng,
) -> Vec<ServerMessage> {
    let mut events = Vec::new();

    // Phase 1: Determine intended positions for moves
    let mut intended_moves: HashMap<String, Hex> = HashMap::new();

    for action in actions {
        if let PlayerAction::Move {
            player_id,
            direction,
        } = action
        {
            if let Some(player) = state.players.iter().find(|p| p.id == *player_id) {
                let new_pos = player.pos.neighbor(*direction);
                if in_bounds(new_pos, rules) {
                    intended_moves.insert(player_id.clone(), new_pos);
                }
            }
        }
    }

    // Phase 2: Resolve move conflicts
    //
    // When two or more players try to move into the same cell, only the
    // one with highest Speed wins. Ties are broken by id (stable).
    let mut move_targets: HashMap<Hex, Vec<String>> = HashMap::new();
    for (pid, pos) in &intended_moves {
        move_targets.entry(*pos).or_default().push(pid.clone());
    }

    // Figure out the winner per contested cell up front
    let mut move_winners: HashMap<Hex, String> = HashMap::new();
    for (cell, contestants) in &move_targets {
        let winner = contestants
            .iter()
            .max_by(|a, b| {
                let sa = state
                    .players
                    .iter()
                    .find(|p| p.id == **a)
                    .map(|p| p.stats.speed)
                    .unwrap_or(0);
                let sb = state
                    .players
                    .iter()
                    .find(|p| p.id == **b)
                    .map(|p| p.stats.speed)
                    .unwrap_or(0);
                sa.cmp(&sb).then_with(|| b.cmp(a)) // higher speed wins; tie -> lex smaller id
            })
            .cloned();
        if let Some(w) = winner {
            move_winners.insert(*cell, w);
        }
    }

    let stationary_positions: Vec<Hex> = state
        .players
        .iter()
        .filter(|p| !intended_moves.contains_key(&p.id))
        .map(|p| p.pos)
        .collect();

    for player in &mut state.players {
        if let Some(target) = intended_moves.get(&player.id) {
            let blocked_by_stationary = stationary_positions.contains(target);
            let is_winner = move_winners
                .get(target)
                .map(|w| w == &player.id)
                .unwrap_or(false);

            // Players may freely move onto the ball's hex — they stand on it,
            // the ball stays put. This is what enables 360° same-cell kicks.
            if is_winner && !blocked_by_stationary {
                player.pos = *target;
            }
        }
    }

    // Gather all collectors for this turn. Used by slide_ball to stop the
    // ball when it enters a collecting player's cell.
    let collectors: HashSet<String> = actions
        .iter()
        .filter_map(|a| match a {
            PlayerAction::Collect { player_id } => Some(player_id.clone()),
            _ => None,
        })
        .collect();

    // Phase 3: Resolve kicks (first valid kick wins; rejections are all reported)
    let mut kick_resolved = false;
    for action in actions {
        if let PlayerAction::Kick {
            player_id,
            target,
            power,
        } = action
        {
            match evaluate_kick(state, player_id, *target) {
                KickOutcome::Valid(direction) => {
                    if kick_resolved {
                        // A later valid kick — suppress it (first valid wins)
                        continue;
                    }
                    kick_resolved = true;

                    let max_steps =
                        ball_kick_steps(state, player_id, *target, *power, rules);
                    let kicker_coord = state
                        .players
                        .iter()
                        .find(|p| p.id == *player_id)
                        .map(|p| p.stats.coordination)
                        .unwrap_or(3);
                    let outcome = slide_ball(
                        state,
                        direction,
                        max_steps,
                        rules,
                        &collectors,
                        kicker_coord,
                        rng,
                    );

                    // Emit bounce / deflect / collect events in the order
                    // they happened during the slide.
                    for ev in outcome.events {
                        events.push(ev);
                    }

                    if let Some(team) = outcome.scored {
                        match team.as_str() {
                            "home" => state.score.home += rules.game.points_per_goal,
                            "away" => state.score.away += rules.game.points_per_goal,
                            _ => {}
                        }
                        events.push(ServerMessage::Goal {
                            team: team.clone(),
                            scorer: player_id.clone(),
                            turn: state.turn,
                        });
                        reset_positions(state, rules);
                    }
                }
                KickOutcome::Invalid(reason) => {
                    events.push(ServerMessage::KickRejected {
                        player_id: player_id.clone(),
                        reason: reason.to_string(),
                        turn: state.turn,
                    });
                }
            }
        }
    }

    state.turn += 1;
    state.turns_remaining = state.turns_remaining.saturating_sub(1);

    events
}

/// Result of checking a kick action. A valid outcome carries the resolved
/// direction; an invalid one carries a short reason string for reporting.
pub enum KickOutcome {
    Valid(Direction),
    Invalid(&'static str),
}

/// Validate a kick action, returning either the resolved Direction or a
/// short snake_case reason describing why it was rejected.
///
/// Rules:
/// - Player must exist
/// - Target must not be the player's own current hex
/// - Player must be on or adjacent to the ball
/// - Direction from ball to target must be one of the 6 hex directions
/// - If player is adjacent (not on) the ball, the kick direction must be within
///   the 120° cone facing the ball (player→ball direction +/- 60°)
fn evaluate_kick(state: &GameState, player_id: &str, target: Hex) -> KickOutcome {
    let player = match state.players.iter().find(|p| p.id == player_id) {
        Some(p) => p,
        None => return KickOutcome::Invalid("no_such_player"),
    };

    if target == player.pos {
        return KickOutcome::Invalid("self_target");
    }

    let dist_to_ball = player.pos.distance(&state.ball.pos);
    if dist_to_ball > 1 {
        return KickOutcome::Invalid("too_far_from_ball");
    }

    // Direction from the ball to the target (must be along a hex line)
    let kick_dir = match direction_along_line(state.ball.pos, target) {
        Some(d) => d,
        None => return KickOutcome::Invalid("not_on_hex_line"),
    };

    if dist_to_ball == 1 {
        let facing = match player.pos.direction_to_neighbor(&state.ball.pos) {
            Some(d) => d,
            None => return KickOutcome::Invalid("not_on_hex_line"),
        };
        if !Direction::within_cone(facing, kick_dir) {
            return KickOutcome::Invalid("out_of_cone");
        }
    }
    // dist_to_ball == 0: player is on the ball — all 6 directions allowed.

    KickOutcome::Valid(kick_dir)
}

/// Returns the Direction from `from` to `to` if they lie on the same hex line
/// (i.e. one of the 6 axial directions). Returns None if `to == from` or if
/// `to` is not on a hex line from `from`.
fn direction_along_line(from: Hex, to: Hex) -> Option<Direction> {
    let dq = to.q - from.q;
    let dr = to.r - from.r;
    if dq == 0 && dr == 0 {
        return None;
    }
    for d in Direction::all() {
        let (ddq, ddr) = d.delta();
        // Need (dq, dr) == k * (ddq, ddr) for some positive integer k
        // Try to find k from whichever component is non-zero
        let k = if ddq != 0 && dq % ddq == 0 {
            dq / ddq
        } else if ddr != 0 && dr % ddr == 0 {
            dr / ddr
        } else {
            continue;
        };
        if k > 0 && k * ddq == dq && k * ddr == dr {
            return Some(*d);
        }
    }
    None
}

/// How many cells the ball should slide for this kick.
///
/// Base cap is `rules.game.kick_distance` but it's scaled by the kicker's
/// Strength stat. Strength 3 (default) is treated as baseline — stronger
/// players reach further, weaker ones fall short.
///
/// The ball never travels further than min(requested_by_target, strength_max,
/// `power` if the agent specified one). Power lets agents make soft passes
/// that don't overshoot teammates.
fn ball_kick_steps(
    state: &GameState,
    player_id: &str,
    target: Hex,
    power: Option<i32>,
    rules: &Rules,
) -> i32 {
    let requested = state.ball.pos.distance(&target);
    let strength = state
        .players
        .iter()
        .find(|p| p.id == player_id)
        .map(|p| p.stats.strength)
        .unwrap_or(3);

    // Strength 3 = baseline (100%), each step is ~33%.
    // 1 → 33%, 2 → 66%, 3 → 100%, 4 → 133%, 5 → 166%
    let scaled = (rules.game.kick_distance * strength as i32) / 3;
    let strength_max = scaled.max(1);

    // Agent-specified power is clamped to [1, strength_max] if present.
    let power_cap = power
        .map(|p| p.clamp(1, strength_max))
        .unwrap_or(strength_max);

    requested.min(strength_max).min(power_cap).max(0)
}

/// Outcome of a ball slide. Carries any intermediate events (bounces,
/// deflects, collects) plus the scoring team if the ball went through a goal.
pub struct SlideOutcome {
    pub events: Vec<ServerMessage>,
    pub scored: Option<String>,
}

/// Max number of wall bounces per kick. Prevents pathological infinite
/// bouncing in corner wedges. Balls with more remaining steps just stop.
const MAX_BOUNCES_PER_KICK: u32 = 2;

fn slide_ball(
    state: &mut GameState,
    initial_dir: Direction,
    max_steps: i32,
    rules: &Rules,
    collectors: &HashSet<String>,
    kicker_coord: u32,
    rng: &mut StdRng,
) -> SlideOutcome {
    let mut events: Vec<ServerMessage> = Vec::new();
    // (id, pos) pairs so we can report the player on collision.
    let players: Vec<(String, Hex)> = state
        .players
        .iter()
        .map(|p| (p.id.clone(), p.pos))
        .collect();

    // Coordination-based per-player clip probability:
    //   coord 1 → 50%, 2 → 40%, 3 → 30%, 4 → 20%, 5 → 10%
    let clip_prob = (0.6_f64 - 0.1 * kicker_coord as f64).clamp(0.05, 0.95);

    let mut dir = initial_dir;
    let mut remaining = max_steps;
    let mut bounces = 0u32;

    while remaining > 0 {
        let (dq, dr) = dir.delta();
        let next = Hex::new(state.ball.pos.q + dq, state.ball.pos.r + dr);

        // Goal always wins — check before bounds / wall.
        if let Some(team) = check_goal(next, rules) {
            state.ball.pos = next;
            return SlideOutcome {
                events,
                scored: Some(team),
            };
        }

        // Wall? Reflect if possible, otherwise stop.
        if !in_bounds(next, rules) {
            if bounces >= MAX_BOUNCES_PER_KICK {
                break;
            }
            let new_dir = match reflect_direction(dir, next, rules) {
                Some(d) => d,
                None => break, // couldn't reflect (shouldn't happen for the 6 dirs)
            };
            bounces += 1;
            dir = new_dir;
            events.push(ServerMessage::BallBounced {
                at: state.ball.pos,
                new_direction: dir,
                turn: state.turn,
            });
            // Don't consume a step for the bounce itself — retry from current cell
            // with the new direction. `remaining` stays the same.
            continue;
        }

        // Player in the next cell?
        if let Some((pid, _)) = players.iter().find(|(_, pos)| *pos == next) {
            let is_collecting = collectors.contains(pid);
            let clipped = !is_collecting && rng.random_bool(clip_prob);

            if is_collecting {
                state.ball.pos = next;
                events.push(ServerMessage::BallCollected {
                    player_id: pid.clone(),
                    at: next,
                    turn: state.turn,
                });
                return SlideOutcome { events, scored: None };
            } else if clipped {
                state.ball.pos = next;
                events.push(ServerMessage::BallDeflected {
                    player_id: pid.clone(),
                    at: next,
                    turn: state.turn,
                });
                return SlideOutcome { events, scored: None };
            }
            // else: pass through — ball continues past this player.
        }

        // Move the ball and consume a step.
        state.ball.pos = next;
        remaining -= 1;
    }

    SlideOutcome { events, scored: None }
}

/// Given the ball's current direction and the out-of-bounds `next` cell it
/// would have moved into, return the reflected direction. If the hit is on
/// a side wall within goal rows, the caller should have handled scoring
/// already; we only reflect on non-goal walls here.
fn reflect_direction(dir: Direction, next: Hex, rules: &Rules) -> Option<Direction> {
    let (col, row) = next.to_offset();
    let top = row < 0;
    let bottom = row >= rules.field.rows;
    let left = col < 0;
    let right = col >= rules.field.cols;

    use Direction::*;
    // Horizontal reflection (mirrors across the vertical axis: swap E<->W)
    let horiz = |d: Direction| match d {
        E => W, W => E, NE => NW, NW => NE, SE => SW, SW => SE,
    };
    // Vertical reflection (mirrors across the horizontal axis: swap N<->S)
    let vert = |d: Direction| match d {
        NE => SE, NW => SW, SE => NE, SW => NW,
        E => E, W => W, // never triggered since E/W can't hit top/bottom
    };

    // Handle corner hits (both a horizontal and vertical wall) by reflecting both.
    let mut new_dir = dir;
    if top || bottom {
        new_dir = vert(new_dir);
    }
    if left || right {
        new_dir = horiz(new_dir);
    }
    if new_dir == dir {
        None
    } else {
        Some(new_dir)
    }
}

fn check_goal(pos: Hex, rules: &Rules) -> Option<String> {
    // Convert to offset to check row bounds for goal
    let (col, row) = pos.to_offset();
    let goal_top = (rules.field.rows - rules.field.goal_width) / 2;
    let goal_bottom = goal_top + rules.field.goal_width;
    let in_goal_row = row >= goal_top && row < goal_bottom;

    if !in_goal_row {
        return None;
    }

    if col < 0 {
        return Some("away".to_string());
    }
    if col >= rules.field.cols {
        return Some("home".to_string());
    }

    None
}

fn in_bounds(pos: Hex, rules: &Rules) -> bool {
    let (col, row) = pos.to_offset();
    col >= 0 && col < rules.field.cols && row >= 0 && row < rules.field.rows
}

fn reset_positions(state: &mut GameState, rules: &Rules) {
    let center_col = rules.field.cols / 2;
    let center_row = rules.field.rows / 2;
    state.ball.pos = Hex::from_offset(center_col, center_row);

    let n = rules.teams.players_per_team as i32;
    let spacing = rules.field.rows / (n + 1);

    let mut home_idx = 0;
    let mut away_idx = 0;
    for player in &mut state.players {
        match player.team.as_str() {
            "home" => {
                let col = center_col / 2;
                let row = spacing * (home_idx + 1);
                player.pos = Hex::from_offset(col, row);
                home_idx += 1;
            }
            "away" => {
                let col = center_col + center_col / 2;
                let row = spacing * (away_idx + 1);
                player.pos = Hex::from_offset(col, row);
                away_idx += 1;
            }
            _ => {}
        }
    }
}
