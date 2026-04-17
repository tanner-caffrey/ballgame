"""Fast-mode game simulator for self-validation.

Spawns the Rust engine in fast mode, connects two agents locally, and
streams through a full game as quickly as possible. Prints per-game and
aggregate statistics useful for validating agent behavior changes.

Usage:
    python -m ballgame_agents.simulate --home heuristic --away random
    python -m ballgame_agents.simulate --games 10 --home heuristic --away heuristic
"""
from __future__ import annotations

import argparse
import asyncio
import json
import os
import signal
import subprocess
import sys
import time
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from pathlib import Path

import websockets

from .base import Agent, GameState
from .random_agent import RandomAgent
from .heuristic_agent import HeuristicAgent


AGENTS: dict[str, type[Agent]] = {
    "random": RandomAgent,
    "heuristic": HeuristicAgent,
}


def repo_root() -> Path:
    """Resolve the ballgame repo root from this file's location."""
    return Path(__file__).resolve().parents[2]


@dataclass
class GameStats:
    final_score_home: int = 0
    final_score_away: int = 0
    total_turns: int = 0
    winner: str | None = None
    rejections: Counter = field(default_factory=Counter)
    rejections_by_team: Counter = field(default_factory=Counter)
    goals: list[tuple[str, str, int]] = field(default_factory=list)  # team, scorer, turn
    ball_stalls: list[tuple[int, int, int]] = field(default_factory=list)  # (col, row, length)
    wall_clock_seconds: float = 0.0

    def summary_line(self) -> str:
        result = (
            f"DRAW"
            if self.winner is None
            else f"{self.winner.upper()} wins"
        )
        return (
            f"{self.final_score_home}-{self.final_score_away} {result} "
            f"({self.total_turns} turns, {self.wall_clock_seconds:.2f}s)"
        )


async def start_engine(
    rules_path: Path,
    home_path: Path,
    away_path: Path,
    port: int,
) -> subprocess.Popen:
    """Launch the engine in fast mode, wait for it to be listening."""
    binary = repo_root() / "engine" / "target" / "release" / "ballgame-engine"
    if not binary.exists():
        raise FileNotFoundError(
            f"Engine binary not found at {binary}. Run `cargo build --release` in engine/."
        )

    proc = subprocess.Popen(
        [
            str(binary),
            str(rules_path),
            str(home_path),
            str(away_path),
            str(port),
            "--fast",
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        # New process group so we can SIGTERM the whole thing cleanly
        preexec_fn=os.setsid,
    )

    # Wait for the port to open (cheap probe)
    for _ in range(50):  # up to ~2.5s
        await asyncio.sleep(0.05)
        try:
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
            writer.close()
            await writer.wait_closed()
            return proc
        except (ConnectionRefusedError, OSError):
            continue

    proc.terminate()
    raise RuntimeError(f"Engine did not start listening on port {port}")


def stop_engine(proc: subprocess.Popen) -> None:
    try:
        os.killpg(os.getpgid(proc.pid), signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        proc.wait(timeout=2)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(os.getpgid(proc.pid), signal.SIGKILL)
        except ProcessLookupError:
            pass


async def run_single_game(
    home_agent_name: str,
    away_agent_name: str,
    rules_path: Path,
    home_team_path: Path,
    away_team_path: Path,
    port: int,
    stall_threshold: int = 5,
) -> GameStats:
    """Run one game and return its stats."""
    stats = GameStats()
    started = time.perf_counter()

    engine = await start_engine(rules_path, home_team_path, away_team_path, port)

    try:
        url = f"ws://127.0.0.1:{port}"
        home_ws = await websockets.connect(url)
        away_ws = await websockets.connect(url)

        await home_ws.send(json.dumps({"type": "join", "team": "home"}))
        await away_ws.send(json.dumps({"type": "join", "team": "away"}))

        # Drain welcome messages
        await asyncio.wait_for(home_ws.recv(), timeout=5)
        await asyncio.wait_for(away_ws.recv(), timeout=5)

        home_agent = AGENTS[home_agent_name]()
        away_agent = AGENTS[away_agent_name]()

        # Ball stall tracking
        last_ball_pos: tuple[int, int] | None = None
        stall_turn_start: int = 0
        # Kickoff position to filter out of stall stats (ball legitimately
        # waits at center field after each goal).
        # Matches the engine's Game::initial_state / reset_positions formula.
        kickoff_col = 21 // 2  # field.cols // 2
        kickoff_row = 13 // 2  # field.rows // 2

        async def play_team(ws, agent: Agent, team: str):
            nonlocal last_ball_pos, stall_turn_start
            while True:
                try:
                    raw = await asyncio.wait_for(ws.recv(), timeout=10)
                except (asyncio.TimeoutError, websockets.exceptions.ConnectionClosed):
                    return
                msg = json.loads(raw)
                mtype = msg.get("type")

                if mtype == "state":
                    state = GameState.from_dict(msg)
                    actions = agent.decide(state, team)
                    try:
                        await ws.send(json.dumps({"type": "actions", "actions": actions}))
                    except websockets.exceptions.ConnectionClosed:
                        return

                    # Home-side bookkeeping: record ball position + turn count
                    if team == "home":
                        stats.total_turns = state.turn
                        pos = (state.ball.pos.q, state.ball.pos.r)
                        if last_ball_pos is None:
                            last_ball_pos = pos
                            stall_turn_start = state.turn
                        elif pos == last_ball_pos:
                            pass  # still stalled, keep counting
                        else:
                            duration = state.turn - stall_turn_start
                            if duration >= stall_threshold:
                                from .base import Hex
                                col, row = Hex(*last_ball_pos).to_offset()
                                # Skip the kickoff position — the ball legitimately
                                # sits at center field after each goal until a player
                                # reaches it. That's not a pathology, just the reset.
                                is_kickoff_pos = (col, row) == (kickoff_col, kickoff_row)
                                if not is_kickoff_pos:
                                    stats.ball_stalls.append((col, row, duration))
                            last_ball_pos = pos
                            stall_turn_start = state.turn

                elif mtype == "goal":
                    # Record once (home side will catch it too; both sides get broadcast)
                    if team == "home":
                        stats.goals.append(
                            (msg["team"], msg["scorer"], msg["turn"])
                        )

                elif mtype == "kick_rejected":
                    # Use team of the player from msg.player_id prefix.
                    pid = msg.get("player_id", "")
                    team_of_player = "home" if pid.startswith("home") else "away"
                    # Only count once — record whichever side sees it first.
                    # Both sides receive the event, so gate on "team == team_of_player"
                    # to dedupe (each rejection is counted exactly by its own team).
                    if team == team_of_player:
                        reason = msg.get("reason", "unknown")
                        stats.rejections[reason] += 1
                        stats.rejections_by_team[team_of_player] += 1

                elif mtype == "game_over":
                    if team == "home":
                        score = msg.get("score", {})
                        stats.final_score_home = score.get("home", 0)
                        stats.final_score_away = score.get("away", 0)
                        stats.winner = msg.get("winner")
                    return

        await asyncio.gather(
            play_team(home_ws, home_agent, "home"),
            play_team(away_ws, away_agent, "away"),
        )

        await home_ws.close()
        await away_ws.close()

    finally:
        stop_engine(engine)

    stats.wall_clock_seconds = time.perf_counter() - started
    return stats


def print_game_summary(i: int, home_name: str, away_name: str, stats: GameStats) -> None:
    print(f"\n=== Game {i}: Home ({home_name}) vs Away ({away_name}) ===")
    print(f"  Final: {stats.summary_line()}")
    rej_total = sum(stats.rejections.values())
    if rej_total:
        rej_detail = ", ".join(
            f"{reason}: {n}" for reason, n in stats.rejections.most_common()
        )
        print(
            f"  Kick rejections: {rej_total} total "
            f"(home={stats.rejections_by_team.get('home',0)}, "
            f"away={stats.rejections_by_team.get('away',0)}) — {rej_detail}"
        )
    else:
        print("  Kick rejections: 0")

    if stats.ball_stalls:
        longest = max(stats.ball_stalls, key=lambda s: s[2])
        print(
            f"  Ball stalls ≥5 turns: {len(stats.ball_stalls)} "
            f"(longest {longest[2]} turns at offset {longest[0]},{longest[1]})"
        )
    else:
        print("  Ball stalls ≥5 turns: 0")


def print_aggregate(all_stats: list[GameStats], home_name: str, away_name: str) -> None:
    print(f"\n=== Aggregate over {len(all_stats)} games ===")
    home_wins = sum(1 for s in all_stats if s.winner == "home")
    away_wins = sum(1 for s in all_stats if s.winner == "away")
    draws = sum(1 for s in all_stats if s.winner is None)
    print(f"  Home ({home_name}) wins: {home_wins}")
    print(f"  Away ({away_name}) wins: {away_wins}")
    print(f"  Draws: {draws}")
    avg_turns = sum(s.total_turns for s in all_stats) / len(all_stats)
    avg_wall = sum(s.wall_clock_seconds for s in all_stats) / len(all_stats)
    print(f"  Avg turns to game end: {avg_turns:.1f}")
    print(f"  Avg wall-clock per game: {avg_wall:.2f}s")

    total_rej = Counter()
    for s in all_stats:
        total_rej.update(s.rejections)
    if total_rej:
        print(f"  Total rejections: {sum(total_rej.values())}")
        for reason, n in total_rej.most_common():
            print(f"    {reason}: {n}")

    total_stalls = sum(len(s.ball_stalls) for s in all_stats)
    if total_stalls:
        all_stall_lengths = [stall[2] for s in all_stats for stall in s.ball_stalls]
        longest = max(all_stall_lengths)
        # Bucket stall locations
        locations = Counter()
        for s in all_stats:
            for (col, row, _) in s.ball_stalls:
                locations[(col, row)] += 1
        print(f"  Ball stalls ≥5 turns: {total_stalls} total (longest {longest})")
        print(f"  Top 5 stall locations (offset col,row):")
        for loc, n in locations.most_common(5):
            print(f"    ({loc[0]},{loc[1]}): {n}")


async def main_async():
    parser = argparse.ArgumentParser(description="Ballgame fast-mode simulator")
    parser.add_argument("--home", default="heuristic", choices=list(AGENTS.keys()))
    parser.add_argument("--away", default="random", choices=list(AGENTS.keys()))
    parser.add_argument("--games", type=int, default=1, help="Number of games to run")
    parser.add_argument("--port", type=int, default=9900)
    parser.add_argument(
        "--rules",
        default=str(repo_root() / "rules" / "default.yaml"),
    )
    parser.add_argument(
        "--home-team",
        default=str(repo_root() / "teams" / "home.yaml"),
    )
    parser.add_argument(
        "--away-team",
        default=str(repo_root() / "teams" / "away.yaml"),
    )
    args = parser.parse_args()

    all_stats: list[GameStats] = []
    for i in range(1, args.games + 1):
        port = args.port + (i - 1)  # different port per game to avoid TIME_WAIT
        stats = await run_single_game(
            args.home,
            args.away,
            Path(args.rules),
            Path(args.home_team),
            Path(args.away_team),
            port,
        )
        all_stats.append(stats)
        print_game_summary(i, args.home, args.away, stats)

    if args.games > 1:
        print_aggregate(all_stats, args.home, args.away)


def main():
    asyncio.run(main_async())


if __name__ == "__main__":
    main()
