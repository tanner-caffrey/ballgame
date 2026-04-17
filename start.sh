#!/usr/bin/env bash
set -e
cd "$(dirname "$0")"

ENGINE_PORT=${ENGINE_PORT:-9876}
FRONTEND_PORT=${FRONTEND_PORT:-3000}
RULES=${RULES:-rules/default.yaml}
HOME_TEAM=${HOME_TEAM:-teams/home.yaml}
AWAY_TEAM=${AWAY_TEAM:-teams/away.yaml}

cleanup() {
    echo ""
    echo "Shutting down..."
    kill $ENGINE_PID $HOME_PID $AWAY_PID $FRONTEND_PID 2>/dev/null
    wait 2>/dev/null
    echo "Stopped."
}
trap cleanup INT TERM

# Activate venv if it exists
if [ -f .venv/bin/activate ]; then
    source .venv/bin/activate
fi

PYTHON=${PYTHON:-python3}

# Read agent type from team YAML
read_agent_type() {
    grep -m1 '^\s*type:' "$1" | sed 's/.*type:\s*//' | tr -d '"' | tr -d "'"
}

HOME_AGENT=$(read_agent_type "$HOME_TEAM")
AWAY_AGENT=$(read_agent_type "$AWAY_TEAM")
HOME_NAME=$(grep -m1 '^name:' "$HOME_TEAM" | sed 's/name:\s*//' | tr -d '"')
AWAY_NAME=$(grep -m1 '^name:' "$AWAY_TEAM" | sed 's/name:\s*//' | tr -d '"')

echo "=== BALLGAME ==="
echo ""
echo "  Home: $HOME_NAME ($HOME_AGENT)"
echo "  Away: $AWAY_NAME ($AWAY_AGENT)"
echo ""

# Build engine
echo "Building engine..."
(cd engine && cargo build --release 2>&1 | tail -1)
echo ""

# Start engine
echo "Starting engine on port $ENGINE_PORT..."
./engine/target/release/ballgame-engine "$RULES" "$HOME_TEAM" "$AWAY_TEAM" "$ENGINE_PORT" &
ENGINE_PID=$!
sleep 1

# Start agents
echo "Starting home team ($HOME_AGENT)..."
PYTHONPATH=agents $PYTHON -m ballgame_agents.cli \
    --team home --agent "$HOME_AGENT" --url "ws://localhost:$ENGINE_PORT" &
HOME_PID=$!

echo "Starting away team ($AWAY_AGENT)..."
PYTHONPATH=agents $PYTHON -m ballgame_agents.cli \
    --team away --agent "$AWAY_AGENT" --url "ws://localhost:$ENGINE_PORT" &
AWAY_PID=$!

# Start frontend
echo "Starting frontend on http://localhost:$FRONTEND_PORT ..."
$PYTHON -m http.server $FRONTEND_PORT --directory frontend --bind 0.0.0.0 &
FRONTEND_PID=$!

echo ""
echo "Game running!"
echo "  Engine:   ws://localhost:$ENGINE_PORT"
echo "  Watch:    http://localhost:$FRONTEND_PORT"
echo ""
echo "Swap teams:  HOME_TEAM=teams/home.yaml AWAY_TEAM=teams/away.yaml ./start.sh"
echo "Press Ctrl+C to stop."

wait
