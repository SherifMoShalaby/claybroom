//! Cleaning over MCP end to end (`cargo test --features mcp-clean --test mcp_clean`), in a
//! throw-away home folder whose settings keep every scan inside it (no system folders, no
//! external drives, no large-file walk). Checks the person's "no", the Settings switch, single-use
//! plans, and that a confirmed clean removes exactly what was planned.
#![cfg(all(unix, feature = "mcp-clean"))]

use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn config_dirs(home: &Path) -> Vec<PathBuf> {
    vec![home.join("Library/Application Support/claybroom"), home.join(".config/claybroom")]
}

fn write_settings(home: &Path, allow: bool) {
    let s = json!({ "scan_system": false, "scan_external": false, "scan_large_files": false, "mcp_clean": allow });
    for d in config_dirs(home) {
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("settings.json"), s.to_string()).unwrap();
    }
}

#[test]
fn an_ai_tool_cleans_only_what_the_person_allowed() {
    let home = std::env::temp_dir().join(format!("claybroom-mcp-clean-test-{}", std::process::id())).canonicalize_or_self();
    let _ = fs::remove_dir_all(&home);
    let cache = if cfg!(target_os = "macos") { home.join("Library/Caches/com.example.app") } else { home.join(".cache/exampleapp") };
    let trash = if cfg!(target_os = "macos") { home.join(".Trash") } else { home.join(".local/share/Trash/files") };
    for d in [&cache, &trash, &home.join("Downloads"), &home.join(".config")] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(cache.join("blob"), vec![1u8; 300_000]).unwrap();
    fs::write(trash.join("old.txt"), vec![2u8; 50_000]).unwrap();
    fs::write(home.join("Downloads/report.pdf"), vec![3u8; 80_000]).unwrap();
    fs::write(home.join(".config/user-dirs.dirs"), "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n").unwrap();
    write_settings(&home, true);

    let mut child = Command::new(env!("CARGO_BIN_EXE_claybroom"))
        .args(["--mcp", "--privacy", "full"])
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start claybroom --mcp");
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    // What the "person" answers to the next confirmation prompt, and the prompts seen.
    let mut answer = "decline";
    let mut prompts: Vec<String> = vec![];
    let mut ask = |id: u64, method: &str, params: Value, answer: &str, prompts: &mut Vec<String>| -> Value {
        if id == 0 {
            writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "method": method})).unwrap();
            return Value::Null;
        }
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        loop {
            let line = lines.next().expect("server closed stdout").unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON-RPC on stdout: {line}"));
            if msg["method"] == "elicitation/create" {
                prompts.push(msg["params"]["message"].as_str().unwrap_or("").to_string());
                let reply = if answer == "accept" { json!({"action": "accept", "content": {"remove": true}}) } else { json!({"action": answer}) };
                writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": msg["id"], "result": reply})).unwrap();
                continue;
            }
            if msg["id"] == id {
                assert!(msg.get("error").is_none(), "{method} failed: {msg}");
                return msg["result"].clone();
            }
        }
    };
    ask(1, "initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {"elicitation": {}}, "clientInfo": {"name": "test", "version": "1"}}), answer, &mut prompts);
    ask(0, "notifications/initialized", Value::Null, answer, &mut prompts);
    let mut n = 10;
    let mut call = |name: &str, args: Value, answer: &str, prompts: &mut Vec<String>| -> (bool, Value) {
        n += 1;
        let r = ask(n, "tools/call", json!({"name": name, "arguments": args}), answer, prompts);
        let text = r["content"][0]["text"].as_str().unwrap_or("").to_string();
        (r["isError"] == true, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    };


    let (err, scan) = call("scan_start", json!({"scope": "junk", "wait_secs": 20}), answer, &mut prompts);
    assert!(!err && scan["state"] == "done", "{scan}");
    let sid = scan["scan_id"].clone();

    // 1. A personal file: the person says no, so it stays.
    let (_, dl) = call("list_items", json!({"scan_id": sid, "category": "downloads"}), answer, &mut prompts);
    let dl_id = dl["items"][0]["id"].clone();
    assert!(dl["items"][0]["location"].as_str().unwrap().starts_with(home.to_str().unwrap()), "{dl}");
    let (err, plan) = call("plan_clean", json!({"scan_id": sid, "item_ids": [dl_id]}), answer, &mut prompts);
    assert!(!err && plan["to_trash"]["items"] == 1, "{plan}");
    assert!(plan["confirmation"].as_str().unwrap().starts_with("prompt"), "{plan}");
    let (err, res) = call("commit_clean", json!({"plan_id": plan["plan_id"]}), "decline", &mut prompts);
    assert!(!err && res["removed"] == 0, "{res}");
    assert!(home.join("Downloads/report.pdf").exists());
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("move to the Trash: 1 item"), "{}", prompts[0]);

    // 2. A plan is single use.
    let (err, _) = call("commit_clean", json!({"plan_id": plan["plan_id"]}), answer, &mut prompts);
    assert!(err, "a used plan must be refused");

    // 3. With the Settings switch off, nothing is removed and nobody is even asked.
    write_settings(&home, false);
    let (_, plan) = call("plan_clean", json!({"scan_id": sid, "categories": ["app_caches"]}), answer, &mut prompts);
    assert!(plan["confirmation"].as_str().unwrap().starts_with("off"), "{plan}");
    let (err, _) = call("commit_clean", json!({"plan_id": plan["plan_id"]}), "accept", &mut prompts);
    assert!(err);
    assert_eq!(prompts.len(), 1);
    assert!(cache.join("blob").exists());

    // 4. Switch on: caches plus emptying the Trash, confirmed, are removed; nothing else is.
    write_settings(&home, true);
    let (_, plan) = call("plan_clean", json!({"scan_id": sid, "categories": ["app_caches", "trash", "saved_form_data"]}), answer, &mut prompts);
    assert_eq!(plan["to_trash"]["items"], 0, "{plan}");
    assert!(plan["delete_forever"]["items"].as_u64().unwrap() >= 2, "{plan}");
    answer = "accept";
    let (err, res) = call("commit_clean", json!({"plan_id": plan["plan_id"]}), answer, &mut prompts);
    assert!(!err && res["failed"] == 0, "{res}");
    assert_eq!(prompts.len(), 2);
    assert!(!cache.join("blob").exists() && cache.exists(), "the cache's contents go, the folder stays");
    assert!(!trash.join("old.txt").exists());
    assert!(home.join("Downloads/report.pdf").exists());

    drop(call);
    drop(ask);
    let _ = child.kill();
    let _ = child.wait();
    // The audit log names only files inside the test home.
    let audit = config_dirs(&home).into_iter().map(|d| d.join("mcp-audit.jsonl")).find(|p| p.exists()).expect("audit log");
    let paths: Vec<String> = fs::read_to_string(audit).unwrap().lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()?["path"].as_str().map(String::from)).collect();
    assert!(!paths.is_empty() && paths.iter().all(|p| p.starts_with(home.to_str().unwrap())), "{paths:?}");
    let _ = fs::remove_dir_all(&home);
}

trait CanonOrSelf {
    fn canonicalize_or_self(self) -> PathBuf;
}

impl CanonOrSelf for PathBuf {
    /// macOS's temp folder is behind a link (/var → /private/var); scans report the real path.
    fn canonicalize_or_self(self) -> PathBuf {
        fs::create_dir_all(&self).ok();
        self.canonicalize().unwrap_or(self)
    }
}
