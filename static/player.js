// Player screen (phone): join, answer, see results and your own ship.
"use strict";

const app = $("#app");
const urlPin = new URLSearchParams(location.search).get("pin");
// Per tab, so several tabs on one computer can play as different players.
let session = JSON.parse(sessionStorage.getItem("qb_player") || "null");
if (session && urlPin && session.pin !== urlPin) session = null; // scanned a new game's code
let S = null;
let countdown = null;
let stars = null;
let joinForm = null;

const socket = new Socket("/ws/play", {
  onOpen() {
    if (session) socket.send({ type: "rejoin", pin: session.pin, token: session.token });
    else if (!joinForm) showJoin();
  },
  onStatus(ok) {
    $("#conn").classList.toggle("hidden", ok);
  },
  onMessage(msg) {
    switch (msg.type) {
      case "joined":
        session = { pin: msg.pin, token: msg.token };
        sessionStorage.setItem("qb_player", JSON.stringify(session));
        localStorage.setItem("qb_name", msg.name);
        joinForm = null;
        break;
      case "rejoin_failed":
        clearSession();
        showJoin();
        break;
      case "state":
        S = msg;
        render();
        break;
      case "kicked":
        clearSession();
        showMessage("You were removed from the crew.", "Join again");
        break;
      case "replaced":
        socket.stop();
        reset();
        mount(app,
          el("div", { class: "panel stack center" },
            el("p", { class: "big-status", style: "font-size:1.5rem" }, "You're playing in another window."),
            el("button", { class: "btn", onclick: () => socket.start() }, "Continue here")));
        break;
      case "closed":
        clearSession();
        showMessage("This game has closed.", "Join another game");
        break;
      case "error":
        if (joinForm) {
          joinForm.error.textContent = msg.message;
          joinForm.button.disabled = false;
        } else toast(msg.message);
        break;
    }
  },
});

function clearSession() {
  session = null;
  S = null;
  sessionStorage.removeItem("qb_player");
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

function reset() {
  countdown?.stop();
  countdown = null;
}

// ---------- Join ----------

function showJoin() {
  reset();
  setBackground(null);
  setStars(0.15);
  $("#top").classList.add("hidden");
  const pin = el("input", { class: "field", inputmode: "numeric", autocomplete: "off", maxlength: 6, placeholder: "Game PIN", value: urlPin || "" });
  const name = el("input", { class: "field", maxlength: 20, autocomplete: "nickname", placeholder: "Nickname", value: localStorage.getItem("qb_name") || "" });
  const button = el("button", { class: "btn amber big", type: "submit" }, "Board the ship");
  const error = el("div", { class: "error-msg" });
  joinForm = { error, button };
  const form = el("form", {
      class: "panel stack",
      onsubmit(e) {
        e.preventDefault();
        error.textContent = "";
        if (!/^\d{6}$/.test(pin.value.trim())) return (error.textContent = "The PIN has 6 digits.");
        if (!name.value.trim()) return (error.textContent = "Choose a nickname.");
        if (!socket.isOpen()) return (error.textContent = "Not connected to the server yet. Try again in a moment.");
        button.disabled = true;
        socket.send({ type: "join", pin: pin.value.trim(), name: name.value.trim() });
      },
    },
    el("div", { class: "hud center" }, "QuizBlitz"),
    el("h1", { class: "big-status" }, "Join the crew"),
    pin, name, button, error);
  app.replaceChildren(form);
  (urlPin ? name : pin).focus();
}

function showMessage(text, buttonLabel) {
  reset();
  setStars(0.15);
  $("#top").classList.add("hidden");
  app.replaceChildren(
    el("div", { class: "panel stack center" },
      el("p", { class: "big-status", style: "font-size:1.5rem" }, text),
      el("button", { class: "btn", onclick: showJoin }, buttonLabel)));
}

// ---------- Game ----------

function render() {
  reset();
  setBackground(S.background);
  setStars(S.phase === "finished" ? 1.4 : S.phase === "lobby" ? 0.15 : null);
  $("#top").classList.remove("hidden");
  document.body.classList.toggle("question-mode", S.phase === "preview" || S.phase === "answering");
  $("#me").textContent = S.name;
  $("#my-score").textContent = `${S.score} pts`;
  const view = { lobby, preview, answering, reveal, leaderboard, finished }[S.phase];
  mount(app, view());
}

function ship(built, newParts = [], opts) {
  return el("div", { html: shipSVG(built, newParts, opts) });
}

function lobby() {
  return [
    el("div", { class: "hud center" }, S.quiz_title),
    el("p", { class: "big-status" }, "You're on board!"),
    ship(S.ship.built),
    el("p", { class: "center muted" }, "Watch the main screen. Each right answer installs a part on your ship."),
  ];
}

function timebar(totalMs) {
  const bar = el("div");
  countdown = new Countdown(S.remaining_ms, totalMs, (_, frac) => {
    bar.style.transform = `scaleX(${frac})`;
  });
  return el("div", { class: "timebar" }, bar);
}

function missionLabel(q) {
  return el("div", { class: "hud" }, `Mission ${q.index + 1}/${q.total} · ${q.part}`);
}

function preview() {
  const q = S.question;
  return [
    el("p", { class: "q-small", style: "font-size:1.5rem;text-align:center" }, q.text),
    timebar(4000),
  ];
}

function submit(value) {
  if (!socket.isOpen()) return toast("Not connected. Try again in a moment.");
  socket.send({ type: "answer", index: S.question.index, value });
  S.answered = true;
  render();
}

function answering() {
  const q = S.question;
  if (S.answered) {
    return [
      el("div", { class: "spinner" }),
      el("p", { class: "big-status", style: "font-size:1.7rem" }, "Answer locked in"),
      el("p", { class: "center muted" }, "Waiting for the rest of the crew…"),
    ];
  }
  const head = [el("p", { class: "q-small" }, q.text), timebar(q.time * 1000)];
  switch (q.type) {
    case "choice":
    case "truefalse":
      return [...head, choiceButtons(q, false)];
    case "multi":
      return [...head, choiceButtons(q, true)];
    case "text":
      return [...head, textAnswer()];
    case "order":
      return [...head, orderAnswer(q)];
  }
}

function choiceButtons(q, multi) {
  const tf = q.type === "truefalse";
  const picked = new Set();
  const go = el("button", { class: "btn amber big", disabled: true, onclick: () => submit([...picked]) }, "Submit");
  const grid = el("div", { class: `answers${tf ? " tf" : ""}` },
    q.options.map((text, i) =>
      el("button", {
          class: `answer ${"abcd"[i]}`,
          onclick(e) {
            if (!multi) return submit(i);
            picked.has(i) ? picked.delete(i) : picked.add(i);
            e.currentTarget.classList.toggle("selected", picked.has(i));
            go.disabled = picked.size === 0;
          },
        },
        el("span", { class: "letter" }, tf ? (i === 0 ? "T" : "F") : LETTERS[i]),
        el("span", {}, text))));
  return multi ? el("div", { class: "stack grow" }, grid, go) : grid;
}

function textAnswer() {
  const input = el("input", { class: "field", maxlength: 100, autocomplete: "off", autocapitalize: "off", placeholder: "Your answer" });
  const form = el("form", {
      class: "stack",
      onsubmit(e) {
        e.preventDefault();
        if (input.value.trim()) submit(input.value.trim());
      },
    },
    input,
    el("button", { class: "btn amber big", type: "submit" }, "Submit"));
  setTimeout(() => input.focus(), 50);
  return form;
}

function orderAnswer(q) {
  const order = q.items.map((it) => it.id);
  const text = Object.fromEntries(q.items.map((it) => [it.id, it.text]));
  const list = el("div", { class: "order-list" });
  const move = (i, d) => {
    [order[i], order[i + d]] = [order[i + d], order[i]];
    draw();
  };
  const draw = () =>
    list.replaceChildren(
      ...order.map((id, i) =>
        el("div", { class: "order-item" },
          el("span", { class: "num" }, i + 1),
          el("span", { class: "grow" }, text[id]),
          el("span", { class: "moves" },
            el("button", { "aria-label": "Move up", disabled: i === 0, onclick: () => move(i, -1) }, "▲"),
            el("button", { "aria-label": "Move down", disabled: i === order.length - 1, onclick: () => move(i, 1) }, "▼")))));
  draw();
  return el("div", { class: "stack" },
    list,
    el("button", { class: "btn amber big", onclick: () => submit([...order]) }, "Submit"));
}

function reveal() {
  const r = S.result;
  const q = S.question;
  const status = !r.answered ? ["Time's up!", "bad"] : r.correct ? ["Correct!", "good"] : ["Not quite", "bad"];
  return [
    missionLabel(q),
    el("p", { class: `big-status ${status[1]}` }, status[0]),
    r.correct && el("div", { class: "points-gain" }, `+${r.points}`),
    r.correct && r.streak >= 2 && el("div", { class: "center streak" }, `⚡ ${r.streak} answer streak`),
    !r.correct && el("p", { class: "center" }, el("span", { class: "muted" }, "Answer: "), el("b", {}, r.correct_text)),
    ship(S.ship.built, r.correct ? S.ship.new : []),
    el("div", { class: `installed center${r.correct ? "" : " failed"}` }, r.correct ? `✓ ${q.part} installed` : `✗ ${q.part} not installed`),
    S.rank && el("div", { class: "hud center" }, `${ordinal(S.rank)} place`),
  ];
}

function leaderboard() {
  const built = S.ship.built.filter(Boolean).length;
  return [
    el("div", { class: "hud center" }, "Crew rankings"),
    el("p", { class: "big-status" }, S.rank ? `${ordinal(S.rank)} place` : ""),
    el("p", { class: "center" },
      S.rank === 1 ? "You're in the lead!" : S.ahead ? `${S.ahead.gap} pts behind ${S.ahead.name}` : ""),
    ship(S.ship.built),
    el("div", { class: "hud center muted" }, `${built} of ${SHIP_PART_COUNT} parts installed`),
  ];
}

function finished() {
  const built = S.ship.built.filter(Boolean).length;
  return [
    el("p", { class: "big-status" }, built === SHIP_PART_COUNT ? "Ship complete. Launch!" : "Launch!"),
    el("div", { class: "flight" }, ship(S.ship.built, [], { flying: true })),
    el("p", { class: "big-status", style: "font-size:1.8rem;color:var(--amber)" }, S.rank ? `${ordinal(S.rank)} of ${S.player_count}` : ""),
    el("p", { class: "center" }, `${S.score} pts · ${S.correct_count} of ${S.question_count} right · ${built}/${SHIP_PART_COUNT} parts`),
    el("button", { class: "btn ghost", onclick: () => { clearSession(); showJoin(); } }, "Play again"),
  ];
}
