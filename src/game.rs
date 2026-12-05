//! One running game. Each game is an actor: a tokio task that owns all of
//! the game's state and handles commands from WebSocket connections one at
//! a time, so there are no locks around game state and timers are simple.

use crate::AppState;
use crate::quiz::{AnswerValue, Kind, Quiz, SHIP_PARTS, parts_for_question};
use rand::seq::SliceRandom;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Duration, Instant, sleep_until};

/// "Get ready" pause between showing a question and accepting answers.
const PREVIEW: Duration = Duration::from_secs(4);
const MAX_NAME_CHARS: usize = 20;
const MAX_PLAYERS: usize = 200;
/// Games without a connected host, or finished games, are dropped after this.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const STREAK_STEP: u32 = 100;
const STREAK_MAX: u32 = 500;

pub enum Outgoing {
    Text(String),
    Close,
}

#[derive(Clone)]
pub struct Conn {
    pub id: u64,
    pub tx: mpsc::UnboundedSender<Outgoing>,
}

impl Conn {
    fn send(&self, msg: &Value) {
        let _ = self.tx.send(Outgoing::Text(msg.to_string()));
    }
    fn close(&self) {
        let _ = self.tx.send(Outgoing::Close);
    }
}

pub enum HostAction {
    Start,
    Next,
    Skip,
    Kick(u64),
    End,
}

pub enum Cmd {
    AttachHost {
        token: String,
        conn: Conn,
        reply: oneshot::Sender<bool>,
    },
    Host {
        conn_id: u64,
        action: HostAction,
    },
    Join {
        name: String,
        conn: Conn,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Rejoin {
        token: String,
        conn: Conn,
        reply: oneshot::Sender<Result<(), String>>,
    },
    Answer {
        conn_id: u64,
        index: usize,
        value: AnswerValue,
    },
    Disconnect {
        conn_id: u64,
    },
    ResultsCsv {
        token: String,
        reply: oneshot::Sender<Option<String>>,
    },
}

/// Background image URLs, already resolved against the assets directory.
#[derive(Default)]
pub struct Backgrounds {
    pub lobby: Option<String>,
    pub finale: Option<String>,
    pub questions: Vec<Option<String>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Lobby,
    Preview(usize),
    Answering(usize),
    Reveal(usize),
    Leaderboard(usize),
    Finished,
}

#[derive(Clone, Copy)]
struct QResult {
    correct: bool,
    points: u32,
}

struct Submitted {
    value: AnswerValue,
    elapsed: Duration,
}

struct Player {
    id: u64,
    token: String,
    name: String,
    conn: Option<Conn>,
    score: u32,
    streak: u32,
    /// One entry per question; `None` = not answered (or joined later).
    results: Vec<Option<QResult>>,
    current: Option<Submitted>,
}

pub struct Game {
    pin: String,
    host_token: String,
    join_url: String,
    quiz: Quiz,
    backgrounds: Backgrounds,
    host: Option<Conn>,
    idle_since: Option<Instant>,
    players: Vec<Player>,
    next_player_id: u64,
    phase: Phase,
    deadline: Option<Instant>,
    answering_started: Instant,
    /// Display order of the current ordering question's items.
    shuffle: Vec<usize>,
}

pub fn random_token() -> String {
    let bytes: [u8; 16] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Registers a new game and starts its actor. Returns (pin, host token, sender).
pub fn spawn(
    state: Arc<AppState>,
    quiz: Quiz,
    backgrounds: Backgrounds,
) -> (String, String, mpsc::UnboundedSender<Cmd>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let pin = {
        let mut games = state.games.lock().unwrap();
        let pin = loop {
            let pin = format!("{:06}", rand::random_range(100_000..1_000_000u32));
            if !games.contains_key(&pin) {
                break pin;
            }
        };
        games.insert(pin.clone(), tx.clone());
        pin
    };
    let host_token = random_token();
    let game = Game {
        join_url: format!("{}/?pin={pin}", state.base_url),
        pin: pin.clone(),
        host_token: host_token.clone(),
        quiz,
        backgrounds,
        host: None,
        idle_since: Some(Instant::now()),
        players: Vec::new(),
        next_player_id: 1,
        phase: Phase::Lobby,
        deadline: None,
        answering_started: Instant::now(),
        shuffle: Vec::new(),
    };
    tokio::spawn(game.run(rx, state));
    (pin, host_token, tx)
}

impl Game {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Cmd>, state: Arc<AppState>) {
        let mut housekeeping = tokio::time::interval(Duration::from_secs(60));
        loop {
            let deadline = self.deadline;
            tokio::select! {
                cmd = rx.recv() => match cmd {
                    Some(cmd) => self.handle(cmd),
                    None => break,
                },
                _ = async { sleep_until(deadline.unwrap()).await }, if deadline.is_some() => {
                    self.deadline = None;
                    self.on_deadline();
                }
                _ = housekeeping.tick() => {
                    if self.idle_since.is_some_and(|t| t.elapsed() > IDLE_TIMEOUT) {
                        break;
                    }
                }
            }
        }
        for p in &self.players {
            if let Some(c) = &p.conn {
                c.send(&json!({"type": "closed"}));
                c.close();
            }
        }
        state.games.lock().unwrap().remove(&self.pin);
        println!("Game {} closed", self.pin);
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::AttachHost { token, conn, reply } => {
                let ok = token == self.host_token;
                if ok {
                    if let Some(old) = self.host.replace(conn) {
                        // Tell the old window to stop reconnecting, or two
                        // windows would keep taking the game from each other.
                        old.send(&json!({"type": "replaced"}));
                        old.close();
                    }
                    self.update_idle();
                    self.send_host_state();
                }
                let _ = reply.send(ok);
            }
            Cmd::Host { conn_id, action } => {
                if self.host.as_ref().is_some_and(|h| h.id == conn_id) {
                    self.host_action(action);
                }
            }
            Cmd::Join { name, conn, reply } => {
                let result = self.join(name, conn);
                let _ = reply.send(result);
            }
            Cmd::Rejoin { token, conn, reply } => {
                let result = self.rejoin(&token, conn);
                let _ = reply.send(result);
            }
            Cmd::Answer {
                conn_id,
                index,
                value,
            } => self.answer(conn_id, index, value),
            Cmd::Disconnect { conn_id } => self.disconnect(conn_id),
            Cmd::ResultsCsv { token, reply } => {
                let _ = reply.send((token == self.host_token).then(|| self.results_csv()));
            }
        }
    }

    // ---------- Host actions & phase transitions ----------

    fn host_action(&mut self, action: HostAction) {
        match (action, self.phase) {
            (HostAction::Start, Phase::Lobby) if !self.players.is_empty() => self.start_question(0),
            (HostAction::Next | HostAction::Skip, Phase::Preview(i)) => self.begin_answering(i),
            (HostAction::Skip, Phase::Answering(i)) => self.end_question(i),
            (HostAction::Next, Phase::Reveal(i)) => {
                if i + 1 == self.quiz.questions.len() {
                    self.finish();
                } else {
                    self.phase = Phase::Leaderboard(i);
                    self.broadcast_state();
                }
            }
            (HostAction::Next, Phase::Leaderboard(i)) => self.start_question(i + 1),
            (HostAction::Kick(id), _) => self.kick(id),
            (HostAction::End, phase) if phase != Phase::Finished => self.finish(),
            _ => {}
        }
    }

    fn on_deadline(&mut self) {
        match self.phase {
            Phase::Preview(i) => self.begin_answering(i),
            Phase::Answering(i) => self.end_question(i),
            _ => {}
        }
    }

    fn start_question(&mut self, i: usize) {
        for p in &mut self.players {
            p.current = None;
        }
        self.shuffle.clear();
        if let Kind::Order { items } = &self.quiz.questions[i].kind {
            let mut order: Vec<usize> = (0..items.len()).collect();
            // Never show the items already in the right order.
            while order.iter().copied().eq(0..items.len()) {
                order.shuffle(&mut rand::rng());
            }
            self.shuffle = order;
        }
        self.phase = Phase::Preview(i);
        self.deadline = Some(Instant::now() + PREVIEW);
        self.broadcast_state();
    }

    fn begin_answering(&mut self, i: usize) {
        let limit = Duration::from_secs(self.quiz.questions[i].time_secs.into());
        self.phase = Phase::Answering(i);
        self.answering_started = Instant::now();
        self.deadline = Some(self.answering_started + limit);
        self.broadcast_state();
    }

    fn end_question(&mut self, i: usize) {
        self.deadline = None;
        let q = &self.quiz.questions[i];
        let limit = Duration::from_secs(q.time_secs.into());
        for p in &mut self.players {
            let Some(sub) = &p.current else {
                p.streak = 0;
                continue;
            };
            let correct = q.check(&sub.value).unwrap_or(false);
            let mut points = 0;
            if correct {
                p.streak += 1;
                if q.points > 0 {
                    // Full points for an instant answer, half at the buzzer.
                    let frac = sub.elapsed.min(limit).as_secs_f64() / limit.as_secs_f64();
                    points = (q.points as f64 * (1.0 - frac / 2.0)).round() as u32;
                    points += ((p.streak - 1) * STREAK_STEP).min(STREAK_MAX);
                }
            } else {
                p.streak = 0;
            }
            p.score += points;
            p.results[i] = Some(QResult { correct, points });
        }
        self.phase = Phase::Reveal(i);
        self.broadcast_state();
    }

    fn finish(&mut self) {
        self.deadline = None;
        self.phase = Phase::Finished;
        self.update_idle();
        self.broadcast_state();
    }

    // ---------- Players ----------

    fn join(&mut self, name: String, conn: Conn) -> Result<(), String> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return Err("Please enter a nickname.".into());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!(
                "Nicknames can be at most {MAX_NAME_CHARS} characters."
            ));
        }
        if self.phase == Phase::Finished {
            return Err("This game has already ended.".into());
        }
        if self.players.len() >= MAX_PLAYERS {
            return Err("This game is full.".into());
        }
        if self
            .players
            .iter()
            .any(|p| p.name.to_lowercase() == name.to_lowercase())
        {
            return Err("That nickname is taken. Try another one.".into());
        }
        let id = self.next_player_id;
        self.next_player_id += 1;
        let player = Player {
            id,
            token: random_token(),
            name,
            conn: Some(conn),
            score: 0,
            streak: 0,
            results: vec![None; self.quiz.questions.len()],
            current: None,
        };
        self.players.push(player);
        self.after_attach(self.players.len() - 1);
        Ok(())
    }

    fn rejoin(&mut self, token: &str, conn: Conn) -> Result<(), String> {
        let idx = self
            .players
            .iter()
            .position(|p| p.token == token)
            .ok_or("Your session has expired. Please join again.")?;
        if let Some(old) = self.players[idx].conn.replace(conn) {
            old.send(&json!({"type": "replaced"}));
            old.close();
        }
        self.after_attach(idx);
        Ok(())
    }

    fn after_attach(&mut self, idx: usize) {
        let p = &self.players[idx];
        let conn = p.conn.as_ref().unwrap();
        conn.send(&json!({"type": "joined", "pin": self.pin, "token": p.token, "name": p.name}));
        conn.send(&self.player_state(p));
        self.send_host_players();
    }

    fn kick(&mut self, id: u64) {
        let Some(idx) = self.players.iter().position(|p| p.id == id) else {
            return;
        };
        let p = self.players.remove(idx);
        if let Some(c) = p.conn {
            c.send(&json!({"type": "kicked"}));
            c.close();
        }
        self.send_host_players();
        self.end_if_all_answered();
    }

    fn disconnect(&mut self, conn_id: u64) {
        if self.host.as_ref().is_some_and(|h| h.id == conn_id) {
            self.host = None;
            self.update_idle();
            return;
        }
        if let Some(p) = self
            .players
            .iter_mut()
            .find(|p| p.conn.as_ref().is_some_and(|c| c.id == conn_id))
        {
            p.conn = None;
            self.send_host_players();
            self.end_if_all_answered();
        }
    }

    fn answer(&mut self, conn_id: u64, index: usize, value: AnswerValue) {
        let Phase::Answering(i) = self.phase else {
            return;
        };
        if index != i {
            return;
        }
        let question = &self.quiz.questions[i];
        let Some(p) = self
            .players
            .iter_mut()
            .find(|p| p.conn.as_ref().is_some_and(|c| c.id == conn_id))
        else {
            return;
        };
        if p.current.is_some() || question.check(&value).is_none() {
            return;
        }
        p.current = Some(Submitted {
            value,
            elapsed: self.answering_started.elapsed(),
        });
        let p = &self
            .players
            .iter()
            .find(|p| p.conn.as_ref().is_some_and(|c| c.id == conn_id))
            .unwrap();
        p.conn.as_ref().unwrap().send(&self.player_state(p));
        self.send_host_progress();
        self.end_if_all_answered();
    }

    fn end_if_all_answered(&mut self) {
        let Phase::Answering(i) = self.phase else {
            return;
        };
        let mut connected = self.players.iter().filter(|p| p.conn.is_some()).peekable();
        if connected.peek().is_some() && connected.all(|p| p.current.is_some()) {
            self.end_question(i);
        }
    }

    fn update_idle(&mut self) {
        self.idle_since = if self.host.is_none() || self.phase == Phase::Finished {
            Some(self.idle_since.unwrap_or_else(Instant::now))
        } else {
            None
        };
    }

    // ---------- Standings & ship ----------

    /// Player indices sorted by score, with competition ranks (1, 2, 2, 4).
    fn standings(&self) -> Vec<(usize, usize)> {
        let mut idx: Vec<usize> = (0..self.players.len()).collect();
        idx.sort_by(|&a, &b| {
            self.players[b]
                .score
                .cmp(&self.players[a].score)
                .then_with(|| self.players[a].id.cmp(&self.players[b].id))
        });
        let mut out: Vec<(usize, usize)> = Vec::with_capacity(idx.len());
        for (pos, &i) in idx.iter().enumerate() {
            let rank = if pos > 0 && self.players[i].score == self.players[idx[pos - 1]].score {
                out[pos - 1].1
            } else {
                pos + 1
            };
            out.push((i, rank));
        }
        out
    }

    /// Questions whose results have been revealed.
    fn completed_questions(&self) -> usize {
        match self.phase {
            Phase::Lobby => 0,
            Phase::Preview(i) | Phase::Answering(i) => i,
            Phase::Reveal(i) | Phase::Leaderboard(i) => i + 1,
            Phase::Finished => self.quiz.questions.len(),
        }
    }

    /// The crew ship on the host screen: a part is built once its question is done.
    fn crew_ship(&self) -> Value {
        let n = self.quiz.questions.len();
        let mut built = vec![false; SHIP_PARTS.len()];
        for i in 0..self.completed_questions() {
            parts_for_question(i, n).for_each(|p| built[p] = true);
        }
        json!({ "built": built, "new": self.new_parts() })
    }

    /// A player's own ship: a part is built if they answered one of its questions right.
    fn player_ship(&self, p: &Player) -> Value {
        let n = self.quiz.questions.len();
        let mut built = vec![false; SHIP_PARTS.len()];
        for (i, r) in p.results.iter().enumerate() {
            if r.is_some_and(|r| r.correct) {
                parts_for_question(i, n).for_each(|p| built[p] = true);
            }
        }
        json!({ "built": built, "new": self.new_parts() })
    }

    fn new_parts(&self) -> Vec<usize> {
        match self.phase {
            Phase::Reveal(i) => parts_for_question(i, self.quiz.questions.len()).collect(),
            _ => Vec::new(),
        }
    }

    fn part_label(&self, i: usize) -> String {
        let q = &self.quiz.questions[i];
        q.part.clone().unwrap_or_else(|| {
            parts_for_question(i, self.quiz.questions.len())
                .map(|p| SHIP_PARTS[p])
                .collect::<Vec<_>>()
                .join(" + ")
        })
    }

    // ---------- Messages ----------

    fn background(&self) -> Option<&String> {
        match self.phase {
            Phase::Lobby => self.backgrounds.lobby.as_ref(),
            Phase::Finished => self.backgrounds.finale.as_ref(),
            Phase::Preview(i) | Phase::Answering(i) | Phase::Reveal(i) | Phase::Leaderboard(i) => {
                self.backgrounds.questions[i].as_ref()
            }
        }
    }

    fn remaining_ms(&self) -> u64 {
        self.deadline.map_or(0, |d| {
            d.saturating_duration_since(Instant::now()).as_millis() as u64
        })
    }

    /// The question as shown while answering (no correct answers included).
    fn question_view(&self, i: usize) -> Value {
        let q = &self.quiz.questions[i];
        let mut v = json!({
            "index": i,
            "total": self.quiz.questions.len(),
            "text": q.text,
            "type": q.kind.type_name(),
            "time": q.time_secs,
            "points": q.points,
            "part": self.part_label(i),
            "parts": parts_for_question(i, self.quiz.questions.len()).collect::<Vec<_>>(),
        });
        match &q.kind {
            Kind::Choice { options, .. } => v["options"] = json!(options),
            Kind::Order { items } => {
                v["items"] = self
                    .shuffle
                    .iter()
                    .map(|&id| json!({"id": id, "text": items[id]}))
                    .collect();
            }
            Kind::Text { .. } => {}
        }
        v
    }

    fn reveal_view(&self, i: usize) -> Value {
        let q = &self.quiz.questions[i];
        let answered: Vec<&Submitted> = self
            .players
            .iter()
            .filter_map(|p| p.current.as_ref())
            .collect();
        let correct_count = self
            .players
            .iter()
            .filter(|p| p.results[i].is_some_and(|r| r.correct))
            .count();
        let mut v = json!({
            "answered": answered.len(),
            "correct_count": correct_count,
            "player_count": self.players.len(),
            "correct_text": q.correct_answer_text(),
        });
        match &q.kind {
            Kind::Choice {
                options, correct, ..
            } => {
                let mut counts = vec![0usize; options.len()];
                for s in &answered {
                    match &s.value {
                        AnswerValue::Index(c) => counts[*c] += 1,
                        AnswerValue::List(cs) => cs.iter().for_each(|c| counts[*c] += 1),
                        AnswerValue::Text(_) => {}
                    }
                }
                v["counts"] = json!(counts);
                v["correct"] = json!(correct);
            }
            Kind::Text { accept } => {
                let mut tally: HashMap<String, usize> = HashMap::new();
                for s in &answered {
                    if let AnswerValue::Text(t) = &s.value {
                        *tally.entry(crate::quiz::normalize(t)).or_default() += 1;
                    }
                }
                let accepted: Vec<String> =
                    accept.iter().map(|a| crate::quiz::normalize(a)).collect();
                let mut top: Vec<(String, usize)> = tally.into_iter().collect();
                top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                v["top"] = top
                    .into_iter()
                    .take(8)
                    .map(|(t, n)| json!({"text": t, "count": n, "correct": accepted.contains(&t)}))
                    .collect();
                v["accept"] = json!(accept);
            }
            Kind::Order { items } => v["order"] = json!(items),
        }
        v
    }

    fn leaderboard(&self, limit: usize) -> Value {
        let last = match self.phase {
            Phase::Reveal(i) | Phase::Leaderboard(i) => Some(i),
            _ => None,
        };
        self.standings()
            .into_iter()
            .take(limit)
            .map(|(i, rank)| {
                let p = &self.players[i];
                let gained = last.and_then(|q| p.results[q]).map_or(0, |r| r.points);
                json!({"rank": rank, "name": p.name, "score": p.score, "gained": gained, "streak": p.streak})
            })
            .collect()
    }

    fn players_json(&self) -> Value {
        self.players
            .iter()
            .map(|p| json!({"id": p.id, "name": p.name, "connected": p.conn.is_some()}))
            .collect()
    }

    fn host_state(&self) -> Value {
        let mut v = json!({
            "type": "state",
            "pin": self.pin,
            "join_url": self.join_url,
            "quiz_title": self.quiz.title,
            "question_count": self.quiz.questions.len(),
            "players": self.players_json(),
            "background": self.background(),
            "ship": self.crew_ship(),
            "remaining_ms": self.remaining_ms(),
        });
        match self.phase {
            Phase::Lobby => v["phase"] = json!("lobby"),
            Phase::Preview(i) => {
                v["phase"] = json!("preview");
                v["question"] = self.question_view(i);
            }
            Phase::Answering(i) => {
                v["phase"] = json!("answering");
                v["question"] = self.question_view(i);
                v["answered"] = json!(self.players.iter().filter(|p| p.current.is_some()).count());
            }
            Phase::Reveal(i) => {
                v["phase"] = json!("reveal");
                v["question"] = self.question_view(i);
                v["reveal"] = self.reveal_view(i);
            }
            Phase::Leaderboard(i) => {
                v["phase"] = json!("leaderboard");
                v["question"] = self.question_view(i);
                v["leaderboard"] = self.leaderboard(5);
            }
            Phase::Finished => {
                v["phase"] = json!("finished");
                v["leaderboard"] = self.leaderboard(10);
            }
        }
        v
    }

    fn player_state(&self, p: &Player) -> Value {
        let standings = self.standings();
        let pos = standings
            .iter()
            .position(|&(i, _)| self.players[i].id == p.id);
        let rank = pos.map(|pos| standings[pos].1);
        let mut v = json!({
            "type": "state",
            "name": p.name,
            "score": p.score,
            "rank": rank,
            "player_count": self.players.len(),
            "quiz_title": self.quiz.title,
            "background": self.background(),
            "ship": self.player_ship(p),
            "remaining_ms": self.remaining_ms(),
        });
        match self.phase {
            Phase::Lobby => v["phase"] = json!("lobby"),
            Phase::Preview(i) => {
                v["phase"] = json!("preview");
                v["question"] = self.question_view(i);
            }
            Phase::Answering(i) => {
                v["phase"] = json!("answering");
                v["question"] = self.question_view(i);
                v["answered"] = json!(p.current.is_some());
            }
            Phase::Reveal(i) => {
                v["phase"] = json!("reveal");
                v["question"] = self.question_view(i);
                let r = p.results[i];
                v["result"] = json!({
                    "answered": r.is_some(),
                    "correct": r.is_some_and(|r| r.correct),
                    "points": r.map_or(0, |r| r.points),
                    "streak": p.streak,
                    "correct_text": self.quiz.questions[i].correct_answer_text(),
                });
            }
            Phase::Leaderboard(_) => {
                v["phase"] = json!("leaderboard");
                // The player directly ahead, to show the gap.
                if let Some(pos) = pos.filter(|&pos| pos > 0) {
                    let ahead = &self.players[standings[pos - 1].0];
                    v["ahead"] = json!({"name": ahead.name, "gap": ahead.score - p.score});
                }
            }
            Phase::Finished => {
                v["phase"] = json!("finished");
                v["correct_count"] = json!(
                    p.results
                        .iter()
                        .filter(|r| r.is_some_and(|r| r.correct))
                        .count()
                );
                v["question_count"] = json!(self.quiz.questions.len());
            }
        }
        v
    }

    fn send_host_state(&self) {
        if let Some(h) = &self.host {
            h.send(&self.host_state());
        }
    }

    fn send_host_players(&self) {
        if let Some(h) = &self.host {
            h.send(&json!({"type": "players", "players": self.players_json()}));
        }
        self.send_host_progress();
    }

    fn send_host_progress(&self) {
        if let (Some(h), Phase::Answering(_)) = (&self.host, self.phase) {
            let answered = self.players.iter().filter(|p| p.current.is_some()).count();
            h.send(&json!({"type": "progress", "answered": answered, "player_count": self.players.len()}));
        }
    }

    fn broadcast_state(&self) {
        self.send_host_state();
        for p in &self.players {
            if let Some(c) = &p.conn {
                c.send(&self.player_state(p));
            }
        }
    }

    fn results_csv(&self) -> String {
        fn field(s: &str) -> String {
            // Quote, and defuse spreadsheet formulas in player names.
            let s = if s.starts_with(['=', '+', '-', '@']) {
                format!("'{s}")
            } else {
                s.to_string()
            };
            format!("\"{}\"", s.replace('"', "\"\""))
        }
        let n = self.quiz.questions.len();
        let mut out = String::from("Rank,Name,Score,Correct");
        for i in 1..=n {
            out.push_str(&format!(",Q{i}"));
        }
        out.push_str("\r\n");
        for (i, rank) in self.standings() {
            let p = &self.players[i];
            let correct = p
                .results
                .iter()
                .filter(|r| r.is_some_and(|r| r.correct))
                .count();
            out.push_str(&format!("{rank},{},{},{correct}", field(&p.name), p.score));
            for r in &p.results {
                match r {
                    Some(r) => out.push_str(&format!(",{}", r.points)),
                    None => out.push(','),
                }
            }
            out.push_str("\r\n");
        }
        out
    }
}
