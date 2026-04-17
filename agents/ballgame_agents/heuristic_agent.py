from .base import (
    Agent,
    GameState,
    Hex,
    DIRECTIONS,
    DIRECTION_DELTAS,
    hex_neighbor,
    direction_to_neighbor,
    within_cone,
)


# Field dimensions from rules/default.yaml. Future: read from rules broadcast.
FIELD_COLS = 21
FIELD_ROWS = 13
GOAL_WIDTH = 3
GOAL_TOP_ROW = (FIELD_ROWS - GOAL_WIDTH) // 2     # 5
GOAL_BOTTOM_ROW = GOAL_TOP_ROW + GOAL_WIDTH       # 8 (exclusive)


def in_bounds(h: Hex) -> bool:
    col, row = h.to_offset()
    return 0 <= col < FIELD_COLS and 0 <= row < FIELD_ROWS


def is_scoring_cell(h: Hex, scoring_team: str) -> bool:
    """True if a ball landing in `h` would score a goal for `scoring_team`.
    Matches `check_goal` in engine/src/physics.rs."""
    col, row = h.to_offset()
    if not (GOAL_TOP_ROW <= row < GOAL_BOTTOM_ROW):
        return False
    if scoring_team == "home" and col >= FIELD_COLS:
        return True
    if scoring_team == "away" and col < 0:
        return True
    return False


def best_direction_toward(src: Hex, dst: Hex) -> str:
    """Pick the hex direction that minimizes distance to target."""
    best_dir = DIRECTIONS[0]
    best_dist = float("inf")
    for d in DIRECTIONS:
        neighbor = hex_neighbor(src, d)
        dist = neighbor.distance(dst)
        if dist < best_dist:
            best_dist = dist
            best_dir = d
    return best_dir


def project_kick_landing(
    ball: Hex, direction: str, kick_distance: int, scoring_team: str = "home"
) -> tuple[Hex, bool]:
    """Predict where the ball stops when kicked in `direction`.

    Returns (landing_hex, scored). Accounts for walls (stops at last in-bounds
    cell before the edge) and goals (if the path exits through the opponent's
    goal mouth, `scored=True` and the landing hex is the out-of-bounds cell).
    Doesn't account for other players — that's harder to simulate cheaply.
    """
    dq, dr = DIRECTION_DELTAS[direction]
    last = ball
    for step in range(1, kick_distance + 1):
        candidate = Hex(ball.q + dq * step, ball.r + dr * step)
        if is_scoring_cell(candidate, scoring_team):
            return candidate, True
        if not in_bounds(candidate):
            break
        last = candidate
    return last, False


def best_cone_kick_direction(
    player: Hex,
    ball: Hex,
    goal: Hex,
    kick_distance: int,
    scoring_team: str = "home",
) -> tuple[str | None, float, bool]:
    """Find the best cone-valid kick direction.

    Returns (direction, landing_distance_to_goal, scores). A kick that scores
    is always preferred over any non-scoring kick (distance=0, scores=True).
    """
    current_dist = float(ball.distance(goal))

    dist_to_ball = player.distance(ball)
    if dist_to_ball == 0:
        valid_dirs = list(DIRECTIONS)
    else:
        facing = direction_to_neighbor(player, ball)
        if facing is None:
            return None, current_dist, False
        valid_dirs = [d for d in DIRECTIONS if within_cone(facing, d)]

    best_dir = None
    best_score = float("inf")
    best_scores = False
    for d in valid_dirs:
        landing, scored = project_kick_landing(ball, d, kick_distance, scoring_team)
        score = 0.0 if scored else float(landing.distance(goal))
        # Scoring kicks always win.
        if scored and not best_scores:
            best_score = score
            best_dir = d
            best_scores = True
            continue
        if best_scores:
            continue  # don't overwrite a scoring kick
        if score < best_score:
            best_score = score
            best_dir = d

    return best_dir, best_score, best_scores


def best_kick_target(
    player: Hex, ball: Hex, goal: Hex, kick_distance: int, scoring_team: str = "home"
) -> Hex:
    """Pick a target hex to kick the ball toward (assumed improving direction)."""
    best_dir, _, _ = best_cone_kick_direction(
        player, ball, goal, kick_distance, scoring_team
    )
    if best_dir is None:
        best_dir = DIRECTIONS[0]
    dq, dr = DIRECTION_DELTAS[best_dir]
    return Hex(ball.q + dq * kick_distance, ball.r + dr * kick_distance)


class HeuristicAgent(Agent):
    """Closest player chases ball and kicks toward goal.
    Others position between ball and own goal."""

    BASE_KICK_DISTANCE = 5  # matches rules/default.yaml; future: read from rules

    def _player_kick_distance(self, player) -> int:
        """Scale the base kick distance by the player's Strength stat.
        Strength 3 is baseline (100%), each step is ~33%.
        Mirrors the formula in the Rust physics engine."""
        strength = player.stats.strength if player.stats else 3
        return max(1, (self.BASE_KICK_DISTANCE * strength) // 3)

    def decide(self, state: GameState, team: str) -> list[dict]:
        actions = []
        my_players = [p for p in state.players if p.team == team]
        ball = state.ball

        # Opponent's goal center (offset coords → axial)
        if team == "home":
            goal = Hex.from_offset(20, 6)
        else:
            goal = Hex.from_offset(0, 6)

        closest = min(my_players, key=lambda p: p.pos.distance(ball.pos))

        for player in my_players:
            if player.id == closest.id:
                dist = player.pos.distance(ball.pos)
                if dist <= 1:
                    kick_distance = self._player_kick_distance(player)
                    best_dir, best_landing_dist, scores = best_cone_kick_direction(
                        player.pos, ball.pos, goal, kick_distance, team
                    )
                    current_ball_dist = float(ball.pos.distance(goal))
                    kick_improves = (
                        best_dir is not None
                        and (scores or best_landing_dist < current_ball_dist)
                    )

                    if kick_improves:
                        dq, dr = DIRECTION_DELTAS[best_dir]
                        target = Hex(
                            ball.pos.q + dq * kick_distance,
                            ball.pos.r + dr * kick_distance,
                        )
                        actions.append({
                            "action": "kick",
                            "player_id": player.id,
                            "target": {"q": target.q, "r": target.r},
                        })
                    elif dist == 1:
                        # Adjacent with bad angles — walk onto the ball to
                        # unlock 360° options next turn (fixes corner stalls).
                        step_dir = direction_to_neighbor(player.pos, ball.pos)
                        actions.append({
                            "action": "move",
                            "player_id": player.id,
                            "direction": step_dir or best_direction_toward(
                                player.pos, ball.pos
                            ),
                        })
                    else:
                        # On the ball and no cone direction improves toward
                        # the goal. Don't step off the ball — that just creates
                        # an oscillation (step off → step on → step off...).
                        # Instead, idle and let a teammate catch up or the
                        # situation change (opponent moves, etc.).
                        actions.append({
                            "action": "idle",
                            "player_id": player.id,
                        })
                else:
                    actions.append({
                        "action": "move",
                        "player_id": player.id,
                        "direction": best_direction_toward(player.pos, ball.pos),
                    })
            else:
                own_goal_col = 0 if team == "home" else 20
                target_support = Hex.from_offset(
                    (ball.pos.to_offset()[0] + own_goal_col) // 2,
                    player.pos.to_offset()[1],
                )
                actions.append({
                    "action": "move",
                    "player_id": player.id,
                    "direction": best_direction_toward(player.pos, target_support),
                })

        return actions
