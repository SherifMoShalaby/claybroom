//! Installed apps (uninstaller) and startup items, per operating system.

use crate::clean::{home, Progress};
#[cfg(target_os = "macos")]
use crate::clean::size_of;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

// ---------- uninstaller ----------

#[derive(Clone)]
pub struct App {
    pub name: String,
    pub path: Option<PathBuf>,
    pub size: Option<u64>,
    pub last_used: Option<SystemTime>,
    /// macOS: leftover files (category, path, size).
    pub leftovers: Vec<(String, PathBuf, u64)>,
    /// Windows: the app's own uninstaller command. Linux: a flatpak id.
    pub uninstall_cmd: Option<String>,
    pub selected: bool,
    /// macOS bundle id, for finding leftovers.
    pub id: String,
    /// Size, last use and leftovers are known. On macOS they're measured after the list shows.
    pub measured: bool,
}

/// What measuring one app finds (the slow part: walking the bundle and ~/Library).
pub struct Measured {
    pub size: Option<u64>,
    pub last_used: Option<SystemTime>,
    pub leftovers: Vec<(String, PathBuf, u64)>,
}

impl App {
    pub fn total(&self) -> u64 {
        self.size.unwrap_or(0) + self.leftovers.iter().map(|l| l.2).sum::<u64>()
    }
    pub fn can_uninstall(&self) -> bool {
        cfg!(target_os = "macos") && (self.path.is_some() || !self.leftovers.is_empty()) || self.uninstall_cmd.is_some()
    }
}

/// List the installed apps fast: sizes come after, from
/// `measure_in_background`.
pub fn scan_apps(p: &Progress) -> Vec<App> {
    let mut apps = platform_apps(p);
    apps.sort_by_key(|a| a.name.to_lowercase());
    crate::clean::say(p, "");
    apps
}

/// Measure the apps the list doesn't know yet on a few threads, in list order, sending each
/// result as soon as it's ready. Stops when the receiver is dropped (the list was closed).
pub fn measure_in_background(list: &[App], tx: std::sync::mpsc::Sender<(PathBuf, Measured)>, ctx: eframe::egui::Context) {
    let mut todo: Vec<(PathBuf, String, String)> =
        list.iter().filter(|a| !a.measured).filter_map(|a| Some((a.path.clone()?, a.id.clone(), a.name.clone()))).collect();
    todo.reverse();
    let todo = std::sync::Arc::new(std::sync::Mutex::new(todo));
    for _ in 0..4 {
        let (todo, tx, ctx) = (todo.clone(), tx.clone(), ctx.clone());
        std::thread::spawn(move || loop {
            let Some((path, id, name)) = todo.lock().unwrap().pop() else { break };
            let m = measure(&path, &id, &name);
            if tx.send((path, m)).is_err() {
                break;
            }
            ctx.request_repaint();
        });
    }
}

/// Measure every app now (Super Clean needs last-used dates before it can suggest anything).
pub fn measure_now(list: &mut [App], ctx: eframe::egui::Context) {
    let (tx, rx) = std::sync::mpsc::channel();
    measure_in_background(list, tx, ctx);
    for (path, m) in rx {
        if let Some(a) = list.iter_mut().find(|a| a.path.as_ref() == Some(&path)) {
            (a.size, a.last_used, a.leftovers, a.measured) = (m.size, m.last_used, m.leftovers, true);
        }
    }
}

#[cfg(target_os = "macos")]
fn measure(path: &Path, id: &str, name: &str) -> Measured {
    Measured { size: Some(size_of(path, &[])), last_used: mac_last_used(path), leftovers: mac_leftovers(&home(), id, name) }
}

#[cfg(not(target_os = "macos"))]
fn measure(_path: &Path, _id: &str, _name: &str) -> Measured {
    Measured { size: None, last_used: None, leftovers: vec![] }
}

#[cfg(target_os = "macos")]
fn platform_apps(_p: &Progress) -> Vec<App> {
    let h = home();
    let mut out = Vec::new();
    // A test home (debug builds) is a sandbox: only its own Applications folder.
    let system_apps = if crate::clean::test_home().is_some() { None } else { Some(PathBuf::from("/Applications")) };
    for dir in system_apps.into_iter().chain([h.join("Applications")]) {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.filter_map(Result::ok) {
            let path = e.path();
            if path.extension().map_or(true, |x| x != "app") {
                continue;
            }
            let info = plist::Value::from_file(path.join("Contents/Info.plist")).ok();
            let id = info
                .as_ref()
                .and_then(|v| v.as_dictionary())
                .and_then(|d| d.get("CFBundleIdentifier"))
                .and_then(|v| v.as_string())
                .unwrap_or_default()
                .to_string();
            if id.starts_with("com.apple.") {
                continue; // part of macOS
            }
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            out.push(App { size: None, last_used: None, name, path: Some(path), leftovers: vec![], uninstall_cmd: None, selected: false, id, measured: false });
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn mac_last_used(app: &Path) -> Option<SystemTime> {
    let o = std::process::Command::new("mdls").args(["-raw", "-name", "kMDItemLastUsedDate"]).arg(app).output().ok()?;
    // Format: "2026-11-20 09:15:02 +0000"
    let s = String::from_utf8_lossy(&o.stdout);
    let date = s.split_whitespace().next()?;
    let mut it = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    // days since 1970-01-01 (civil-from-days inverse, Howard Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs((days.max(0) * 86400) as u64))
}

/// Whether a file named `f` in ~/Library/`sub` belongs to the app with this bundle id and name.
#[cfg(target_os = "macos")]
fn belongs(f: &str, sub: &str, id: &str, name: &str) -> bool {
    // Group containers are "<team id>.<bundle id>" or "group.<bundle id>".
    let group = sub == "Group Containers" && !id.is_empty() && (f.ends_with(&format!(".{id}")) || f == format!("group.{id}"));
    (!id.is_empty() && (f == id || f.starts_with(&format!("{id}.")))) || f == name || group
}

#[cfg(target_os = "macos")]
fn mac_leftovers(h: &Path, id: &str, name: &str) -> Vec<(String, PathBuf, u64)> {
    let lib = h.join("Library");
    let places = [
        ("Caches", "Caches"),
        ("Preferences", "Preferences"),
        ("Supporting files", "Application Support"),
        ("Logs", "Logs"),
        ("Containers", "Containers"),
        ("Saved state", "Saved Application State"),
        ("Caches", "HTTPStorages"),
        ("Caches", "WebKit"),
        ("Cookies", "Cookies"),
        ("Launchd Services", "LaunchAgents"),
        ("Extensions", "Application Scripts"),
        ("Shared files", "Group Containers"),
    ];
    let mut out = Vec::new();
    for (cat, sub) in places {
        let Ok(rd) = fs::read_dir(lib.join(sub)) else { continue };
        for e in rd.filter_map(Result::ok) {
            let f = e.file_name().to_string_lossy().into_owned();
            if belongs(&f, sub, id, name) {
                out.push((cat.to_string(), e.path(), size_of(&e.path(), &[])));
            }
        }
    }
    // Temporary files the app keeps in its own folder under the system temp folder.
    if !id.is_empty() {
        let tmp = std::env::temp_dir().join(id);
        if tmp.is_dir() {
            out.push(("Temporary".to_string(), tmp.clone(), size_of(&tmp, &[])));
        }
    }
    out
}

#[cfg(windows)]
fn platform_apps(_p: &Progress) -> Vec<App> {
    use winreg::enums::*;
    use winreg::RegKey;
    let mut out = Vec::new();
    let roots = [
        (HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (HKEY_LOCAL_MACHINE, "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (HKEY_CURRENT_USER, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
    ];
    let mut seen = std::collections::HashSet::new();
    for (hive, path) in roots {
        let Ok(key) = RegKey::predef(hive).open_subkey(path) else { continue };
        for sub in key.enum_keys().filter_map(Result::ok) {
            let Ok(k) = key.open_subkey(&sub) else { continue };
            let Ok(name) = k.get_value::<String, _>("DisplayName") else { continue };
            if k.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 || !seen.insert(name.clone()) {
                continue;
            }
            let size = k.get_value::<u32, _>("EstimatedSize").ok().map(|kb| kb as u64 * 1024);
            let cmd = k
                .get_value::<String, _>("QuietUninstallString")
                .or_else(|_| k.get_value::<String, _>("UninstallString"))
                .ok();
            let path = k.get_value::<String, _>("InstallLocation").ok().filter(|s| !s.is_empty()).map(PathBuf::from);
            out.push(App { name, path, size, last_used: None, leftovers: vec![], uninstall_cmd: cmd, selected: false, id: String::new(), measured: true });
        }
    }
    out
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_apps(_p: &Progress) -> Vec<App> {
    let h = home();
    let dirs = [
        PathBuf::from("/usr/share/applications"),
        h.join(".local/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        h.join(".local/share/flatpak/exports/share/applications"),
        PathBuf::from("/var/lib/snapd/desktop/applications"),
    ];
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.filter_map(Result::ok) {
            let path = e.path();
            let Ok(text) = fs::read_to_string(&path) else { continue };
            let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(str::to_string);
            if field("NoDisplay=").as_deref() == Some("true") || field("Type=").as_deref() != Some("Application") {
                continue;
            }
            let Some(name) = field("Name=") else { continue };
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            let shown = path.to_string_lossy();
            // How it was installed: Flatpak, Snap, or the system's package manager.
            let how = if shown.contains("flatpak") {
                Some(format!("flatpak:{stem}"))
            } else if shown.contains("snapd") {
                Some(format!("snap:{}", stem.split('_').next().unwrap_or(&stem)))
            } else if shown.starts_with("/usr/") {
                Some("package".to_string())
            } else {
                None
            };
            out.push(App { name, path: Some(path), size: None, last_used: None, leftovers: vec![], uninstall_cmd: how, selected: false, id: String::new(), measured: true });
        }
    }
    out
}

/// The package that owns a .desktop file and the command that removes it: dpkg/apt (Debian,
/// Ubuntu), rpm/dnf (Fedora), or pacman (Arch), whichever answers.
#[cfg(all(unix, not(target_os = "macos")))]
fn linux_package(desktop: &Path) -> Option<(String, &'static [&'static str])> {
    use std::process::Command;
    let ask = |prog: &str, args: &[&str]| -> Option<String> {
        let o = Command::new(prog).args(args).arg(desktop).output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    if let Some(line) = ask("dpkg-query", &["-S"]) {
        // "package[:arch]: /usr/share/applications/x.desktop"
        let pkg = line.lines().next()?.split(':').next()?.trim().to_string();
        return Some((pkg, &["apt-get", "remove", "-y"]));
    }
    if let Some(pkg) = ask("rpm", &["-qf", "--queryformat", "%{NAME}"]) {
        return Some((pkg, &["dnf", "remove", "-y"]));
    }
    if let Some(pkg) = ask("pacman", &["-Qqo"]) {
        return Some((pkg, &["pacman", "-R", "--noconfirm"]));
    }
    None
}

/// Uninstall one app. Returns a message on failure.
pub fn uninstall(app: &App) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        // Not measured yet: find its leftovers now, so none stay behind.
        let found;
        let leftovers = if app.measured {
            &app.leftovers
        } else {
            found = mac_leftovers(&home(), &app.id, &app.name);
            &found
        };
        // An app that's already gone (removed_apps) has only its leftovers to remove.
        if let Some(path) = &app.path {
            crate::clean::remove_one(path, true)?;
        }
        for (_, p, _) in leftovers {
            let _ = crate::clean::remove_one(p, true);
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let cmd = app.uninstall_cmd.as_ref().ok_or("no uninstaller")?;
        std::process::Command::new("cmd").args(["/C", cmd]).status().map_err(|e| e.to_string()).map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::process::Command;
        let how = app.uninstall_cmd.as_deref().ok_or("this app wasn't installed by a package manager")?;
        // System packages and Snaps need an administrator: pkexec asks for the password.
        let mut cmd = if let Some(id) = how.strip_prefix("flatpak:") {
            let mut c = Command::new("flatpak");
            c.args(["uninstall", "-y", id]);
            c
        } else if let Some(name) = how.strip_prefix("snap:") {
            let mut c = Command::new("pkexec");
            c.args(["snap", "remove", name]);
            c
        } else {
            let desktop = app.path.as_ref().ok_or("no app path")?;
            let (pkg, remove) = linux_package(desktop).ok_or("couldn't tell which package installed this app")?;
            let mut c = Command::new("pkexec");
            c.args(remove).arg(pkg);
            c
        };
        let ok = cmd.status().map_err(|e| e.to_string())?;
        ok.success().then_some(()).ok_or_else(|| format!("{} was not uninstalled", app.name))
    }
}

// ---------- apps removed outside Claybroom (CLAY-60) ----------

/// An app Claybroom saw installed, kept in `apps-seen.json` to spot one that's gone.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Seen {
    id: String,
    name: String,
    /// When it was first found missing (Unix seconds); 0 while installed.
    #[serde(default)]
    gone_since: u64,
    /// The person was already told about its leftovers.
    #[serde(default)]
    told: bool,
}

fn seen_file() -> PathBuf {
    crate::schedule::dir().join("apps-seen.json")
}

/// Apps that were installed when Claybroom last looked and are gone now (dragged to the Trash,
/// say), each with only the files it left behind, for the Apps screen. One gone for less than
/// `min_gone` seconds is held back: an update or `brew upgrade` replaces the app within seconds.
/// The first call only remembers what's installed. Apps without a bundle id are never tracked
/// (a name alone is too loose), and a leftover that a still-installed app would also match is
/// left alone. macOS only; nothing elsewhere yet.
pub fn removed_apps(min_gone: u64) -> Vec<App> {
    removed_in(&seen_file(), &platform_apps(&Progress::default()), &home(), min_gone, crate::schedule::now())
}

#[cfg(target_os = "macos")]
fn removed_in(file: &Path, installed: &[App], h: &Path, min_gone: u64, now: u64) -> Vec<App> {
    let first = !file.exists();
    let before: Vec<Seen> = fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut seen: Vec<Seen> = installed.iter().filter(|a| !a.id.is_empty()).map(|a| Seen { id: a.id.clone(), name: a.name.clone(), gone_since: 0, told: false }).collect();
    let mut out = Vec::new();
    if !first {
        for mut g in before.into_iter().filter(|b| !installed.iter().any(|a| a.id == b.id)) {
            if g.gone_since == 0 {
                g.gone_since = now;
            }
            let mut left = mac_leftovers(h, &g.id, &g.name);
            // Shared with an app that's still here (same name, or a folder its id also matches).
            left.retain(|(_, p, _)| {
                let f = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                let sub = p.parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                !installed.iter().any(|a| belongs(&f, &sub, &a.id, &a.name))
            });
            if left.is_empty() {
                continue; // nothing left behind: forget it
            }
            // In the Trash it was dragged there, not updated: no need to wait.
            let trashed = h.join(".Trash").join(format!("{}.app", g.name)).exists();
            if trashed || now.saturating_sub(g.gone_since) >= min_gone {
                out.push(App { name: g.name.clone(), path: None, size: Some(0), last_used: None, leftovers: left, uninstall_cmd: None, selected: false, id: g.id.clone(), measured: true });
            }
            seen.push(g);
        }
    }
    if let Ok(b) = serde_json::to_vec(&seen) {
        if fs::read(file).ok().as_deref() != Some(&b[..]) {
            let _ = fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
            let _ = fs::write(file, b);
        }
    }
    out
}

#[cfg(not(target_os = "macos"))]
fn removed_in(_file: &Path, _installed: &[App], _h: &Path, _min_gone: u64, _now: u64) -> Vec<App> {
    vec![]
}

/// Removed apps whose leftovers the person hasn't been told about yet; marks them told.
pub fn untold_removed_apps(min_gone: u64) -> Vec<App> {
    let list = removed_apps(min_gone);
    let Ok(b) = fs::read(seen_file()) else { return vec![] };
    let Ok(mut seen) = serde_json::from_slice::<Vec<Seen>>(&b) else { return vec![] };
    let mut out = vec![];
    for a in list {
        if let Some(s) = seen.iter_mut().find(|s| s.id == a.id && !s.told) {
            s.told = true;
            out.push(a);
        }
    }
    if let Ok(b) = serde_json::to_vec(&seen) {
        let _ = fs::write(seen_file(), b);
    }
    out
}

/// Removed apps the menu-bar panel hasn't asked about yet (filled by `watch_removed_apps`).
pub static REMOVED: std::sync::Mutex<Vec<App>> = std::sync::Mutex::new(Vec::new());

/// While Claybroom keeps running (menu bar), look every few seconds for apps that were removed
/// outside it and ask once, in a popup under the menu-bar icon, about what each left behind.
/// A popup, not a notification: Do Not Disturb hides notifications.
pub fn watch_removed_apps(ctx: &eframe::egui::Context) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if !cfg!(target_os = "macos") {
        return;
    }
    let ctx = ctx.clone();
    // ponytail: the watcher and the Apps screen can both rewrite apps-seen.json; the last write wins.
    ONCE.call_once(|| { std::thread::spawn(move || loop {
        if crate::schedule::read_settings().alert_leftovers {
            let found = untold_removed_apps(LEFTOVER_WAIT_SECS);
            if !found.is_empty() {
                REMOVED.lock().unwrap().extend(found);
                ctx.request_repaint();
            }
        }
        // ponytail: polling (~50 Info.plists, a few ms); an FSEvents watch on the app folders if it ever shows up.
        std::thread::sleep(std::time::Duration::from_secs(LEFTOVER_POLL_SECS));
    }); });
}

/// How long an app must be gone before its leftovers are offered in a notification.
pub const LEFTOVER_WAIT_SECS: u64 = 3;
/// How often the menu-bar watcher looks.
pub const LEFTOVER_POLL_SECS: u64 = 1;

// ---------- startup items ----------

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum StartKind {
    Application,
    LaunchAgent,
    LaunchDaemon,
}

impl StartKind {
    pub fn label(self) -> &'static str {
        match self {
            StartKind::Application => "Application",
            StartKind::LaunchAgent => "Launch agent",
            StartKind::LaunchDaemon => "Launch daemon",
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct StartItem {
    pub name: String,
    pub kind: StartKind,
    /// Where it lives when it's on (a file, or "HKCU\\...\\Run\\Name" on Windows).
    pub location: String,
    pub on: bool,
    /// Needs administrator rights to change.
    pub system: bool,
    /// Windows registry command, kept while the item is off.
    #[serde(default)]
    pub reg_value: Option<String>,
}

fn store_dir() -> PathBuf {
    // Claybroom's own folder (the test home's when there is one).
    crate::schedule::dir().join("disabled")
}

fn store_file() -> PathBuf {
    store_dir().join("disabled.json")
}

fn load_disabled() -> Vec<StartItem> {
    fs::read(store_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_disabled(v: &[StartItem]) -> Result<(), String> {
    fs::create_dir_all(store_dir()).map_err(|e| e.to_string())?;
    fs::write(store_file(), serde_json::to_vec_pretty(v).unwrap()).map_err(|e| e.to_string())
}

/// A system-wide launch agent or daemon (in /Library) turned off or on with an administrator's
/// approval: off stops it and keeps its file in Claybroom's store, on puts it back.
#[cfg(target_os = "macos")]
fn set_on_system(item: &mut StartItem, on: bool) -> Result<(), String> {
    use crate::shell::{admin_sh, sh_quote};
    let loc = sh_quote(&item.location);
    let copy = sh_quote(&stored_copy(&item.location).display().to_string());
    let daemon = item.location.starts_with("/Library/LaunchDaemons/");
    let script = if on {
        let start = if daemon { format!("; /bin/launchctl bootstrap system {loc} 2>/dev/null; true") } else { String::new() };
        format!("/bin/mv {copy} {loc} && /usr/sbin/chown root:wheel {loc} && /bin/chmod 644 {loc}{start}")
    } else {
        let stop = if daemon { format!("/bin/launchctl bootout system {loc} 2>/dev/null; ") } else { String::new() };
        format!("{stop}/bin/mkdir -p {} && /bin/mv {loc} {copy}", sh_quote(&store_dir().display().to_string()))
    };
    admin_sh(&script, &format!("Claybroom needs an administrator to turn {} {}.", item.name, if on { "on" } else { "off" }))?;
    let mut store = load_disabled();
    item.on = on;
    if on {
        store.retain(|s| s.location != item.location);
    } else {
        store.push(item.clone());
    }
    save_disabled(&store)
}

#[cfg(target_os = "macos")]
fn remove_system(item: &StartItem) -> Result<(), String> {
    use crate::shell::{admin_sh, sh_quote};
    let script = if item.on {
        let loc = sh_quote(&item.location);
        let stop = if item.location.starts_with("/Library/LaunchDaemons/") { format!("/bin/launchctl bootout system {loc} 2>/dev/null; ") } else { String::new() };
        format!("{stop}/bin/rm -f {loc}")
    } else {
        format!("/bin/rm -f {}", sh_quote(&stored_copy(&item.location).display().to_string()))
    };
    admin_sh(&script, &format!("Claybroom needs an administrator to remove {} from startup items.", item.name))?;
    let mut store = load_disabled();
    store.retain(|s| s.location != item.location);
    save_disabled(&store)
}

fn stored_copy(location: &str) -> PathBuf {
    let name = Path::new(location).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    store_dir().join(name)
}

pub fn scan_startup() -> Vec<StartItem> {
    let mut v = platform_startup();
    v.extend(load_disabled());
    v.sort_by_key(|i| i.name.to_lowercase());
    v
}

#[cfg(target_os = "macos")]
fn plist_label(path: &Path) -> Option<String> {
    let v = plist::Value::from_file(path).ok()?;
    let d = v.as_dictionary()?;
    let prog = d
        .get("Program")
        .and_then(|x| x.as_string())
        .or_else(|| d.get("ProgramArguments")?.as_array()?.first()?.as_string());
    // A friendly name: the program's file name, else the label.
    prog.and_then(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()))
        .or_else(|| d.get("Label")?.as_string().map(str::to_string))
}

#[cfg(target_os = "macos")]
fn platform_startup() -> Vec<StartItem> {
    let h = home();
    let mut out = Vec::new();
    for (dir, kind, system) in [
        (h.join("Library/LaunchAgents"), StartKind::LaunchAgent, false),
        (PathBuf::from("/Library/LaunchAgents"), StartKind::LaunchAgent, true),
        (PathBuf::from("/Library/LaunchDaemons"), StartKind::LaunchDaemon, true),
    ] {
        // A test home (debug builds) is a sandbox: only its own agents.
        if system && crate::clean::test_home().is_some() {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.filter_map(Result::ok).filter(|e| e.path().extension().map_or(false, |x| x == "plist")) {
            let path = e.path();
            let name = plist_label(&path).unwrap_or_else(|| path.file_stem().unwrap().to_string_lossy().into_owned());
            out.push(StartItem { name, kind, location: path.display().to_string(), on: true, system, reg_value: None });
        }
    }
    // Login items, through System Events (not in a test home: they're the real account's).
    if crate::clean::test_home().is_some() {
        return out;
    }
    if let Ok(o) = std::process::Command::new("osascript")
        .args(["-e", "tell application \"System Events\" to get the name of every login item"])
        .output()
    {
        for name in String::from_utf8_lossy(&o.stdout).trim().split(", ").filter(|s| !s.is_empty()) {
            out.push(StartItem {
                name: name.to_string(),
                kind: StartKind::Application,
                location: "Login items".into(),
                on: true,
                system: false,
                reg_value: None,
            });
        }
    }
    out
}

#[cfg(windows)]
fn platform_startup() -> Vec<StartItem> {
    use winreg::enums::*;
    use winreg::RegKey;
    let mut out = Vec::new();
    let run = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    for (hive, tag, system) in [(HKEY_CURRENT_USER, "HKCU", false), (HKEY_LOCAL_MACHINE, "HKLM", true)] {
        let Ok(k) = RegKey::predef(hive).open_subkey(run) else { continue };
        for (name, _) in k.enum_values().filter_map(Result::ok) {
            out.push(StartItem {
                location: format!("{tag}\\{run}\\{name}"),
                name,
                kind: StartKind::Application,
                on: true,
                system,
                reg_value: None,
            });
        }
    }
    if let Some(dir) = dirs::config_dir().map(|c| c.join("Microsoft\\Windows\\Start Menu\\Programs\\Startup")) {
        for e in fs::read_dir(dir).into_iter().flatten().filter_map(Result::ok) {
            let path = e.path();
            if path.file_name().map_or(false, |n| n == "desktop.ini") {
                continue;
            }
            out.push(StartItem {
                name: path.file_stem().unwrap().to_string_lossy().into_owned(),
                kind: StartKind::Application,
                location: path.display().to_string(),
                on: true,
                system: false,
                reg_value: None,
            });
        }
    }
    out
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_startup() -> Vec<StartItem> {
    let mut out = Vec::new();
    for (dir, system) in [(home().join(".config/autostart"), false), (PathBuf::from("/etc/xdg/autostart"), true)] {
        for e in fs::read_dir(dir).into_iter().flatten().filter_map(Result::ok) {
            let path = e.path();
            let Ok(text) = fs::read_to_string(&path) else { continue };
            let name = text.lines().find_map(|l| l.strip_prefix("Name=")).unwrap_or("?").to_string();
            let hidden = text.lines().any(|l| l == "Hidden=true");
            out.push(StartItem { name, kind: StartKind::Application, location: path.display().to_string(), on: !hidden, system, reg_value: None });
        }
    }
    out
}

/// Turn an item off (moved into Claybroom's own folder) or back on.
pub fn set_on(item: &mut StartItem, on: bool) -> Result<(), String> {
    if item.system {
        #[cfg(target_os = "macos")]
        return set_on_system(item, on);
        #[cfg(not(target_os = "macos"))]
        return Err("This is a system-wide item; changing it needs administrator rights.".into());
    }
    if item.location == "Login items" {
        return Err("Login items can only be removed, not paused.".into());
    }
    let mut store = load_disabled();
    if !on {
        #[cfg(windows)]
        if item.location.starts_with("HKCU\\") {
            use winreg::{enums::HKEY_CURRENT_USER, RegKey};
            let (key, name) = item.location[5..].rsplit_once('\\').unwrap();
            let k = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(key, winreg::enums::KEY_ALL_ACCESS).map_err(|e| e.to_string())?;
            item.reg_value = Some(k.get_value::<String, _>(name).map_err(|e| e.to_string())?);
            k.delete_value(name).map_err(|e| e.to_string())?;
            item.on = false;
            store.push(item.clone());
            return save_disabled(&store);
        }
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("launchctl").args(["unload", &item.location]).status();
        fs::create_dir_all(store_dir()).map_err(|e| e.to_string())?;
        fs::rename(&item.location, stored_copy(&item.location)).map_err(|e| e.to_string())?;
        item.on = false;
        store.push(item.clone());
    } else {
        #[cfg(windows)]
        if let Some(val) = &item.reg_value {
            use winreg::{enums::HKEY_CURRENT_USER, RegKey};
            let (key, name) = item.location[5..].rsplit_once('\\').unwrap();
            let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(key).map_err(|e| e.to_string())?;
            k.set_value(name, val).map_err(|e| e.to_string())?;
        }
        if item.reg_value.is_none() {
            fs::rename(stored_copy(&item.location), &item.location).map_err(|e| e.to_string())?;
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("launchctl").args(["load", &item.location]).status();
        }
        item.on = true;
        item.reg_value = None;
        store.retain(|s| s.location != item.location);
    }
    save_disabled(&store)
}

/// Remove an item for good (files go to the Trash).
pub fn remove(item: &StartItem) -> Result<(), String> {
    if item.system {
        #[cfg(target_os = "macos")]
        return remove_system(item);
        #[cfg(not(target_os = "macos"))]
        return Err("This is a system-wide item; removing it needs administrator rights.".into());
    }
    let mut store = load_disabled();
    if item.location == "Login items" {
        let script = format!("tell application \"System Events\" to delete login item \"{}\"", item.name.replace('"', ""));
        let ok = std::process::Command::new("osascript").args(["-e", &script]).status().map_err(|e| e.to_string())?;
        return ok.success().then_some(()).ok_or_else(|| "System Events refused".into());
    }
    if !item.on {
        if item.reg_value.is_none() {
            crate::clean::remove_one(&stored_copy(&item.location), true)?;
        }
        store.retain(|s| s.location != item.location);
        return save_disabled(&store);
    }
    #[cfg(windows)]
    if item.location.starts_with("HKCU\\") {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let (key, name) = item.location[5..].rsplit_once('\\').unwrap();
        let k = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(key, winreg::enums::KEY_ALL_ACCESS).map_err(|e| e.to_string())?;
        return k.delete_value(name).map_err(|e| e.to_string());
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("launchctl").args(["unload", &item.location]).status();
    crate::clean::remove_one(std::path::Path::new(&item.location), true)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn app(id: &str, name: &str) -> App {
        App { name: name.into(), path: Some(PathBuf::from(format!("/Applications/{name}.app"))), size: None, last_used: None, leftovers: vec![], uninstall_cmd: None, selected: false, id: id.into(), measured: false }
    }

    #[test]
    fn a_removed_app_offers_only_its_own_leftovers_and_an_update_offers_nothing() {
        let h = std::env::temp_dir().join(format!("claybroom-removed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let lib = h.join("Library");
        for d in ["Caches/com.x.gone", "Caches/com.x.gone.helper", "Application Support/Gone", "Caches/com.x.stays"] {
            fs::create_dir_all(lib.join(d)).unwrap();
            fs::write(lib.join(d).join("f"), "data").unwrap();
        }
        fs::create_dir_all(lib.join("Preferences")).unwrap();
        fs::write(lib.join("Preferences/com.x.gone.plist"), "p").unwrap();
        let file = h.join("apps-seen.json");
        let (gone, helper, stays, noid) = (app("com.x.gone", "Gone"), app("com.x.gone.helper", "Gone Helper"), app("com.x.stays", "Stays"), app("", "NoId"));
        let all = vec![gone.clone(), helper.clone(), stays.clone(), noid.clone()];
        let t = 1_000_000;

        // The first look only remembers what's installed.
        assert!(removed_in(&file, &all, &h, 0, t).is_empty());
        // Gone is dragged to the Trash; NoId too, but an app without a bundle id is never tracked.
        let now = vec![helper.clone(), stays.clone()];
        let found = removed_in(&file, &now, &h, 0, t + 1);
        assert_eq!(found.len(), 1, "only Gone");
        let mut paths: Vec<String> = found[0].leftovers.iter().map(|l| l.1.strip_prefix(&lib).unwrap().to_string_lossy().into_owned()).collect();
        paths.sort();
        // Its own files, never the helper's folder (com.x.gone.helper also starts with its id).
        assert_eq!(paths, ["Application Support/Gone", "Caches/com.x.gone", "Preferences/com.x.gone.plist"]);
        assert!(found[0].path.is_none() && found[0].can_uninstall());
        // The question waits until it has been gone a while (an update replaces it sooner).
        assert!(removed_in(&file, &now, &h, 60, t + 30).is_empty());
        assert_eq!(removed_in(&file, &now, &h, 60, t + 61).len(), 1);
        // Unless it's in the Trash: dragged there, so it's asked about at once.
        fs::create_dir_all(h.join(".Trash/Gone.app")).unwrap();
        assert_eq!(removed_in(&file, &now, &h, 60, t + 30).len(), 1);
        fs::remove_dir_all(h.join(".Trash")).unwrap();
        // It came back (reinstalled or updated): nothing to offer.
        assert!(removed_in(&file, &all, &h, 0, t + 70).is_empty());
        // Removed again and its leftovers cleaned: it's forgotten.
        assert_eq!(removed_in(&file, &now, &h, 0, t + 80).len(), 1);
        for d in ["Caches/com.x.gone", "Application Support/Gone", "Preferences/com.x.gone.plist"] {
            let p = lib.join(d);
            let _ = fs::remove_dir_all(&p).or_else(|_| fs::remove_file(&p));
        }
        assert!(removed_in(&file, &now, &h, 0, t + 90).is_empty());
        let seen: Vec<Seen> = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert!(seen.iter().all(|s| s.id != "com.x.gone"));
        let _ = fs::remove_dir_all(&h);
    }
}
