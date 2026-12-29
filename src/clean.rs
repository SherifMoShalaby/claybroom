//! Finding and removing clutter, browser data, large files and duplicates.
//! The rules come from MECHANICS.md.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use walkdir::WalkDir;

/// What a running scan or clean is doing, for the progress ring.
#[derive(Default, Clone)]
pub struct Status {
    pub text: String,
    /// 0..=1
    pub frac: f32,
    pub found: u64,
    /// The part of the ring the current step fills: it moves from `base` over `span`.
    pub base: f32,
    pub span: f32,
    /// Super Clean: what this step found, once it's finished.
    pub notes: Vec<String>,
    /// The person pressed Cancel: long loops stop early and the results are thrown away.
    pub cancel: bool,
}

pub type Progress = Arc<Mutex<Status>>;

pub fn say(p: &Progress, s: impl Into<String>) {
    p.lock().unwrap().text = s.into();
}

pub fn set_frac(p: &Progress, f: f32) {
    p.lock().unwrap().frac = f.clamp(0.0, 1.0);
}

fn add_found(p: &Progress, bytes: u64) {
    p.lock().unwrap().found += bytes;
}

/// Ask a running scan to stop (its loops check `cancelled`).
pub fn cancel(p: &Progress) {
    p.lock().unwrap().cancel = true;
}

pub fn cancelled(p: &Progress) -> bool {
    p.lock().unwrap().cancel
}

pub fn reset(p: &Progress) {
    *p.lock().unwrap() = Status::default();
}

// ---------- settings ----------

pub const LARGE_FILE_SIZES: [u64; 6] = [
    250_000_000, 500_000_000, 1_000_000_000, 2_000_000_000, 5_000_000_000, 10_000_000_000,
];
pub const DUP_SIZES: [u64; 5] = [16_000, 500_000, 1_000_000, 10_000_000, 50_000_000];
pub const LARGE_APP_SIZES: [u64; 6] = [
    500_000_000, 1_000_000_000, 2_000_000_000, 5_000_000_000, 10_000_000_000, 15_000_000_000,
];
/// Folders inside ~/Library/Caches and ~/Library/Logs that are never cleaned.
pub const USER_CACHE_EXCLUDES: [&str; 3] = ["com.apple.Safari/Extensions", "fontconfig", "Java"];
pub const USER_LOG_EXCLUDES: [&str; 0] = [];
/// Helper files macOS leaves on external drives (config.json SystemMeta.ExternalDisk).
pub const DRIVE_JUNK_DIRS: [&str; 3] = [".fseventsd", ".Spotlight-V100", ".TemporaryItems"];
pub const DRIVE_JUNK_FILES: [&str; 2] = [".DS_Store", ".VolumeIcon.icns"];
pub const DRIVE_JUNK_PREFIX: &str = "._";
/// A temp entry is left unticked when anything inside it changed in the last this many days: a program
/// may still be working there (Windows' temp folder holds working files, not only caches).
pub const TEMP_QUIET_DAYS: u64 = 7;
/// Statistics "enough space for about…" (bytes per picture, minute of video, song).
pub const PICTURE_BYTES: f64 = 3.0e6;
pub const VIDEO_MINUTE_BYTES: f64 = 16.0e6;
pub const SONG_BYTES: f64 = 4.0e6;

/// Inside an external drive's Trash (`/Volumes/<drive>/.Trashes/…`).
pub fn in_drive_trash(p: &Path) -> bool {
    p.components().any(|c| c.as_os_str() == ".Trashes")
}

pub fn is_drive_junk(name: &str, is_dir: bool) -> bool {
    if is_dir {
        DRIVE_JUNK_DIRS.contains(&name)
    } else {
        DRIVE_JUNK_FILES.contains(&name) || name.starts_with(DRIVE_JUNK_PREFIX)
    }
}

/// Unused-app limits in days: 1, 3, 6 months and 1 year.
pub const UNUSED_DAYS: [(u64, &str); 4] =
    [(30, "1 month"), (91, "3 months"), (182, "6 months"), (365, "1 year")];

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub scan_system: bool,
    pub scan_downloads: bool,
    pub scan_external: bool,
    pub scan_large_files: bool,
    pub large_file_idx: usize,
    /// Look for large files on the whole startup disk, not only the home folder.
    /// Off by default: it takes much longer.
    pub large_whole_disk: bool,
    pub dup_min_idx: usize,
    pub dup_ignore_hidden: bool,
    pub dup_to_trash: bool,
    pub large_app_idx: usize,
    pub unused_idx: usize,
    pub photos_to_trash: bool,
    /// Analyze photos also looks in the Photos app library (macOS); photos to remove from it are
    /// put in an album in Photos, never deleted as files.
    pub photos_library: bool,
    /// Settings › Trash: empty Trash items older than TRASH_DAYS[trash_days_idx] on start.
    pub trash_auto: bool,
    pub trash_days_idx: usize,
    /// Settings › Alerts.
    pub alert_clutter: bool,
    pub alert_clutter_idx: usize,
    pub alert_disk: bool,
    pub alert_disk_idx: usize,
    /// Settings › Alerts: tell me when a removed app left files behind (macOS, CLAY-60).
    pub alert_leftovers: bool,
    /// Settings › Browser Cleaning: browsers left out of scans.
    pub browsers_off: Vec<String>,
    /// Settings › Browser Cleaning: delete only history older than
    /// HISTORY_AGES[history_age_idx]; per-browser schedules; sites whose cookies are kept.
    pub history_older: bool,
    pub history_age_idx: usize,
    pub schedules: std::collections::BTreeMap<String, crate::schedule::Schedule>,
    pub allowlist: Vec<String>,
    /// Settings › General › Appearance: 0 match the system's light/dark (default), 1 light, 2 dark.
    pub appearance: u8,
    /// Ask GitHub for a newer release when Claybroom starts. Off by default (nothing is sent
    /// anywhere unless the person turns it on).
    pub check_updates: bool,
    /// Settings › General: keep an icon in the menu bar / system tray, and keep running there
    /// when the window is closed.
    pub tray: bool,
    /// "Find duplicates with Claybroom" on folders' right-click menu.
    pub folder_action: bool,
    /// Settings › General: let AI tools clean over MCP (`claybroom --mcp`). Off by default, and
    /// no MCP tool can turn it on. Personal files still need a "yes" each time.
    pub mcp_clean: bool,
    /// Settings › General (macOS): AI tools' scans run in a Claybroom process started by macOS,
    /// so Claybroom's Full Disk Access applies instead of the AI tool's. Off by default.
    pub mcp_broker: bool,
    /// Settings › AI tools: answer AI tools at all (`claybroom --mcp`). On by default; when off,
    /// only `claybroom_status` answers, and it says so.
    pub mcp_enabled: bool,
    /// Settings › AI tools: what AI tools see when their setup passes no `--privacy`:
    /// 0 sizes and counts only, 1 names and `~/` locations (default), 2 full paths.
    pub mcp_privacy: u8,
}

pub const TRASH_DAYS: [u64; 5] = [1, 3, 7, 14, 30];
pub const CLUTTER_ALERT: [u64; 4] = [1_000_000_000, 2_000_000_000, 5_000_000_000, 10_000_000_000];
pub const DISK_ALERT: [u64; 4] = [5_000_000_000, 10_000_000_000, 20_000_000_000, 50_000_000_000];

// Default settings.
impl Default for Settings {
    fn default() -> Self {
        Self {
            scan_system: true,
            scan_downloads: true,
            scan_external: true,
            scan_large_files: true,
            large_file_idx: 2, // 1 GB
            large_whole_disk: false,
            dup_min_idx: 1,    // 500 KB
            dup_ignore_hidden: true,
            dup_to_trash: true, // Trash is safer for personal files
            large_app_idx: 1, // 1 GB
            unused_idx: 2,    // 6 months
            photos_to_trash: true,
            photos_library: true,
            trash_auto: false,     // off, 7 days
            trash_days_idx: 2,
            alert_clutter: true, // on, 2 GB
            alert_clutter_idx: 1,
            alert_disk: true, // on, 10 GB
            alert_disk_idx: 1,
            alert_leftovers: true,
            browsers_off: vec![],
            history_older: false, // off, 1 day
            history_age_idx: 0,
            schedules: Default::default(), // NEVER
            allowlist: vec![],
            appearance: 0,
            check_updates: false,
            tray: true,
            folder_action: true,
            mcp_clean: false,
            mcp_broker: false,
            mcp_enabled: true,
            mcp_privacy: 1,
        }
    }
}

// ---------- results ----------

#[derive(Clone, Default)]
pub struct Item {
    pub path: PathBuf,
    pub label: String,
    pub size: u64,
    pub selected: bool,
    /// Clean the folder's contents but keep the folder itself (app caches expect it).
    pub keep_dir: bool,
    pub excludes: Vec<PathBuf>,
    pub modified: Option<SystemTime>,
    /// Browser this belongs to, and its process names: it must be closed to clean.
    pub app: Option<&'static str>,
    pub procs: &'static [&'static str],
    /// A browser database that can be edited instead of deleted.
    pub db: crate::browser_pro::Db,
    /// Removed together with `path` (an Ollama model's data files that no other model uses).
    pub also: Vec<PathBuf>,
    pub temp: Temp,
}

/// Whether an item lies in a temp folder, and if a program may still be using it.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Temp {
    #[default]
    No,
    /// Nothing inside changed for TEMP_QUIET_DAYS: ticked like other junk, checked again before the clean.
    Quiet,
    /// Changed since: only the person can tick it, one by one.
    InUse,
}

#[derive(Clone)]
pub struct Category {
    pub title: String,
    pub tip: &'static str,
    pub items: Vec<Item>,
    pub to_trash: bool,
    pub open: bool,
    /// Browser data (for Statistics).
    pub browser: bool,
}

impl Category {
    pub fn size(&self) -> u64 {
        self.items.iter().map(|i| i.size).sum()
    }
    pub fn selected_size(&self) -> u64 {
        self.items.iter().filter(|i| i.selected).map(|i| i.size).sum()
    }
    pub fn selected_count(&self) -> usize {
        self.items.iter().filter(|i| i.selected).count()
    }
    /// The part in temp folders that programs may still be using.
    pub fn in_use_size(&self) -> u64 {
        self.items.iter().filter(|i| i.temp == Temp::InUse).map(|i| i.size).sum()
    }
    /// Tick or untick everything at once. Temp items in use stay out: they're ticked one by one.
    pub fn tick_all(&mut self, on: bool) {
        self.items.iter_mut().for_each(|i| i.selected = on && i.temp != Temp::InUse);
    }
    /// How many items count as "all" for the category's tick box: temp items in use only once ticked.
    pub fn tickable(&self) -> usize {
        self.items.iter().filter(|i| i.selected || i.temp != Temp::InUse).count()
    }
}

#[derive(Default, Clone)]
pub struct CleanReport {
    pub freed: u64,
    pub removed: usize,
    pub failed: usize,
    pub skipped: Vec<String>,
    /// Per category: (title, is browser data, bytes freed, items removed).
    pub by_cat: Vec<(String, bool, u64, usize)>,
    /// Things to tell the person afterwards.
    pub notes: Vec<String>,
    /// Items refused for lack of permission (path, bytes still there): offered to an administrator.
    pub needs_admin: Vec<(PathBuf, u64)>,
    /// What went to the Trash, so the clean can be undone (src/undo.rs).
    pub trashed: Vec<crate::undo::Trashed>,
}

// ---------- helpers ----------

/// Tests only (debug builds): a throw-away home folder, from `CLAYBROOM_TEST_HOME`. Windows finds
/// the home, AppData and Downloads through the system, not `HOME`/`USERPROFILE`, so this is how the
/// stdio tests sandbox it on every OS. Release builds never read it.
pub fn test_home() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    return std::env::var_os("CLAYBROOM_TEST_HOME").map(PathBuf::from);
    #[cfg(not(debug_assertions))]
    None
}

/// The Downloads folder (the test home's when there is one).
pub fn downloads() -> Option<PathBuf> {
    test_home().map(|h| h.join("Downloads")).or_else(dirs::download_dir)
}

pub fn home() -> PathBuf {
    test_home().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("/"))
}

pub fn protected(p: &Path) -> bool {
    #[cfg(target_os = "macos")]
    let list: &[&str] = &["/System/"];
    #[cfg(windows)]
    let list: &[&str] = &["C:\\Windows\\System32"];
    #[cfg(all(unix, not(target_os = "macos")))]
    let list: &[&str] = &["/usr/", "/bin/", "/sbin/", "/etc/", "/boot/", "/lib/"];
    let s = p.to_string_lossy();
    list.iter().any(|x| s.to_lowercase().starts_with(&x.to_lowercase())) || p.parent().is_none()
}

fn is_hidden(p: &Path) -> bool {
    p.file_name().map_or(false, |n| n.to_string_lossy().starts_with('.'))
}

/// Bytes a file really takes: its length, or less when it's sparse (a virtual disk that says
/// 500 GB but uses 20 GB).
pub(crate) fn used_bytes(m: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        m.len().min(m.blocks() * 512)
    }
    #[cfg(not(unix))]
    {
        m.len()
    }
}

/// Total size of a file or folder; never follows links, skips `excludes`.
pub fn size_of(p: &Path, excludes: &[PathBuf]) -> u64 {
    WalkDir::new(p)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|e| !excludes.iter().any(|x| e.path().starts_with(x)))
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| used_bytes(&m))
        .sum()
}

/// The latest change anywhere inside a file or folder. A folder's own date moves only when its direct
/// entries do, and copied or unpacked files keep their old dates, so on Windows the creation date counts too.
pub(crate) fn last_change(p: &Path) -> Option<SystemTime> {
    let when = |m: fs::Metadata| {
        let created = if cfg!(windows) { m.created().ok() } else { None };
        m.modified().ok().max(created)
    };
    WalkDir::new(p).follow_root_links(false).into_iter().filter_map(Result::ok).filter_map(|e| e.metadata().ok()).filter_map(when).max()
}

/// Changed within TEMP_QUIET_DAYS. An unknown date, or one in the future, counts as in use.
fn in_use(changed: Option<SystemTime>) -> bool {
    let quiet = std::time::Duration::from_secs(TEMP_QUIET_DAYS * 86_400);
    !changed.and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age >= quiet)
}

pub fn fmt_size(b: u64) -> String {
    let b = b as f64;
    match b {
        b if b >= 1e9 => format!("{:.2} GB", b / 1e9),
        b if b >= 1e6 => format!("{:.1} MB", b / 1e6),
        b if b >= 1e3 => format!("{:.0} KB", b / 1e3),
        _ => format!("{} bytes", b as u64),
    }
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// One scanning rule: every child of each root becomes an item.
pub(crate) struct Rule {
    roots: Vec<PathBuf>,
    excludes: Vec<&'static str>,
    keep_dir: bool,
    selected: bool,
    temp: bool,
}

pub(crate) fn rule(roots: Vec<PathBuf>, excludes: Vec<&'static str>, keep_dir: bool, selected: bool) -> Rule {
    Rule { roots, excludes, keep_dir, selected, temp: false }
}

/// Temp folders: ticked junk, except what changed in the last TEMP_QUIET_DAYS.
pub(crate) fn temp_rule(roots: Vec<PathBuf>) -> Rule {
    Rule { temp: true, ..rule(roots, vec![], true, true) }
}

pub(crate) fn run_rules(rules: Vec<Rule>, p: &Progress) -> Vec<Item> {
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for r in rules {
        for root in r.roots {
            let Ok(root) = root.canonicalize() else { continue };
            if !seen.insert(root.clone()) || protected(&root) {
                continue;
            }
            say(p, format!("Scanning {}", root.display()));
            let excludes: Vec<PathBuf> = r.excludes.iter().map(|x| root.join(x)).collect();
            let kids = children(&root);
            let n = kids.len().max(1) as f32;
            for (k, c) in kids.into_iter().enumerate() {
                if cancelled(p) {
                    break;
                }
                {
                    // Move the ring within this step as folders are measured.
                    let mut st = p.lock().unwrap();
                    st.frac = (st.base + st.span * k as f32 / n).max(st.frac).min(1.0);
                }
                // Never follow a link out of the folder being cleaned.
                if fs::symlink_metadata(&c).map_or(true, |m| m.file_type().is_symlink()) {
                    continue;
                }
                if excludes.contains(&c) || c.file_name().map_or(false, |n| n == ".DS_Store" || n == "desktop.ini") {
                    continue;
                }
                let ex: Vec<PathBuf> = excludes.iter().filter(|x| x.starts_with(&c)).cloned().collect();
                let size = size_of(&c, &ex);
                if size == 0 && r.keep_dir {
                    continue;
                }
                let label = c.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                add_found(p, size);
                let modified = if r.temp { last_change(&c) } else { fs::symlink_metadata(&c).and_then(|m| m.modified()).ok() };
                let temp = match r.temp {
                    false => Temp::No,
                    true if in_use(modified) => Temp::InUse,
                    true => Temp::Quiet,
                };
                items.push(Item { path: c, label, size, selected: r.selected && temp != Temp::InUse, keep_dir: r.keep_dir, excludes: ex, modified, temp, ..Default::default() });
            }
        }
    }
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items
}

/// Where apps keep their settings, below the home folder: `Library/Application Support` on macOS,
/// `AppData/Roaming` on Windows, `.config` on Linux.
pub(crate) fn app_data_rel() -> &'static str {
    if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else if cfg!(windows) {
        "AppData/Roaming"
    } else {
        ".config"
    }
}

/// AI tools' folders that only hold rebuildable data: (tool, folder, whether it's below the app-data
/// folder or the home folder, process names that mean the tool is running). Checked on macOS
/// (docs/ai-tools-storage.md); the same names elsewhere are estimated. Chats, sessions, models,
/// keys and settings are deliberately absent.
pub const AI_TOOL_CACHES: &[(&str, &str, bool, &[&str])] = &[
    ("Claude", "Claude/Cache", true, &["claude"]),
    ("Claude", "Claude/Code Cache", true, &["claude"]),
    ("Claude", "Claude/GPUCache", true, &["claude"]),
    ("Claude", "Claude/GraphiteDawnCache", true, &["claude"]),
    ("Claude", "Claude/Shared Dictionary", true, &["claude"]),
    ("Claude Code", ".claude/cache", false, &["claude"]),
    ("Codex", ".codex/cache", false, &["codex"]),
    ("Cursor", "Cursor/Cache", true, &["cursor"]),
    ("Cursor", "Cursor/CachedData", true, &["cursor"]),
    ("Cursor", "Cursor/logs", true, &["cursor"]),
    ("VS Code", "Code/Cache", true, &["code", "electron"]),
    ("VS Code", "Code/CachedData", true, &["code", "electron"]),
    ("VS Code", "Code/CachedExtensionVSIXs", true, &["code", "electron"]),
    ("VS Code", "Code/logs", true, &["code", "electron"]),
    ("LM Studio", ".lmstudio/server-logs", false, &["lm studio"]),
    ("Ollama", ".ollama/logs", false, &["ollama"]),
];

/// Copies of Claude Code that Claude Desktop downloads, one folder per version: all but the newest.
pub const AI_OLD_VERSIONS: &[&str] = &["Claude/claude-code", "Claude/claude-code-vm"];

/// Version folders sorted oldest first ("2.1.9" before "2.1.10").
fn by_version(mut v: Vec<PathBuf>) -> Vec<PathBuf> {
    let key = |p: &PathBuf| -> Vec<u64> { p.file_name().map(|n| n.to_string_lossy().split('.').map(|x| x.parse().unwrap_or(0)).collect()).unwrap_or_default() };
    v.sort_by_key(key);
    v
}

/// Downloaded AI models, one item per model (docs/ai-tools-storage.md). Ollama keeps a manifest
/// per model and shares data files ("blobs") between models: a model's item is its manifest plus
/// the blobs no other manifest uses. Hugging Face and LM Studio keep one folder per model.
fn scan_ai_models(h: &Path, p: &Progress) -> Vec<Item> {
    let mut items = Vec::new();
    let meta_time = |p: &Path| fs::symlink_metadata(p).and_then(|m| m.modified()).ok();
    // Ollama
    let ollama = env_path("OLLAMA_MODELS").filter(|_| test_home().is_none()).unwrap_or_else(|| h.join(".ollama/models"));
    let manifests: Vec<PathBuf> = WalkDir::new(ollama.join("manifests")).follow_links(false).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
    let blobs_of = |m: &Path| -> Vec<PathBuf> {
        let Some(v) = fs::read(m).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return vec![] };
        let digests = v["layers"].as_array().into_iter().flatten().chain(std::iter::once(&v["config"])).filter_map(|l| l["digest"].as_str());
        digests.map(|d| ollama.join("blobs").join(d.replace(':', "-"))).filter(|b| b.is_file()).collect()
    };
    let all: Vec<(PathBuf, Vec<PathBuf>)> = manifests.iter().map(|m| (m.clone(), blobs_of(m))).collect();
    for (m, blobs) in &all {
        let own: Vec<PathBuf> = blobs.iter().filter(|b| all.iter().filter(|(_, o)| o.contains(b)).count() == 1).cloned().collect();
        // .../manifests/<registry>/<namespace>/<model>/<tag>
        let parts: Vec<String> = m.strip_prefix(ollama.join("manifests")).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        let name = match parts.as_slice() {
            [_, ns, model, tag] if ns == "library" => format!("{model}:{tag}"),
            [_, ns, model, tag] => format!("{ns}/{model}:{tag}"),
            _ => parts.join("/"),
        };
        let size = own.iter().chain(std::iter::once(m)).filter_map(|b| fs::metadata(b).ok()).map(|m| used_bytes(&m)).sum();
        add_found(p, size);
        items.push(Item { path: m.clone(), label: format!("Ollama · {name}"), size, modified: meta_time(m), app: Some("Ollama"), procs: &["ollama"], also: own, ..Default::default() });
    }
    // Hugging Face: ~/.cache/huggingface/hub/models--<org>--<name>
    for d in children(&h.join(".cache/huggingface/hub")).into_iter().filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("models--"))) {
        let size = size_of(&d, &[]);
        if size == 0 {
            continue;
        }
        let name = d.file_name().unwrap().to_string_lossy().trim_start_matches("models--").replacen("--", "/", 1);
        add_found(p, size);
        items.push(Item { modified: meta_time(&d), label: format!("Hugging Face · {name}"), path: d, size, app: Some("Hugging Face"), ..Default::default() });
    }
    // LM Studio: <models>/<publisher>/<model>
    for root in [h.join(".lmstudio/models"), h.join(".cache/lm-studio/models")] {
        for publisher in children(&root).into_iter().filter(|d| d.is_dir()) {
            for d in children(&publisher).into_iter().filter(|d| d.is_dir()) {
                let size = size_of(&d, &[]);
                if size == 0 {
                    continue;
                }
                let name = format!("{}/{}", publisher.file_name().unwrap().to_string_lossy(), d.file_name().unwrap().to_string_lossy());
                add_found(p, size);
                items.push(Item { modified: meta_time(&d), label: format!("LM Studio · {name}"), path: d, size, app: Some("LM Studio"), procs: &["lm studio"], ..Default::default() });
            }
        }
    }
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items
}

fn scan_ai_tools(h: &Path, p: &Progress) -> Vec<Item> {
    let app = h.join(app_data_rel());
    let mut items = Vec::new();
    let mut add = |tool: &'static str, what: String, path: PathBuf, keep_dir: bool, procs: &'static [&'static str]| {
        if fs::symlink_metadata(&path).map_or(true, |m| !m.is_dir()) || protected(&path) {
            return;
        }
        let size = size_of(&path, &[]);
        if size == 0 {
            return;
        }
        add_found(p, size);
        let modified = fs::symlink_metadata(&path).and_then(|m| m.modified()).ok();
        items.push(Item { path, label: format!("{tool} · {what}"), size, selected: true, keep_dir, modified, app: Some(tool), procs, ..Default::default() });
    };
    for &(tool, rel, in_app, procs) in AI_TOOL_CACHES {
        let what = rel.rsplit('/').next().unwrap_or(rel).to_string();
        add(tool, what, if in_app { app.join(rel) } else { h.join(rel) }, true, procs);
    }
    for rel in AI_OLD_VERSIONS {
        let versions = by_version(children(&app.join(rel)).into_iter().filter(|c| c.is_dir()).collect());
        for old in versions.iter().take(versions.len().saturating_sub(1)) {
            let v = old.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            add("Claude", format!("old Claude Code {v}"), old.clone(), false, &["claude"]);
        }
    }
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items
}

#[cfg(target_os = "macos")]
fn glob_children(dir: PathBuf, sub: &str) -> Vec<PathBuf> {
    children(&dir).into_iter().map(|c| c.join(sub)).collect()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from)
}

// ---------- clutter ----------

pub fn scan_clutter(s: &Settings, p: &Progress) -> Vec<Category> {
    let h = home();
    // A test home is a sandbox: no system folders.
    let system = s.scan_system && test_home().is_none();
    let mut cats = Vec::new();
    let stages = 7.0 + s.scan_external as u8 as f32 + s.scan_large_files as u8 as f32;
    let mut push = |title: &str, tip: &'static str, to_trash: bool, rules: Vec<Rule>, p: &Progress| {
        say(p, format!("Scanning {title}"));
        {
            let mut st = p.lock().unwrap();
            st.base = st.frac;
            st.span = 1.0 / stages;
        }
        let items = run_rules(rules, p);
        let next = (p.lock().unwrap().base * stages + 1.0) / stages;
        set_frac(p, next);
        cats.push(Category { title: title.into(), tip, items, to_trash, open: false, browser: false });
    };

    // Application cache
    let mut caches = Vec::new();
    #[cfg(target_os = "macos")]
    {
        caches.push(rule(vec![h.join("Library/Caches")], USER_CACHE_EXCLUDES.to_vec(), true, true));
        caches.push(rule(glob_children(h.join("Library/Containers"), "Data/Library/Caches"), vec![], true, true));
        if system {
            caches.push(rule(vec!["/Library/Caches".into()], vec![], true, true));
            let darwin = std::process::Command::new("getconf").arg("DARWIN_USER_CACHE_DIR").output();
            if let Ok(o) = darwin {
                let d = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if !d.is_empty() {
                    caches.push(rule(vec![d.into()], vec!["com.apple.FontRegistry", "com.apple.metadata.mdworker"], true, true));
                }
            }
        }
    }
    #[cfg(windows)]
    {
        let mut roots: Vec<PathBuf> = env_path("TEMP").into_iter().collect();
        roots.extend(env_path("LOCALAPPDATA").map(|l| l.join("Temp")));
        caches.push(temp_rule(roots));
        if system {
            caches.push(temp_rule(vec![env_path("SystemRoot").unwrap_or("C:\\Windows".into()).join("Temp")]));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        caches.push(rule(vec![h.join(".cache")], vec!["fontconfig"], true, true));
        if system {
            caches.push(rule(vec!["/var/cache".into()], vec![], true, true));
        }
    }
    push("App caches", "Files apps keep to start faster. They are rebuilt when needed, so they're safe to remove.", false, caches, p);

    // Log files
    let mut logs = Vec::new();
    #[cfg(target_os = "macos")]
    {
        logs.push(rule(vec![h.join("Library/Logs")], USER_LOG_EXCLUDES.to_vec(), true, true));
        logs.push(rule(glob_children(h.join("Library/Containers"), "Data/Library/Logs"), vec![], true, true));
        if system {
            logs.push(rule(vec!["/Library/Logs".into()], vec![], true, true));
        }
    }
    #[cfg(windows)]
    {
        logs.push(rule(env_path("LOCALAPPDATA").map(|l| l.join("CrashDumps")).into_iter().collect(), vec![], true, true));
        if system {
            logs.push(rule(vec![env_path("SystemRoot").unwrap_or("C:\\Windows".into()).join("Logs")], vec![], true, true));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if system {
        logs.push(rule(vec!["/var/log".into()], vec![], true, true));
    }
    push("Log Files", "Records of activity, errors and crashes. Useful for fixing problems, otherwise just taking space.", false, logs, p);

    // Trash
    #[cfg(target_os = "macos")]
    let trash = vec![rule(vec![h.join(".Trash")], vec![], false, true)];
    #[cfg(windows)]
    let trash = vec![rule(
        match test_home() {
            Some(t) => vec![t.join(".Trash")],
            None => ('A'..='Z').flat_map(|d| children(Path::new(&format!("{d}:\\$Recycle.Bin")))).collect(),
        },
        vec![],
        false,
        true,
    )];
    #[cfg(all(unix, not(target_os = "macos")))]
    let trash = vec![rule(vec![h.join(".local/share/Trash/files"), h.join(".local/share/Trash/info")], vec![], false, true)];
    push("Trash", "Files you already moved to the Trash but haven't deleted yet.", false, trash, p);

    // Downloads (personal files: never preselected, go to the Trash)
    let mut dl = Vec::new();
    if s.scan_downloads {
        dl.push(rule(downloads().into_iter().collect(), vec![], false, false));
    }
    #[cfg(target_os = "macos")]
    dl.push(rule(
        [
            "MailDownloads",
            "Mail Downloads",
            "Library/MailDownloads",
            "Library/Mail Downloads",
            "Library/Containers/com.apple.mail/Data/MailDownloads",
            "Library/Containers/com.apple.mail/Data/Mail Downloads",
            "Library/Containers/com.apple.mail/Data/Library/Mail Downloads",
        ]
        .iter()
        .map(|x| h.join(x))
        .collect(),
        vec![],
        false,
        false,
    ));
    push("Downloads", "Everything in your Downloads folder. Check before removing: these are your files.", true, dl, p);

    // Development junk
    #[cfg_attr(all(unix, not(target_os = "macos")), allow(unused_mut))]
    let mut dev = vec![rule(vec![h.join(".npm/_cacache")], vec![], false, true)];
    #[cfg(windows)]
    dev.push(rule(env_path("LOCALAPPDATA").map(|l| l.join("npm-cache/_cacache")).into_iter().collect(), vec![], false, true));
    #[cfg(target_os = "macos")]
    dev.push(rule(
        vec![h.join("Library/Developer/Xcode/DerivedData"), h.join("Library/Developer/Xcode/Simulators")],
        vec![],
        false,
        true,
    ));
    push("Developer leftovers", "Temporary build files left by developer tools. They are rebuilt when needed.", false, dev, p);

    // AI models: personal (never ticked), to the Trash, removed a whole model at a time.
    say(p, "Scanning AI models".to_string());
    let items = scan_ai_models(&h, p);
    cats.push(Category {
        title: "AI models".into(),
        tip: "Language models downloaded by Ollama, LM Studio and Hugging Face tools. They can be downloaded again, but that takes time and data, so nothing here is ticked for you. Removed models go to the Trash, which frees the space once it's emptied.",
        items,
        to_trash: true,
        open: false,
        browser: false,
    });

    // AI tools: their caches, logs and old versions, never chats, sessions or models.
    say(p, "Scanning AI tools".to_string());
    let items = scan_ai_tools(&h, p);
    cats.push(Category {
        title: "AI tools".into(),
        tip: "Caches, logs and old versions kept by AI apps (Claude, Codex, Cursor, VS Code, LM Studio, Ollama). They are rebuilt when needed; chats, sessions and models are never listed here.",
        items,
        to_trash: false,
        open: false,
        browser: false,
    });

    #[cfg(target_os = "macos")]
    if s.scan_external {
        // A drive's .Trashes is that drive's Trash: it's listed (and emptied) with the Trash,
        // not hidden among helper files.
        let (trash, items): (Vec<Item>, Vec<Item>) = scan_external(p).into_iter().partition(|i| in_drive_trash(&i.path));
        if let Some(t) = cats.iter_mut().find(|c| c.title == "Trash") {
            t.items.extend(trash);
            t.items.sort_by(|a, b| b.size.cmp(&a.size));
        }
        cats.push(Category {
            title: "Junk on external drives".into(),
            tip: "Helper files macOS leaves on external drives (.DS_Store, ._ files, Spotlight and other indexes).",
            items,
            to_trash: false,
            open: false,
            browser: false,
        });
    }

    if s.scan_large_files {
        let min = LARGE_FILE_SIZES[s.large_file_idx.min(5)];
        let items = if s.large_whole_disk { scan_large_in(&computer_root(), &h, min, p) } else { scan_large_in(&h, &h, min, p) };
        cats.push(Category {
            title: "Large Files".into(),
            tip: if s.large_whole_disk { "Big files anywhere on your computer outside the system, over the size set in Settings." } else { "Big files in your home folder, over the size set in Settings." },
            items,
            to_trash: true,
            open: false,
            browser: false,
        });
    }
    // Empty categories stay, shown greyed out as "Already clean".
    say(p, "");
    cats
}

#[cfg(target_os = "macos")]
fn scan_external(p: &Progress) -> Vec<Item> {
    let mut out = Vec::new();
    // The original leaves Mac OS Extended (HFS) drives alone (config.json UnsupportedFS ["hfs"]).
    let hfs_vols: Vec<PathBuf> = sysinfo::Disks::new_with_refreshed_list()
        .map(|d| d.iter().filter(|d| d.file_system().to_string_lossy().eq_ignore_ascii_case("hfs")).map(|d| d.mount_point().to_path_buf()).collect())
        .unwrap_or_default();
    let hfs = |vol: &Path| hfs_vols.iter().any(|v| v == vol);
    for vol in children(Path::new("/Volumes")) {
        if fs::symlink_metadata(&vol).map_or(true, |m| m.file_type().is_symlink()) {
            continue; // the startup disk is a link to "/"
        }
        if hfs(&vol) {
            continue;
        }
        say(p, format!("Scanning {}", vol.display()));
        let trashes = vol.join(".Trashes");
        for c in children(&trashes) {
            if c.file_name().map_or(false, |n| n == "MobileBackups") {
                continue;
            }
            out.push(Item { size: size_of(&c, &[]), label: c.display().to_string(), path: c, selected: true, keep_dir: false, excludes: vec![], ..Default::default() });
        }
        let mut it = WalkDir::new(&vol).into_iter();
        while let Some(Ok(e)) = it.next() {
            if e.path() == trashes {
                it.skip_current_dir();
                continue;
            }
            let name = e.file_name().to_string_lossy();
            let dir_junk = e.file_type().is_dir() && is_drive_junk(&name, true);
            let file_junk = e.file_type().is_file() && is_drive_junk(&name, false);
            if dir_junk || file_junk {
                let path = e.path().to_path_buf();
                out.push(Item { size: size_of(&path, &[]), label: path.display().to_string(), path, selected: true, keep_dir: false, excludes: vec![], ..Default::default() });
                if dir_junk {
                    it.skip_current_dir();
                }
            }
        }
    }
    out
}

/// The startup disk: `/`, or the Windows system drive.
pub fn computer_root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())))
    } else {
        PathBuf::from("/")
    }
}

/// Operating-system folders a whole-disk search leaves alone (only those that exist matter). On
/// macOS `/System` also holds the data volume, which `/Users` already reaches.
const SYSTEM_DIRS: [&str; 30] = [
    "System", "Library", "private", "dev", "Volumes", "usr", "bin", "sbin", "opt", "cores", "Applications", "Network",
    "proc", "sys", "run", "lib", "lib64", "boot", "etc", "var", "snap", "tmp", "media", "mnt", "lost+found",
    "Windows", "Program Files", "Program Files (x86)", "ProgramData", "$Recycle.Bin",
];

/// Inside app data or the Photos library: `~/Library`, `~/AppData` or any `.photoslibrary`, at any
/// depth. Files there belong to apps (Mail, Messages, iPhone backups, Photos originals), never to the
/// large-file or duplicate lists, and never to an AI tool's personal-file plan.
pub(crate) fn app_data(p: &Path) -> bool {
    let h = home();
    p.starts_with(h.join("Library")) || p.starts_with(h.join("AppData")) || p.components().any(|c| c.as_os_str().to_string_lossy().to_lowercase().ends_with(".photoslibrary"))
}

pub(crate) fn scan_large_in(root: &Path, home: &Path, min: u64, p: &Progress) -> Vec<Item> {
    let mut skip: Vec<PathBuf> = ["Applications", "Library", "AppData", ".Trash", ".local/share/Trash"]
        .iter()
        .map(|x| home.join(x))
        .collect();
    if root != home {
        skip.extend(SYSTEM_DIRS.iter().map(|d| root.join(d)));
        skip.extend(["System Volume Information", "Recovery"].iter().map(|d| root.join(d)));
    }
    // ponytail: package and git stores are huge to walk and never hold the person's large files.
    let skip_names = ["node_modules", ".git", ".npm", ".cargo", ".rustup", "uv", "pip", ".gradle", ".m2"];
    let base = p.lock().unwrap().frac;
    let tops = children(root);
    let n = tops.len().max(1) as f32;
    let mut out = Vec::new();
    for (k, top) in tops.into_iter().enumerate() {
        if cancelled(p) {
            break;
        }
        set_frac(p, base + (1.0 - base) * k as f32 / n);
        if skip.contains(&top) || app_data(&top) {
            continue;
        }
        // Stay on this disk: other drives and network shares aren't "this computer".
        let mut it = WalkDir::new(&top).same_file_system(true).into_iter();
        while let Some(e) = it.next() {
            let Ok(e) = e else { continue };
            if e.file_type().is_dir() {
                if cancelled(p) {
                    break;
                }
                if skip_names.iter().any(|x| e.file_name() == *x) || skip.iter().any(|s| s == e.path()) || app_data(e.path()) {
                    it.skip_current_dir();
                } else if e.depth() <= 2 {
                    say(p, format!("Looking for large files in {}", e.path().display()));
                }
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if e.file_type().is_file() && m.len() >= min {
                add_found(p, m.len());
                out.push(Item {
                    label: e.path().strip_prefix(home).unwrap_or(e.path()).display().to_string(),
                    path: e.path().to_path_buf(),
                    size: m.len(),
                    modified: m.modified().ok(),
                    ..Default::default()
                });
            }
        }
    }
    out.sort_by(|a, b| b.size.cmp(&a.size));
    out
}

// ---------- automatic Trash emptying ----------

/// When an item went into the Trash. Moving a file changes its inode time on macOS and Linux;
/// on Windows the Recycle Bin writes a small "$I" file next to each "$R" item at deletion.
fn trashed_at(p: &Path) -> Option<SystemTime> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::symlink_metadata(p).ok()?;
        Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(m.ctime().max(0) as u64))
    }
    #[cfg(windows)]
    {
        let name = p.file_name()?.to_string_lossy().into_owned();
        let info = p.with_file_name(name.replacen("$R", "$I", 1));
        fs::metadata(info).and_then(|m| m.modified()).ok()
    }
}

/// Settings › Trash: delete what has been in the Trash longer than `days`.
pub fn empty_old_trash(days: u64) -> CleanReport {
    #[cfg_attr(windows, allow(unused_variables))]
    let h = home();
    #[cfg(target_os = "macos")]
    let roots = vec![h.join(".Trash")];
    #[cfg(windows)]
    let roots: Vec<PathBuf> = ('A'..='Z').flat_map(|d| children(Path::new(&format!("{d}:\\$Recycle.Bin")))).collect();
    #[cfg(all(unix, not(target_os = "macos")))]
    let roots = vec![h.join(".local/share/Trash/files")];
    let limit = SystemTime::now() - std::time::Duration::from_secs(days * 86_400);
    let mut r = CleanReport::default();
    for root in roots {
        for c in children(&root) {
            let name = c.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name == ".DS_Store" || name == "desktop.ini" || name.starts_with("$I") {
                continue;
            }
            if trashed_at(&c).is_some_and(|t| t < limit) {
                remove_path(&c, false, &mut r);
                #[cfg(all(unix, not(target_os = "macos")))]
                let _ = fs::remove_file(h.join(".local/share/Trash/info").join(format!("{name}.trashinfo")));
                #[cfg(windows)]
                let _ = fs::remove_file(c.with_file_name(name.replacen("$R", "$I", 1)));
            }
        }
    }
    r
}

// ---------- browsers ----------

pub struct Browser {
    pub name: &'static str,
    pub cats: Vec<Category>,
}

pub(crate) struct BrowserDef {
    pub name: &'static str,
    procs: &'static [&'static str],
    pub(crate) chromium: bool,
    /// Profile root and cache root, per OS (relative to home or to an env var on Windows).
    pub(crate) data: Option<PathBuf>,
    cache: Option<PathBuf>,
}

pub(crate) fn browser_defs() -> Vec<BrowserDef> {
    let h = home();
    let mut v = Vec::new();
    let mut add = |name, procs, chromium, data: Option<PathBuf>, cache: Option<PathBuf>| {
        v.push(BrowserDef { name, procs, chromium, data, cache })
    };
    #[cfg(target_os = "macos")]
    {
        let sup = h.join("Library/Application Support");
        let cac = h.join("Library/Caches");
        add("Safari", &["safari"][..], false, Some(h.join("Library/Safari")), Some(cac.join("com.apple.Safari")));
        add("Chrome", &["google chrome"], true, Some(sup.join("Google/Chrome")), Some(cac.join("Google/Chrome")));
        add("Firefox", &["firefox"], false, Some(sup.join("Firefox/Profiles")), Some(cac.join("Firefox/Profiles")));
        add("Opera", &["opera"], true, Some(sup.join("com.operasoftware.Opera")), Some(cac.join("com.operasoftware.Opera")));
        add("Edge", &["microsoft edge"], true, Some(sup.join("Microsoft Edge")), Some(cac.join("Microsoft Edge")));
        add("Brave", &["brave browser"], true, Some(sup.join("BraveSoftware/Brave-Browser")), Some(cac.join("BraveSoftware/Brave-Browser")));
        add("Vivaldi", &["vivaldi"], true, Some(sup.join("Vivaldi")), Some(cac.join("Vivaldi")));
    }
    #[cfg(windows)]
    {
        let local = env_path("LOCALAPPDATA").unwrap_or(h.join("AppData/Local"));
        let roam = env_path("APPDATA").unwrap_or(h.join("AppData/Roaming"));
        add("Chrome", &["chrome"][..], true, Some(local.join("Google/Chrome/User Data")), None);
        add("Firefox", &["firefox"], false, Some(roam.join("Mozilla/Firefox/Profiles")), Some(local.join("Mozilla/Firefox/Profiles")));
        add("Opera", &["opera"], true, Some(roam.join("Opera Software/Opera Stable")), Some(local.join("Opera Software/Opera Stable")));
        add("Edge", &["msedge"], true, Some(local.join("Microsoft/Edge/User Data")), None);
        add("Brave", &["brave"], true, Some(local.join("BraveSoftware/Brave-Browser/User Data")), None);
        add("Vivaldi", &["vivaldi"], true, Some(local.join("Vivaldi/User Data")), None);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let cfg = h.join(".config");
        let cac = h.join(".cache");
        add("Chrome", &["chrome", "google-chrome"][..], true, Some(cfg.join("google-chrome")), Some(cac.join("google-chrome")));
        add("Firefox", &["firefox", "firefox-bin", "firefox-esr"], false, Some(h.join(".mozilla/firefox")), Some(cac.join("mozilla/firefox")));
        add("Opera", &["opera"], true, Some(cfg.join("opera")), Some(cac.join("opera")));
        add("Edge", &["msedge", "microsoft-edge"], true, Some(cfg.join("microsoft-edge")), Some(cac.join("microsoft-edge")));
        add("Brave", &["brave", "brave-browser"], true, Some(cfg.join("BraveSoftware/Brave-Browser")), Some(cac.join("BraveSoftware/Brave-Browser")));
        add("Vivaldi", &["vivaldi", "vivaldi-bin"], true, Some(cfg.join("vivaldi")), Some(cac.join("vivaldi")));
    }
    v
}

fn file_items(paths: impl IntoIterator<Item = PathBuf>, selected: bool, keep_dir: bool) -> Vec<Item> {
    paths
        .into_iter()
        .filter(|p| p.exists())
        .map(|p| {
            let label = p.iter().rev().take(2).collect::<Vec<_>>().into_iter().rev().collect::<PathBuf>().display().to_string();
            Item { size: size_of(&p, &[]), label, path: p, selected, keep_dir, excludes: vec![], ..Default::default() }
        })
        .filter(|i| i.size > 0)
        .collect()
}

/// "Saved form data" and "Autofill passwords":
/// never ticked for you, never part of scheduled cleaning.
pub(crate) fn browser_private_cats(autofill: Vec<Item>, passwords: Vec<Item>) -> Vec<Category> {
    let mk = |title: &str, tip, items| Category { title: title.into(), tip, items, to_trash: false, open: false, browser: false };
    vec![
        mk(AUTOFILL, "Addresses, cards and form entries the browser fills in for you.", autofill),
        mk(PASSWORDS, "Passwords the browser saved. Removing them means typing them again (your password manager is not touched).", passwords),
    ]
    .into_iter()
    .filter(|c| !c.items.is_empty())
    .collect()
}

pub const AUTOFILL: &str = "Saved form data";
pub const PASSWORDS: &str = "Autofill passwords";

pub(crate) fn browser_cats(cookies: Vec<Item>, caches: Vec<Item>, history: Vec<Item>) -> Vec<Category> {
    let mk = |title: &str, tip, items| Category { title: title.into(), tip, items, to_trash: false, open: false, browser: false };
    vec![
        mk("Caches", "Temporary files from sites you've visited, kept to load them faster.", caches),
        mk("Browsing history", "Your visited sites, searches and downloads list.", history),
        mk("Cookies", "Small files sites use to remember you. Removing them signs you out of websites.", cookies),
    ]
    .into_iter()
    .filter(|c| !c.items.is_empty())
    .collect()
}

pub fn scan_browsers(p: &Progress, off: &[String]) -> Vec<Browser> {
    scan_browsers_in(p, 0.0, 1.0, off)
}

/// Scan browsers, moving the progress ring from `base` over `span`.
fn scan_browsers_in(p: &Progress, base: f32, span: f32, off: &[String]) -> Vec<Browser> {
    let mut out = Vec::new();
    let defs = browser_defs();
    let n = defs.len() as f32;
    for (i, d) in defs.into_iter().enumerate().filter(|(_, d)| !off.iter().any(|o| o == d.name)) {
        set_frac(p, base + span * i as f32 / n);
        let Some(data) = d.data.clone().filter(|x| x.exists()) else { continue };
        say(p, format!("Scanning {}", d.name));
        let (mut cookies, mut caches, mut history, mut autofill, mut passwords) = (vec![], vec![], vec![], vec![], vec![]);
        if d.chromium {
            let mut profiles: Vec<PathBuf> = children(&data).into_iter().filter(|c| c.join("Preferences").is_file()).collect();
            if data.join("Preferences").is_file() {
                profiles.push(data.clone());
            }
            for pr in profiles {
                let j = |xs: &[&str]| xs.iter().map(|x| pr.join(x)).collect::<Vec<_>>();
                cookies.extend(file_items(j(&["Cookies", "Cookies-journal", "Network/Cookies", "Network/Cookies-journal", "Extension Cookies"]), false, false));
                history.extend(file_items(j(&["History", "History-journal", "Visited Links", "Top Sites", "Top Sites-journal", "Shortcuts", "Shortcuts-journal"]), true, false));
                caches.extend(file_items(j(&["Cache", "Code Cache", "GPUCache", "Service Worker/CacheStorage"]), true, true));
                // Edited table by table: search engines and settings in the same files stay.
                autofill.extend(file_items(j(&["Web Data"]), false, false));
                passwords.extend(file_items(j(&["Login Data", "Login Data For Account"]), false, false));
                if let (Some(c), Ok(rel)) = (&d.cache, pr.strip_prefix(&data)) {
                    caches.extend(file_items([c.join(rel)], true, true));
                }
            }
        } else if d.name == "Firefox" {
            for pr in children(&data).into_iter().filter(|c| c.join("prefs.js").is_file()) {
                let j = |xs: &[&str]| xs.iter().map(|x| pr.join(x)).collect::<Vec<_>>();
                cookies.extend(file_items(j(&["cookies.sqlite", "cookies.sqlite-wal", "cookies.sqlite-shm"]), false, false));
                // places.sqlite also holds bookmarks: it is edited (visits removed), never deleted.
                history.extend(file_items(j(&["places.sqlite", "sessionstore-backups"]), true, false));
                autofill.extend(file_items(j(&["formhistory.sqlite"]), false, false));
                // key4.db (the key) stays, so a password saved later still works.
                passwords.extend(file_items(j(&["logins.json", "logins-backup.json"]), false, false));
                caches.extend(file_items(j(&["startupCache", "shader-cache"]), true, true));
                if let Some(c) = &d.cache {
                    caches.extend(file_items([c.join(pr.file_name().unwrap()).join("cache2")], true, true));
                }
            }
        } else {
            // Safari
            let h = home();
            let sc = h.join("Library/Containers/com.apple.Safari/Data/Library");
            caches.extend(file_items([d.cache.clone().unwrap(), sc.join("Caches")], true, true));
            history.extend(file_items(["History.db", "History.db-wal", "History.db-shm"].iter().map(|x| data.join(x)), true, false));
            cookies.extend(file_items([sc.join("Cookies/Cookies.binarycookies"), h.join("Library/Cookies/Cookies.binarycookies")], false, false));
        }
        let mut cats = browser_cats(cookies, caches, history);
        cats.extend(browser_private_cats(autofill, passwords));
        for c in cats.iter_mut() {
            c.browser = true;
            for i in c.items.iter_mut() {
                i.app = Some(d.name);
                i.procs = d.procs;
                i.db = db_kind(&i.path, d.chromium);
                add_found(p, i.size);
            }
        }
        if !cats.is_empty() {
            out.push(Browser { name: d.name, cats });
        }
    }
    say(p, "");
    out
}

/// Quick Clean's list, or with `everything` every Clean clutter category too (Super Clean),
/// with browser data merged in and nothing counted twice.
pub fn scan_junk(s: &Settings, p: &Progress, everything: bool) -> Vec<Category> {
    let q = if everything { s.clone() } else { Settings { scan_downloads: false, scan_large_files: false, scan_external: false, ..s.clone() } };
    let mut cats: Vec<Category> = scan_clutter(&q, p)
        .into_iter()
        .filter(|c| everything || ["App caches", "Log Files", "Trash"].contains(&c.title.as_str()))
        .collect();
    let scale = 0.6; // clutter is the first 60% of the ring
    set_frac(p, scale);
    // Browser caches under ~/Library/Caches are already in "App caches": don't count them twice.
    let taken: Vec<PathBuf> = cats.iter().flat_map(|c| c.items.iter().map(|i| i.path.clone())).collect();
    let mut merged = [
        ("Cookies", "Small files sites use to remember you. Removing them signs you out.", vec![]),
        ("Web cache", "Temporary files from sites you've visited, kept to load them faster.", vec![]),
        ("Browsing history", "Your visited sites, searches and downloads list.", vec![]),
        (AUTOFILL, "Addresses, cards and form entries the browser fills in for you.", vec![]),
        (PASSWORDS, "Passwords the browser saved. Removing them means typing them again.", vec![]),
    ];
    for b in scan_browsers_in(p, scale, 1.0 - scale, &s.browsers_off) {
        for c in b.cats {
            let slot = match c.title.as_str() {
                "Cookies" => 0,
                "Caches" => 1,
                AUTOFILL => 3,
                PASSWORDS => 4,
                _ => 2,
            };
            for mut i in c.items.into_iter().filter(|i| !taken.iter().any(|t| i.path.starts_with(t))) {
                i.label = format!("{} · {}", b.name, i.label);
                merged[slot].2.push(i);
            }
        }
    }
    for (title, tip, mut items) in merged {
        items.sort_by(|a, b| b.size.cmp(&a.size));
        cats.push(Category { title: title.into(), tip, items, to_trash: false, open: false, browser: true });
    }
    set_frac(p, 1.0);
    cats
}

/// macOS hides the Trash, Mail and some browsers' data until the app has Full Disk Access.
pub fn needs_full_disk_access() -> bool {
    cfg!(target_os = "macos") && fs::read_dir(home().join(".Trash")).is_err()
}

pub fn open_full_disk_access_settings() {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
        .status();
}

/// Leave out items whose browser is running, and App caches folders of apps that are open (an
/// app can misbehave when its cache vanishes under it); returns what can be cleaned and who to close.
pub fn without_running(cats: &[Category]) -> (Vec<Category>, Vec<String>) {
    let running = running_processes();
    let apps = running_apps();
    let owner = |c: &Category, i: &Item| -> Option<String> {
        if i.procs.iter().any(|n| running.iter().any(|r| r == n)) {
            return Some(i.app.unwrap_or("a browser").to_string());
        }
        (c.title == "App caches").then(|| cache_owner(&i.path, &apps)).flatten()
    };
    let mut skipped: Vec<String> = vec![];
    let mut ok = vec![];
    for c in cats {
        let mut keep = c.clone();
        keep.items.clear();
        for i in &c.items {
            match owner(c, i) {
                Some(name) => {
                    if i.selected && !skipped.contains(&name) {
                        skipped.push(name);
                    }
                }
                None => keep.items.push(i.clone()),
            }
        }
        ok.push(keep);
    }
    (ok, skipped)
}

/// Running apps as (lowercased bundle id, name). Without bundle ids (Windows, Linux) the
/// process names stand in for both.
fn running_apps() -> Vec<(String, String)> {
    #[cfg(target_os = "macos")]
    {
        let apps = objc2_app_kit::NSWorkspace::sharedWorkspace().runningApplications();
        apps.iter()
            .filter_map(|a| {
                let id = a.bundleIdentifier()?.to_string().to_lowercase();
                let name = a.localizedName().map(|n| n.to_string()).unwrap_or_default();
                Some((id, name))
            })
            .collect()
    }
    #[cfg(not(target_os = "macos"))]
    running_processes().into_iter().map(|p| (p.clone(), p)).collect()
}

/// The open app a cache folder belongs to: named by its bundle id (`com.google.Chrome`), by the
/// id's last part or the app's name (`Firefox`), as its vendor folder holding the app's folder
/// (`Google/Chrome`), or inside its container (`Containers/<bundle id>/…`).
/// ponytail: name matching; a cache whose folder names none of these is still cleaned.
pub(crate) fn cache_owner(path: &Path, apps: &[(String, String)]) -> Option<String> {
    let lower = |s: &std::ffi::OsStr| s.to_string_lossy().to_lowercase();
    let name = lower(path.file_name()?);
    let parts: Vec<String> = path.components().map(|c| lower(c.as_os_str())).collect();
    let kids: Vec<String> = children(path).iter().filter_map(|k| k.file_name().map(lower)).collect();
    apps.iter()
        .find(|(id, app)| {
            let seg: Vec<&str> = id.split('.').collect();
            let last = seg.last().copied().unwrap_or_default();
            name == *id
                || (!last.is_empty() && name == last)
                || (!app.is_empty() && name == app.to_lowercase())
                || (seg.len() >= 2 && name == seg[seg.len() - 2] && kids.iter().any(|k| k == last))
                || (!id.is_empty() && parts.iter().any(|p| p == id))
        })
        .map(|(id, app)| if app.is_empty() { id.clone() } else { app.clone() })
}

/// Names of running processes, lowercased and without ".exe".
pub fn running_processes() -> Vec<String> {
    let sys = sysinfo::System::new_with_specifics(
        sysinfo::RefreshKind::nothing().with_processes(sysinfo::ProcessRefreshKind::nothing()),
    );
    let Ok(sys) = sys else { return vec![] };
    sys.processes()
        .values()
        .map(|p| p.name().to_string_lossy().to_lowercase().trim_end_matches(".exe").to_string())
        .collect()
}

// ---------- duplicates ----------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Pictures,
    Songs,
    Videos,
    Documents,
    Others,
    /// Whole folders with the same contents.
    Folders,
}

pub fn kind_of(p: &Path) -> Kind {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "heic" | "heif" | "bmp" | "tif" | "tiff" | "webp" | "raw" | "cr2" | "nef" | "dng" | "svg" => Kind::Pictures,
        "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "aiff" | "wma" | "opus" => Kind::Songs,
        "mp4" | "mov" | "m4v" | "avi" | "mkv" | "wmv" | "webm" | "mpg" | "mpeg" => Kind::Videos,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "rtf" | "odt" | "ods" | "odp" | "pages" | "numbers" | "key" | "md" | "csv" | "epub" => Kind::Documents,
        _ => Kind::Others,
    }
}

#[derive(Clone)]
pub struct DupFile {
    pub path: PathBuf,
    pub modified: SystemTime,
    pub selected: bool,
}

#[derive(Clone)]
pub struct DupGroup {
    pub size: u64,
    pub kind: Kind,
    pub files: Vec<DupFile>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Preselect {
    KeepNewest,
    KeepOldest,
    None,
}

/// Downloads, the Desktop and the Trash: places files pass through rather than live.
pub(crate) fn passing_through(p: &Path) -> bool {
    let h = home();
    [h.join("Downloads"), h.join("Desktop"), h.join(".Trash")].into_iter().chain(downloads()).any(|d| p.starts_with(d)) || p.components().any(|c| c.as_os_str() == ".Trashes")
}

pub fn preselect(groups: &mut [DupGroup], how: Preselect) {
    for g in groups {
        // On a date tie, keep the copy that lives somewhere settled, not one passing through
        // Downloads, the Desktop or the Trash.
        let keep = match how {
            Preselect::KeepNewest => g.files.iter().enumerate().max_by_key(|(_, f)| (f.modified, !passing_through(&f.path))).map(|x| x.0),
            Preselect::KeepOldest => g.files.iter().enumerate().min_by_key(|(_, f)| (f.modified, passing_through(&f.path))).map(|x| x.0),
            Preselect::None => None,
        };
        for (i, f) in g.files.iter_mut().enumerate() {
            f.selected = how != Preselect::None && Some(i) != keep;
        }
    }
}

fn hash_file(p: &Path) -> Option<[u8; 32]> {
    let mut h = blake3::Hasher::new();
    h.update_reader(fs::File::open(p).ok()?).ok()?;
    Some(*h.finalize().as_bytes())
}

/// The first 64 KB's hash: files that differ there can't be copies, so most same-size files are
/// told apart without reading them whole.
fn hash_head(p: &Path) -> Option<[u8; 32]> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(65536);
    fs::File::open(p).ok()?.take(65536).read_to_end(&mut buf).ok()?;
    Some(*blake3::hash(&buf).as_bytes())
}

/// Files every folder has that differ by themselves and say nothing about its contents.
const FOLDER_NOISE: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// Folders with the same contents: every file inside, small
/// ones too, has an identical twin at the same place in the other folder. Only the top-most
/// matches are kept (two copied projects show once, not once per subfolder).
fn match_folders(groups: &[DupGroup], roots: &[PathBuf], min: u64, ignore_hidden: bool, p: &Progress) -> Vec<DupGroup> {
    say(p, "Matching folders…");
    // Each duplicate file's content: the group it is in.
    let id: HashMap<&Path, usize> = groups.iter().enumerate().flat_map(|(gi, g)| g.files.iter().map(move |f| (f.path.as_path(), gi))).collect();
    // Folders holding a duplicate, below the folders the person chose.
    let mut cands = std::collections::BTreeSet::new();
    for f in id.keys() {
        for a in f.ancestors().skip(1) {
            if roots.iter().any(|r| a == r.as_path() || !a.starts_with(r)) {
                break;
            }
            cands.insert(a.to_path_buf());
        }
    }
    let mut by_sig: HashMap<[u8; 32], Vec<(PathBuf, u64)>> = HashMap::new();
    for dir in cands {
        if let Some((sig, size)) = folder_sig(&dir, &id, min, ignore_hidden) {
            by_sig.entry(sig).or_default().push((dir, size));
        }
    }
    let mut found: Vec<Vec<(PathBuf, u64)>> = by_sig.into_values().filter(|v| v.len() > 1).collect();
    let all: Vec<PathBuf> = found.iter().flatten().map(|x| x.0.clone()).collect();
    found.retain(|g| !g.iter().all(|(d, _)| all.iter().any(|t| t != d && d.starts_with(t))));
    found
        .into_iter()
        .map(|v| DupGroup {
            size: v[0].1,
            kind: Kind::Folders,
            files: v
                .into_iter()
                .map(|(path, _)| DupFile { modified: fs::metadata(&path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), path, selected: false })
                .collect(),
        })
        .collect()
}

/// A folder's contents as one fingerprint (each file's place and content), and its size. None
/// when it holds a file with no twin anywhere, a link, or something unreadable.
fn folder_sig(dir: &Path, id: &HashMap<&Path, usize>, min: u64, ignore_hidden: bool) -> Option<([u8; 32], u64)> {
    let (mut entries, mut small, mut size) = (Vec::new(), Vec::new(), 0u64);
    let walk = WalkDir::new(dir).min_depth(1).into_iter().filter_entry(|e| !(ignore_hidden && is_hidden(e.path())));
    for e in walk {
        let e = e.ok()?;
        let name = e.file_name().to_string_lossy();
        if e.file_type().is_symlink() {
            return None;
        }
        if !e.file_type().is_file() || FOLDER_NOISE.contains(&name.as_ref()) {
            continue;
        }
        if entries.len() + small.len() > 20_000 {
            return None;
        }
        let len = e.metadata().ok()?.len();
        size += len;
        let rel = e.path().strip_prefix(dir).ok()?.to_string_lossy().into_owned();
        match id.get(e.path()) {
            Some(gi) => {
                let mut c = [0u8; 32];
                c[..8].copy_from_slice(&(*gi as u64).to_le_bytes());
                entries.push((rel, c));
            }
            // Small files weren't compared: read them now (only for folders that could match).
            None if len < min => small.push((rel, e.path().to_path_buf())),
            None => return None,
        }
    }
    if entries.is_empty() {
        return None;
    }
    for (rel, path) in small {
        entries.push((rel, hash_file(&path)?));
    }
    entries.sort();
    let mut h = blake3::Hasher::new();
    for (rel, c) in &entries {
        h.update(rel.as_bytes());
        h.update(&[0]);
        h.update(c);
    }
    Some((*h.finalize().as_bytes(), size))
}

/// The copies among files of one size: same first 64 KB, then the same whole content.
fn match_same_size(size: u64, paths: &[PathBuf]) -> Vec<DupGroup> {
    let mut by_head: HashMap<[u8; 32], Vec<&PathBuf>> = HashMap::new();
    for path in paths {
        if let Some(hash) = hash_head(path) {
            by_head.entry(hash).or_default().push(path);
        }
    }
    let mut by_hash: HashMap<[u8; 32], Vec<&PathBuf>> = HashMap::new();
    for path in by_head.into_values().filter(|v| v.len() > 1).flatten() {
        // Files of 64 KB or less were read whole already.
        let hash = if size <= 65536 { hash_head(path) } else { hash_file(path) };
        if let Some(hash) = hash {
            by_hash.entry(hash).or_default().push(path);
        }
    }
    by_hash
        .into_values()
        .filter(|v| v.len() > 1)
        .map(|paths| {
            let files: Vec<DupFile> = paths
                .into_iter()
                .map(|path| DupFile { modified: fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), path: path.clone(), selected: false })
                .collect();
            DupGroup { size, kind: kind_of(&files[0].path), files }
        })
        .collect()
}

pub fn scan_duplicates(folders: &[PathBuf], s: &Settings, p: &Progress) -> Vec<DupGroup> {
    let min = DUP_SIZES[s.dup_min_idx.min(4)];
    let h = home();
    // App data folders hold files apps rely on; duplicates there are not the person's to remove.
    let skip: Vec<PathBuf> = ["Library", "AppData", ".Trash"].iter().map(|x| h.join(x)).collect();
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for f in folders {
        say(p, format!("Preparing scan… {}", f.display()));
        for e in WalkDir::new(f)
            .into_iter()
            // Package folders hold copies tools made, not the person's files.
            .filter_entry(|e| !skip.contains(&e.path().to_path_buf()) && !app_data(e.path()) && e.file_name() != "node_modules" && !(s.dup_ignore_hidden && e.depth() > 0 && is_hidden(e.path())))
            .filter_map(Result::ok)
        {
            if e.file_type().is_dir() {
                if cancelled(p) {
                    break;
                }
                say(p, e.path().display().to_string());
                continue;
            }
            if !e.file_type().is_file() {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.len() >= min && !protected(e.path()) && seen.insert(e.path().to_path_buf()) {
                by_size.entry(m.len()).or_default().push(e.path().to_path_buf());
            }
        }
    }
    set_frac(p, 0.3);
    let mut candidates: Vec<(u64, Vec<PathBuf>)> = by_size.into_iter().filter(|(_, v)| v.len() > 1).collect();
    // Big files first, dealt round-robin to the threads so each gets a fair share of reading.
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    let total = candidates.len();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let done = std::sync::atomic::AtomicUsize::new(0);
    let mut groups: Vec<DupGroup> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let (candidates, done) = (&candidates, &done);
                sc.spawn(move || {
                    let mut out = Vec::new();
                    for (size, paths) in candidates.iter().skip(t).step_by(threads) {
                        if cancelled(p) {
                            break;
                        }
                        let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        say(p, format!("Matching files… {n}/{total}"));
                        set_frac(p, 0.3 + 0.7 * n as f32 / total.max(1) as f32);
                        out.extend(match_same_size(*size, paths));
                    }
                    out
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    // Whole folders that are copies; their files aren't listed again on their own.
    let folders_found = match_folders(&groups, folders, min, s.dup_ignore_hidden, p);
    let inside = |f: &Path| folders_found.iter().flat_map(|g| &g.files).any(|d| f.starts_with(&d.path));
    groups.retain(|g| !g.files.iter().all(|f| inside(&f.path)));
    groups.extend(folders_found);
    groups.sort_by(|a, b| (b.size * b.files.len() as u64).cmp(&(a.size * a.files.len() as u64)));
    preselect(&mut groups, Preselect::KeepNewest);
    say(p, "");
    groups
}

// ---------- removing ----------

/// What to tell the person when a change can't wait for another clean to finish.
pub const BUSY: &str = "Claybroom is already cleaning (here, on a schedule or for an AI tool). Try again in a moment.";

/// Only one clean at a time across Claybroom processes (window, scheduled job, MCP servers):
/// `clean.lock` next to settings.json holds the cleaning process's id.
pub struct CleanLock(PathBuf);

impl CleanLock {
    pub fn take() -> Option<CleanLock> {
        CleanLock::take_in(&crate::schedule::dir(), "clean.lock")
    }

    /// The same kind of lock in any folder and under any name (`log.lock` guards the pending
    /// Statistics logs).
    pub(crate) fn take_in(dir: &Path, name: &str) -> Option<CleanLock> {
        let path = dir.join(name);
        let _ = fs::create_dir_all(&dir);
        // ponytail: two processes taking over the same abandoned lock at once could both win; it
        // only happens after a crash, and a rename-based takeover would close it.
        if fs::read_to_string(&path).is_ok_and(|s| lock_abandoned(&s, &path)) {
            let _ = fs::remove_file(&path);
        }
        // Write the owner first, then link it into place: linking fails if the lock exists, and
        // nobody ever sees a lock without its owner (and mistakes it for an abandoned one).
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = dir.join(format!("{name}.{}.{n}", std::process::id()));
        fs::write(&tmp, std::process::id().to_string()).ok()?;
        let got = fs::hard_link(&tmp, &path).is_ok();
        let _ = fs::remove_file(&tmp);
        // Not `then_some`: it would build (and drop, deleting the lock) even when linking failed.
        if got { Some(CleanLock(path)) } else { None }
    }

    /// Wait for another process's clean to finish (for the window's cleans, on their own thread).
    pub fn wait(p: &Progress) -> CleanLock {
        loop {
            if let Some(l) = CleanLock::take() {
                return l;
            }
            say(p, "Waiting for another clean to finish…");
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}

impl Drop for CleanLock {
    fn drop(&mut self) {
        // Only remove our own lock (another process may have taken over an abandoned one).
        if fs::read_to_string(&self.0).is_ok_and(|s| s.trim() == std::process::id().to_string()) {
            let _ = fs::remove_file(&self.0);
        }
    }
}

/// A lock whose process is gone. Windows can't tell cheaply, so there it expires after 10 minutes.
fn lock_abandoned(owner: &str, path: &Path) -> bool {
    #[cfg(unix)]
    {
        let _ = path;
        // SAFETY: kill with signal 0 only checks that the process exists.
        owner.trim().parse::<i32>().map_or(true, |pid| unsafe { libc::kill(pid, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
    }
    #[cfg(not(unix))]
    {
        let _ = owner;
        fs::metadata(path).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default().as_secs() > 600)
    }
}

pub(crate) fn remove_path(path: &Path, to_trash: bool, r: &mut CleanReport) {
    if protected(path) {
        r.failed += 1;
        return;
    }
    let size = size_of(path, &[]);
    let mtime = fs::symlink_metadata(path).and_then(|m| m.modified()).ok();
    // Err(true): the system refused for lack of permission (an administrator could remove it).
    let denied = |e: std::io::Error| e.kind() == std::io::ErrorKind::PermissionDenied;
    let res = if to_trash {
        trash::delete(path).map_err(|_| false)
    } else if fs::symlink_metadata(path).map_or(false, |m| m.is_dir()) {
        fs::remove_dir_all(path).map_err(denied)
    } else {
        fs::remove_file(path).map_err(denied)
    };
    match res {
        Ok(()) => {
            r.freed += size;
            r.removed += 1;
            if to_trash {
                r.trashed.push(crate::undo::Trashed::new(path, size, mtime));
            }
        }
        Err(refused) => {
            r.failed += 1;
            let left = size_of(path, &[]);
            r.freed += size.saturating_sub(left);
            if refused && left > 0 {
                r.needs_admin.push((path.to_path_buf(), left));
            }
        }
    }
}

/// One removal through `remove_path`, for callers that want an error message instead of a report
/// (app uninstalls, startup items).
pub(crate) fn remove_one(path: &Path, to_trash: bool) -> Result<(), String> {
    let mut r = CleanReport::default();
    remove_path(path, to_trash, &mut r);
    match () {
        _ if r.removed == 1 => Ok(()),
        _ if protected(path) => Err(format!("{} is a protected folder and was left alone", path.display())),
        _ => Err(format!("Couldn't remove {}", path.display())),
    }
}

/// Remove an item. A `keep_dir` item keeps its folder (and excluded parts) and loses the rest.
pub fn clean_item(item: &Item, to_trash: bool, r: &mut CleanReport) {
    for p in &item.also {
        remove_path(p, to_trash, r);
    }
    if !item.keep_dir || !fs::symlink_metadata(&item.path).map_or(false, |m| m.is_dir()) {
        return remove_path(&item.path, to_trash, r);
    }
    for c in children(&item.path) {
        if item.excludes.iter().any(|x| x == &c) {
            continue;
        }
        if item.excludes.iter().any(|x| x.starts_with(&c)) {
            let sub = Item { path: c, excludes: item.excludes.clone(), ..item.clone() };
            clean_item(&sub, to_trash, r);
        } else {
            remove_path(&c, to_trash, r);
        }
    }
}

/// Which browser database a file is (by name), so it can be edited instead of deleted.
fn db_kind(path: &Path, chromium: bool) -> crate::browser_pro::Db {
    use crate::browser_pro::Db;
    match (chromium, path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_str()) {
        (true, "Cookies") => Db::ChromiumCookies,
        (true, "History") => Db::ChromiumHistory,
        (true, "Visited Links" | "Top Sites" | "Shortcuts") => Db::HistoryExtra,
        (true, "Web Data") => Db::ChromiumAutofill,
        (true, "Login Data" | "Login Data For Account") => Db::ChromiumLogins,
        (false, "cookies.sqlite") => Db::FirefoxCookies,
        (false, "places.sqlite") => Db::FirefoxHistory,
        (false, "History.db") => Db::SafariHistory,
        (false, "Cookies.binarycookies") => Db::SafariCookies,
        _ => Db::None,
    }
}

/// Clean, editing browser databases where the cookie allowlist or "only older history" asks for it.
pub fn clean_categories_with(cats: &[Category], p: &Progress, o: &crate::browser_pro::BrowserOpts) -> CleanReport {
    use crate::browser_pro::{clean_cookies, clean_history, Db};
    let edit = |i: &Item| match i.db {
        Db::ChromiumCookies | Db::FirefoxCookies => !o.allow.is_empty(),
        Db::ChromiumHistory | Db::SafariHistory => o.history_before.is_some(),
        Db::FirefoxHistory | Db::ChromiumAutofill | Db::ChromiumLogins => true,
        _ => false,
    };
    let edited: Vec<PathBuf> = cats.iter().flat_map(|c| &c.items).filter(|i| i.selected && edit(i)).map(|i| i.path.clone()).collect();
    let mut r = CleanReport::default();
    let total: usize = cats.iter().map(|c| c.selected_count()).sum();
    let (mut done, mut woke) = (0, 0);
    for c in cats {
        let (freed, removed) = (r.freed, r.removed);
        for i in c.items.iter().filter(|i| i.selected) {
            done += 1;
            set_frac(p, done as f32 / total.max(1) as f32);
            say(p, format!("Cleaning {}", i.label));
            // Quiet when scanned, but a program has started using it since.
            if i.temp == Temp::Quiet && i.path.exists() && in_use(last_change(&i.path)) {
                woke += 1;
                continue;
            }
            let name = i.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            // The journal of a database being edited belongs to it: leave it to SQLite.
            let main = ["-journal", "-wal", "-shm"].iter().find_map(|x| name.strip_suffix(x)).map(|b| i.path.with_file_name(b));
            if main.is_some_and(|m| edited.contains(&m)) {
                continue;
            }
            match i.db {
                _ if edit(i) => {
                    let res = if matches!(i.db, Db::ChromiumCookies | Db::FirefoxCookies) {
                        clean_cookies(&i.path, i.db, &o.allow)
                    } else if matches!(i.db, Db::ChromiumAutofill | Db::ChromiumLogins) {
                        crate::browser_pro::clean_rows(&i.path, i.db)
                    } else {
                        clean_history(&i.path, i.db, o.history_before.unwrap_or_else(crate::schedule::now))
                    };
                    match res {
                        Ok(b) => {
                            r.freed += b;
                            r.removed += 1;
                        }
                        Err(_) => r.failed += 1,
                    }
                }
                Db::SafariCookies if !o.allow.is_empty() => match crate::browser_pro::clean_safari_cookies(&i.path, &o.allow) {
                    Ok(b) => {
                        r.freed += b;
                        r.removed += 1;
                    }
                    Err(e) => {
                        r.failed += 1;
                        let note = format!("Safari's cookies were kept: {e}.");
                        if !r.notes.contains(&note) {
                            r.notes.push(note);
                        }
                    }
                },
                Db::HistoryExtra if o.history_before.is_some() => {}
                _ => clean_item(i, c.to_trash, &mut r),
            }
        }
        r.by_cat.push((c.title.clone(), c.browser, r.freed - freed, r.removed - removed));
    }
    if woke > 0 {
        r.notes.push(format!("{woke} temporary item(s) were kept: something changed in them since the scan."));
    }
    say(p, "");
    r
}

pub fn clean_duplicates(groups: &[DupGroup], to_trash: bool, p: &Progress) -> CleanReport {
    let mut r = CleanReport::default();
    for f in groups.iter().flat_map(|g| g.files.iter()).filter(|f| f.selected) {
        say(p, format!("Removing {}", f.path.display()));
        remove_path(&f.path, to_trash, &mut r);
    }
    say(p, "");
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Threads of one process, each holding the lock for a read-add-write: none is lost.
    #[test]
    fn file_lock_is_held_by_one_at_a_time() {
        let dir = std::env::temp_dir().join(format!("claybroom-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("n"), "0").unwrap();
        let ts: Vec<_> = (0..8)
            .map(|_| {
                let d = dir.clone();
                std::thread::spawn(move || {
                    for _ in 0..200 {
                        let _l = loop {
                            if let Some(l) = CleanLock::take_in(&d, "t.lock") {
                                break l;
                            }
                            std::thread::yield_now();
                        };
                        let n: u64 = fs::read_to_string(d.join("n")).unwrap().parse().unwrap();
                        fs::write(d.join("n"), (n + 1).to_string()).unwrap();
                    }
                })
            })
            .collect();
        ts.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(fs::read_to_string(dir.join("n")).unwrap(), "1600");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancelled_scan_stops_early() {
        let root = std::env::temp_dir().join(format!("claybroom-cancel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for i in 0..5 {
            fs::write(root.join(format!("f{i}")), [1u8; 2000]).unwrap();
        }
        let p = Progress::default();
        assert_eq!(run_rules(vec![rule(vec![root.clone()], vec![], false, true)], &p).len(), 5);
        cancel(&p);
        assert!(run_rules(vec![rule(vec![root.clone()], vec![], false, true)], &p).is_empty());
        assert!(scan_large_in(&root, &root, 1, &p).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn drive_trash_is_told_apart_from_helper_files() {
        assert!(in_drive_trash(Path::new("/Volumes/USB/.Trashes/501/holiday.mov")));
        assert!(!in_drive_trash(Path::new("/Volumes/USB/.Spotlight-V100")));
        assert!(!in_drive_trash(Path::new("/Volumes/USB/Photos/._IMG_1.jpg")));
    }

    #[test]
    fn remove_one_refuses_protected_folders() {
        let p = std::env::temp_dir().join(format!("claybroom-one-{}", std::process::id()));
        fs::write(&p, [1u8; 4]).unwrap();
        assert_eq!(remove_one(&p, false), Ok(()));
        assert!(!p.exists());
        assert!(remove_one(Path::new("/"), false).unwrap_err().contains("protected"));
        #[cfg(target_os = "macos")]
        assert!(remove_one(Path::new("/System/Library/CoreServices/Finder.app"), true).unwrap_err().contains("protected"));
    }

    #[test]
    fn caches_of_open_apps_are_found() {
        let root = std::env::temp_dir().join(format!("claybroom-owner-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["Google/Chrome", "com.google.Chrome", "Firefox", "com.example.Other", "Containers/com.tinyapp.mac/Data/Library/Caches/x"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let apps = vec![("com.google.chrome".to_string(), "Google Chrome".to_string()), ("org.mozilla.firefox".to_string(), "Firefox".to_string()), ("com.tinyapp.mac".to_string(), "Tiny".to_string())];
        let who = |d: &str| cache_owner(&root.join(d), &apps);
        assert_eq!(who("Google").as_deref(), Some("Google Chrome"), "vendor folder holding the app's folder");
        assert_eq!(who("com.google.Chrome").as_deref(), Some("Google Chrome"), "bundle id");
        assert_eq!(who("Firefox").as_deref(), Some("Firefox"), "app name");
        assert_eq!(who("Containers/com.tinyapp.mac/Data/Library/Caches/x").as_deref(), Some("Tiny"), "inside the app's container");
        assert_eq!(who("com.example.Other"), None);
        let cat = |items| Category { title: "App caches".into(), tip: "", items, to_trash: false, open: false, browser: false };
        let _ = fs::remove_dir_all(&root);
        // A cache of no open app passes untouched through without_running.
        let item = Item { path: root.join("com.claybroom.nobody-runs-this"), selected: true, ..Default::default() };
        let (ok, skipped) = without_running(&[cat(vec![item])]);
        assert_eq!(ok[0].items.len(), 1);
        assert!(skipped.is_empty());
    }

    /// Which App caches folders on this computer belong to open apps (read-only).
    /// `cargo test open_apps_caches -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn open_apps_caches_on_this_computer() {
        let s = Settings { scan_system: false, scan_external: false, scan_downloads: false, scan_large_files: false, ..Default::default() };
        let cats: Vec<Category> = scan_clutter(&s, &Progress::default()).into_iter().filter(|c| c.title == "App caches").collect();
        let before = cats[0].items.len();
        let (ok, skipped) = without_running(&cats);
        println!("{} of {before} cache folders held back; close to clean: {skipped:?}", before - ok[0].items.len());
    }

    #[test]
    fn keep_dir_cleans_contents_but_keeps_folder_and_excludes() {
        let root = std::env::temp_dir().join(format!("claybroom-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("keep/inner")).unwrap();
        fs::write(root.join("a.bin"), [0u8; 10]).unwrap();
        fs::write(root.join("keep/inner/x"), [0u8; 5]).unwrap();
        fs::write(root.join("keep/y"), [0u8; 7]).unwrap();
        let outside = std::env::temp_dir().join(format!("claybroom-outside-{}", std::process::id()));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("precious"), [1u8; 3]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let item = Item {
            path: root.clone(),
            label: String::new(),
            size: 22,
            selected: true,
            keep_dir: true,
            excludes: vec![root.join("keep/inner")],
            ..Default::default()
        };
        let mut r = CleanReport::default();
        clean_item(&item, false, &mut r);
        assert!(root.is_dir() && root.join("keep/inner/x").exists());
        assert!(!root.join("a.bin").exists() && !root.join("keep/y").exists());
        assert!(outside.join("precious").exists(), "cleaning must not follow links");
        assert_eq!(r.freed, 17);
        fs::remove_dir_all(&root).unwrap();
        fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn temp_folders_in_use_are_never_ticked_for_you() {
        use crate::mechanics::backdate;
        let root = std::env::temp_dir().join(format!("claybroom-temp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let days = |n: u64| std::time::Duration::from_secs(n * 86_400);
        for name in ["old", "busy", "deep"] {
            fs::create_dir_all(root.join(name).join("a/b")).unwrap();
            fs::write(root.join(name).join("a/b/data"), [1u8; 100]).unwrap();
            for part in ["a/b/data", "a/b", "a", ""] {
                backdate(&root.join(name).join(part), days(30));
            }
        }
        backdate(&root.join("busy"), days(1));
        // Only a file deep inside is new; the folder itself still looks a month old.
        backdate(&root.join("deep/a/b/data"), days(1));
        let scan = || Category { title: "App caches".into(), tip: "", items: run_rules(vec![temp_rule(vec![root.clone()])], &Progress::default()), to_trash: false, open: false, browser: false };
        let ticked = |c: &Category| {
            let mut v: Vec<String> = c.items.iter().filter(|i| i.selected).map(|i| i.label.clone()).collect();
            v.sort();
            v
        };
        let mut c = scan();
        assert_eq!((c.items.len(), ticked(&c)), (3, vec!["old".to_string()]), "all are listed, only the quiet one is ticked");
        // The presets and the category's own tick box leave them out as well.
        for how in [0, 1] {
            crate::screens::apply_preset(std::slice::from_mut(&mut c), how);
            assert_eq!(ticked(&c), ["old"], "preset {how}");
        }
        assert_eq!((c.selected_count(), c.tickable()), (1, 1));
        assert_eq!((c.size(), c.in_use_size()), (300, 200));
        // The person can still tick one by hand, and then it's cleaned.
        c.items.iter_mut().find(|i| i.label == "busy").unwrap().selected = true;
        assert_eq!((c.selected_count(), c.tickable()), (2, 2));
        // Quiet when scanned, used since: kept, and the person is told.
        fs::write(root.join("old/a/b/new"), [2u8; 10]).unwrap();
        let r = clean_categories_with(&[c], &Progress::default(), &Default::default());
        assert!(root.join("old/a/b/data").exists() && root.join("deep/a/b/data").exists());
        assert!(!root.join("busy/a").exists());
        assert!(r.notes.iter().any(|n| n.starts_with("1 temporary item(s) were kept")), "{:?}", r.notes);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unknown_or_future_date_counts_as_in_use() {
        assert!(in_use(None));
        assert!(in_use(Some(SystemTime::now() + std::time::Duration::from_secs(3600))));
    }

    #[test]
    fn duplicates_need_identical_content() {
        let root = std::env::temp_dir().join(format!("claybroom-dup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let big = vec![7u8; 20_000];
        let mut other = big.clone();
        other[0] = 1;
        fs::write(root.join("one.jpg"), &big).unwrap();
        fs::write(root.join("copy of one.jpg"), &big).unwrap();
        fs::write(root.join("same size.jpg"), &other).unwrap();
        let s = Settings { dup_min_idx: 0, ..Settings::default() };
        let g = scan_duplicates(&[root.clone()], &s, &Progress::default());
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].files.len(), 2);
        assert_eq!(g[0].files.iter().filter(|f| f.selected).count(), 1);
        assert_eq!(g[0].kind, Kind::Pictures);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Read-only scan of this computer: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn scan_this_computer() {
        let p = Progress::default();
        for c in scan_junk(&Settings::default(), &p, false) {
            println!("{:<28} {:>10} {:>5} items, {} selected", c.title, fmt_size(c.size()), c.items.len(), c.selected_count());
        }
    }

    #[test]
    fn large_files_and_duplicates_never_look_in_app_data_or_the_photos_library() {
        let h = home();
        for p in ["Library/Mail/V10/a.emlx", "Library/Application Support/MobileSync/Backup/x", "Pictures/Photos Library.photoslibrary/originals/A/1.mov", "AppData/Roaming/x"] {
            assert!(app_data(&h.join(p)), "{p}");
        }
        for p in ["Movies/talk.mov", "Pictures/holiday.jpg", "Documents/Library notes.txt"] {
            assert!(!app_data(&h.join(p)), "{p}");
        }
        // Started inside ~/Library or a Photos library, the scans find nothing there.
        let root = std::env::temp_dir().join(format!("claybroom-appdata-{}", std::process::id()));
        let lib = root.join("Pics.photoslibrary/originals");
        fs::create_dir_all(&lib).unwrap();
        fs::write(lib.join("a.mov"), vec![1u8; 2000]).unwrap();
        fs::write(lib.join("b.mov"), vec![1u8; 2000]).unwrap();
        assert!(scan_large_in(&root, &root, 1000, &Progress::default()).is_empty());
        let s = Settings { dup_min_idx: 0, ..Default::default() };
        assert!(scan_duplicates(&[root.clone()], &s, &Progress::default()).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicates_keep_the_settled_copy_on_a_tie() {
        let t = SystemTime::now();
        let f = |p: PathBuf, m| DupFile { path: p, modified: m, selected: false };
        let h = home();
        let mut g = vec![DupGroup { size: 1, kind: Kind::Others, files: vec![f(h.join("Downloads/a.zip"), t), f(h.join("Documents/a.zip"), t), f(h.join("Desktop/a.zip"), t)] }];
        preselect(&mut g, Preselect::KeepNewest);
        assert_eq!(g[0].files.iter().map(|f| f.selected).collect::<Vec<_>>(), [true, false, true]);
        preselect(&mut g, Preselect::KeepOldest);
        assert_eq!(g[0].files.iter().map(|f| f.selected).collect::<Vec<_>>(), [true, false, true]);
        // A newer copy still wins, wherever it is.
        g[0].files[0].modified = t + std::time::Duration::from_secs(60);
        preselect(&mut g, Preselect::KeepNewest);
        assert!(!g[0].files[0].selected);
    }

    #[test]
    fn ai_models_are_whole_models_and_never_ticked() {
        let h = std::env::temp_dir().join(format!("claybroom-models-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let put = |p: PathBuf, n: usize| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, vec![1u8; n]).unwrap();
        };
        let o = h.join(".ollama/models");
        // Two Ollama models sharing one data file (the license).
        put(o.join("blobs/sha256-aaa"), 3000);
        put(o.join("blobs/sha256-bbb"), 2000);
        put(o.join("blobs/sha256-lic"), 10);
        let manifest = |layers: &[&str]| serde_json::json!({ "config": {"digest": "sha256:lic"}, "layers": layers.iter().map(|d| serde_json::json!({"digest": d})).collect::<Vec<_>>() }).to_string();
        fs::create_dir_all(o.join("manifests/registry.ollama.ai/library/qwen2.5")).unwrap();
        fs::write(o.join("manifests/registry.ollama.ai/library/qwen2.5/7b"), manifest(&["sha256:aaa"])).unwrap();
        fs::create_dir_all(o.join("manifests/registry.ollama.ai/ana/tiny")).unwrap();
        fs::write(o.join("manifests/registry.ollama.ai/ana/tiny/latest"), manifest(&["sha256:bbb"])).unwrap();
        put(h.join(".cache/huggingface/hub/models--mlx-community--Qwen-4bit/blobs/x"), 500);
        put(h.join(".lmstudio/models/lmstudio-community/gemma-3/model.gguf"), 700);
        // Not models: Ollama's key and logs.
        put(h.join(".ollama/id_ed25519"), 5);
        let items = scan_ai_models(&h, &Progress::default());
        let mut labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        labels.sort();
        assert_eq!(labels, ["Hugging Face · mlx-community/Qwen-4bit", "LM Studio · lmstudio-community/gemma-3", "Ollama · ana/tiny:latest", "Ollama · qwen2.5:7b"]);
        assert!(items.iter().all(|i| !i.selected));
        let q = items.iter().find(|i| i.label.ends_with("qwen2.5:7b")).unwrap();
        // Its own data file goes with it; the shared one stays for the other model.
        assert_eq!(q.also, vec![o.join("blobs/sha256-aaa")]);
        let mut r = CleanReport::default();
        clean_item(q, false, &mut r);
        assert!(!o.join("blobs/sha256-aaa").exists() && o.join("blobs/sha256-lic").exists() && o.join("blobs/sha256-bbb").exists());
        assert!(!o.join("manifests/registry.ollama.ai/library/qwen2.5/7b").exists());
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn ai_tools_lists_caches_and_old_versions_only() {
        let h = std::env::temp_dir().join(format!("claybroom-ai-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let app = h.join(app_data_rel());
        let put = |p: PathBuf| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"x").unwrap();
        };
        put(app.join("Claude/Cache/data_0"));
        put(h.join(".ollama/logs/server.log"));
        for v in ["2.1.9", "2.1.10", "2.1.331"] {
            put(app.join(format!("Claude/claude-code/{v}/claude")));
        }
        // Personal data next to the caches: never listed.
        put(h.join(".claude/projects/p/s.jsonl"));
        put(h.join(".ollama/id_ed25519"));
        put(h.join(".ollama/models/blobs/sha256-1"));
        put(app.join("Claude/local-agent-mode-sessions/s.json"));
        let items = scan_ai_tools(&h, &Progress::default());
        let mut labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        labels.sort();
        assert_eq!(labels, ["Claude · Cache", "Claude · old Claude Code 2.1.10", "Claude · old Claude Code 2.1.9", "Ollama · logs"]);
        assert!(items.iter().all(|i| i.selected && !i.procs.is_empty()));
        // Caches keep their folder; an old version goes whole.
        assert!(items.iter().all(|i| i.keep_dir != i.label.contains("old Claude Code")));
        let _ = fs::remove_dir_all(&h);
    }

    /// Read-only clutter scan with progress every 10 s: `cargo test -- --ignored scan_clutter_here --nocapture`.
    #[test]
    #[ignore]
    fn scan_clutter_here() {
        let p = Progress::default();
        let w = p.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(10));
            let st = w.lock().unwrap().clone();
            println!("{:>3.0}% {}", st.frac * 100.0, st.text);
        });
        let t = std::time::Instant::now();
        for c in scan_clutter(&Settings::default(), &p) {
            println!("{:<28} {:>10} {:>5} items", c.title, fmt_size(c.size()), c.items.len());
        }
        println!("took {:?}", t.elapsed());
    }

    #[test]
    fn system_folder_is_protected() {
        #[cfg(target_os = "macos")]
        assert!(protected(Path::new("/System/Library")));
        assert!(protected(Path::new("/")));
        assert!(!protected(&home().join("Library/Caches/x")));
    }
}

#[cfg(test)]
mod whole_disk {
    /// Read-only: the whole-disk large-file search lists each file once (macOS reaches the data
    /// volume through both /Users and /System, which is skipped). `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn whole_disk_large_files_once_each() {
        let h = super::home();
        let found = super::scan_large_in(&super::computer_root(), &h, 1 << 30, &super::Progress::default());
        let mut paths: Vec<_> = found.iter().map(|i| i.path.clone()).collect();
        let n = paths.len();
        paths.sort();
        paths.dedup();
        println!("{n} large files over 1 GB on the whole disk");
        assert_eq!(n, paths.len());
        assert!(found.iter().all(|i| !i.path.starts_with("/System") && !i.path.starts_with(h.join("Library"))));
    }
}

#[cfg(test)]
mod dup_folders {
    /// Two identical folders show once as a folder pair; a folder missing a file doesn't match,
    /// and files already covered by the folder pair aren't listed again.
    #[test]
    fn identical_folders_are_found_once() {
        let root = std::env::temp_dir().join(format!("claybroom-dupdirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let big: Vec<u8> = (0..700_000u32).map(|i| (i.wrapping_mul(2654435761u32) >> 13) as u8).collect();
        let big2: Vec<u8> = big.iter().map(|b| b.wrapping_add(7)).collect();
        for d in ["a", "b"] {
            std::fs::create_dir_all(root.join(d).join("sub")).unwrap();
            std::fs::write(root.join(d).join("x.bin"), &big).unwrap();
            std::fs::write(root.join(d).join("sub/y.bin"), &big2).unwrap();
            std::fs::write(root.join(d).join("note.txt"), b"same small file").unwrap();
        }
        std::fs::write(root.join("a/.DS_Store"), b"differs").unwrap();
        std::fs::create_dir_all(root.join("c")).unwrap();
        std::fs::write(root.join("c/x.bin"), &big).unwrap();
        let s = super::Settings::default();
        let groups = super::scan_duplicates(&[root.clone()], &s, &super::Progress::default());
        let folders: Vec<_> = groups.iter().filter(|g| g.kind == super::Kind::Folders).collect();
        assert_eq!(folders.len(), 1, "one folder pair");
        let mut names: Vec<_> = folders[0].files.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["a", "b"]);
        // x.bin has a third copy outside the pair, so it stays; y.bin is covered by the pair.
        assert!(groups.iter().any(|g| g.kind != super::Kind::Folders && g.files.len() == 3));
        assert!(!groups.iter().any(|g| g.files.iter().any(|f| f.path.ends_with("sub/y.bin"))));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, unix))]
mod needs_admin {
    /// A file the system won't let Claybroom remove (its folder is read-only) is offered to an
    /// administrator instead of only being counted as failed.
    #[test]
    fn refused_items_are_offered_to_an_administrator() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("claybroom-admin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("locked.log");
        std::fs::write(&f, [1u8; 4096]).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let mut r = super::CleanReport::default();
        super::remove_path(&f, false, &mut r);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(r.failed, 1);
        assert_eq!(r.needs_admin.len(), 1);
        assert_eq!(r.needs_admin[0].0, f);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
