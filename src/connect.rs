//! `claybroom --connect`: add Claybroom to the AI tools found on this computer, then check that it
//! answers. Each tool's own config file is edited in place: the first original is kept next to it
//! (`*.claybroom-backup`), links and files that don't parse are left alone, and a "claybroom" entry
//! that points at some other program is never overwritten.

use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const NAME: &str = "claybroom";

#[derive(Clone, Copy)]
enum Format {
    /// `{ "<key>": { "claybroom": { "command", "args" } } }`; VS Code also wants `"type": "stdio"`.
    Json { key: &'static str, typed: bool },
    /// `[mcp_servers.claybroom]` in Codex's config.toml.
    CodexToml,
    /// Claude Code keeps its servers in ~/.claude.json, which it rewrites itself: use its CLI.
    ClaudeCli,
}

pub struct Client {
    pub name: &'static str,
    format: Format,
    /// The config file (or, for Claude Code, the `claude` program).
    path: PathBuf,
}

/// The folder apps keep their settings in, below the home folder (so a test home works on every OS).
fn app_data() -> PathBuf {
    crate::clean::home().join(crate::clean::app_data_rel())
}

/// Where `claude` is: on PATH, or where its installers put it (apps opened from the Dock get no shell PATH).
fn claude_cli() -> Option<PathBuf> {
    // Tests only see what they put in the test home, not the PATH.
    let path = if crate::clean::test_home().is_some() { None } else { std::env::var_os("PATH") };
    claude_cli_in(&crate::clean::home(), path)
}

fn claude_cli_in(home: &Path, path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    // npm installs a claude.cmd launcher on Windows; the native installer a claude.exe.
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    let mut dirs: Vec<PathBuf> = path.map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend([home.join(".claude/local"), home.join(".local/bin"), home.join("AppData/Roaming/npm"), PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]);
    // npm installs under nvm: ~/.nvm/versions/node/<version>/bin, newest last.
    let mut nvm: Vec<PathBuf> = std::fs::read_dir(home.join(".nvm/versions/node")).into_iter().flatten().flatten().map(|e| e.path().join("bin")).collect();
    nvm.sort();
    dirs.extend(nvm.into_iter().rev());
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

/// A batch file (npm's claude.cmd) only runs through cmd.exe.
fn is_batch(cli: &Path) -> bool {
    cli.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// The line `cmd /D /S /C "<line>"` runs: each part quoted, the whole in one more pair of quotes
/// (with /S, cmd strips exactly that outer pair). Parts cmd would read as its own syntax
/// (quotes, %, !, ^, &, |, <, >, line breaks) are refused rather than escaped.
fn cmd_line(cli: &Path, args: &[&str]) -> Result<String, String> {
    let quote = |s: &str| -> Result<String, String> {
        if s.is_empty() || s.chars().any(|c| matches!(c, '"' | '%' | '!' | '^' | '&' | '|' | '<' | '>' | '\r' | '\n')) {
            return Err(format!("{s:?} has characters Windows' cmd can't pass on safely"));
        }
        Ok(if s.contains([' ', '\t', '(', ')', ',', ';', '=']) { format!("\"{s}\"") } else { s.to_string() })
    };
    let mut parts = vec![quote(&cli.to_string_lossy())?];
    for a in args {
        parts.push(quote(a)?);
    }
    Ok(format!("\"{}\"", parts.join(" ")))
}

/// Run the claude program with `args`; npm's claude.cmd goes through `cmd /C`.
fn claude(cli: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut c = if is_batch(cli) {
        let line = cmd_line(cli, args)?;
        let mut c = Command::new("cmd");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.raw_arg("/D /S /C").raw_arg(line);
        }
        #[cfg(not(windows))]
        c.args(["/D", "/S", "/C", &line]);
        c
    } else {
        let mut c = Command::new(cli);
        c.args(args);
        c
    };
    c.stdin(Stdio::null()).output().map_err(|e| e.to_string())
}

/// Every AI tool Claybroom knows how to connect, with where its setting lives.
pub fn clients() -> Vec<Client> {
    let home = crate::clean::home();
    let mcp = Format::Json { key: "mcpServers", typed: false };
    let mut v = vec![Client { name: "Claude Code", format: Format::ClaudeCli, path: claude_cli().unwrap_or_default() }];
    v.extend([
        Client { name: "Claude Desktop", format: mcp, path: app_data().join("Claude/claude_desktop_config.json") },
        Client { name: "Codex", format: Format::CodexToml, path: home.join(".codex/config.toml") },
        Client { name: "Cursor", format: mcp, path: home.join(".cursor/mcp.json") },
        Client { name: "VS Code", format: Format::Json { key: "servers", typed: true }, path: app_data().join("Code/User/mcp.json") },
        Client { name: "Windsurf", format: mcp, path: home.join(".codeium/windsurf/mcp_config.json") },
        Client { name: "Gemini CLI", format: mcp, path: home.join(".gemini/settings.json") },
        Client { name: "LM Studio", format: mcp, path: home.join(".lmstudio/mcp.json") },
    ]);
    v
}

impl Client {
    /// Installed here: the tool's own folder exists (or `claude` was found).
    pub fn found(&self) -> bool {
        match self.format {
            Format::ClaudeCli => self.path.is_file(),
            _ => self.path.parent().is_some_and(Path::is_dir),
        }
    }

    fn entry(&self, exe: &str) -> Value {
        match self.format {
            Format::Json { typed: true, .. } => json!({ "type": "stdio", "command": exe, "args": ["--mcp"] }),
            _ => json!({ "command": exe, "args": ["--mcp"] }),
        }
    }

    /// Add Claybroom (`on`) or take it out again.
    pub fn set(&self, exe: &str, on: bool) -> Result<Outcome, String> {
        match self.format {
            Format::Json { key, .. } => edit_json(&self.path, key, on.then(|| self.entry(exe))),
            Format::CodexToml => edit_toml(&self.path, on.then_some(exe)),
            Format::ClaudeCli => claude_code(&self.path, exe, on),
        }
    }

    /// Whether Claybroom is set up in this tool now, and for this copy of it.
    pub fn state(&self, exe: &str) -> State {
        let current = match self.format {
            Format::Json { key, .. } => read_json(&self.path).ok().and_then(|v| v.get(key)?.get(NAME)?.get("command")?.as_str().map(String::from)),
            Format::CodexToml => std::fs::read_to_string(&self.path).ok().and_then(|t| toml_section(&t).map(|(_, _, cmd)| cmd)),
            Format::ClaudeCli => claude_get(&self.path),
        };
        match current {
            None => State::Off,
            Some(c) if c == exe => State::On,
            Some(c) if ours(&c) => State::Moved,
            Some(_) => State::Other,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum State {
    Off,
    On,
    /// Set up for a Claybroom at another path (it was moved or replaced).
    Moved,
    /// A "claybroom" entry that runs some other program.
    Other,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Added,
    Updated,
    Unchanged,
    Removed,
    NotThere,
}

impl Outcome {
    pub fn text(&self) -> &'static str {
        match self {
            Outcome::Added => "connected",
            Outcome::Updated => "connected (updated to this copy of Claybroom)",
            Outcome::Unchanged => "already connected",
            Outcome::Removed => "disconnected",
            Outcome::NotThere => "wasn't connected",
        }
    }
}

/// A command that runs some Claybroom (by file name), so Claybroom may replace it.
fn ours(cmd: &str) -> bool {
    // Split on both separators: a Windows path is checked the same way on every system.
    cmd.rsplit(['/', '\\']).next().is_some_and(|n| n.to_ascii_lowercase().starts_with(NAME))
}

fn read_json(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
        Ok(t) if t.trim().is_empty() => Ok(json!({})),
        Ok(t) => serde_json::from_str(&t).map_err(|_| "its settings file isn't plain JSON, so it was left alone; add Claybroom by hand".into()),
    }
}

/// Write `text` to `path` the safe way: keep the first original as a backup, then write a temporary
/// file next to it and rename it over the original, so a crash never leaves half a file.
fn write_safely(path: &Path, text: &str) -> Result<(), String> {
    let backup = PathBuf::from(format!("{}.claybroom-backup", path.display()));
    if path.exists() && !backup.exists() {
        std::fs::copy(path, &backup).map_err(|e| e.to_string())?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = PathBuf::from(format!("{}.claybroom-tmp", path.display()));
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn not_a_link(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err("its settings file is a link, so it was left alone; add Claybroom by hand".into()),
        _ => Ok(()),
    }
}

/// Put `entry` under `key.claybroom`, or remove it when `entry` is None. Other servers and settings stay as they were.
fn edit_json(path: &Path, key: &str, entry: Option<Value>) -> Result<Outcome, String> {
    not_a_link(path)?;
    let mut doc = read_json(path)?;
    let Some(root) = doc.as_object_mut() else { return Err("its settings file has an unexpected shape, so it was left alone".into()) };
    let servers = root.entry(key).or_insert_with(|| Value::Object(Map::new()));
    let Some(servers) = servers.as_object_mut() else { return Err(format!("\"{key}\" in its settings file has an unexpected shape, so it was left alone")) };
    let old = servers.get(NAME).cloned();
    if let Some(cmd) = old.as_ref().map(|o| o.get("command").and_then(Value::as_str).unwrap_or_default())
        && !ours(cmd)
    {
        return Err("it already has a \"claybroom\" entry that runs another program, so it was left alone".into());
    }
    let outcome = match (&old, &entry) {
        (None, None) => return Ok(Outcome::NotThere),
        (Some(_), None) => {
            servers.remove(NAME);
            Outcome::Removed
        }
        (Some(o), Some(e)) if o == e => return Ok(Outcome::Unchanged),
        (o, Some(e)) => {
            servers.insert(NAME.into(), e.clone());
            if o.is_some() { Outcome::Updated } else { Outcome::Added }
        }
    };
    write_safely(path, &(serde_json::to_string_pretty(&doc).unwrap() + "\n"))?;
    Ok(outcome)
}

/// The `[mcp_servers.claybroom]` section: its first and last line numbers, and its command.
fn toml_section(text: &str) -> Option<(usize, usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.trim() == "[mcp_servers.claybroom]")?;
    let end = (start + 1..lines.len()).find(|&i| lines[i].trim_start().starts_with('[')).unwrap_or(lines.len());
    let cmd = lines[start + 1..end]
        .iter()
        .find_map(|l| l.trim().strip_prefix("command").map(|r| r.trim_start().trim_start_matches('=').trim()))
        .and_then(|v| serde_json::from_str::<String>(v).ok().or_else(|| Some(v.trim_matches('\'').to_string())))
        .unwrap_or_default();
    Some((start, end, cmd))
}

/// Add or update Codex's `[mcp_servers.claybroom]` (exe = Some) or remove it. Everything else in the file is kept as written.
fn edit_toml(path: &Path, exe: Option<&str>) -> Result<Outcome, String> {
    not_a_link(path)?;
    let text = match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r.map_err(|e| e.to_string())?,
    };
    // JSON string escaping also suits TOML basic strings (backslashes and quotes in Windows paths).
    let section = exe.map(|e| format!("[mcp_servers.claybroom]\ncommand = {}\nargs = [\"--mcp\"]\n", serde_json::to_string(e).unwrap()));
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let outcome = match (toml_section(&text), &section) {
        (None, None) => return Ok(Outcome::NotThere),
        (None, Some(s)) => {
            if text.contains("mcp_servers.claybroom") || text.lines().any(|l| l.trim_start().starts_with("claybroom")) {
                return Err("its config.toml mentions claybroom in a way Claybroom doesn't edit, so it was left alone".into());
            }
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.extend(s.lines().map(String::from));
            Outcome::Added
        }
        (Some((_, _, cmd)), _) if !ours(&cmd) => return Err("it already has a \"claybroom\" entry that runs another program, so it was left alone".into()),
        (Some((a, b, _)), None) => {
            lines.drain(a..b);
            Outcome::Removed
        }
        (Some((a, b, cmd)), Some(s)) => {
            if Some(cmd.as_str()) == exe {
                return Ok(Outcome::Unchanged);
            }
            // Keep a blank line before the next section if there was one.
            let blank = lines[a..b].last().is_some_and(|l| l.trim().is_empty());
            lines.splice(a..b, s.lines().map(String::from).chain(blank.then(String::new)));
            Outcome::Updated
        }
    };
    write_safely(path, &(lines.join("\n") + "\n"))?;
    Ok(outcome)
}

/// The command Claude Code runs for "claybroom", if it has one (user scope).
fn claude_get(cli: &Path) -> Option<String> {
    let out = claude(cli, &["mcp", "get", NAME]).ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.trim().strip_prefix("Command:").map(|c| c.trim().to_string()))
}

fn claude_code(cli: &Path, exe: &str, on: bool) -> Result<Outcome, String> {
    if !cli.is_file() {
        return Err("the claude program wasn't found".into());
    }
    let run = |args: &[&str]| -> Result<(), String> {
        let out = claude(cli, args)?;
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("claude mcp failed").to_string()) }
    };
    let current = claude_get(cli);
    if current.as_deref().is_some_and(|c| !ours(c)) {
        return Err("it already has a \"claybroom\" server that runs another program, so it was left alone".into());
    }
    match (current, on) {
        (None, false) => Ok(Outcome::NotThere),
        (Some(_), false) => run(&["mcp", "remove", "--scope", "user", NAME]).map(|_| Outcome::Removed),
        (Some(c), true) if c == exe => Ok(Outcome::Unchanged),
        (had, true) => {
            if had.is_some() {
                run(&["mcp", "remove", "--scope", "user", NAME])?;
            }
            run(&["mcp", "add", "--transport", "stdio", "--scope", "user", NAME, "--", exe, "--mcp"])?;
            Ok(if had.is_some() { Outcome::Updated } else { Outcome::Added })
        }
    }
}

/// Start `exe --mcp` the way an AI tool would and ask for its status. Ok = it answered.
pub fn self_test(exe: &str) -> Result<String, String> {
    let mut child = Command::new(exe)
        .arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("couldn't start it: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["id"] == 2
            {
                let _ = tx.send(v);
                return;
            }
        }
    });
    let msgs = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "claybroom-connect", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "claybroom_status", "arguments": {}}}),
    ];
    for m in msgs {
        let _ = writeln!(stdin, "{m}");
    }
    let got = rx.recv_timeout(Duration::from_secs(15));
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    let v = got.map_err(|_| "it didn't answer within 15 seconds".to_string())?;
    let text = v["result"]["content"][0]["text"].as_str().unwrap_or_default();
    match serde_json::from_str::<Value>(text).ok().and_then(|s| s["enabled"].as_bool()) {
        Some(false) => Ok("answers, but AI tools are turned off in Settings › AI tools".into()),
        _ if v.get("result").is_some() => Ok("answers".into()),
        _ => Err("it answered with an error".into()),
    }
}

/// The program path AI tools should run.
pub fn exe() -> String {
    crate::shell::exe().map(|p| p.display().to_string()).unwrap_or_else(|| NAME.into())
}

/// Connect (or disconnect) every tool found, or just the named ones. One line per tool.
pub fn run(on: bool, only: &[String]) -> Vec<String> {
    let exe = exe();
    let mut out = Vec::new();
    for c in clients().iter().filter(|c| only.is_empty() || only.iter().any(|n| n.eq_ignore_ascii_case(c.name) || n.eq_ignore_ascii_case(&c.name.replace(' ', "-")))) {
        if !c.found() {
            if !only.is_empty() {
                out.push(format!("{}: not found on this computer", c.name));
            }
            continue;
        }
        out.push(match c.set(&exe, on) {
            Ok(o) => format!("{}: {}", c.name, o.text()),
            Err(e) => format!("{}: skipped, {e}", c.name),
        });
    }
    if out.is_empty() {
        out.push("No AI tools that Claybroom can connect to were found.".into());
    } else if on {
        out.push(match self_test(&exe) {
            Ok(s) => format!("Check: Claybroom {s}. Restart the AI tools to pick it up."),
            Err(e) => format!("Check failed: {e}."),
        });
    }
    out
}

/// One line per tool: found or not, and whether it's connected.
pub fn list() -> Vec<String> {
    let exe = exe();
    clients()
        .iter()
        .map(|c| {
            let s = if !c.found() {
                "not found"
            } else {
                match c.state(&exe) {
                    State::Off => "found, not connected",
                    State::On => "connected",
                    State::Moved => "connected to another copy of Claybroom (connect again to update)",
                    State::Other => "has a \"claybroom\" entry for another program",
                }
            };
            format!("{}: {s}", c.name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("claybroom-connect-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn json_keeps_other_servers_and_backs_up_once() {
        let d = tmp("json");
        let f = d.join("mcp.json");
        std::fs::write(&f, r#"{"zeta": 1, "mcpServers": {"other": {"command": "x"}}}"#).unwrap();
        let e = json!({"command": "/Apps/claybroom", "args": ["--mcp"]});
        assert_eq!(edit_json(&f, "mcpServers", Some(e.clone())).unwrap(), Outcome::Added);
        assert_eq!(edit_json(&f, "mcpServers", Some(e)).unwrap(), Outcome::Unchanged);
        let v = read_json(&f).unwrap();
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["zeta"], 1);
        // Key order is kept, so the person's file reads the same.
        assert!(std::fs::read_to_string(&f).unwrap().find("zeta") < std::fs::read_to_string(&f).unwrap().find("mcpServers"));
        let moved = json!({"command": "/New/Claybroom.exe", "args": ["--mcp"]});
        assert_eq!(edit_json(&f, "mcpServers", Some(moved)).unwrap(), Outcome::Updated);
        // The backup is the very first original, not an intermediate version.
        assert!(!std::fs::read_to_string(d.join("mcp.json.claybroom-backup")).unwrap().contains("claybroom"));
        assert_eq!(edit_json(&f, "mcpServers", None).unwrap(), Outcome::Removed);
        assert_eq!(edit_json(&f, "mcpServers", None).unwrap(), Outcome::NotThere);
        assert_eq!(read_json(&f).unwrap()["mcpServers"]["other"]["command"], "x");
    }

    #[test]
    fn json_leaves_foreign_entries_bad_files_and_links_alone() {
        let d = tmp("foreign");
        let e = json!({"command": "/Apps/claybroom", "args": ["--mcp"]});
        let f = d.join("a.json");
        std::fs::write(&f, r#"{"mcpServers": {"claybroom": {"command": "/usr/bin/python3"}}}"#).unwrap();
        assert!(edit_json(&f, "mcpServers", Some(e.clone())).is_err());
        assert!(edit_json(&f, "mcpServers", None).is_err());
        let bad = d.join("b.json");
        std::fs::write(&bad, "{ // comments\n}").unwrap();
        assert!(edit_json(&bad, "mcpServers", Some(e.clone())).is_err());
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{ // comments\n}");
        #[cfg(unix)]
        {
            let link = d.join("c.json");
            std::os::unix::fs::symlink(&f, &link).unwrap();
            assert!(edit_json(&link, "mcpServers", Some(e)).is_err());
        }
        // A new file is created when the tool has none yet.
        let new = d.join("sub/new.json");
        assert_eq!(edit_json(&new, "servers", Some(json!({"type": "stdio", "command": "claybroom"}))).unwrap(), Outcome::Added);
    }

    #[test]
    fn claude_cmd_lines_are_quoted_for_cmd() {
        let cli = Path::new(r"C:\Users\Ana Lee\AppData\Roaming\npm\claude.cmd");
        assert!(is_batch(cli) && is_batch(Path::new("x.BAT")) && !is_batch(Path::new("claude.exe")) && !is_batch(Path::new("claude")));
        let exe = r"C:\Program Files\Claybroom\claybroom.exe";
        assert_eq!(
            cmd_line(cli, &["mcp", "add", "--scope", "user", "claybroom", "--", exe, "--mcp"]).unwrap(),
            r#""" C:\Users\Ana Lee\AppData\Roaming\npm\claude.cmd" mcp add --scope user claybroom -- "C:\Program Files\Claybroom\claybroom.exe" --mcp""#.replacen("\" ", "\"", 1)
        );
        // Anything cmd would treat as its own syntax is refused, never passed on.
        for bad in [r"C:\a&b\claybroom.exe", r"C:\100%\claybroom.exe", "C:\\x\"y", "a|b", "a^b", "a!b", ""] {
            assert!(cmd_line(cli, &["mcp", "add", bad]).is_err(), "{bad}");
        }
    }

    /// The real thing on Windows: a fake npm claude.cmd in the test home, found and run through cmd.
    #[cfg(windows)]
    #[test]
    fn finds_and_runs_npm_claude_cmd() {
        let d = tmp("npm");
        let npm = d.join("AppData/Roaming/npm");
        std::fs::create_dir_all(&npm).unwrap();
        // Answers `mcp get claybroom` like Claude Code, echoing back the arguments it was given.
        std::fs::write(npm.join("claude.cmd"), "@echo off\r\nif \"%1 %2 %3\"==\"mcp get claybroom\" (\r\n  echo claybroom:\r\n  echo   Command: C:\\Program Files\\Claybroom\\claybroom.exe\r\n  exit /b 0\r\n)\r\nexit /b 1\r\n").unwrap();
        let cli = npm.join("claude.cmd");
        assert_eq!(claude_get(&cli).as_deref(), Some(r"C:\Program Files\Claybroom\claybroom.exe"));
        // The same search --connect uses finds it in %APPDATA%\\npm.
        assert_eq!(claude_cli_in(&d, None).unwrap(), cli);
    }

    #[test]
    fn codex_toml_section_is_added_updated_and_removed_in_place() {
        let d = tmp("toml");
        let f = d.join("config.toml");
        let before = "model = \"o4\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        std::fs::write(&f, before).unwrap();
        assert_eq!(edit_toml(&f, Some("C:\\Apps\\claybroom.exe")).unwrap(), Outcome::Added);
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(t.starts_with(before) && t.contains("command = \"C:\\\\Apps\\\\claybroom.exe\""));
        assert_eq!(toml_section(&t).unwrap().2, "C:\\Apps\\claybroom.exe");
        assert_eq!(edit_toml(&f, Some("C:\\Apps\\claybroom.exe")).unwrap(), Outcome::Unchanged);
        assert_eq!(edit_toml(&f, Some("/usr/bin/claybroom")).unwrap(), Outcome::Updated);
        assert_eq!(edit_toml(&f, None).unwrap(), Outcome::Removed);
        assert_eq!(std::fs::read_to_string(&f).unwrap().trim_end(), before.trim_end());
        std::fs::write(&f, "[mcp_servers.claybroom]\ncommand = \"/bin/sh\"\n").unwrap();
        assert!(edit_toml(&f, Some("/usr/bin/claybroom")).is_err());
    }
}
