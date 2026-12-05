//! WebSocket endpoints for the host screen and for players. These only
//! translate JSON messages into game commands; all game logic lives in
//! the game actor.

use crate::AppState;
use crate::game::{self, Cmd, Conn, HostAction, Outgoing};
use crate::quiz::{self, AnswerValue};
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use futures_util::stream::SplitStream;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum HostIn {
    Create { quiz: String },
    Resume { pin: String, token: String },
    Start,
    Next,
    Skip,
    Kick { player: u64 },
    End,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum PlayerIn {
    Join { pin: String, name: String },
    Rejoin { pin: String, token: String },
    Answer { index: usize, value: AnswerValue },
}

pub async fn host_ws(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |socket| host_conn(socket, state))
}

pub async fn player_ws(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |socket| player_conn(socket, state))
}

/// Splits the socket: a writer task forwards outgoing messages (and sends
/// periodic pings so dead phone connections are noticed); the caller reads.
fn start(
    socket: WebSocket,
    state: &AppState,
) -> (Conn, SplitStream<WebSocket>, tokio::task::JoinHandle<()>) {
    let (mut sink, stream) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Outgoing>();
    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(15));
        loop {
            let msg = tokio::select! {
                out = rx.recv() => match out {
                    Some(Outgoing::Text(s)) => Message::Text(s.into()),
                    Some(Outgoing::Close) | None => {
                        let _ = sink.send(Message::Close(None)).await;
                        break;
                    }
                },
                _ = ping.tick() => Message::Ping(Default::default()),
            };
            if sink.send(msg).await.is_err() {
                break;
            }
        }
    });
    let id = state.next_conn_id.fetch_add(1, Ordering::Relaxed);
    (Conn { id, tx }, stream, writer)
}

fn send_error(conn: &Conn, message: &str) {
    let _ = conn.tx.send(Outgoing::Text(
        json!({"type": "error", "message": message}).to_string(),
    ));
}

/// Reads the next text message, skipping pings/binary. `None` when the socket closes.
async fn next_text(stream: &mut SplitStream<WebSocket>) -> Option<String> {
    while let Some(Ok(msg)) = stream.next().await {
        match msg {
            Message::Text(t) => return Some(t.to_string()),
            Message::Close(_) => return None,
            _ => {}
        }
    }
    None
}

fn find_game(state: &AppState, pin: &str) -> Option<mpsc::UnboundedSender<Cmd>> {
    state.games.lock().unwrap().get(pin.trim()).cloned()
}

async fn host_conn(socket: WebSocket, state: Arc<AppState>) {
    let (conn, mut stream, writer) = start(socket, &state);
    let mut game: Option<mpsc::UnboundedSender<Cmd>> = None;

    while let Some(text) = next_text(&mut stream).await {
        let Ok(msg) = serde_json::from_str::<HostIn>(&text) else {
            send_error(&conn, "Malformed message.");
            continue;
        };
        let action = match msg {
            HostIn::Create { quiz: id } => {
                let quiz = match quiz::load(&state.quiz_dir, &id) {
                    Ok(q) => q,
                    Err(e) => {
                        send_error(&conn, &format!("Cannot load quiz: {e}"));
                        continue;
                    }
                };
                let backgrounds = state.backgrounds(&quiz);
                let (pin, token, tx) = game::spawn(state.clone(), quiz, backgrounds);
                println!("Game {pin} created from quiz '{id}'");
                if let Some(old) = game.replace(tx) {
                    let _ = old.send(Cmd::Disconnect { conn_id: conn.id });
                }
                let _ = conn.tx.send(Outgoing::Text(
                    json!({"type": "hosting", "pin": pin, "token": token}).to_string(),
                ));
                attach_host(&game, &conn, token).await;
                continue;
            }
            HostIn::Resume { pin, token } => {
                let Some(tx) = find_game(&state, &pin) else {
                    let _ = conn
                        .tx
                        .send(Outgoing::Text(json!({"type": "resume_failed"}).to_string()));
                    continue;
                };
                let found = Some(tx);
                if attach_host(&found, &conn, token).await {
                    game = found;
                } else {
                    let _ = conn
                        .tx
                        .send(Outgoing::Text(json!({"type": "resume_failed"}).to_string()));
                }
                continue;
            }
            HostIn::Start => HostAction::Start,
            HostIn::Next => HostAction::Next,
            HostIn::Skip => HostAction::Skip,
            HostIn::Kick { player } => HostAction::Kick(player),
            HostIn::End => HostAction::End,
        };
        if let Some(g) = &game {
            let _ = g.send(Cmd::Host {
                conn_id: conn.id,
                action,
            });
        }
    }

    if let Some(g) = game {
        let _ = g.send(Cmd::Disconnect { conn_id: conn.id });
    }
    writer.abort();
}

async fn attach_host(
    game: &Option<mpsc::UnboundedSender<Cmd>>,
    conn: &Conn,
    token: String,
) -> bool {
    let Some(g) = game else { return false };
    let (reply, rx) = oneshot::channel();
    if g.send(Cmd::AttachHost {
        token,
        conn: conn.clone(),
        reply,
    })
    .is_err()
    {
        return false;
    }
    rx.await.unwrap_or(false)
}

async fn player_conn(socket: WebSocket, state: Arc<AppState>) {
    let (conn, mut stream, writer) = start(socket, &state);
    let mut game: Option<mpsc::UnboundedSender<Cmd>> = None;

    while let Some(text) = next_text(&mut stream).await {
        let Ok(msg) = serde_json::from_str::<PlayerIn>(&text) else {
            send_error(&conn, "Malformed message.");
            continue;
        };
        if game.is_some() && !matches!(msg, PlayerIn::Answer { .. }) {
            send_error(&conn, "Already joined.");
            continue;
        }
        match msg {
            PlayerIn::Join { pin, name } => {
                let Some(tx) = find_game(&state, &pin) else {
                    send_error(&conn, "No game found with that PIN.");
                    continue;
                };
                let (reply, rx) = oneshot::channel();
                let _ = tx.send(Cmd::Join {
                    name,
                    conn: conn.clone(),
                    reply,
                });
                match rx.await {
                    Ok(Ok(())) => game = Some(tx),
                    Ok(Err(e)) => send_error(&conn, &e),
                    Err(_) => send_error(&conn, "That game has ended."),
                }
            }
            PlayerIn::Rejoin { pin, token } => {
                let Some(tx) = find_game(&state, &pin) else {
                    let _ = conn
                        .tx
                        .send(Outgoing::Text(json!({"type": "rejoin_failed"}).to_string()));
                    continue;
                };
                let (reply, rx) = oneshot::channel();
                let _ = tx.send(Cmd::Rejoin {
                    token,
                    conn: conn.clone(),
                    reply,
                });
                match rx.await {
                    Ok(Ok(())) => game = Some(tx),
                    _ => {
                        let _ = conn
                            .tx
                            .send(Outgoing::Text(json!({"type": "rejoin_failed"}).to_string()));
                    }
                }
            }
            PlayerIn::Answer { index, value } => {
                if let Some(g) = &game {
                    let _ = g.send(Cmd::Answer {
                        conn_id: conn.id,
                        index,
                        value,
                    });
                }
            }
        }
    }

    if let Some(g) = game {
        let _ = g.send(Cmd::Disconnect { conn_id: conn.id });
    }
    writer.abort();
}
