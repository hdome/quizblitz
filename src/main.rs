mod game;
mod quiz;
mod ws;

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use std::collections::HashMap;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

pub struct AppState {
    pub games: Mutex<HashMap<String, mpsc::UnboundedSender<game::Cmd>>>,
    pub quiz_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub base_url: String,
    pub next_conn_id: AtomicU64,
}

const IMAGE_EXTS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "avif"];

impl AppState {
    /// Resolves the quiz's background images. Missing files fall back to
    /// `lobby.*`, `question.*` and `finale.*` in the assets dir, and then to
    /// the built-in look.
    pub fn backgrounds(&self, quiz: &quiz::Quiz) -> game::Backgrounds {
        let pick = |name: &Option<String>, default_stem: &str| {
            name.as_deref()
                .and_then(|n| self.asset_url(n))
                .or_else(|| self.default_asset(default_stem))
        };
        game::Backgrounds {
            lobby: pick(&quiz.lobby_background, "lobby"),
            finale: pick(&quiz.finale_background, "finale"),
            questions: quiz
                .questions
                .iter()
                .map(|q| {
                    pick(
                        &q.background.clone().or_else(|| quiz.background.clone()),
                        "question",
                    )
                })
                .collect(),
        }
    }

    fn asset_url(&self, name: &str) -> Option<String> {
        if !is_safe_asset_path(name) || !self.assets_dir.join(name).is_file() {
            eprintln!(
                "warning: background '{name}' not found in {}",
                self.assets_dir.display()
            );
            return None;
        }
        Some(format!("/assets/{}", percent_encode(name)))
    }

    fn default_asset(&self, stem: &str) -> Option<String> {
        IMAGE_EXTS
            .iter()
            .map(|ext| format!("{stem}.{ext}"))
            .find(|f| self.assets_dir.join(f).is_file())
            .map(|f| format!("/assets/{f}"))
    }
}

fn is_safe_asset_path(p: &str) -> bool {
    !p.is_empty()
        && !p.contains('\\')
        && !p.contains(':')
        && !p.starts_with('/')
        && p.split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

struct Args {
    port: u16,
    quiz_dir: PathBuf,
    assets_dir: PathBuf,
    url: Option<String>,
    open: bool,
}

fn parse_args() -> Args {
    let mut args = Args {
        port: std::env::var("PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(8080),
        quiz_dir: "quizzes".into(),
        assets_dir: "assets".into(),
        url: None,
        open: true,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .unwrap_or_else(|| fail(&format!("{name} needs a value")))
        };
        match arg.as_str() {
            "--port" => {
                args.port = value("--port")
                    .parse()
                    .unwrap_or_else(|_| fail("invalid port"))
            }
            "--quizzes" => args.quiz_dir = value("--quizzes").into(),
            "--assets" => args.assets_dir = value("--assets").into(),
            "--url" => args.url = Some(value("--url").trim_end_matches('/').to_string()),
            "--no-open" => args.open = false,
            "-h" | "--help" => {
                println!(
                    "quizblitz [--port 8080] [--quizzes DIR] [--assets DIR] [--url http://IP:PORT] [--no-open]\n\n\
                     --url      Address players use to join (default: detected LAN address)\n\
                     --no-open  Don't open the host screen in a browser on startup"
                );
                std::process::exit(0);
            }
            other => fail(&format!("unknown argument '{other}' (try --help)")),
        }
    }
    args
}

fn fail(msg: &str) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(2);
}

/// The address other devices on the Wi-Fi can reach. Connecting a UDP socket
/// sends no packets; it just makes the OS pick the outgoing interface.
fn lan_ip() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

#[tokio::main]
async fn main() {
    let args = parse_args();
    let base_url = args.url.clone().unwrap_or_else(|| {
        let ip = lan_ip().map_or("localhost".to_string(), |ip| ip.to_string());
        format!("http://{ip}:{}", args.port)
    });
    if !args.quiz_dir.is_dir() {
        eprintln!(
            "warning: quiz folder '{}' does not exist",
            args.quiz_dir.display()
        );
    }
    let state = Arc::new(AppState {
        games: Mutex::new(HashMap::new()),
        quiz_dir: args.quiz_dir,
        assets_dir: args.assets_dir,
        base_url: base_url.clone(),
        next_conn_id: AtomicU64::new(1),
    });

    let app = Router::new()
        .route("/", get(|| page(include_str!("../static/index.html"))))
        .route("/host", get(|| page(include_str!("../static/host.html"))))
        .route("/static/{file}", get(static_file))
        .route("/assets/{*path}", get(asset_file))
        .route("/api/quizzes", get(list_quizzes))
        .route("/api/qr.svg", get(qr_svg))
        .route("/api/games/{pin}/results.csv", get(results_csv))
        .route("/ws/host", get(ws::host_ws))
        .route("/ws/play", get(ws::player_ws))
        .with_state(state);

    let listener = match tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, args.port)).await {
        Ok(l) => l,
        Err(e) => fail(&format!("cannot listen on port {}: {e}", args.port)),
    };
    let host_url = format!("http://localhost:{}/host", args.port);
    println!("\n  QuizBlitz is running\n");
    println!("  Host screen (this computer): {host_url}");
    println!("  Players join at:             {base_url}\n");
    println!("  Press Ctrl+C to stop.\n");
    if args.open {
        open_browser(&host_url);
    }
    axum::serve(listener, app).await.unwrap();
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    let _ = result;
}

async fn page(html: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        html,
    )
        .into_response()
}

async fn static_file(Path(file): Path<String>) -> Response {
    let (body, mime) = match file.as_str() {
        "style.css" => (include_str!("../static/style.css"), "text/css"),
        "common.js" => (include_str!("../static/common.js"), "text/javascript"),
        "ship.js" => (include_str!("../static/ship.js"), "text/javascript"),
        "host.js" => (include_str!("../static/host.js"), "text/javascript"),
        "player.js" => (include_str!("../static/player.js"), "text/javascript"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn asset_file(State(state): State<Arc<AppState>>, Path(path): Path<String>) -> Response {
    if !is_safe_asset_path(&path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match tokio::fs::read(state.assets_dir.join(&path)).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "max-age=3600"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn list_quizzes(State(state): State<Arc<AppState>>) -> Json<Vec<quiz::QuizListing>> {
    let dir = state.quiz_dir.clone();
    Json(
        tokio::task::spawn_blocking(move || quiz::list(&dir))
            .await
            .unwrap_or_default(),
    )
}

#[derive(Deserialize)]
struct QrQuery {
    pin: String,
}

async fn qr_svg(State(state): State<Arc<AppState>>, Query(q): Query<QrQuery>) -> Response {
    if !q.pin.chars().all(|c| c.is_ascii_digit()) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let url = format!("{}/?pin={}", state.base_url, q.pin);
    let Ok(code) = qrcode::QrCode::new(url.as_bytes()) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(240, 240)
        .dark_color(qrcode::render::svg::Color("#0b1020"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();
    ([(header::CONTENT_TYPE, "image/svg+xml")], svg).into_response()
}

#[derive(Deserialize)]
struct TokenQuery {
    token: String,
}

async fn results_csv(
    State(state): State<Arc<AppState>>,
    Path(pin): Path<String>,
    Query(q): Query<TokenQuery>,
) -> Response {
    let Some(tx) = state.games.lock().unwrap().get(&pin).cloned() else {
        return (StatusCode::NOT_FOUND, "Game not found").into_response();
    };
    let (reply, rx) = oneshot::channel();
    let _ = tx.send(game::Cmd::ResultsCsv {
        token: q.token,
        reply,
    });
    match rx.await {
        Ok(Some(csv)) => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"quizblitz-{pin}.csv\""),
                ),
            ],
            // BOM so Excel reads UTF-8 names correctly.
            format!("\u{feff}{csv}"),
        )
            .into_response(),
        _ => StatusCode::FORBIDDEN.into_response(),
    }
}
