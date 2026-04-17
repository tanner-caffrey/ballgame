import asyncio
import json
import websockets
from .base import Agent, GameState, Hex


async def run_agent(agent: Agent, team: str, url: str = "ws://localhost:9876"):
    print(f"[{team}] Connecting to {url}...")

    async with websockets.connect(url) as ws:
        await ws.send(json.dumps({"type": "join", "team": team}))
        print(f"[{team}] Joined as {team}")

        async for raw in ws:
            msg = json.loads(raw)
            msg_type = msg.get("type")

            if msg_type == "state":
                state = GameState.from_dict(msg)
                actions = agent.decide(state, team)
                await ws.send(json.dumps({"type": "actions", "actions": actions}))

            elif msg_type == "goal":
                agent.on_goal(msg["team"], msg["scorer"], msg["turn"])
                print(f"[{team}] GOAL by {msg['scorer']} for {msg['team']}!")

            elif msg_type == "kick_rejected":
                agent.on_kick_rejected(
                    msg["player_id"], msg.get("reason", "unknown"), msg.get("turn", 0)
                )

            elif msg_type == "ball_collected":
                at = Hex(**msg["at"])
                agent.on_ball_collected(msg["player_id"], at, msg.get("turn", 0))

            elif msg_type == "ball_deflected":
                at = Hex(**msg["at"])
                agent.on_ball_deflected(msg["player_id"], at, msg.get("turn", 0))

            elif msg_type == "ball_bounced":
                at = Hex(**msg["at"])
                agent.on_ball_bounced(
                    at, msg.get("new_direction", "e"), msg.get("turn", 0)
                )

            elif msg_type == "game_over":
                agent.on_game_over(msg.get("winner"), msg.get("score", {}))
                print(f"[{team}] Game over! Winner: {msg.get('winner', 'draw')}")
                break

            elif msg_type == "welcome":
                print(f"[{team}] Welcome: role={msg.get('role')}")


def start_agent(agent: Agent, team: str, url: str = "ws://localhost:9876"):
    asyncio.run(run_agent(agent, team, url))
