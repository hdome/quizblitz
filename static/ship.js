// The spaceship, drawn as 10 parts in build order (must match SHIP_PARTS in
// src/quiz.rs). Unbuilt parts render as blueprint outlines; built parts as
// metal. `newParts` get an install animation; `flying` adds engine flames.
"use strict";

const SHIP_PARTS = [
  // 0 Keel Frame
  `<path d="M40 100H330M40 88H300M40 112H300M70 86V114M110 84V116M150 82V118M190 82V118M230 82V118M270 84V116M305 88V112"
     fill="none" stroke="#7d93ad" stroke-width="3"/>`,
  // 1 Hull Plating
  `<path d="M40 84L80 78H290C305 78 318 84 325 92V108C318 116 305 122 290 122H80L40 116Z" fill="url(#sg-metal)" stroke="#0a1020" stroke-width="2"/>
   <path d="M80 78V122M150 78V122M215 78V122" stroke="#0a1020" stroke-opacity=".35" stroke-width="1.5" fill="none"/>
   <path d="M60 106H300" stroke="#ff8a2a" stroke-width="4" fill="none"/>
   <circle cx="165" cy="92" r="4.5" fill="#9fe9ff" stroke="#0a1020"/><circle cx="185" cy="92" r="4.5" fill="#9fe9ff" stroke="#0a1020"/><circle cx="205" cy="92" r="4.5" fill="#9fe9ff" stroke="#0a1020"/>`,
  // 2 Cockpit
  `<path d="M226 79C236 58 280 54 304 80Z" fill="url(#sg-glass)" stroke="#0a1020" stroke-width="2"/>
   <path d="M246 74C252 64 266 62 278 66" stroke="#fff" stroke-opacity=".7" stroke-width="3" fill="none" stroke-linecap="round"/>`,
  // 3 Nose Cone
  `<path d="M322 86C350 88 378 94 394 100C378 106 350 112 322 114Z" fill="url(#sg-dark)" stroke="#0a1020" stroke-width="2"/>
   <path d="M340 91V109" stroke="#ff8a2a" stroke-width="3" fill="none"/>`,
  // 4 Dorsal Fin
  `<path d="M68 79L100 34H136L160 79Z" fill="url(#sg-dark)" stroke="#0a1020" stroke-width="2"/>
   <path d="M98 50H132" stroke="#ff8a2a" stroke-width="4" fill="none"/>`,
  // 5 Wings
  `<path d="M128 120H242L152 178H96Z" fill="url(#sg-dark)" stroke="#0a1020" stroke-width="2"/>
   <path d="M140 140H205" stroke="#4fd8ff" stroke-opacity=".6" stroke-width="2" fill="none"/>
   <circle cx="104" cy="172" r="4" fill="#ff4d5e" class="blink"/>`,
  // 6 Main Engine
  `<path d="M8 80L42 84V116L8 120Z" fill="url(#sg-dark)" stroke="#0a1020" stroke-width="2"/>
   <path d="M-10 86L8 82V118L-10 114Z" fill="#3a4658" stroke="#0a1020" stroke-width="2"/>
   <path d="M18 88V112M28 86V114" stroke="#0a1020" stroke-opacity=".4" stroke-width="2" fill="none"/>`,
  // 7 Booster Pods
  `<rect x="160" y="62" width="62" height="14" rx="7" fill="url(#sg-metal)" stroke="#0a1020" stroke-width="2"/>
   <rect x="46" y="126" width="74" height="16" rx="8" fill="url(#sg-metal)" stroke="#0a1020" stroke-width="2"/>
   <path d="M152 64L160 66V72L152 74Z M36 128L46 130V138L36 140Z" fill="#3a4658" stroke="#0a1020" stroke-width="1.5"/>`,
  // 8 Sensor Array
  `<path d="M270 60L276 26" stroke="#9fb3c8" stroke-width="3" fill="none"/>
   <path d="M262 28Q276 14 290 28Z" fill="url(#sg-metal)" stroke="#0a1020" stroke-width="1.5"/>
   <circle cx="276" cy="20" r="3.5" fill="#4fd8ff" class="blink"/>`,
  // 9 Shield Generator
  `<ellipse cx="160" cy="100" rx="244" ry="94" fill="none" stroke="#4fd8ff" stroke-opacity=".28" stroke-width="2" class="shield-bubble"/>
   <circle cx="110" cy="100" r="11" fill="#0b1630" stroke="#4fd8ff" stroke-width="3"/>
   <circle cx="110" cy="100" r="5" fill="#4fd8ff" class="pulse"/>`,
];

// Back-to-front drawing order, so the hull covers the frame, wing roots etc.
const DRAW_ORDER = [9, 5, 4, 7, 6, 0, 1, 3, 2, 8];

function shipSVG(built = [], newParts = [], { flying = false } = {}) {
  const parts = DRAW_ORDER.map((i) => {
    const cls = ["part", built[i] ? "built" : "", newParts.includes(i) ? "new" : ""].join(" ");
    return `<g class="${cls}" data-part="${i}">${SHIP_PARTS[i]}</g>`;
  }).join("");
  const flames = flying
    ? `${built[6] ? `<g class="flame"><path d="M-10 88L-86 100L-10 112Z" fill="url(#sg-flame)"/><path d="M-10 93L-50 100L-10 107Z" fill="#fff6d0"/></g>` : ""}
       ${built[7] ? `<g class="flame small"><path d="M152 65L128 69L152 73Z" fill="url(#sg-flame)"/><path d="M36 129L6 134L36 139Z" fill="url(#sg-flame)"/></g>` : ""}`
    : "";
  return `<svg class="ship${flying ? " flying" : ""}" viewBox="-92 0 504 200" role="img" aria-label="Spaceship">
    <defs>
      <linearGradient id="sg-metal" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#e9f0f8"/><stop offset=".55" stop-color="#9fb0c4"/><stop offset="1" stop-color="#5d6c80"/></linearGradient>
      <linearGradient id="sg-dark" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#a9b8ca"/><stop offset="1" stop-color="#465468"/></linearGradient>
      <linearGradient id="sg-glass" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#bff4ff"/><stop offset="1" stop-color="#1b78b8"/></linearGradient>
      <linearGradient id="sg-flame" x1="1" y1="0" x2="0" y2="0"><stop offset="0" stop-color="#ffe27a"/><stop offset=".45" stop-color="#ff8a2a"/><stop offset="1" stop-color="#ff3d6e" stop-opacity="0"/></linearGradient>
    </defs>
    ${flames}${parts}
  </svg>`;
}

const SHIP_PART_COUNT = SHIP_PARTS.length;
