//! Playback through mpv: it plays everything anime releases throw at it
//! (MKV, HEVC 10-bit, multiple audio tracks, styled ASS subtitles).
//!
//! Kuro starts mpv with a whole season as a playlist and listens on mpv's JSON IPC
//! pipe for the current file and position, so progress is saved while you watch.
//! The bundled `kuro.lua` script adds picture-in-picture and a Sub/Dub toggle.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

/// mpv script with picture-in-picture (Ctrl+P) and Sub/Dub toggle (Ctrl+D).
pub const SCRIPT: &str = include_str!("../player/kuro.lua");

/// How often (at most) progress is reported while playing.
const REPORT_EVERY: Duration = Duration::from_secs(5);

/// mpv properties the player controls show, passed on as [`PlayerEvent::Property`].
const UI_PROPS: &[&str] = &[
    "path",
    "pause",
    "time-pos",
    "duration",
    "volume",
    "mute",
    "speed",
    "aid",
    "sid",
    "track-list",
    "chapter-list",
    "playlist-pos",
    "playlist-count",
];
/// The position changes every frame; the controls only need a few updates a second.
const UI_TIME_EVERY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
pub struct PlayRequest {
    pub mpv: PathBuf,
    /// The season, in order; playback starts at `start_index` and continues automatically.
    pub files: Vec<PathBuf>,
    pub start_index: usize,
    /// Resume position (seconds) for the first file.
    pub start_at: f64,
    pub prefer_dub: bool,
    pub fullscreen: bool,
    pub script: Option<PathBuf>,
    /// Draw into this native window (`--wid`) instead of opening mpv's own window.
    pub wid: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    Progress { path: String, position: f64, duration: f64 },
    /// The file played to its end.
    Finished { path: String, duration: f64 },
    /// mpv's fullscreen state changed (F, double-click, the OSC button).
    /// When embedded, the host app fullscreens its own window to match.
    Fullscreen(bool),
    /// kuro.lua asks the host app for something it can't do itself when embedded
    /// (`script-message kuro-app <request>`), e.g. "pip".
    Request(String),
    /// A property the player controls show changed (pause, volume, tracks… see `UI_PROPS`).
    Property(String, Value),
    /// mpv closed.
    Closed,
}

/// Send commands to a running mpv (pause, quit, set properties...).
#[derive(Clone)]
pub struct PlayerHandle {
    tx: mpsc::UnboundedSender<Value>,
    alive: Arc<AtomicBool>,
}

impl PlayerHandle {
    pub fn command(&self, args: Value) -> bool {
        self.is_alive() && self.tx.send(json!({ "command": args })).is_ok()
    }

    pub fn quit(&self) {
        self.command(json!(["quit"]));
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }
}

/// Find mpv: the configured path, then next to Kuro (`mpv/mpv.exe`), then PATH,
/// then the usual install folders (none of the Windows installers add mpv to PATH).
pub fn find_mpv(configured: Option<&Path>, extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    if let Some(p) = configured.filter(|p| p.is_file()) {
        return Some(p.to_path_buf());
    }
    let exe = if cfg!(windows) { "mpv.exe" } else { "mpv" };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for d in extra_dirs {
        dirs.push(d.clone());
        dirs.push(d.join("mpv"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    if cfg!(windows) {
        let env = |var: &str| std::env::var_os(var).map(PathBuf::from);
        let known: [(&str, &[&str]); 5] = [
            // `winget install shinchiro.mpv` installs to "Program Files\MPV Player".
            ("ProgramFiles", &["MPV Player", "mpv"]),
            ("LOCALAPPDATA", &["Programs\\MPV Player", "Programs\\mpv", "mpv", "Microsoft\\WinGet\\Links"]),
            ("USERPROFILE", &["scoop\\apps\\mpv\\current", "scoop\\shims"]),
            ("ProgramData", &["chocolatey\\bin"]),
            ("ProgramFiles(x86)", &["MPV Player", "mpv"]),
        ];
        for (var, subdirs) in known {
            if let Some(base) = env(var) {
                dirs.extend(subdirs.iter().map(|s| base.join(s)));
            }
        }
    }
    dirs.into_iter().map(|d| d.join(exe)).find(|p| p.is_file())
}

/// Start mpv and return a handle plus a stream of playback events.
pub async fn play(req: PlayRequest) -> Result<(PlayerHandle, mpsc::UnboundedReceiver<PlayerEvent>)> {
    if req.files.is_empty() {
        bail!("nothing to play");
    }
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let name = format!("kuro-mpv-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));

    let mut cmd = Command::new(&req.mpv);
    cmd.arg(format!("--input-ipc-server={}", ipc_path(&name)))
        .arg("--force-window=immediate")
        .arg("--keep-open=no")
        .arg("--hwdec=auto-safe")
        .arg(format!("--playlist-start={}", req.start_index.min(req.files.len() - 1)))
        // Sub mode: Japanese audio + English subs. Dub mode: English audio first.
        .arg(if req.prefer_dub { "--alang=eng,en,enm" } else { "--alang=jpn,ja,jp" })
        .arg("--slang=eng,en,enm");
    if req.fullscreen {
        cmd.arg("--fs");
    }
    if let Some(wid) = req.wid {
        cmd.arg(format!("--wid={wid}"));
    }
    if let Some(script) = &req.script {
        // kuro.lua re-picks audio and subtitles on every episode, by tags and track titles.
        let yes_no = |b: bool| if b { "yes" } else { "no" };
        cmd.arg(format!("--script={}", script.display())).arg(format!(
            "--script-opts=kuro-dub={},kuro-embedded={}",
            yes_no(req.prefer_dub),
            yes_no(req.wid.is_some())
        ));
    }
    for (i, file) in req.files.iter().enumerate() {
        if i == req.start_index && req.start_at > 1.0 {
            // Per-file option: only the first episode resumes mid-way.
            cmd.arg("--{").arg(format!("--start={:.1}", req.start_at)).arg(file).arg("--}");
        } else {
            cmd.arg(file);
        }
    }
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flash

    let mut child = cmd
        .spawn()
        .with_context(|| format!("could not start mpv at {}", req.mpv.display()))?;
    let stream = connect(&name, &mut child).await?;
    let (reader, mut writer) = tokio::io::split(stream);

    let alive = Arc::new(AtomicBool::new(true));
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<Value>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();

    let watched = ["fullscreen"].iter().chain(UI_PROPS);
    for (id, prop) in watched.enumerate() {
        let _ = cmd_tx.send(json!({ "command": ["observe_property", id + 1, prop] }));
    }

    tokio::spawn(async move {
        while let Some(msg) = cmd_rx.recv().await {
            let mut line = msg.to_string();
            line.push('\n');
            if writer.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });

    let alive_reader = alive.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        let mut track = Tracker::default();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                track.handle(&v, &ev_tx);
            }
        }
        alive_reader.store(false, Ordering::Relaxed);
        track.flush(&ev_tx);
        let _ = ev_tx.send(PlayerEvent::Closed);
        let _ = child.wait().await;
    });

    Ok((PlayerHandle { tx: cmd_tx, alive }, ev_rx))
}

#[derive(Default)]
struct Tracker {
    path: Option<String>,
    position: f64,
    duration: f64,
    last_report: Option<Instant>,
    last_ui_time: Option<Instant>,
    /// Paused: the position only changes when you seek, so every change is passed on.
    paused: bool,
}

impl Tracker {
    fn handle(&mut self, v: &Value, tx: &mpsc::UnboundedSender<PlayerEvent>) {
        if v["event"] == "property-change" {
            self.forward(v, tx);
        }
        match v["event"].as_str() {
            Some("property-change") => match v["name"].as_str() {
                Some("path") => {
                    let new = v["data"].as_str().map(str::to_string);
                    if new != self.path {
                        self.flush(tx);
                        // mpv stays paused across files.
                        *self = Tracker { path: new, paused: self.paused, ..Default::default() };
                    }
                }
                Some("time-pos") => {
                    if let Some(p) = v["data"].as_f64() {
                        self.position = p;
                        if self.last_report.is_none_or(|t| t.elapsed() >= REPORT_EVERY) {
                            self.flush(tx);
                        }
                    }
                }
                Some("duration") => {
                    if let Some(d) = v["data"].as_f64() {
                        self.duration = d;
                    }
                }
                Some("fullscreen") => {
                    if let Some(fs) = v["data"].as_bool() {
                        let _ = tx.send(PlayerEvent::Fullscreen(fs));
                    }
                }
                _ => {}
            },
            Some("client-message") => {
                let args = v["args"].as_array();
                let arg = |i: usize| args.and_then(|a| a.get(i)).and_then(Value::as_str);
                if let (Some("kuro-app"), Some(request)) = (arg(0), arg(1)) {
                    let _ = tx.send(PlayerEvent::Request(request.to_string()));
                }
            }
            Some("end-file") if v["reason"].as_str() == Some("eof") => {
                if let Some(path) = &self.path {
                    let _ = tx.send(PlayerEvent::Finished {
                        path: path.clone(),
                        duration: self.duration,
                    });
                }
            }
            _ => {}
        }
    }

    /// Pass on what the player controls show; while playing, the position only a few
    /// times a second (a held-back value is replaced by the next frame's moments later).
    fn forward(&mut self, v: &Value, tx: &mpsc::UnboundedSender<PlayerEvent>) {
        let Some(name) = v["name"].as_str().filter(|n| UI_PROPS.contains(n)) else { return };
        if name == "pause" {
            self.paused = v["data"].as_bool().unwrap_or(false);
            if self.paused {
                // The last position before pausing may have been held back.
                let _ = tx.send(PlayerEvent::Property("pause".into(), json!(true)));
                let _ = tx.send(PlayerEvent::Property("time-pos".into(), json!(self.position)));
                return;
            }
        }
        if name == "time-pos" && !self.paused {
            if self.last_ui_time.is_some_and(|t| t.elapsed() < UI_TIME_EVERY) {
                return;
            }
            self.last_ui_time = Some(Instant::now());
        }
        let _ = tx.send(PlayerEvent::Property(name.to_string(), v["data"].clone()));
    }

    fn flush(&mut self, tx: &mpsc::UnboundedSender<PlayerEvent>) {
        if let Some(path) = &self.path {
            if self.position > 0.0 {
                let _ = tx.send(PlayerEvent::Progress {
                    path: path.clone(),
                    position: self.position,
                    duration: self.duration,
                });
            }
        }
        self.last_report = Some(Instant::now());
    }
}

#[cfg(windows)]
fn ipc_path(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

#[cfg(unix)]
fn ipc_path(name: &str) -> String {
    std::env::temp_dir().join(format!("{name}.sock")).to_string_lossy().into_owned()
}

#[cfg(windows)]
type IpcStream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type IpcStream = tokio::net::UnixStream;

/// mpv creates its IPC endpoint a moment after starting; retry until it appears.
async fn connect(name: &str, child: &mut Child) -> Result<IpcStream> {
    let path = ipc_path(name);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        #[cfg(windows)]
        let attempt = tokio::net::windows::named_pipe::ClientOptions::new().open(&path);
        #[cfg(unix)]
        let attempt = tokio::net::UnixStream::connect(&path).await;

        match attempt {
            Ok(stream) => return Ok(stream),
            Err(e) => {
                if let Some(status) = child.try_wait()? {
                    bail!("mpv exited before it was ready ({status})");
                }
                if Instant::now() > deadline {
                    return Err(e).context("timed out waiting for mpv's IPC pipe");
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_reports_progress_and_finish() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut t = Tracker::default();
        let ev = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        t.handle(&ev(r#"{"event":"property-change","name":"path","data":"D:\\a.mkv"}"#), &tx);
        t.handle(&ev(r#"{"event":"property-change","name":"duration","data":1400.0}"#), &tx);
        t.handle(&ev(r#"{"event":"property-change","name":"time-pos","data":12.5}"#), &tx);
        t.handle(&ev(r#"{"event":"end-file","reason":"eof"}"#), &tx);
        t.handle(&ev(r#"{"event":"property-change","name":"path","data":"D:\\b.mkv"}"#), &tx);

        let mut rx = std::iter::from_fn(|| rx.try_recv().ok()).filter(|e| !matches!(e, PlayerEvent::Property(..)));
        assert!(matches!(rx.next().unwrap(), PlayerEvent::Progress { position, .. } if position == 12.5));
        assert!(matches!(rx.next().unwrap(), PlayerEvent::Finished { path, .. } if path == "D:\\a.mkv"));
        assert!(matches!(rx.next().unwrap(), PlayerEvent::Progress { path, .. } if path == "D:\\a.mkv"));
    }

    #[test]
    fn tracker_forwards_control_state_and_throttles_position() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut t = Tracker::default();
        let ev = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        // Playing: the second position, a frame later, is held back.
        t.handle(&ev(r#"{"event":"property-change","name":"time-pos","data":1.0}"#), &tx);
        t.handle(&ev(r#"{"event":"property-change","name":"time-pos","data":1.04}"#), &tx);
        t.handle(&ev(r#"{"event":"property-change","name":"hwdec-current","data":"d3d11va"}"#), &tx);
        // Paused: a seek's positions all go through, however close together.
        t.handle(&ev(r#"{"event":"property-change","name":"pause","data":true}"#), &tx);
        t.handle(&ev(r#"{"event":"property-change","name":"time-pos","data":11.04}"#), &tx);
        t.handle(&ev(r#"{"event":"property-change","name":"time-pos","data":1.04}"#), &tx);

        let props: Vec<PlayerEvent> =
            std::iter::from_fn(|| rx.try_recv().ok()).filter(|e| matches!(e, PlayerEvent::Property(..))).collect();
        assert_eq!(
            props,
            vec![
                PlayerEvent::Property("time-pos".into(), json!(1.0)),
                PlayerEvent::Property("pause".into(), json!(true)),
                PlayerEvent::Property("time-pos".into(), json!(1.04)),
                PlayerEvent::Property("time-pos".into(), json!(11.04)),
                PlayerEvent::Property("time-pos".into(), json!(1.04)),
            ]
        );
    }

    #[test]
    fn tracker_forwards_fullscreen_and_script_requests() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut t = Tracker::default();
        let ev = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        t.handle(&ev(r#"{"event":"property-change","name":"fullscreen","data":true}"#), &tx);
        t.handle(&ev(r#"{"event":"client-message","args":["kuro-app","pip"]}"#), &tx);
        t.handle(&ev(r#"{"event":"client-message","args":["some-other-script","x"]}"#), &tx);

        assert_eq!(rx.try_recv().unwrap(), PlayerEvent::Fullscreen(true));
        assert_eq!(rx.try_recv().unwrap(), PlayerEvent::Request("pip".into()));
        assert!(rx.try_recv().is_err());
    }
}
