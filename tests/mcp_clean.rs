//! `claybroom --mcp` end to end, driven over stdin/stdout like an AI tool, in a throw-away home
//! folder whose settings keep every scan inside it (no system folders, no external drives, no
//! large-file walk). Every line on stdout must be JSON-RPC.
//! - Read-only tools: `cargo test --test mcp_clean`.
//! - Cleaning (`--features mcp-clean`): the person's "no", the Settings switch, single-use plans,
//!   clients that can't ask the person, and that a confirmed clean removes exactly what was planned.
//! The server runs against a throw-away home: `CLAYBROOM_TEST_HOME` (debug builds) on every OS,
//! plus `HOME` and, on Windows, the temp and AppData variables it reads.
#![cfg(feature = "mcp")]

use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Lines, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// A location with / as the separator (Windows answers with \\).
fn slash(v: &Value) -> String {
    v.as_str().unwrap_or_default().replace('\\', "/")
}

/// Windows keeps app caches in the temp folder, where only what was quiet for a week is cleaned: make it old.
#[cfg(windows)]
fn make_old(p: &std::path::Path) {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 86_400);
    // FILE_WRITE_ATTRIBUTES, and FILE_FLAG_BACKUP_SEMANTICS to open a folder.
    let f = fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(p).unwrap();
    f.set_times(fs::FileTimes::new().set_modified(t).set_created(t)).unwrap();
}

struct Home {
    root: PathBuf,
    cache: PathBuf,
    trash: PathBuf,
}

impl Home {
    fn new(name: &str) -> Home {
        Home::at(std::env::temp_dir().join(format!("claybroom-{name}-{}", std::process::id())))
    }

    fn at(root: PathBuf) -> Home {
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // macOS's temp folder is behind a link (/var → /private/var); scans report the real path.
        let root = root.canonicalize().unwrap();
        let cache = if cfg!(target_os = "macos") {
            root.join("Library/Caches/com.example.app")
        } else if cfg!(windows) {
            root.join("AppData/Local/Temp/exampleapp")
        } else {
            root.join(".cache/exampleapp")
        };
        let trash = if cfg!(any(target_os = "macos", windows)) { root.join(".Trash") } else { root.join(".local/share/Trash/files") };
        for d in [&cache, &trash, &root.join("Downloads"), &root.join(".config")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(cache.join("blob"), vec![1u8; 300_000]).unwrap();
        #[cfg(windows)]
        for p in [cache.join("blob"), cache.clone()] {
            make_old(&p);
        }
        fs::write(trash.join("old.txt"), vec![2u8; 50_000]).unwrap();
        fs::write(root.join("Downloads/report.pdf"), vec![3u8; 80_000]).unwrap();
        fs::write(root.join(".config/user-dirs.dirs"), "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n").unwrap();
        let h = Home { root, cache, trash };
        h.allow(true, false);
        h
    }

    /// Where Claybroom keeps settings, logs and locks for a test home.
    fn configs(&self) -> Vec<PathBuf> {
        vec![self.root.join(".config/claybroom")]
    }

    /// Settings › "Let AI tools clean junk", as the app would save it.
    fn allow(&self, on: bool, broker: bool) {
        self.settings(json!({ "mcp_clean": on, "mcp_broker": broker }));
    }

    /// Write settings.json: scans stay inside the test home, plus `extra`.
    fn settings(&self, extra: Value) {
        let mut s = json!({ "scan_system": false, "scan_external": false, "scan_large_files": false });
        s.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        for d in self.configs() {
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("settings.json"), s.to_string()).unwrap();
        }
    }

    fn download(&self) -> PathBuf {
        self.root.join("Downloads/report.pdf")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// An AI tool talking to `claybroom --mcp`; `answer` is what the person says to the next prompt.
struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    n: u64,
    /// The server's reply to `initialize`.
    init: Value,
    /// A 2026-07-28 client: no `initialize`; this goes in every request's `_meta`.
    meta: Option<Value>,
    answer: Value,
    prompts: Vec<String>,
}

impl Client {
    #[cfg(feature = "mcp-clean")]
    fn start(home: &Home, can_prompt: bool) -> Client {
        Client::start_as(home, can_prompt, "full", &[])
    }

    /// `privacy` "2026" starts a 2026-07-28 client (full privacy).
    fn start_as(home: &Home, can_prompt: bool, privacy: &str, env: &[(&str, &str)]) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_claybroom"))
            .arg("--mcp")
            .args(match privacy {
                "" => vec![], // no --privacy: Settings › AI tools decides
                "2026" => vec!["--privacy", "full"],
                p => vec!["--privacy", p],
            })
            .envs(env.iter().copied())
            .env("CLAYBROOM_TEST_HOME", &home.root)
            .env("HOME", &home.root)
            .env("XDG_CONFIG_HOME", home.root.join(".config"))
            .env("USERPROFILE", &home.root)
            .env("TEMP", home.root.join("AppData/Local/Temp"))
            .env("TMP", home.root.join("AppData/Local/Temp"))
            .env("LOCALAPPDATA", home.root.join("AppData/Local"))
            .env("APPDATA", home.root.join("AppData/Roaming"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start claybroom --mcp");
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let caps = if can_prompt { json!({"elicitation": {}}) } else { json!({}) };
        let meta = (privacy == "2026").then(|| {
            json!({
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": caps,
                "io.modelcontextprotocol/clientInfo": {"name": "test-2026", "version": "1"}
            })
        });
        let mut c = Client { child, stdin, lines, n: 0, init: Value::Null, meta, answer: json!({"action": "decline"}), prompts: vec![] };
        if c.meta.is_some() {
            return c;
        }
        c.init = c.ask("initialize", json!({"protocolVersion": "2025-11-25", "capabilities": caps, "clientInfo": {"name": "test", "version": "1"}}));
        writeln!(c.stdin, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
        c
    }

    fn ask(&mut self, method: &str, mut params: Value) -> Value {
        if let Some(m) = &self.meta {
            params["_meta"] = m.clone();
        }
        self.n += 1;
        writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params})).unwrap();
        loop {
            let line = self.lines.next().expect("server closed stdout").unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON-RPC on stdout: {line}"));
            if msg["method"] == "elicitation/create" {
                self.prompts.push(msg["params"]["message"].as_str().unwrap_or("").to_string());
                writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "id": msg["id"], "result": self.answer})).unwrap();
                continue;
            }
            if msg["id"] == self.n {
                assert!(msg.get("error").is_none(), "{method} failed: {msg}");
                return msg["result"].clone();
            }
        }
    }

    /// (is an error, the tool's JSON or text)
    fn call(&mut self, name: &str, args: Value) -> (bool, Value) {
        let r = self.ask("tools/call", json!({"name": name, "arguments": args}));
        let text = r["content"][0]["text"].as_str().unwrap_or("").to_string();
        (r["isError"] == true, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    #[cfg(feature = "mcp-clean")]
    fn scan(&mut self) -> Value {
        let (err, scan) = self.call("scan_start", json!({"scope": "junk", "wait_secs": 20}));
        assert!(!err && scan["state"] == "done", "{scan}");
        scan["scan_id"].clone()
    }

    #[cfg(feature = "mcp-clean")]
    fn plan_download(&mut self, sid: &Value) -> Value {
        let (_, dl) = self.call("list_items", json!({"scan_id": sid, "category": "downloads"}));
        let (err, plan) = self.call("plan_clean", json!({"scan_id": sid, "item_ids": [dl["items"][0]["id"]]}));
        assert!(!err && plan["to_trash"]["items"] == 1, "{plan}");
        assert!(plan["confirmation"].as_str().unwrap().starts_with("prompt"), "{plan}");
        plan["plan_id"].clone()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn an_ai_tool_can_scan_and_read_results() {
    let home = Home::new("mcp-read");
    let copy = vec![7u8; 600_000]; // over the default 500 KB duplicate limit
    fs::create_dir_all(home.root.join("Documents")).unwrap();
    fs::write(home.root.join("Documents/report.pdf"), &copy).unwrap();
    fs::write(home.root.join("Downloads/report (1).pdf"), &copy).unwrap();
    let mut c = Client::start_as(&home, false, "names", &[]);
    assert_eq!(c.init["serverInfo"]["name"], "claybroom");
    assert!(c.init["instructions"].as_str().unwrap().contains("untrusted"));

    let tools = c.ask("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    // The cleaning tools exist only in an `mcp-clean` build.
    assert_eq!(tools.len(), if cfg!(feature = "mcp-clean") { 14 } else { 11 });
    for t in tools.iter().filter(|t| !["commit_clean", "cancel_plan"].contains(&t["name"].as_str().unwrap())) {
        assert_eq!(t["annotations"]["readOnlyHint"], true, "{} must be read-only", t["name"]);
    }

    let (_, st) = c.call("claybroom_status", json!({}));
    if !cfg!(feature = "mcp-clean") {
        assert!(st["cleaning"].as_str().is_some_and(|t| t.contains("read-only") && t.contains("Claybroom window")), "{st}");
    }
    let (err, scan) = c.call("scan_start", json!({"scope": "duplicates", "wait_secs": 20}));
    assert!(!err && scan["state"] == "done", "{scan}");
    let (_, dups) = c.call("list_duplicates", json!({"scan_id": scan["scan_id"]}));
    assert_eq!(dups["total"], 1, "{dups}");
    let g = &dups["groups"][0];
    assert_eq!((g["copies"].as_u64(), g["others"].as_array().map(Vec::len), g["more"].as_u64()), (Some(2), Some(1), Some(0)), "{g}");
    // Every copy of the group, with the kept one marked.
    let (_, all) = c.call("list_duplicates", json!({"scan_id": scan["scan_id"], "group_id": g["group"]}));
    let copies = all["copies"].as_array().unwrap();
    assert_eq!(copies.len(), 2);
    let home_text = home.root.to_string_lossy().into_owned();
    assert!(copies.iter().all(|c| c["location"].as_str().unwrap().starts_with('~') && !c["location"].as_str().unwrap().contains(&home_text)), "home stays private: {copies:?}");
    assert_eq!(copies.iter().filter(|c| c["keep"] == true).count(), 1);
    assert_eq!(copies.iter().find(|c| c["keep"] == true).unwrap()["id"], g["keep"]["id"]);

    // One summary call says what each category is, whether it comes back, and its biggest items.
    let (_, junk) = c.call("scan_start", json!({"scope": "junk", "wait_secs": 20}));
    assert!(junk.get("replaced").is_none(), "the first junk scan replaces nothing: {junk}");
    let (_, again) = c.call("scan_start", json!({"scope": "duplicates", "folders": ["~/Documents"], "wait_secs": 20}));
    assert_eq!(again["replaced"], scan["scan_id"], "a second duplicate scan says it replaced the first: {again}");
    let (_, sum) = c.call("scan_summary", json!({"scan_id": junk["scan_id"]}));
    assert_eq!(sum["done"], json!(["junk"]), "{sum}");
    let cats = sum["junk"]["categories"].as_array().unwrap();
    assert!(cats.iter().all(|c| c["items"].as_u64() > Some(0) && c["top"].as_array().is_some_and(|t| !t.is_empty() && t.len() <= 3)), "{sum}");
    let caches = cats.iter().find(|c| c["category"] == "app_caches").expect("app caches");
    assert!(caches["comes_back"] == true && caches["about"].as_str().is_some_and(|a| a.contains("rebuilt")) && caches["disposal"] == "delete", "{caches}");
    let dl = cats.iter().find(|c| c["category"] == "downloads").expect("downloads");
    assert!(dl["comes_back"] == false && dl["disposal"] == "trash", "{dl}");
    assert!(sum["junk"]["already_clean"].as_array().is_some_and(|a| a.iter().any(|x| x == "log_files")), "{sum}");
    let item = &caches["top"][0];
    assert!(item["location"].as_str().unwrap().starts_with('~') && item["size"].is_string() && item.get("bytes").is_none() && item.get("browser").is_none(), "{item}");
    assert!(item["modified"].as_str().is_some_and(|d| d.len() == 10 && d.as_bytes()[4] == b'-'), "ISO date: {item}");

    // Where the space goes: folder sizes, biggest first, and one level further in.
    fs::create_dir_all(home.root.join("Movies/raw")).unwrap();
    fs::write(home.root.join("Movies/raw/talk.mov"), vec![1u8; 3_000_000]).unwrap();
    let (_, sp) = c.call("scan_start", json!({"scope": "space", "wait_secs": 20}));
    let (_, top) = c.call("space_by_folder", json!({"scan_id": sp["scan_id"]}));
    assert_eq!(slash(&top["folders"][0]["location"]), "~/Movies", "{top}");
    assert!(top["folders"][0]["share"].as_str().is_some_and(|s| s.ends_with('%')), "{top}");
    let (_, movies) = c.call("space_by_folder", json!({"scan_id": sp["scan_id"], "folder": "~/Movies"}));
    assert_eq!(slash(&movies["folders"][0]["location"]), "~/Movies/raw", "{movies}");
    let (err, _) = c.call("space_by_folder", json!({"scan_id": sp["scan_id"], "folder": "/etc"}));
    assert!(err, "outside the home folder is refused");
    let (_, s2) = c.call("scan_summary", json!({"scan_id": sp["scan_id"]}));
    assert_eq!(slash(&s2["space"]["biggest_folders"][0]["location"]), "~/Movies", "{s2}");
    drop(c);
    // Read-only: everything is still there.
    assert!(home.root.join("Downloads/report (1).pdf").exists() && home.download().exists());
    assert!(home.cache.join("blob").exists() && home.trash.join("old.txt").exists());
}

#[cfg(feature = "mcp-clean")]
#[test]
fn an_ai_tool_cleans_only_what_the_person_allowed() {
    let home = Home::new("mcp-clean");
    let mut c = Client::start(&home, true);
    let sid = c.scan();

    // 1. A personal file: the person says no, then answers yes without ticking the box. It stays.
    let plan = c.plan_download(&sid);
    let (err, res) = c.call("commit_clean", json!({"plan_id": plan}));
    assert!(!err && res["removed"] == 0, "{res}");
    assert!(c.prompts[0].contains("move to the Trash: 1 item"), "{}", c.prompts[0]);
    c.answer = json!({"action": "accept", "content": {"remove": false}});
    let plan2 = c.plan_download(&sid);
    let (err, res) = c.call("commit_clean", json!({"plan_id": plan2}));
    assert!(!err && res["removed"] == 0, "{res}");
    assert_eq!(c.prompts.len(), 2);
    assert!(home.download().exists());

    // 2. A plan is single use.
    assert!(c.call("commit_clean", json!({"plan_id": plan})).0, "a used plan must be refused");

    // 3. With the Settings switch off, nothing is removed and nobody is even asked.
    home.allow(false, false);
    let (_, plan) = c.call("plan_clean", json!({"scan_id": sid, "categories": ["app_caches"]}));
    assert!(plan["confirmation"].as_str().unwrap().starts_with("off"), "{plan}");
    c.answer = json!({"action": "accept", "content": {"remove": true}});
    assert!(c.call("commit_clean", json!({"plan_id": plan["plan_id"]})).0);
    assert_eq!(c.prompts.len(), 2);
    assert!(home.cache.join("blob").exists());

    // 4. Switch on: caches plus emptying the Trash, confirmed, are removed; nothing else is.
    home.allow(true, false);
    let (_, plan) = c.call("plan_clean", json!({"scan_id": sid, "categories": ["app_caches", "trash"]}));
    assert_eq!(plan["to_trash"]["items"], 0, "{plan}");
    assert!(plan["delete_forever"]["items"].as_u64().unwrap() >= 2, "{plan}");
    let (err, res) = c.call("commit_clean", json!({"plan_id": plan["plan_id"]}));
    assert!(!err && res["failed"] == 0, "{res}");
    assert_eq!(c.prompts.len(), 3);
    assert!(!home.cache.join("blob").exists() && home.cache.exists(), "the cache's contents go, the folder stays");
    assert!(!home.trash.join("old.txt").exists());
    assert!(home.download().exists());
    drop(c);

    // The audit log names only files inside the test home.
    let audit = home.configs().into_iter().map(|d| d.join("mcp-audit.jsonl")).find(|p| p.exists()).expect("audit log");
    let paths: Vec<String> = fs::read_to_string(audit).unwrap().lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()?["path"].as_str().map(String::from)).collect();
    assert!(!paths.is_empty() && paths.iter().all(|p| p.starts_with(home.root.to_str().unwrap())), "{paths:?}");
}

#[cfg(feature = "mcp-clean")]
#[test]
fn a_tool_that_cannot_ask_the_person_cleans_no_personal_files() {
    let home = Home::new("mcp-noprompt");
    let mut c = Client::start(&home, false);
    let sid = c.scan();
    let plan = c.plan_download(&sid);
    let (err, msg) = c.call("commit_clean", json!({"plan_id": plan}));
    assert!(err && msg.to_string().contains("Claybroom window"), "{msg}");
    assert!(home.download().exists());
    // Junk alone needs no prompt, so it still works, but not while another process cleans.
    let lock = home.configs()[0].join("clean.lock");
    fs::write(&lock, std::process::id().to_string()).unwrap(); // this test process: alive
    let (_, plan) = c.call("plan_clean", json!({"scan_id": sid, "categories": ["app_caches"]}));
    let (err, msg) = c.call("commit_clean", json!({"plan_id": plan["plan_id"]}));
    assert!(err && msg.to_string().contains("already cleaning"), "{msg}");
    assert!(home.cache.join("blob").exists());
    // A process that's gone: its lock is taken over (Windows waits 10 minutes, so remove it there).
    fs::write(&lock, "999999").unwrap();
    if cfg!(windows) {
        fs::remove_file(&lock).unwrap();
    }
    let (_, plan) = c.call("plan_clean", json!({"scan_id": sid, "categories": ["app_caches"]}));
    let (err, res) = c.call("commit_clean", json!({"plan_id": plan["plan_id"]}));
    assert!(!err && res["removed"].as_u64().unwrap() >= 1, "{res}");
    assert!(!home.cache.join("blob").exists());
    assert!(!lock.exists(), "the lock is released after the clean");
}

/// A confirmed personal file goes to the Trash. Linux only: there the Trash follows $HOME, while on
/// macOS the trash crate asks Finder, which uses the real account's Trash.
#[cfg(all(target_os = "linux", feature = "mcp-clean"))]
#[test]
fn a_confirmed_download_goes_to_the_trash() {
    let home = Home::new("mcp-totrash");
    let mut c = Client::start(&home, true);
    let sid = c.scan();
    let plan = c.plan_download(&sid);
    c.answer = json!({"action": "accept", "content": {"remove": true}});
    let (err, res) = c.call("commit_clean", json!({"plan_id": plan}));
    assert!(!err && res["moved_to_trash"] == 1 && res["removed"] == 1, "{res}");
    assert!(!home.download().exists());
    assert!(home.trash.join("report.pdf").exists(), "in the Trash, not deleted");
}

/// macOS: with "Let AI tools use Claybroom's Full Disk Access" on, `--mcp` pipes to a separate
/// `--mcp-broker` process (started directly here; a real one is started by `open`), and the same
/// tools, prompts and cleaning work through it.
#[cfg(all(target_os = "macos", feature = "mcp-clean"))]
#[test]
fn the_broker_serves_the_same_tools() {
    // A short home: socket paths are capped at 104 bytes.
    let home = Home::at(PathBuf::from(format!("/tmp/cb{}", std::process::id())));
    home.allow(true, true);
    let mut c = Client::start_as(&home, true, "full", &[("CLAYBROOM_TEST_BROKER", "1"), ("CLAYBROOM_BROKER_IDLE_SECS", "3")]);
    let (_, st) = c.call("claybroom_status", json!({}));
    assert_eq!(st["via_claybroom_app"], true, "{st}");
    let sid = c.scan();
    let plan = c.plan_download(&sid);
    let (err, res) = c.call("commit_clean", json!({"plan_id": plan}));
    assert!(!err && res["removed"] == 0, "{res}");
    assert_eq!(c.prompts.len(), 1, "the prompt reaches the AI tool through the broker");
    let (_, plan) = c.call("plan_clean", json!({"scan_id": sid, "categories": ["app_caches"]}));
    let (err, res) = c.call("commit_clean", json!({"plan_id": plan["plan_id"]}));
    assert!(!err && res["removed"].as_u64().unwrap() >= 1, "{res}");
    assert!(!home.cache.join("blob").exists());
    // At most 4 AI tools at once: a fifth is served in-process instead.
    let env = [("CLAYBROOM_TEST_BROKER", "1"), ("CLAYBROOM_BROKER_IDLE_SECS", "3")];
    let mut more: Vec<Client> = (0..3).map(|_| Client::start_as(&home, true, "full", &env)).collect();
    for m in &mut more {
        assert_eq!(m.call("claybroom_status", json!({})).1["via_claybroom_app"], true);
    }
    let mut fifth = Client::start_as(&home, true, "full", &env);
    assert_eq!(fifth.call("claybroom_status", json!({})).1["via_claybroom_app"], false);
    drop(fifth);
    drop(more);
    drop(c);
    // With the switch off, the same command serves in-process.
    home.allow(true, false);
    let mut c = Client::start(&home, true);
    assert_eq!(c.call("claybroom_status", json!({})).1["via_claybroom_app"], false);
    drop(c);
    std::thread::sleep(std::time::Duration::from_secs(5)); // the broker exits when idle
    assert!(!home.configs()[0].join("broker/mcp.sock").exists(), "an idle broker cleans up");
}

/// A 2026-07-28 client can't be asked mid-call, so the confirmation comes back as an
/// "input required" result (MRTR) and the client retries with the person's answer.
#[cfg(feature = "mcp-clean")]
#[test]
fn a_2026_client_confirms_by_retrying_with_the_answer() {
    let home = Home::new("mcp-mrtr");
    let mut c = Client::start_as(&home, true, "2026", &[]);
    let sid = c.scan();
    // First call: the form, not a clean.
    let commit = |c: &mut Client, plan: &Value, extra: Value| {
        let mut p = json!({"name": "commit_clean", "arguments": {"plan_id": plan}});
        if let Value::Object(m) = extra {
            p.as_object_mut().unwrap().extend(m);
        }
        c.ask("tools/call", p)
    };
    let plan = c.plan_download(&sid);
    let r = commit(&mut c, &plan, json!({}));
    assert_eq!(r["resultType"], "input_required", "{r}");
    assert!(r["inputRequests"]["confirm"]["params"]["message"].as_str().unwrap().contains("move to the Trash: 1 item"), "{r}");
    let state = r["requestState"].clone();
    // The person declines: nothing removed.
    let r = commit(&mut c, &plan, json!({"requestState": state, "inputResponses": {"confirm": {"action": "decline"}}}));
    assert!(r["content"][0]["text"].as_str().unwrap().contains("didn't confirm"), "{r}");
    assert!(home.download().exists());

    // A retry that was never sent the form doesn't count, even with "accept".
    let plan = c.plan_download(&sid);
    let r = commit(&mut c, &plan, json!({"requestState": plan.clone(), "inputResponses": {"confirm": {"action": "accept", "content": {"remove": true}}}}));
    assert_eq!(r["isError"], true, "{r}");
    assert!(home.download().exists());

    // The person accepts emptying the Trash: it's emptied.
    let (_, plan) = c.call("plan_clean", json!({"scan_id": sid, "categories": ["trash"]}));
    let plan = plan["plan_id"].clone();
    let r = commit(&mut c, &plan, json!({}));
    let state = r["requestState"].clone();
    let r = commit(&mut c, &plan, json!({"requestState": state, "inputResponses": {"confirm": {"action": "accept", "content": {"remove": true}}}}));
    assert_ne!(r["isError"], true, "{r}");
    assert!(!home.trash.join("old.txt").exists());
    drop(c);

    // A 2026 client that can't show forms gets a refusal, and nothing is removed.
    let mut c = Client::start_as(&home, false, "2026", &[]);
    let sid = c.scan();
    let plan = c.plan_download(&sid);
    // The gap between AI cleans holds across processes: this new one must wait too...
    let r = commit(&mut c, &plan, json!({}));
    assert!(r["content"][0]["text"].as_str().unwrap().contains("One clean per"), "{r}");
    // ...until 30 seconds have passed (made to have passed here).
    for d in home.configs() {
        let _ = fs::remove_file(d.join("mcp-last-commit"));
    }
    let r = commit(&mut c, &plan, json!({}));
    assert!(r["isError"] == true && r["content"][0]["text"].as_str().unwrap().contains("can't show a confirmation prompt"), "{r}");
    assert!(home.download().exists());
}

/// Settings › AI tools: turning AI tools off leaves only a status that says so, and with no
/// --privacy in the AI tool's setup the privacy chosen in Settings applies.
#[test]
fn settings_decide_whether_and_what_ai_tools_see() {
    let home = Home::new("mcp-settings");
    home.settings(json!({ "mcp_enabled": false }));
    let mut c = Client::start_as(&home, false, "", &[]);
    let tools = c.ask("tools/list", json!({}));
    let names: Vec<&str> = tools["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["claybroom_status"]);
    let (_, st) = c.call("claybroom_status", json!({}));
    assert_eq!(st["enabled"], false, "{st}");
    // Turned back on: the very same server answers again (checked on every request).
    home.settings(json!({ "mcp_privacy": 0 }));
    assert!(c.ask("tools/list", json!({}))["tools"].as_array().unwrap().len() >= 10);
    let (_, st) = c.call("claybroom_status", json!({}));
    assert_eq!(st["enabled"], true);
    drop(c);
    // A fresh server with no --privacy uses Settings: 0 is sizes and counts only.
    let mut c = Client::start_as(&home, false, "", &[]);
    assert_eq!(c.call("claybroom_status", json!({})).1["privacy"], "minimal");
}
