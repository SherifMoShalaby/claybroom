//! macOS: let MCP scans use Claybroom's own Full Disk Access (docs/mcp-design.md §7).
//!
//! macOS checks privacy permissions against the app that started a process, so `claybroom --mcp`
//! run by an AI tool gets the AI tool's access, not Claybroom's. With Settings › "Let AI tools use
//! Claybroom's Full Disk Access" on (off by default), `--mcp` becomes a byte pipe: it starts
//! `claybroom --mcp-broker` through LaunchServices (`open -n -g`), so Claybroom is that process's
//! responsible app, and copies stdin/stdout to and from the broker's Unix socket. The broker runs
//! the same MCP server per connection. Anything that fails falls back to serving in-process.
//!
//! The broker is a confused deputy: any process of this user can start `claybroom --mcp` and read
//! what Claybroom's access can see. That's why it has its own switch, and why cleaning keeps its
//! own gates (the cleaning switch, a prompt for personal files).
use crate::mcp::{Privacy, Server};
use crate::{clean, schedule};
use rmcp::ServiceExt;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Bumped when the pipe and the broker stop understanding each other.
const PROTOCOL: u32 = 1;
const IDLE_SECS: u64 = 600;
const START_WAIT: Duration = Duration::from_secs(8);
/// AI tools connected at once; more are turned away (each holds its own scans in memory).
const MAX_CONNECTIONS: usize = 4;

/// `<config>/claybroom/broker/mcp.sock`; the folder is private to this user (0700).
fn socket() -> PathBuf {
    schedule::dir().join("broker").join("mcp.sock")
}

/// macOS caps socket paths at 104 bytes; a longer one can't be used.
fn usable(p: &Path) -> bool {
    p.as_os_str().len() < 100
}

fn hello(privacy: Privacy) -> String {
    format!(
        "{{\"claybroom_broker\":{PROTOCOL},\"version\":\"{}\",\"privacy\":\"{}\"}}\n",
        env!("CARGO_PKG_VERSION"),
        format!("{privacy:?}").to_lowercase()
    )
}

/// This broker's program file was replaced since it started (an update): it's running old code.
fn replaced() -> bool {
    use std::os::unix::fs::MetadataExt;
    static AT_START: std::sync::OnceLock<Option<(u64, u64)>> = std::sync::OnceLock::new();
    let id = || std::env::current_exe().ok().and_then(|e| std::fs::metadata(e).ok()).map(|m| (m.dev(), m.ino()));
    let start = *AT_START.get_or_init(id);
    start.is_some() && id() != start
}

/// The Claybroom.app this binary is in, if any (…/Claybroom.app/Contents/MacOS/claybroom).
fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// Connect and say hello; `None` if no broker answers with the same protocol.
fn connect(privacy: Privacy) -> Option<UnixStream> {
    let mut s = UnixStream::connect(socket()).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    s.write_all(hello(privacy).as_bytes()).ok()?;
    let mut ok = [0u8; 3];
    s.read_exact(&mut ok).ok()?;
    s.set_read_timeout(None).ok()?;
    (&ok == b"ok\n").then_some(s)
}

/// Start the broker so that Claybroom, not the AI tool, is its responsible app.
fn launch() -> bool {
    #[cfg(debug_assertions)]
    if std::env::var_os("CLAYBROOM_TEST_BROKER").is_some() {
        // Tests: start it directly (no app bundle in a cargo build). Never in a release build.
        return std::env::current_exe().is_ok_and(|exe| {
            Command::new(exe).arg("--mcp-broker").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
        });
    }
    let Some(app) = bundle() else { return false };
    // -n: a new instance even when the Claybroom window or tray is running (it would drop the
    // arguments); -g: stay in the background. All three streams are nulled: stdout is the protocol.
    Command::new("open")
        .args(["-n", "-g", "-a"])
        .arg(app)
        .args(["--args", "--mcp-broker"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `claybroom --mcp` with the switch on: pipe to the broker. Returns false, having read nothing
/// from stdin, when it can't, so the caller serves in-process instead.
pub fn pipe(privacy: Privacy) -> bool {
    if !schedule::read_settings().mcp_broker || !usable(&socket()) {
        return false;
    }
    let stream = connect(privacy).or_else(|| {
        if !launch() {
            return None;
        }
        let until = Instant::now() + START_WAIT;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(150));
            if let Some(s) = connect(privacy) {
                return Some(s);
            }
        }
        None
    });
    let Some(stream) = stream else { return false };
    let Ok(mut up) = stream.try_clone() else { return false };
    // stdin → broker; on EOF, tell the broker we're done writing.
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut up);
        let _ = up.shutdown(std::net::Shutdown::Write);
    });
    // broker → stdout until the broker hangs up.
    let mut down = stream;
    let mut out = std::io::stdout().lock();
    let mut buf = [0u8; 16 * 1024];
    while let Ok(n) = down.read(&mut buf) {
        if n == 0 || out.write_all(&buf[..n]).and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    true
}

/// `claybroom --mcp-broker`: serve MCP on the socket until idle. Started by `open`, so it has no
/// terminal; it never opens a window, the tray or writes settings.
pub fn serve() {
    replaced(); // remember which program file this broker started from
    let sock = socket();
    if !usable(&sock) || !schedule::read_settings().mcp_broker {
        return;
    }
    let dir = sock.parent().unwrap().to_path_buf();
    let _ = std::fs::create_dir_all(schedule::dir());
    if std::fs::DirBuilder::new().mode(0o700).create(&dir).is_err() && !dir.is_dir() {
        return;
    }
    // Only this user's folder, only this user's access: refuse a folder someone else made or opened up.
    // SAFETY: getuid has no preconditions and can't fail.
    let uid = unsafe { libc::getuid() };
    let Ok(meta) = std::fs::symlink_metadata(&dir) else { return };
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return;
    }
    // One broker at a time: two launched together would race to unlink and bind the socket and
    // leave one running but unreachable. The lock is held for the broker's whole life.
    let Some(_one) = clean::CleanLock::take_in(&dir, "broker.lock") else { return };
    // Never take over a socket a running broker still answers.
    if UnixStream::connect(&sock).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&sock);
    // LaunchServices starts it as a regular app; take it out of the Dock and the app switcher.
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(mtm).setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Prohibited);
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
    rt.block_on(async move {
        let Ok(listener) = tokio::net::UnixListener::bind(&sock) else { return };
        let live = Arc::new(AtomicUsize::new(0));
        let idle = idle_secs();
        let mut last = Instant::now();
        loop {
            let accepted = tokio::select! {
                a = listener.accept() => Some(a),
                _ = tokio::time::sleep(Duration::from_secs(1)) => None,
            };
            if live.load(Ordering::SeqCst) > 0 {
                last = Instant::now();
            }
            let Some(Ok((stream, _))) = accepted else {
                if last.elapsed().as_secs() >= idle {
                    break;
                }
                continue;
            };
            // Same user only, and only while the person still allows it.
            if stream.peer_cred().map_or(true, |c| c.uid() != uid) || live.load(Ordering::SeqCst) >= MAX_CONNECTIONS || !schedule::read_settings().mcp_broker {
                continue;
            }
            last = Instant::now();
            live.fetch_add(1, Ordering::SeqCst);
            let live = live.clone();
            tokio::spawn(async move {
                let _ = session(stream).await;
                live.fetch_sub(1, Ordering::SeqCst);
            });
        }
        let _ = std::fs::remove_file(&sock);
    });
}

/// The hello's limits: a few hundred bytes, sent right after connecting.
const HELLO_MAX: u64 = 4096;
const HELLO_SECS: u64 = 5;

async fn session(stream: tokio::net::UnixStream) -> std::io::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    let (r, mut w) = stream.into_split();
    let mut r = tokio::io::BufReader::new(r);
    // The hello is one short line, sent at once: a peer that stays silent or sends a huge line
    // would otherwise hold one of the MAX_CONNECTIONS slots (and keep the broker from idling out).
    let mut line = String::new();
    let mut hello = (&mut r).take(HELLO_MAX);
    match tokio::time::timeout(Duration::from_secs(HELLO_SECS), hello.read_line(&mut line)).await {
        Ok(Ok(_)) if line.ends_with('\n') => {}
        _ => return Ok(()),
    }
    let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
    if v["claybroom_broker"] != PROTOCOL {
        return Ok(()); // the pipe falls back to serving in-process
    }
    // Another version is asking. If this broker's own app was updated under it, step aside so
    // the newer one can start; either way, don't answer with code of another version.
    if v["version"] != env!("CARGO_PKG_VERSION") {
        if replaced() {
            std::process::exit(0);
        }
        return Ok(());
    }
    w.write_all(b"ok\n").await?;
    let mut server = Server::new(Privacy::parse(v["privacy"].as_str()));
    server.via_broker = true;
    if let Ok(s) = server.serve((r, w)).await {
        let _ = s.waiting().await;
    }
    Ok(())
}

fn idle_secs() -> u64 {
    #[cfg(debug_assertions)]
    if let Some(s) = std::env::var("CLAYBROOM_BROKER_IDLE_SECS").ok().and_then(|s| s.parse().ok()) {
        return s;
    }
    IDLE_SECS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_names_the_protocol_and_privacy() {
        assert!(!replaced(), "this test binary wasn't replaced while running");
        let v: serde_json::Value = serde_json::from_str(&hello(Privacy::Minimal)).unwrap();
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(v["claybroom_broker"], PROTOCOL);
        assert_eq!(v["privacy"], "minimal");
        assert!(!usable(&PathBuf::from("/".repeat(120))));
    }
}
