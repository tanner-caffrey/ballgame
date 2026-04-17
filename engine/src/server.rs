use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc, Mutex, Notify};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

use crate::adapter::TeamAdapter;
use crate::game::Game;
use crate::roster::Roster;
use crate::rules::Rules;
use crate::state::{ClientMessage, PlayerAction, ServerMessage};

struct TeamSlot {
    actions: Vec<PlayerAction>,
    /// Set to true after actions arrive for the current turn; cleared at
    /// the start of each new turn. Used with `ready_notify` to implement
    /// fast-mode's "wait until both teams submit" behavior.
    ready: bool,
    /// Sends transformed state JSON to the connected agent (if any).
    agent_tx: Option<mpsc::Sender<String>>,
}

pub async fn run_server(
    rules: Rules,
    home_adapter: TeamAdapter,
    away_adapter: TeamAdapter,
    home_roster: Roster,
    away_roster: Roster,
    port: u16,
) {
    let listener = TcpListener::bind(format!("0.0.0.0:{}", port))
        .await
        .expect("Failed to bind");
    println!("Engine listening on port {}", port);
    println!("  Home: {} ({})", home_adapter.config.name, home_adapter.config.agent.agent_type);
    println!("  Away: {} ({})", away_adapter.config.name, away_adapter.config.agent.agent_type);

    // Broadcast channel for spectators (raw full state)
    let (spectator_tx, _) = broadcast::channel::<String>(64);

    let home_adapter = Arc::new(home_adapter);
    let away_adapter = Arc::new(away_adapter);

    let home_slot = Arc::new(Mutex::new(TeamSlot {
        actions: Vec::new(),
        ready: false,
        agent_tx: None,
    }));
    let away_slot = Arc::new(Mutex::new(TeamSlot {
        actions: Vec::new(),
        ready: false,
        agent_tx: None,
    }));

    // Per-team notifications: signaled when that team submits its actions.
    // The game loop waits on these in fast mode to advance as soon as
    // both teams are ready.
    let home_ready = Arc::new(Notify::new());
    let away_ready = Arc::new(Notify::new());

    let game = Arc::new(Mutex::new(Game::new(rules.clone(), home_roster, away_roster)));
    let teams_connected: Arc<Mutex<HashMap<String, bool>>> =
        Arc::new(Mutex::new(HashMap::new()));

    // Game loop (turn-based)
    let game_loop = {
        let game = game.clone();
        let spectator_tx = spectator_tx.clone();
        let home_slot = home_slot.clone();
        let away_slot = away_slot.clone();
        let home_adapter = home_adapter.clone();
        let away_adapter = away_adapter.clone();
        let teams_connected = teams_connected.clone();
        let home_ready = home_ready.clone();
        let away_ready = away_ready.clone();
        let turn_time = Duration::from_millis(rules.game.turn_time_ms);
        let action_timeout = Duration::from_millis(rules.game.action_timeout_ms);
        let fast_mode = rules.game.fast_mode;

        tokio::spawn(async move {
            println!("Waiting for both teams to connect...");
            loop {
                let tc = teams_connected.lock().await;
                if tc.get("home").copied().unwrap_or(false)
                    && tc.get("away").copied().unwrap_or(false)
                {
                    break;
                }
                drop(tc);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            println!("Both teams connected! Game starting!");

            loop {
                let turn_start = tokio::time::Instant::now();

                // Reset per-turn readiness flags before dispatching state
                {
                    let mut home = home_slot.lock().await;
                    home.ready = false;
                    let mut away = away_slot.lock().await;
                    away.ready = false;
                }

                // Get current state
                let state = {
                    let g = game.lock().await;
                    g.state.clone()
                };
                let raw_state_json =
                    serde_json::to_string(&ServerMessage::State(state)).unwrap();

                // Send transformed state to each team agent
                {
                    let home = home_slot.lock().await;
                    if let Some(ref tx) = home.agent_tx {
                        let transformed = home_adapter.transform_state(&raw_state_json);
                        let _ = tx.send(transformed).await;
                    }
                }
                {
                    let away = away_slot.lock().await;
                    if let Some(ref tx) = away.agent_tx {
                        let transformed = away_adapter.transform_state(&raw_state_json);
                        let _ = tx.send(transformed).await;
                    }
                }

                // Broadcast raw state to spectators
                let _ = spectator_tx.send(raw_state_json);

                // Wait for actions.
                // Normal mode: simple sleep for `action_timeout` (agents submit whenever).
                // Fast mode: wait until BOTH teams submit, or until `action_timeout` elapses
                // as a safety cap. We re-check readiness on each wake in case a
                // notification arrives after one team is already ready.
                if fast_mode {
                    let deadline = tokio::time::Instant::now() + action_timeout;
                    loop {
                        let (home_ok, away_ok) = {
                            let h = home_slot.lock().await;
                            let a = away_slot.lock().await;
                            (h.ready, a.ready)
                        };
                        if home_ok && away_ok {
                            break;
                        }
                        let now = tokio::time::Instant::now();
                        if now >= deadline {
                            break;
                        }
                        let remaining = deadline - now;
                        // Wait for either team's notify or the deadline, then re-check.
                        let _ = tokio::time::timeout(
                            remaining,
                            async {
                                tokio::select! {
                                    _ = home_ready.notified() => {}
                                    _ = away_ready.notified() => {}
                                }
                            },
                        )
                        .await;
                    }
                } else {
                    tokio::time::sleep(action_timeout).await;
                }

                // Collect and apply actions
                {
                    let mut g = game.lock().await;
                    let mut home = home_slot.lock().await;
                    let mut away = away_slot.lock().await;
                    g.set_actions("home", home.actions.drain(..).collect());
                    g.set_actions("away", away.actions.drain(..).collect());
                }

                // Resolve turn
                let (events, is_over) = {
                    let mut g = game.lock().await;
                    let events = g.tick();
                    (events, g.finished)
                };

                // Broadcast events to everyone
                for event in &events {
                    let event_json = serde_json::to_string(event).unwrap();
                    let _ = spectator_tx.send(event_json.clone());

                    // Also send events to team agents
                    let home = home_slot.lock().await;
                    if let Some(ref tx) = home.agent_tx {
                        let _ = tx.send(event_json.clone()).await;
                    }
                    drop(home);
                    let away = away_slot.lock().await;
                    if let Some(ref tx) = away.agent_tx {
                        let _ = tx.send(event_json.clone()).await;
                    }
                }

                if is_over {
                    let final_state = {
                        let g = game.lock().await;
                        g.state.clone()
                    };
                    let final_msg =
                        serde_json::to_string(&ServerMessage::State(final_state)).unwrap();
                    let _ = spectator_tx.send(final_msg);
                    println!("Game over!");
                    // In fast mode, exit immediately — no need to linger so spectators can watch.
                    let linger = if fast_mode {
                        Duration::from_millis(50)
                    } else {
                        Duration::from_secs(2)
                    };
                    tokio::time::sleep(linger).await;
                    break;
                }

                if !fast_mode {
                    let elapsed = turn_start.elapsed();
                    if elapsed < turn_time {
                        tokio::time::sleep(turn_time - elapsed).await;
                    }
                }
            }
        })
    };

    // Accept connections
    let accept_loop = {
        let spectator_tx = spectator_tx.clone();
        let home_slot = home_slot.clone();
        let away_slot = away_slot.clone();
        let home_adapter = home_adapter.clone();
        let away_adapter = away_adapter.clone();
        let teams_connected = teams_connected.clone();
        let home_ready = home_ready.clone();
        let away_ready = away_ready.clone();

        tokio::spawn(async move {
            loop {
                let (stream, addr) = match listener.accept().await {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("Accept error: {}", e);
                        continue;
                    }
                };
                println!("New connection from {}", addr);

                let spectator_rx = spectator_tx.subscribe();
                let home_slot = home_slot.clone();
                let away_slot = away_slot.clone();
                let home_adapter = home_adapter.clone();
                let away_adapter = away_adapter.clone();
                let teams_connected = teams_connected.clone();
                let home_ready = home_ready.clone();
                let away_ready = away_ready.clone();

                tokio::spawn(async move {
                    let ws_stream = match accept_async(stream).await {
                        Ok(ws) => ws,
                        Err(e) => {
                            eprintln!("WebSocket handshake error: {}", e);
                            return;
                        }
                    };

                    let (mut ws_tx, mut ws_rx) = ws_stream.split();
                    let team: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
                    // Per-team channel for this agent connection
                    let agent_rx: Arc<Mutex<Option<mpsc::Receiver<String>>>> =
                        Arc::new(Mutex::new(None));

                    // Wait for join/spectate message
                    if let Some(Ok(msg)) = ws_rx.next().await {
                        if let Message::Text(text) = msg {
                            let text_str: &str = text.as_ref();
                            if let Ok(client_msg) =
                                serde_json::from_str::<ClientMessage>(text_str)
                            {
                                match client_msg {
                                    ClientMessage::Join { team: t } => {
                                        // Look up team display name from adapter
                                        let display_name = match t.as_str() {
                                            "home" => home_adapter.config.name.clone(),
                                            "away" => away_adapter.config.name.clone(),
                                            _ => t.clone(),
                                        };
                                        println!(
                                            "{} joined as team '{}' ({})",
                                            addr, t, display_name
                                        );
                                        *team.lock().await = Some(t.clone());

                                        // Create per-team channel and register it in the slot
                                        let (agent_tx, rx) = mpsc::channel::<String>(64);
                                        *agent_rx.lock().await = Some(rx);

                                        match t.as_str() {
                                            "home" => {
                                                let mut slot = home_slot.lock().await;
                                                slot.agent_tx = Some(agent_tx);
                                            }
                                            "away" => {
                                                let mut slot = away_slot.lock().await;
                                                slot.agent_tx = Some(agent_tx);
                                            }
                                            _ => {}
                                        }

                                        let mut tc = teams_connected.lock().await;
                                        tc.insert(t.clone(), true);

                                        let welcome = ServerMessage::Welcome {
                                            your_team: Some(t),
                                            role: "player".to_string(),
                                        };
                                        let _ = ws_tx
                                            .send(Message::Text(
                                                serde_json::to_string(&welcome)
                                                    .unwrap()
                                                    .into(),
                                            ))
                                            .await;
                                    }
                                    ClientMessage::Spectate => {
                                        println!("{} joined as spectator", addr);
                                        let welcome = ServerMessage::Welcome {
                                            your_team: None,
                                            role: "spectator".to_string(),
                                        };
                                        let _ = ws_tx
                                            .send(Message::Text(
                                                serde_json::to_string(&welcome)
                                                    .unwrap()
                                                    .into(),
                                            ))
                                            .await;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    let is_agent = team.lock().await.is_some();

                    if is_agent {
                        // Agent: receives from per-team channel
                        let rx = agent_rx.lock().await.take();
                        if let Some(mut rx) = rx {
                            let send_task = tokio::spawn(async move {
                                while let Some(msg) = rx.recv().await {
                                    if ws_tx.send(Message::Text(msg.into())).await.is_err() {
                                        break;
                                    }
                                }
                            });

                            // Receive actions from agent, validate via adapter
                            let recv_task = {
                                let team = team.clone();
                                let home_slot = home_slot.clone();
                                let away_slot = away_slot.clone();
                                let home_adapter = home_adapter.clone();
                                let away_adapter = away_adapter.clone();
                                let home_ready = home_ready.clone();
                                let away_ready = away_ready.clone();
                                tokio::spawn(async move {
                                    while let Some(Ok(msg)) = ws_rx.next().await {
                                        if let Message::Text(text) = msg {
                                            let text_str: &str = text.as_ref();
                                            if let Ok(ClientMessage::Actions { actions }) =
                                                serde_json::from_str::<ClientMessage>(text_str)
                                            {
                                                let t = team.lock().await;
                                                if let Some(ref team_name) = *t {
                                                    let validated = match team_name.as_str() {
                                                        "home" => home_adapter
                                                            .validate_actions(actions),
                                                        "away" => away_adapter
                                                            .validate_actions(actions),
                                                        _ => actions,
                                                    };
                                                    let (slot, notify) = match team_name.as_str() {
                                                        "home" => (&home_slot, &home_ready),
                                                        "away" => (&away_slot, &away_ready),
                                                        _ => return,
                                                    };
                                                    {
                                                        let mut s = slot.lock().await;
                                                        s.actions = validated;
                                                        s.ready = true;
                                                    }
                                                    // Wake the game loop in fast mode.
                                                    notify.notify_waiters();
                                                }
                                            }
                                        }
                                    }
                                })
                            };

                            let _ = tokio::join!(send_task, recv_task);
                        }
                    } else {
                        // Spectator: receives from broadcast channel
                        let mut spectator_rx = spectator_rx;
                        let send_task = tokio::spawn(async move {
                            while let Ok(msg) = spectator_rx.recv().await {
                                if ws_tx.send(Message::Text(msg.into())).await.is_err() {
                                    break;
                                }
                            }
                        });
                        let recv_task = tokio::spawn(async move {
                            // Spectators don't send anything meaningful, just drain
                            while ws_rx.next().await.is_some() {}
                        });
                        let _ = tokio::join!(send_task, recv_task);
                    }

                    println!("Client {} disconnected", addr);
                });
            }
        })
    };

    let _ = tokio::join!(game_loop, accept_loop);
}
