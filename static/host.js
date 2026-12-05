// Host screen: picks a quiz, shows the lobby, questions, reveals and the launch.
"use strict";

const app = $("#app");
let S = null; // last state from the server
let session = JSON.parse(localStorage.getItem("qb_host") || "null");
let countdown = null;
let stars = null;
let primary = null; // action for Space / Enter

const socket = new Socket("/ws/host", {
  onOpen() {
    if (session) socket.send({ type: "resume", pin: session.pin, token: session.token });
    else showPicker();
  },
  onStatus(ok) {
    $("#conn").classList.toggle("hidden", ok);
  },
  onMessage(msg) {
    switch (msg.type) {
      case "hosting":
        session = { pin: msg.pin, token: msg.token };
        localStorage.setItem("qb_host", JSON.stringify(session));
        break;
      case "resume_failed":
        clearSession();
        showPicker();
        break;
      case "state":
        S = msg;
        render();
        break;
      case "players":
        if (!S) break;
        S.players = msg.players;
        updatePlayers();
        break;
      case "progress":
        if (!S) break;
        S.answered = msg.answered;
        updateProgress(msg.answered, msg.player_count);
        break;
      case "replaced":
        socket.stop();
        countdown?.stop();
        primary = null;
        mount(app,
          el("div", { class: "panel stack center", style: "max-width:560px;margin:auto" },
            el("p", { class: "big-status", style: "font-size:1.6rem" }, "This game is now being run from another window."),
            el("button", { class: "btn", onclick: () => socket.start() }, "Run it from here")));
        break;
      case "error":
        toast(msg.message);
        break;
    }
  },
});

document.addEventListener("keydown", (e) => {
  if ((e.key === " " || e.key === "Enter") && primary && !["INPUT", "BUTTON"].includes(e.target.tagName)) {
    e.preventDefault();
    primary();
  }
});

function clearSession() {
  session = null;
  S = null;
  localStorage.removeItem("qb_host");
}

function setStars(speed) {
  const canvas = $("#stars");
  if (speed == null) {
    stars?.stop();
    stars = null;
    canvas.classList.add("hidden");
    return;
  }
  canvas.classList.remove("hidden");
  if (!stars) stars = new Starfield(canvas, speed);
  stars.speed = speed;
}

function send(type, extra = {}) {
  socket.send({ type, ...extra });
}

function shipBox(ship, opts) {
  return el("div", { class: "ship-wrap", html: shipSVG(ship.built, ship.new, opts) });
}

function shipProgress(ship) {
  return el("div", { class: "ship-progress" }, ship.built.map((b) => el("span", { class: b ? "on" : "" })));
}

function builtCount(ship) {
  return ship.built.filter(Boolean).length;
}

// ---------- Quiz picker ----------

async function showPicker() {
  countdown?.stop();
  primary = null;
  setBackground(null);
  setStars(0.15);
  document.body.classList.remove("question-mode");
  $("#mission").textContent = "Mission control";
  $("#top-right").replaceChildren();
  app.replaceChildren(el("p", { class: "hud" }, "Loading missions…"));
  let quizzes = [];
  try {
    quizzes = await (await fetch("/api/quizzes")).json();
  } catch {
    toast("Could not load quizzes.");
  }
  if (S) return; // a game state arrived meanwhile
  const cards = quizzes.map((q) =>
    q.error
      ? el("div", { class: "panel quiz-card broken" },
          el("div", { class: "hud" }, `${q.id}.json`),
          el("h3", {}, "Can't load this quiz"),
          el("div", { class: "err" }, q.error))
      : el("div", { class: "panel quiz-card", tabindex: 0, onclick: () => send("create", { quiz: q.id }),
            onkeydown: (e) => e.key === "Enter" && send("create", { quiz: q.id }) },
          el("div", { class: "hud" }, `${q.questions} missions`),
          el("h3", {}, q.title),
          q.description && el("p", { class: "muted" }, q.description)),
  );
  app.replaceChildren(
    el("div", { class: "stack" },
      el("h1", { class: "question-text", style: "text-align:left" }, "Choose a mission"),
      el("p", { class: "muted" }, "Quizzes are the .json files in the quizzes folder. Edit or add files, then reload this page."),
      quizzes.length ? el("div", { class: "quiz-grid" }, cards) : el("div", { class: "panel" }, "No quizzes found. Put .json quiz files in the quizzes folder."),
    ),
  );
}

// ---------- Game screens ----------

function render() {
  countdown?.stop();
  countdown = null;
  primary = null;
  setBackground(S.background);
  setStars(S.phase === "finished" ? 1.6 : S.phase === "lobby" ? 0.15 : null);
  document.body.classList.toggle("question-mode", S.phase === "preview" || S.phase === "answering");

  const q = S.question;
  $("#mission").textContent =
    S.phase === "lobby" ? S.quiz_title
    : S.phase === "finished" ? "Mission complete"
    : `Mission ${q.index + 1} / ${q.total}  ·  ${q.part}`;

  mount($("#top-right"),
    el("span", { class: "pin-chip" }, "PIN ", el("b", {}, S.pin)),
    S.phase !== "finished" && S.phase !== "lobby" &&
      el("button", { class: "btn ghost", onclick: () => confirm("End the game now and show the final results?") && send("end") }, "End"),
  );

  const view = { lobby, preview, answering, reveal, leaderboard, finished }[S.phase];
  mount(app, view());
}

function lobby() {
  const start = el("button", { class: "btn amber big", id: "start", onclick: () => send("start") }, "Start mission");
  primary = () => !start.disabled && send("start");
  const view = el("div", { class: "lobby" },
    el("div", { class: "panel join-box" },
      el("div", { class: "hud" }, "Join the crew"),
      el("div", { class: "muted" }, "On your phone, open"),
      el("div", { class: "join-url" }, S.join_url.replace(/\?pin=.*/, "")),
      el("div", { class: "hud" }, "Launch code"),
      el("div", { class: "big-pin" }, S.pin),
      el("div", { class: "qr" }, el("img", { src: `/api/qr.svg?pin=${S.pin}`, alt: "QR code to join" })),
      el("div", { class: "muted" }, "or scan to join"),
    ),
    el("div", { class: "panel stack" },
      el("div", { class: "hud" }, `Blueprint · ${S.question_count} missions to build the ship`),
      shipBox(S.ship),
      el("div", { class: "row" },
        el("div", { class: "hud grow", id: "crew-title" }),
        start),
      el("div", { class: "crew", id: "crew" }),
    ),
  );
  queueMicrotask(updatePlayers);
  return view;
}

function updatePlayers() {
  const crew = $("#crew");
  if (crew) {
    $("#crew-title").textContent = `Crew manifest (${S.players.length})`;
    $("#start").disabled = S.players.length === 0;
    crew.replaceChildren(
      ...S.players.map((p) =>
        el("span", { class: `crew-chip${p.connected ? "" : " offline"}`, title: p.connected ? "" : "Disconnected" },
          p.name,
          el("button", { title: `Remove ${p.name}`, onclick: () => confirm(`Remove ${p.name} from the game?`) && send("kick", { player: p.id }) }, "×"))),
    );
    if (!S.players.length) crew.append(el("span", { class: "muted" }, "Waiting for crew to board…"));
  }
  updateProgress(S.answered ?? 0, S.players.length);
}

function updateProgress(answered, total) {
  const n = $("#answered");
  if (n) n.textContent = answered;
  const t = $("#answer-total");
  if (t) t.textContent = `of ${total} answered`;
}

function preview() {
  const bar = el("div");
  countdown = new Countdown(S.remaining_ms, 4000, (_, frac) => (bar.style.transform = `scaleX(${frac})`));
  primary = () => send("skip");
  return el("div", { class: "preview-stage" },
    el("h1", { class: "question-text" }, S.question.text),
    el("div", { class: "timebar", style: "width:min(600px,80%)" }, bar),
  );
}

function answerTiles(q, { counts, correct } = {}) {
  const tf = q.type === "truefalse";
  return el("div", { class: "answers" },
    q.options.map((text, i) => {
      const cls = ["answer", "abcd"[i]];
      if (correct) cls.push(correct.includes(i) ? "correct" : "dim");
      return el("div", { class: cls.join(" ") },
        el("span", { class: "letter" }, tf ? (i === 0 ? "T" : "F") : LETTERS[i]),
        el("span", {}, text),
        counts && el("span", { class: "count" }, counts[i]));
    }));
}

function answering() {
  const q = S.question;
  const ring = el("div", { class: "timer-ring" });
  countdown = new Countdown(S.remaining_ms, q.time * 1000, (left, frac) => {
    ring.style.setProperty("--p", frac);
    ring.textContent = Math.ceil(left / 1000);
    ring.classList.toggle("low", left < 5000);
  });
  primary = () => send("skip");

  let body;
  if (q.options) body = answerTiles(q);
  else if (q.items)
    body = el("div", { class: "order-list" },
      q.items.map((it, i) => el("div", { class: "order-item" }, el("span", { class: "num" }, "ABCDEF"[i]), it.text)));
  else body = null; // typed answer: players type on their phones

  // Only the question (plus answer choices and timer) while answering.
  // Space / Enter still skips to the reveal.
  const ship = shipBox(S.ship, {});
  markTargets(ship, q.parts);
  return el("div", { class: "stack grow" },
    el("div", { class: "panel" }, el("h1", { class: "question-text" }, q.text)),
    el("div", { class: "answering-mid" },
      ring,
      el("div", { style: "max-width:520px;width:100%;justify-self:center" }, ship),
      el("div", { style: "width:9rem" })),
    body,
  );
}

function markTargets(wrap, parts) {
  for (const p of parts || []) wrap.querySelector(`[data-part="${p}"]`)?.classList.add("target");
}

function reveal() {
  const q = S.question;
  const r = S.reveal;
  const last = q.index + 1 === q.total;
  const next = el("button", { class: "btn amber big", onclick: () => send("next") }, last ? "Launch the ship" : "Crew rankings");
  primary = () => send("next");

  let results;
  if (q.options) {
    results = answerTiles(q, { counts: r.counts, correct: r.correct });
  } else if (r.top) {
    results = el("div", { class: "stack" },
      el("div", {}, el("span", { class: "hud" }, "Accepted: "), el("b", { style: "font-size:1.4rem;color:var(--good)" }, r.accept.join(" / "))),
      el("div", { class: "text-answers" },
        r.top.length ? r.top.map((t) => el("div", { class: `ta${t.correct ? " ok" : ""}` }, el("span", {}, t.text), el("b", {}, t.count)))
          : el("div", { class: "muted" }, "No answers")));
  } else {
    results = el("div", { class: "order-list" },
      r.order.map((t, i) => el("div", { class: "order-item", style: "border-color:var(--good)" }, el("span", { class: "num" }, i + 1), t)));
  }

  return el("div", { class: "stack grow" },
    el("div", { class: "panel" }, el("h2", { class: "question-text", style: "font-size:clamp(1.3rem,2.4vw,2rem)" }, q.text)),
    el("div", { class: "reveal" },
      el("div", { class: "panel stack" },
        el("div", { class: "hud" }, `${r.correct_count} of ${r.player_count} crew got it right`),
        results),
      el("div", { class: "panel stack", style: "justify-content:center" },
        shipBox(S.ship),
        el("div", { class: "installed center" }, `✓ ${q.part} installed`),
        shipProgress(S.ship),
        el("div", { class: "hud center muted" }, `Ship ${Math.round((builtCount(S.ship) / SHIP_PART_COUNT) * 100)}% complete`))),
    el("div", { class: "row", style: "justify-content:flex-end" }, next),
  );
}

function leaderboardRows(rows) {
  return el("div", { class: "leaderboard" },
    rows.map((p) =>
      el("div", { class: "lb-row" },
        el("span", { class: "rank" }, `#${p.rank}`),
        el("span", {}, p.name, p.streak >= 2 && el("span", { class: "streak" }, `  ⚡${p.streak}`)),
        el("span", { class: "gain" }, p.gained ? `+${p.gained}` : ""),
        el("span", { class: "score" }, p.score))));
}

function leaderboard() {
  primary = () => send("next");
  return el("div", { class: "stack grow" },
    el("div", { class: "reveal" },
      el("div", { class: "stack" }, el("div", { class: "hud" }, "Crew rankings"), leaderboardRows(S.leaderboard)),
      el("div", { class: "panel stack", style: "justify-content:center" },
        shipBox(S.ship),
        shipProgress(S.ship),
        el("div", { class: "hud center muted" }, `${builtCount(S.ship)} of ${SHIP_PART_COUNT} parts installed`))),
    el("div", { class: "row", style: "justify-content:flex-end" },
      el("button", { class: "btn amber big", onclick: () => send("next") }, "Next mission")),
  );
}

function finished() {
  const lb = S.leaderboard;
  const step = (p, place) =>
    p && el("div", { class: `step p${place}` },
      el("div", { class: "name" }, p.name),
      el("div", { class: "hud" }, `${p.score} pts`),
      el("div", { class: "block" }, place));
  const rest = lb.slice(3);
  return el("div", { class: "finale" },
    el("h1", {}, "LAUNCH SUCCESSFUL"),
    el("div", { class: "ship-wrap flight" }, el("div", { html: shipSVG(S.ship.built, [], { flying: true }) })),
    lb.length
      ? el("div", { class: "podium" }, step(lb[1], 2), step(lb[0], 1), step(lb[2], 3))
      : el("div", { class: "muted" }, "No crew on board."),
    rest.length > 0 && el("div", { style: "width:min(700px,100%)" }, leaderboardRows(rest)),
    el("div", { class: "row" },
      el("a", { class: "btn ghost", href: `/api/games/${S.pin}/results.csv?token=${encodeURIComponent(session?.token ?? "")}`, style: "text-decoration:none" }, "Download results (CSV)"),
      el("button", { class: "btn", onclick: () => { clearSession(); showPicker(); } }, "New mission")),
  );
}
