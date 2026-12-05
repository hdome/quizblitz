# QuizBlitz

A live quiz game for a room full of people. The host runs one Rust program on a laptop and puts
the host screen on a projector or TV. Players join from their phones (or laptops) on the same
Wi-Fi. Every question is a mission that builds part of a spaceship. When the last answer is in,
the ship launches into the stars.

## Run it

```
cargo run --release
```

It prints two addresses and opens the host screen in your browser:

```
  Host screen (this computer): http://localhost:8080/host
  Players join at:             http://192.168.1.23:8080
```

Pick a quiz, and players join by scanning the QR code or typing the address and the 6-digit PIN.

The first time it runs, Windows asks whether to allow network access. Allow it on **private
networks**, or phones won't be able to connect.

Options:

| Option | Default | What it does |
|---|---|---|
| `--port 8080` | `8080` (or `$PORT`) | Port to listen on |
| `--quizzes DIR` | `quizzes` | Folder with the quiz `.json` files |
| `--assets DIR` | `assets` | Folder with background photos |
| `--url http://IP:PORT` | detected LAN address | Address shown to players and in the QR code. Use it if the detected address is wrong (e.g. with a VPN). |
| `--no-open` | | Don't open the host screen automatically |

To share the program without Rust, copy `target/release/quizblitz.exe` together with the `quizzes`
and `assets` folders. The web pages are built into the executable.

## How a game works

1. **Lobby**: the host screen shows the PIN, the QR code, the ship blueprint and the crew list.
   Click × on a name to remove that player.
2. **Mission briefing** (4 s): the question appears, along with the ship part it will build.
3. **Answering**: players answer on their phones. Faster correct answers score more: full
   points for an instant answer, down to half at the buzzer. The question ends early once
   everyone has answered. **Skip** ends it immediately.
4. **Reveal**: the correct answer, how the crew answered, and the new part installed on the ship.
   On each phone, the part is installed on that player's own ship only if they got it right.
5. **Crew rankings**: the top 5. Answer streaks add a bonus: +100 for the 2nd correct answer in a
   row, +200 for the 3rd, up to +500.
6. **Launch**: the finished ship flies through the stars with the podium below it. Each phone shows
   that player's own ship flying, missing parts and all. **Download results (CSV)** saves every
   player's score for each question.

Space / Enter on the host screen does the main action (Start / Skip / Next).

**Reconnecting:** if a phone locks or the page reloads, it rejoins automatically with its score
intact. If the host screen reloads, it resumes the game. Players can also join after the game
has started.

## Writing quizzes

Each `.json` file in `quizzes/` is one quiz. Files are re-read each time a game starts, so you
can edit them without restarting. If a file has a mistake, the host screen shows the error on
its card. See `quizzes/build-the-starship.json` for an example of every question type.

```json
{
  "title": "Build the Starship",
  "description": "Shown on the quiz card.",
  "background": "hangar.jpg",
  "lobby_background": "launchpad.jpg",
  "finale_background": "deep-space.jpg",
  "questions": [ ... ]
}
```

Question types (options and answers are numbered from **0**):

```json
{ "type": "choice",    "text": "…", "options": ["A", "B", "C", "D"], "answer": 1 }
{ "type": "multi",     "text": "…", "options": ["A", "B", "C", "D"], "answers": [0, 2] }
{ "type": "truefalse", "text": "…", "answer": true }
{ "type": "text",      "text": "…", "accept": ["drag", "air resistance"] }
{ "type": "order",     "text": "…", "items": ["first", "second", "third"] }
```

- `choice` / `multi`: 2–4 options. For `multi`, players must pick exactly the right set.
- `text`: matching ignores capitals, extra spaces and a trailing period.
- `order`: list the items in the **correct** order (2–6). Players see them shuffled.

Optional fields on any question:

| Field | Default | |
|---|---|---|
| `time` | `20` | Seconds to answer (5–240) |
| `points` | `1000` | Points for an instant correct answer; `2000` = double points, `0` = no points |
| `part` | ship part name | The part name shown for this mission, e.g. `"Warp Core"` |
| `background` | quiz `background` | Background photo for this question |

### Ship parts

The ship has 10 parts, built in this order: Keel Frame, Hull Plating, Cockpit, Nose Cone,
Dorsal Fin, Wings, Main Engine, Booster Pods, Sensor Array, Shield Generator. With 10 questions,
each question builds one part. With fewer, each question builds several. With more, some
questions share a part. Either way, the last question always completes the ship.

## Background photos

Put images (`.jpg`, `.png`, `.webp`, `.avif`) in the `assets/` folder. For each screen, the game
uses the first of these that exists:

1. The question's own `background`
2. The quiz's `background` (or `lobby_background` / `finale_background`)
3. A file in `assets/` named `question.*`, `lobby.*` or `finale.*`
4. The built-in dark blueprint grid

Photos are darkened automatically so text stays readable. Images around 1920×1080 and under
1 MB load quickly on phones.

## Project layout

```
src/main.rs    HTTP server, routes, QR code, CSV export, startup
src/game.rs    One game = one async task: phases, timers, scoring, ship progress
src/ws.rs      WebSocket endpoints for the host and players
src/quiz.rs    Quiz file format, validation, answer checking, question→ship-part mapping
static/        Host and player pages (plain HTML/CSS/JS, built into the binary)
  ship.js      The spaceship SVG (10 parts)
quizzes/       Quiz files
assets/        Your background photos
```

Run the unit tests with `cargo test`.

## Security

QuizBlitz is meant for a trusted local network such as a home, classroom or office Wi-Fi.
It has no accounts or passwords: anyone who can reach the server can open `/host` and start a
game. Only the host who started a game (or a window with that host's session) can control it or
download its results. Don't expose the server directly to the internet.

## License

[MIT](LICENSE)
