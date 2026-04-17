from abc import ABC, abstractmethod
from dataclasses import dataclass


@dataclass
class Hex:
    q: int
    r: int

    @property
    def s(self) -> int:
        return -self.q - self.r

    def distance(self, other: "Hex") -> int:
        dq = abs(self.q - other.q)
        dr = abs(self.r - other.r)
        ds = abs(self.s - other.s)
        return (dq + dr + ds) // 2

    @staticmethod
    def from_offset(col: int, row: int) -> "Hex":
        return Hex(q=col, r=row - col // 2)

    def to_offset(self) -> tuple[int, int]:
        return (self.q, self.r + self.q // 2)


# Axial deltas for flat-top hex directions
DIRECTION_DELTAS = {
    "e": (1, 0),
    "w": (-1, 0),
    "ne": (1, -1),
    "nw": (0, -1),
    "se": (0, 1),
    "sw": (-1, 1),
}

DIRECTIONS = list(DIRECTION_DELTAS.keys())

# Clockwise index around a flat-top hex, starting at E.
# Used for cone math — each step is 60°.
DIRECTION_INDEX = {
    "e": 0,
    "se": 1,
    "sw": 2,
    "w": 3,
    "nw": 4,
    "ne": 5,
}


def hex_neighbor(h: Hex, direction: str) -> Hex:
    dq, dr = DIRECTION_DELTAS[direction]
    return Hex(h.q + dq, h.r + dr)


def direction_to_neighbor(src: Hex, dst: Hex) -> str | None:
    """If dst is exactly one hex away, return direction name. Else None."""
    dq = dst.q - src.q
    dr = dst.r - src.r
    for name, (ddq, ddr) in DIRECTION_DELTAS.items():
        if (ddq, ddr) == (dq, dr):
            return name
    return None


def hex_step_toward(src: Hex, dst: Hex, steps: int) -> Hex:
    """Return the hex `steps` cells from src along the direction to dst.
    Only works if dst lies on a hex line from src; otherwise returns src.
    """
    dq = dst.q - src.q
    dr = dst.r - src.r
    if dq == 0 and dr == 0:
        return src
    for (ddq, ddr) in DIRECTION_DELTAS.values():
        # find positive integer multiple
        k = None
        if ddq != 0 and dq % ddq == 0:
            k = dq // ddq
        elif ddr != 0 and dr % ddr == 0:
            k = dr // ddr
        if k is not None and k > 0 and k * ddq == dq and k * ddr == dr:
            return Hex(src.q + ddq * steps, src.r + ddr * steps)
    return src


def within_cone(facing: str, kick_dir: str) -> bool:
    """True if kick_dir is within the 120° cone centered on `facing`."""
    f = DIRECTION_INDEX[facing]
    k = DIRECTION_INDEX[kick_dir]
    diff = (k - f) % 6
    return diff in (0, 1, 5)


def hex_ring(center: Hex, radius: int) -> list[Hex]:
    """Return all hexes at exactly `radius` steps from `center`.
    Useful for finding adjacent cells or scan rings."""
    if radius <= 0:
        return [center]
    results: list[Hex] = []
    # Start at center + radius * direction(W), then walk around
    hex_pos = Hex(center.q - radius, center.r)
    # 6 sides of the ring, each `radius` long
    walk_order = ["ne", "e", "se", "sw", "w", "nw"]
    for dir_name in walk_order:
        for _ in range(radius):
            results.append(hex_pos)
            hex_pos = hex_neighbor(hex_pos, dir_name)
    return results


@dataclass
class Ball:
    pos: Hex

    @classmethod
    def from_dict(cls, d: dict) -> "Ball":
        return cls(pos=Hex(**d["pos"]))


@dataclass
class PlayerStats:
    speed: int = 3
    energy: int = 3
    strength: int = 3
    coordination: int = 3
    intellect: int = 3

    @classmethod
    def from_dict(cls, d: dict) -> "PlayerStats":
        return cls(
            speed=d.get("speed", 3),
            energy=d.get("energy", 3),
            strength=d.get("strength", 3),
            coordination=d.get("coordination", 3),
            intellect=d.get("intellect", 3),
        )


@dataclass
class Player:
    id: str
    team: str
    pos: Hex
    name: str = ""
    stats: PlayerStats = None  # type: ignore[assignment]

    def __post_init__(self):
        if self.stats is None:
            self.stats = PlayerStats()

    @classmethod
    def from_dict(cls, d: dict) -> "Player":
        return cls(
            id=d["id"],
            team=d["team"],
            pos=Hex(**d["pos"]),
            name=d.get("name", d["id"]),
            stats=PlayerStats.from_dict(d.get("stats", {})),
        )


@dataclass
class Score:
    home: int
    away: int


@dataclass
class GameState:
    turn: int
    ball: Ball
    players: list[Player]
    score: Score
    turns_remaining: int

    @classmethod
    def from_dict(cls, d: dict) -> "GameState":
        return cls(
            turn=d["turn"],
            ball=Ball.from_dict(d["ball"]),
            players=[Player.from_dict(p) for p in d["players"]],
            score=Score(home=d["score"]["home"], away=d["score"]["away"]),
            turns_remaining=d["turns_remaining"],
        )


class Agent(ABC):
    @abstractmethod
    def decide(self, state: GameState, team: str) -> list[dict]:
        """Return a list of action dicts for all players on this team."""
        ...

    def on_goal(self, team: str, scorer: str, turn: int) -> None:
        pass

    def on_kick_rejected(self, player_id: str, reason: str, turn: int) -> None:
        """Called when the engine rejects a kick from one of this team's players.
        Reason is a snake_case string: 'out_of_cone', 'too_far_from_ball',
        'not_on_hex_line', 'self_target', 'no_such_player'."""
        pass

    def on_ball_collected(self, player_id: str, at: Hex, turn: int) -> None:
        """A player successfully collected the ball via a Collect action."""
        pass

    def on_ball_deflected(self, player_id: str, at: Hex, turn: int) -> None:
        """The ball accidentally clipped a player in its path (coord roll hit)."""
        pass

    def on_ball_bounced(self, at: Hex, new_direction: str, turn: int) -> None:
        """The ball bounced off a wall and changed direction."""
        pass

    def on_game_over(self, winner: str | None, score: dict) -> None:
        pass
