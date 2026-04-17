import argparse
from .client import start_agent
from .random_agent import RandomAgent
from .heuristic_agent import HeuristicAgent

AGENTS = {
    "random": RandomAgent,
    "heuristic": HeuristicAgent,
}


def main():
    parser = argparse.ArgumentParser(description="Ballgame agent runner")
    parser.add_argument("--team", required=True, choices=["home", "away"])
    parser.add_argument("--agent", default="random", choices=list(AGENTS.keys()))
    parser.add_argument("--url", default="ws://localhost:9876")
    args = parser.parse_args()

    agent_cls = AGENTS[args.agent]
    agent = agent_cls()
    print(f"Starting {args.agent} agent for team {args.team}")
    start_agent(agent, args.team, args.url)


if __name__ == "__main__":
    main()
