// Helpers shared by the host and player pages.
"use strict";

/** Builds a DOM element. Strings become text nodes, so user content is never parsed as HTML. */
function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === "class") node.className = v;
    else if (k === "style") node.style.cssText = v;
    else if (k === "html") node.innerHTML = v; // only for trusted, static markup (the ship SVG)
    else if (k.startsWith("on")) node.addEventListener(k.slice(2), v);
    else node.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat()) {
    if (c == null || c === false) continue;
    node.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return node;
}

function $(sel) {
  return document.querySelector(sel);
}

/** Replaces a node's children, skipping null/false (from `cond && el(...)`). */
function mount(parent, ...children) {
  parent.replaceChildren(...children.flat().filter((c) => c != null && c !== false && c !== ""));
}

/** WebSocket that reconnects with backoff, and right away when a phone wakes up. */
class Socket {
  constructor(path, { onOpen, onMessage, onStatus }) {
    Object.assign(this, { path, onOpen, onMessage, onStatus, retry: 0, timer: null });
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden && !this.isOpen() && !this.stopped) this.reconnectNow();
    });
    window.addEventListener("online", () => !this.stopped && this.reconnectNow());
    this.connect();
  }
  /** Stop reconnecting (another window took over this session). */
  stop() {
    this.stopped = true;
    clearTimeout(this.timer);
    this.ws?.close();
  }
  start() {
    this.stopped = false;
    this.reconnectNow();
  }
  isOpen() {
    return this.ws && this.ws.readyState === WebSocket.OPEN;
  }
  connect() {
    clearTimeout(this.timer);
    const proto = location.protocol === "https:" ? "wss" : "ws";
    const ws = new WebSocket(`${proto}://${location.host}${this.path}`);
    this.ws = ws;
    ws.onopen = () => {
      this.retry = 0;
      this.onStatus?.(true);
      this.onOpen?.();
    };
    ws.onmessage = (e) => this.onMessage(JSON.parse(e.data));
    ws.onclose = () => {
      if (this.ws !== ws || this.stopped) return;
      this.onStatus?.(false);
      const delay = Math.min(500 * 2 ** this.retry++, 5000);
      this.timer = setTimeout(() => this.connect(), delay);
    };
  }
  reconnectNow() {
    if (this.ws && this.ws.readyState === WebSocket.CONNECTING) return;
    this.retry = 0;
    if (this.ws) {
      const old = this.ws;
      this.ws = null;
      old.onclose = null;
      old.close();
    }
    this.connect();
  }
  send(msg) {
    if (this.isOpen()) this.ws.send(JSON.stringify(msg));
  }
}

/** Countdown driven by the server's remaining time, so clock skew doesn't matter. */
class Countdown {
  constructor(remainingMs, totalMs, onTick) {
    this.end = performance.now() + remainingMs;
    this.total = totalMs;
    const tick = () => {
      const left = Math.max(0, this.end - performance.now());
      onTick(left, this.total ? left / this.total : 0);
      if (left > 0) this.raf = requestAnimationFrame(tick);
    };
    tick();
  }
  stop() {
    cancelAnimationFrame(this.raf);
  }
}

/** Sets the page's background photo (or the built-in blueprint look when null). */
function setBackground(url) {
  const bg = $("#bg");
  if (!bg) return;
  const next = url ? `url("${url}")` : "";
  if (bg.dataset.url === (url || "")) return;
  bg.dataset.url = url || "";
  bg.style.backgroundImage = next;
  document.body.classList.toggle("has-photo", !!url);
}

/** Horizontal starfield on a canvas; stars stream left so the ship appears to fly right. */
class Starfield {
  constructor(canvas, speed = 1) {
    this.canvas = canvas;
    this.ctx = canvas.getContext("2d");
    this.speed = speed;
    this.resize = () => {
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      canvas.width = canvas.clientWidth * dpr;
      canvas.height = canvas.clientHeight * dpr;
      this.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    };
    window.addEventListener("resize", this.resize);
    this.resize();
    this.stars = Array.from({ length: 260 }, () => this.star(true));
    this.last = performance.now();
    this.loop = (t) => {
      const dt = Math.min(50, t - this.last);
      this.last = t;
      this.draw(dt);
      this.raf = requestAnimationFrame(this.loop);
    };
    this.raf = requestAnimationFrame(this.loop);
  }
  star(anywhere) {
    const w = this.canvas.clientWidth || 1000;
    const z = Math.random() ** 2 * 0.9 + 0.1;
    return { x: anywhere ? Math.random() * w : w + 10, y: Math.random() * (this.canvas.clientHeight || 600), z };
  }
  draw(dt) {
    const { ctx } = this;
    const w = this.canvas.clientWidth;
    const h = this.canvas.clientHeight;
    ctx.clearRect(0, 0, w, h);
    for (const s of this.stars) {
      const v = s.z * this.speed * dt * 0.9;
      s.x -= v;
      if (s.x < -60) Object.assign(s, this.star(false));
      const len = Math.max(1, v * 6);
      ctx.strokeStyle = `rgba(${200 + 55 * s.z},${220 + 35 * s.z},255,${0.25 + 0.75 * s.z})`;
      ctx.lineWidth = 0.6 + s.z * 1.8;
      ctx.beginPath();
      ctx.moveTo(s.x, s.y);
      ctx.lineTo(s.x + len, s.y);
      ctx.stroke();
    }
  }
  stop() {
    cancelAnimationFrame(this.raf);
    window.removeEventListener("resize", this.resize);
  }
}

function toast(message) {
  const t = el("div", { class: "toast" }, message);
  document.body.append(t);
  setTimeout(() => t.classList.add("gone"), 3200);
  setTimeout(() => t.remove(), 3800);
}

const LETTERS = ["A", "B", "C", "D"];

function ordinal(n) {
  const s = ["th", "st", "nd", "rd"];
  const v = n % 100;
  return n + (s[(v - 20) % 10] || s[v] || s[0]);
}

const TYPE_LABELS = {
  choice: "Pick one",
  multi: "Pick all that apply",
  truefalse: "True or false",
  text: "Type the answer",
  order: "Put in order",
};
