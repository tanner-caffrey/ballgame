import random
from .base import (
    Agent,
    GameState,
    Hex,
    DIRECTIONS,
    DIRECTION_DELTAS,
    direction_to_neighbor,
    within_cone,
)


KICK_DISTANCE = 5  # matches rules/default.yaml


def random_kick_target(player: Hex, ball: Hex) -> Hex:
    """Pick a random valid kick target: a hex somewhere along a legal direction."""
    dist_to_ball = player.distance(ball)
    if dist_to_ball == 0:
        valid_dirs = DIRECTIONS
    else:
        facing = direction_to_neighbor(player, ball)
        if facing is None:
            return ball  # shouldn't happen
        valid_dirs = [d for d in DIRECTIONS if within_cone(facing, d)]

    d = random.choice(valid_dirs)
    dq, dr = DIRECTION_DELTAS[d]
    steps = random.randint(1, KICK_DISTANCE)
    return Hex(ball.q + dq * steps, ball.r + dr * steps)


class RandomAgent(Agent):
    def decide(self, state: GameState, team: str) -> list[dict]:
        actions = []
        my_players = [p for p in state.players if p.team == team]

        for player in my_players:
            dist = player.pos.distance(state.ball.pos)

            if dist <= 1:
                if random.random() < 0.7:
                    target = random_kick_target(player.pos, state.ball.pos)
                    actions.append({
                        "action": "kick",
                        "player_id": player.id,
                        "target": {"q": target.q, "r": target.r},
                    })
                else:
                    actions.append({
                        "action": "move",
                        "player_id": player.id,
                        "direction": random.choice(DIRECTIONS),
                    })
            else:
                actions.append({
                    "action": "move",
                    "player_id": player.id,
                    "direction": random.choice(DIRECTIONS),
                })

        return actions
