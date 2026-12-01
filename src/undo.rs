//! Undo a clean: put back what it moved to the Trash (CLAY-46).
//!
//! Every clean that moves things to the Trash adds an entry to `undo-journal.json` in Claybroom's
//! folder: where each item was, its size and date. Entries older than 90 days are dropped.
//! Undo finds each item in the Trash and moves it back, never over a file that's there now.
//! Items deleted for good (regenerable junk) can't come back, and the screen doesn't offer them.
//!
//! Finding an item: on Windows and Linux the system's Trash list records the original path
//! (`trash::os_limited`). macOS has no such list, so the item is looked up in that volume's Trash
//! by name (Finder may add a time to a repeated name), size and modification date.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const KEEP_DAYS: u64 = 90;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Trashed {
    pub path: PathBuf,
    pub size: u64,
    /// Modification time (seconds), which moving to the Trash keeps.
    pub mtime: u64,
    /// When it was moved.
    pub at: u64,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn secs(t: Option<SystemTime>) -> u64 {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

impl Trashed {
    pub fn new(path: &Path, size: u64, mtime: Option<SystemTime>) -> Trashed {
        Trashed { path: path.to_path_buf(), size, mtime: secs(mtime), at: now() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Entry {
    pub id: u64,
    pub time: u64,
    /// What was cleaned, e.g. "Clean clutter".
    pub what: String,
    pub items: Vec<Trashed>,
}

fn journal_in(dir: &Path) -> Vec<Entry> {
    fs::read(dir.join("undo-journal.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_in(dir: &Path, entries: &[Entry]) {
    let _ = fs::create_dir_all(dir);
    let tmp = dir.join("undo-journal.json.tmp");
    if fs::write(&tmp, serde_json::to_vec(entries).unwrap_or_default()).is_ok() {
        let _ = fs::rename(tmp, dir.join("undo-journal.json"));
    }
}

/// Note a clean's Trashed items. Returns the entry's id, or None when nothing went to the Trash.
pub fn record(what: &str, items: Vec<Trashed>) -> Option<u64> {
    record_in(&crate::schedule::dir(), what, items)
}

fn record_in(dir: &Path, what: &str, items: Vec<Trashed>) -> Option<u64> {
    if items.is_empty() {
        return None;
    }
    let _lock = crate::schedule::log_lock(dir)?;
    let t = now();
    let mut j = journal_in(dir);
    j.retain(|e| t.saturating_sub(e.time) < KEEP_DAYS * 86_400);
    let id = j.iter().map(|e| e.id).max().unwrap_or(0).max(t) + 1;
    j.push(Entry { id, time: t, what: what.into(), items });
    save_in(dir, &j);
    Some(id)
}

/// The Trash folder an item from `path` went to (macOS).
#[cfg(target_os = "macos")]
fn trash_dir_for(path: &Path) -> PathBuf {
    let mut c = path.components();
    if let (Some(_), Some(v), Some(name)) = (c.next(), c.next(), c.next())
        && v.as_os_str() == "Volumes"
    {
        let uid = unsafe { libc::getuid() };
        return Path::new("/Volumes").join(name.as_os_str()).join(".Trashes").join(uid.to_string());
    }
    // The real home's Trash: the system Trash isn't redirected by a test home.
    dirs::home_dir().unwrap_or_default().join(".Trash")
}

/// The entry in `trash` that is `item`: same name (or Finder's "name 10.42.07" for a repeated
/// name), same size and same modification date.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn find_in(trash: &Path, item: &Trashed) -> Option<PathBuf> {
    let name = item.path.file_name()?.to_string_lossy().into_owned();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    let mut hits: Vec<PathBuf> = fs::read_dir(trash)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            n == name || (n.starts_with(&format!("{stem} ")) && n.ends_with(&ext))
        })
        .filter(|p| {
            let m = fs::symlink_metadata(p);
            secs(m.as_ref().ok().and_then(|m| m.modified().ok())) == item.mtime && crate::clean::size_of(p, &[]) == item.size
        })
        .collect();
    // The exact name first.
    hits.sort_by_key(|p| p.file_name() != item.path.file_name());
    hits.into_iter().next()
}

#[derive(Default, Debug, PartialEq)]
pub struct Undone {
    pub restored: usize,
    /// Not in the Trash any more (emptied or moved).
    pub gone: usize,
    /// Something is at the original place now: left in the Trash.
    pub occupied: usize,
    /// macOS hid the Trash (no Full Disk Access), so nothing could be looked up.
    pub no_access: bool,
}

impl Undone {
    pub fn text(&self) -> String {
        if self.no_access {
            return "Claybroom can't see the Trash: allow it in System Settings › Privacy & Security › Full Disk Access, then try again.".into();
        }
        let mut s = format!("Put back {} item(s).", self.restored);
        if self.gone > 0 {
            s += &format!(" {} weren't in the Trash any more.", self.gone);
        }
        if self.occupied > 0 {
            s += &format!(" {} stayed in the Trash because something else is in their place now.", self.occupied);
        }
        s
    }
}

/// Put back what clean `id` moved to the Trash. The entry is then dropped from the journal.
pub fn undo(id: u64) -> Result<Undone, String> {
    let dir = crate::schedule::dir();
    let entry = journal_in(&dir).into_iter().find(|e| e.id == id).ok_or("that clean is no longer in the undo list")?;
    let mut u = Undone::default();
    #[cfg(target_os = "macos")]
    if fs::read_dir(trash_dir_for(Path::new("/"))).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) {
        // Keep the entry: it works once the access is given.
        return Ok(Undone { no_access: true, ..Default::default() });
    }
    #[cfg(target_os = "macos")]
    for it in &entry.items {
        if fs::symlink_metadata(&it.path).is_ok() {
            u.occupied += 1;
            continue;
        }
        match find_in(&trash_dir_for(&it.path), it) {
            Some(found) => {
                let _ = fs::create_dir_all(it.path.parent().unwrap_or(Path::new("/")));
                match fs::rename(&found, &it.path) {
                    Ok(()) => u.restored += 1,
                    Err(_) => u.gone += 1,
                }
            }
            None => u.gone += 1,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let listed = trash::os_limited::list().map_err(|e| e.to_string())?;
        let mut picks = Vec::new();
        for it in &entry.items {
            if fs::symlink_metadata(&it.path).is_ok() {
                u.occupied += 1;
                continue;
            }
            // The latest Trash entry from that place, deleted around the time of the clean.
            let hit = listed
                .iter()
                .filter(|t| t.original_path() == it.path && (t.time_deleted as u64) + 120 >= it.at && (t.time_deleted as u64) <= it.at + 3600)
                .max_by_key(|t| t.time_deleted);
            match hit {
                Some(t) => picks.push(t.clone()),
                None => u.gone += 1,
            }
        }
        let n = picks.len();
        match trash::os_limited::restore_all(picks) {
            Ok(()) => u.restored += n,
            Err(_) => u.gone += n,
        }
    }
    if let Some(_lock) = crate::schedule::log_lock(&dir) {
        let mut j = journal_in(&dir);
        j.retain(|e| e.id != id);
        save_in(&dir, &j);
    }
    Ok(u)
}

/// Recent cleans that can be undone, newest first.
pub fn list() -> Vec<Entry> {
    let mut j = journal_in(&crate::schedule::dir());
    j.reverse();
    j
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("claybroom-undo-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn journal_keeps_entries_and_drops_old_ones() {
        let d = tmp("journal");
        assert_eq!(record_in(&d, "x", vec![]), None);
        let it = Trashed { path: "/a/b.txt".into(), size: 3, mtime: 1, at: now() };
        let a = record_in(&d, "Clean clutter", vec![it.clone()]).unwrap();
        let b = record_in(&d, "Find duplicates", vec![it.clone()]).unwrap();
        assert!(b > a);
        let mut j = journal_in(&d);
        assert_eq!(j.len(), 2);
        j[0].time = now() - (KEEP_DAYS + 1) * 86_400;
        save_in(&d, &j);
        record_in(&d, "Analyze photos", vec![it]).unwrap();
        assert_eq!(journal_in(&d).iter().map(|e| e.what.as_str()).collect::<Vec<_>>(), ["Find duplicates", "Analyze photos"]);
    }

    /// Moves a small temporary file to the real Trash and puts it back:
    /// `cargo test -- --ignored undo_puts_back_a_real_trashed_file`.
    #[test]
    #[ignore]
    fn undo_puts_back_a_real_trashed_file() {
        #[cfg(target_os = "macos")]
        if fs::read_dir(trash_dir_for(Path::new("/"))).is_err() {
            eprintln!("skipped: this process can't read ~/.Trash (give the terminal Full Disk Access)");
            return;
        }
        let d = tmp("real");
        let f = d.join(format!("claybroom-undo-check-{}.txt", std::process::id()));
        fs::write(&f, "put me back").unwrap();
        let mut r = crate::clean::CleanReport::default();
        crate::clean::remove_path(&f, true, &mut r);
        assert!(!f.exists() && r.trashed.len() == 1);
        let id = record("Test", r.trashed).unwrap();
        let u = undo(id).unwrap();
        assert_eq!(u, Undone { restored: 1, ..Default::default() });
        assert_eq!(fs::read_to_string(&f).unwrap(), "put me back");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_the_item_by_name_size_and_date() {
        let trash = tmp("trash");
        let t = SystemTime::now() - Duration::from_secs(3 * 86_400);
        let make = |name: &str, body: &str| {
            let p = trash.join(name);
            fs::write(&p, body).unwrap();
            fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        };
        make("report.pdf", "other version");
        make("report 10.42.07.pdf", "abc");
        make("notes.txt", "abc");
        let it = Trashed { path: "/Users/x/Downloads/report.pdf".into(), size: 3, mtime: secs(Some(t)), at: now() };
        assert_eq!(find_in(&trash, &it).unwrap().file_name().unwrap(), "report 10.42.07.pdf");
        let none = Trashed { size: 99, ..it };
        assert!(find_in(&trash, &none).is_none());
    }
}
