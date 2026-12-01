//! Archive old Claude Code sessions and put them back (CLAY-51, docs/ai-tools-storage.md).
//!
//! A session is `~/.claude/projects/<project>/<id>.jsonl`, plus `projects/<project>/<id>/` (tool
//! results, subagents) and `file-history/<id>/` when they exist. Sessions last changed before the
//! cut-off are packed, one archive per month, into Claybroom's folder. An archive is a zstd stream
//! (level 9, long-range matching): the magic `CLAYARC1`, the header length (u64 LE), a JSON header
//! listing each file (path below ~/.claude, size, mtime, BLAKE3), then the files' bytes in that order.
//!
//! Safety: the archive is written to a temporary file, read back and checked against both the
//! header and the originals, and only then renamed into place; only after that do the originals
//! go (to the Trash in the app). A restore never overwrites a file that exists.

use crate::clean::{remove_path, CleanLock, CleanReport};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 8] = b"CLAYARC1";
const LEVEL: i32 = 9;
const WINDOW_LOG: u32 = 27;
/// The default age: older sessions are offered for archiving.
pub const DEFAULT_DAYS: u64 = 60;

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    path: String,
    size: u64,
    mtime: u64,
    hash: String,
}

#[derive(Serialize, Deserialize)]
struct Header {
    version: u32,
    tool: String,
    month: String,
    sessions: usize,
    files: Vec<Entry>,
}

/// One session found on disk: its files below ~/.claude and their total size.
struct Session {
    month: String,
    /// What to remove afterwards: the .jsonl and its folders.
    roots: Vec<PathBuf>,
    files: Vec<PathBuf>,
    bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ArchiveInfo {
    pub path: PathBuf,
    pub month: String,
    pub sessions: usize,
    /// Size of the sessions before packing, and of the archive.
    pub original: u64,
    pub packed: u64,
}

/// Claude Code's folder, ~/.claude.
pub fn claude_dir() -> PathBuf {
    crate::clean::home().join(".claude")
}

/// Where Claybroom keeps archives.
pub fn archive_dir() -> PathBuf {
    crate::schedule::dir().join("archives")
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn month_of(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m").to_string()
}

/// Every file below `dir`, never following links.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir).follow_links(false).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect()
}

/// Sessions under `base` (a ~/.claude) last changed more than `days` days ago.
fn old_sessions(base: &Path, days: u64) -> Vec<Session> {
    let cutoff = SystemTime::now() - Duration::from_secs(days * 86_400);
    let mut out = Vec::new();
    let Ok(projects) = fs::read_dir(base.join("projects")) else { return out };
    for project in projects.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()) {
        let Ok(rd) = fs::read_dir(&project) else { continue };
        for f in rd.filter_map(Result::ok).map(|e| e.path()) {
            let Ok(meta) = fs::symlink_metadata(&f) else { continue };
            if !meta.is_file() || f.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let Ok(mtime) = meta.modified() else { continue };
            // The session's own folders count too: none of them may have changed since the cut-off.
            let id = f.file_stem().unwrap_or_default().to_os_string();
            let dirs: Vec<PathBuf> = [project.join(&id), base.join("file-history").join(&id)].into_iter().filter(|d| fs::symlink_metadata(d).is_ok_and(|m| m.is_dir())).collect();
            let mut files = vec![f.clone()];
            for d in &dirs {
                files.extend(files_in(d));
            }
            let newest = files.iter().filter_map(|p| fs::symlink_metadata(p).and_then(|m| m.modified()).ok()).max().unwrap_or(mtime);
            if newest >= cutoff {
                continue;
            }
            let bytes = files.iter().filter_map(|p| fs::symlink_metadata(p).ok()).map(|m| m.len()).sum();
            let mut roots = vec![f];
            roots.extend(dirs);
            out.push(Session { month: month_of(mtime), roots, files, bytes });
        }
    }
    out
}

/// How many sessions are older than `days` days, and their size.
pub fn count_old(days: u64) -> (usize, u64) {
    let s = old_sessions(&claude_dir(), days);
    (s.len(), s.iter().map(|s| s.bytes).sum())
}

/// What Settings shows: old sessions (count, bytes), the archives, and the last action's result.
#[derive(Clone, Default)]
pub struct Snapshot {
    pub old: (usize, u64),
    pub archives: Vec<ArchiveInfo>,
    pub message: Option<String>,
}

pub fn snapshot(message: Option<String>) -> Snapshot {
    Snapshot { old: count_old(DEFAULT_DAYS), archives: archives(), message }
}

fn hash_file(p: &Path) -> std::io::Result<String> {
    let mut h = blake3::Hasher::new();
    h.update_reader(fs::File::open(p)?)?;
    Ok(h.finalize().to_hex().to_string())
}

fn rel(base: &Path, p: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// A path from an archive, made safe: only plain names, never `..` or an absolute path.
fn safe_rel(s: &str) -> Option<PathBuf> {
    let p = Path::new(s);
    (!s.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))).then(|| p.to_path_buf())
}

fn write_archive(base: &Path, out: &Path, month: &str, sessions: &[&Session]) -> Result<Header, String> {
    let mut files = Vec::new();
    for p in sessions.iter().flat_map(|s| &s.files) {
        let m = fs::symlink_metadata(p).map_err(|e| e.to_string())?;
        files.push(Entry { path: rel(base, p), size: m.len(), mtime: m.modified().map(secs).unwrap_or(0), hash: hash_file(p).map_err(|e| e.to_string())? });
    }
    let header = Header { version: 1, tool: "Claude Code".into(), month: month.into(), sessions: sessions.len(), files };
    let f = fs::File::create(out).map_err(|e| e.to_string())?;
    let mut enc = zstd::stream::Encoder::new(BufWriter::new(f), LEVEL).map_err(|e| e.to_string())?;
    enc.long_distance_matching(true).map_err(|e| e.to_string())?;
    enc.window_log(WINDOW_LOG).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec(&header).map_err(|e| e.to_string())?;
    enc.write_all(MAGIC).and_then(|_| enc.write_all(&(json.len() as u64).to_le_bytes())).and_then(|_| enc.write_all(&json)).map_err(|e| e.to_string())?;
    for e in &header.files {
        let mut src = fs::File::open(base.join(&e.path)).map_err(|e| e.to_string())?;
        let n = std::io::copy(&mut (&mut src).take(e.size), &mut enc).map_err(|e| e.to_string())?;
        if n != e.size {
            return Err(format!("{} changed while it was being archived", e.path));
        }
    }
    enc.finish().and_then(|mut w| w.flush()).map_err(|e| e.to_string())?;
    Ok(header)
}

fn open(path: &Path) -> Result<(Header, impl Read), String> {
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut dec = zstd::stream::Decoder::new(BufReader::new(f)).map_err(|e| e.to_string())?;
    dec.window_log_max(WINDOW_LOG).map_err(|e| e.to_string())?;
    let mut magic = [0u8; 8];
    let mut len = [0u8; 8];
    dec.read_exact(&mut magic).and_then(|_| dec.read_exact(&mut len)).map_err(|_| "not a Claybroom archive".to_string())?;
    if &magic != MAGIC {
        return Err("not a Claybroom archive".into());
    }
    let len = u64::from_le_bytes(len);
    if len > 256 << 20 {
        return Err("the archive's index is damaged".into());
    }
    let mut json = vec![0u8; len as usize];
    dec.read_exact(&mut json).map_err(|e| e.to_string())?;
    let header: Header = serde_json::from_slice(&json).map_err(|_| "the archive's index is damaged".to_string())?;
    Ok((header, dec))
}

/// Read every file in the archive and check it against its hash (and, with `base`, against the
/// file still on disk).
fn verify(path: &Path, base: Option<&Path>) -> Result<(), String> {
    let (header, mut dec) = open(path)?;
    for e in &header.files {
        let mut h = blake3::Hasher::new();
        let n = std::io::copy(&mut (&mut dec).take(e.size), &mut h).map_err(|e| e.to_string())?;
        let got = h.finalize().to_hex().to_string();
        if n != e.size || got != e.hash {
            return Err(format!("the archive didn't read back correctly ({})", e.path));
        }
        if let Some(b) = base
            && hash_file(&b.join(&e.path)).ok().as_deref() != Some(e.hash.as_str())
        {
            return Err(format!("{} changed while it was being archived", e.path));
        }
    }
    Ok(())
}

#[derive(Default, Debug)]
pub struct ArchiveReport {
    pub sessions: usize,
    pub original: u64,
    pub packed: u64,
    pub archives: Vec<PathBuf>,
    pub failed: usize,
}

/// Archive sessions in `base` older than `days` into `out_dir`, then remove the originals
/// (to the Trash when `to_trash`).
fn archive_in(base: &Path, out_dir: &Path, days: u64, to_trash: bool) -> Result<ArchiveReport, String> {
    let sessions = old_sessions(base, days);
    let mut by_month: BTreeMap<&str, Vec<&Session>> = BTreeMap::new();
    for s in &sessions {
        by_month.entry(&s.month).or_default().push(s);
    }
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let mut report = ArchiveReport::default();
    for (month, group) in by_month {
        let name = |n: usize| out_dir.join(if n == 1 { format!("claude-code-{month}.claybroom.zst") } else { format!("claude-code-{month}-{n}.claybroom.zst") });
        let path = (1..).map(name).find(|p| !p.exists()).unwrap();
        let tmp = path.with_extension("tmp");
        let res = write_archive(base, &tmp, month, &group).and_then(|_| verify(&tmp, Some(base)));
        if let Err(e) = res {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        let mut r = CleanReport::default();
        for s in &group {
            for root in &s.roots {
                remove_path(root, to_trash, &mut r);
            }
        }
        report.failed += r.failed;
        report.sessions += group.len();
        report.original += group.iter().map(|s| s.bytes).sum::<u64>();
        report.packed += fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        report.archives.push(path);
    }
    Ok(report)
}

/// Archive Claude Code sessions older than `days`; the originals go to the Trash.
pub fn archive(days: u64) -> Result<ArchiveReport, String> {
    let _lock = CleanLock::take().ok_or("Claybroom is cleaning in another window or the scheduled clean; try again in a moment")?;
    archive_in(&claude_dir(), &archive_dir(), days, true)
}

/// The archives in `dir`, newest month first.
fn archives_in(dir: &Path) -> Vec<ArchiveInfo> {
    let mut v: Vec<ArchiveInfo> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".claybroom.zst"))
        .filter_map(|p| {
            let (h, _) = open(&p).ok()?;
            Some(ArchiveInfo { month: h.month, sessions: h.sessions, original: h.files.iter().map(|f| f.size).sum(), packed: fs::metadata(&p).map(|m| m.len()).unwrap_or(0), path: p })
        })
        .collect();
    v.sort_by(|a, b| b.month.cmp(&a.month).then(b.path.cmp(&a.path)));
    v
}

pub fn archives() -> Vec<ArchiveInfo> {
    archives_in(&archive_dir())
}

#[derive(Default, Debug)]
pub struct RestoreReport {
    pub restored: usize,
    /// Files already there (left as they are).
    pub skipped: usize,
    pub notes: Vec<String>,
}

/// Claude Code's own retention (`cleanupPeriodDays` in ~/.claude/settings.json, 30 days by default).
fn cleanup_days(base: &Path) -> u64 {
    fs::read_to_string(base.join("settings.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).and_then(|v| v["cleanupPeriodDays"].as_u64()).unwrap_or(30)
}

/// Put an archive's files back below `base`. When every file came back, the archive itself goes
/// (to the Trash when `to_trash`).
fn restore_in(base: &Path, path: &Path, to_trash: bool) -> Result<RestoreReport, String> {
    let (header, mut dec) = open(path)?;
    let mut r = RestoreReport::default();
    let mut oldest = u64::MAX;
    for e in &header.files {
        let Some(relp) = safe_rel(&e.path) else { return Err("the archive holds an unsafe path; nothing more was restored".into()) };
        let dest = base.join(relp);
        if fs::symlink_metadata(&dest).is_ok() {
            std::io::copy(&mut (&mut dec).take(e.size), &mut std::io::sink()).map_err(|e| e.to_string())?;
            r.skipped += 1;
            continue;
        }
        fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = PathBuf::from(format!("{}.claybroom-tmp", dest.display()));
        let mut h = blake3::Hasher::new();
        {
            let mut out = BufWriter::new(fs::File::create(&tmp).map_err(|e| e.to_string())?);
            let mut buf = vec![0u8; 1 << 16];
            let mut left = e.size;
            while left > 0 {
                let want = left.min(buf.len() as u64) as usize;
                let n = dec.read(&mut buf[..want]).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
                out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                left -= n as u64;
            }
            out.flush().map_err(|e| e.to_string())?;
            if left > 0 || h.finalize().to_hex().to_string() != e.hash {
                let _ = fs::remove_file(&tmp);
                return Err(format!("{} didn't read back correctly; it was left out", e.path));
            }
        }
        fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
        if let Ok(f) = fs::File::options().write(true).open(&dest) {
            let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(e.mtime));
        }
        oldest = oldest.min(e.mtime);
        r.restored += 1;
    }
    if r.skipped == 0 {
        let mut cr = CleanReport::default();
        remove_path(path, to_trash, &mut cr);
    } else {
        r.notes.push(format!("{} file(s) were already there and were left as they are; the archive was kept.", r.skipped));
    }
    let keep = cleanup_days(base);
    let age_days = secs(SystemTime::now()).saturating_sub(oldest) / 86_400;
    if r.restored > 0 && age_days > keep {
        r.notes.push(format!(
            "Claude Code deletes sessions older than {keep} days when it starts (cleanupPeriodDays in ~/.claude/settings.json). Raise it before opening Claude Code to keep these."
        ));
    }
    Ok(r)
}

pub fn restore(path: &Path) -> Result<RestoreReport, String> {
    let _lock = CleanLock::take().ok_or("Claybroom is cleaning in another window or the scheduled clean; try again in a moment")?;
    restore_in(&claude_dir(), path, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("claybroom-arc-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(p: PathBuf, body: &str, days_old: u64) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        let t = SystemTime::now() - Duration::from_secs(days_old * 86_400);
        fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
    }

    #[test]
    fn archive_then_restore_round_trips_exactly() {
        let base = tmp("base");
        let out = tmp("out");
        let line = "{\"type\":\"assistant\",\"message\":\"hello\"}\n".repeat(200);
        put(base.join("projects/p1/old.jsonl"), &line, 90);
        put(base.join("projects/p1/old/tool-results/r.txt"), "result", 90);
        put(base.join("file-history/old/f@v1"), "snapshot", 90);
        put(base.join("projects/p1/new.jsonl"), &line, 5);
        // An old session whose tool results changed recently is still in use: left alone.
        put(base.join("projects/p2/busy.jsonl"), &line, 90);
        put(base.join("projects/p2/busy/tool-results/r.txt"), "fresh", 1);

        let r = archive_in(&base, &out, 60, false).unwrap();
        assert_eq!((r.sessions, r.failed, r.archives.len()), (1, 0, 1));
        assert!(r.packed < r.original);
        assert!(!base.join("projects/p1/old.jsonl").exists() && !base.join("projects/p1/old").exists() && !base.join("file-history/old").exists());
        assert!(base.join("projects/p1/new.jsonl").exists() && base.join("projects/p2/busy.jsonl").exists());
        let list = archives_in(&out);
        assert_eq!((list.len(), list[0].sessions), (1, 1));

        let rr = restore_in(&base, &list[0].path, false).unwrap();
        assert_eq!((rr.restored, rr.skipped), (3, 0));
        assert_eq!(fs::read_to_string(base.join("projects/p1/old.jsonl")).unwrap(), line);
        assert_eq!(fs::read_to_string(base.join("file-history/old/f@v1")).unwrap(), "snapshot");
        let age = SystemTime::now().duration_since(fs::metadata(base.join("projects/p1/old.jsonl")).unwrap().modified().unwrap()).unwrap();
        assert!(age > Duration::from_secs(89 * 86_400), "the original date comes back");
        assert!(!list[0].path.exists(), "a fully restored archive goes");
        assert!(rr.notes.iter().any(|n| n.contains("cleanupPeriodDays")));
    }

    #[test]
    fn restore_never_overwrites_and_keeps_the_archive() {
        let base = tmp("keep");
        let out = tmp("keep-out");
        put(base.join("projects/p/s.jsonl"), "original\n", 90);
        archive_in(&base, &out, 60, false).unwrap();
        put(base.join("projects/p/s.jsonl"), "newer\n", 0);
        let a = &archives_in(&out)[0].path;
        let rr = restore_in(&base, a, false).unwrap();
        assert_eq!((rr.restored, rr.skipped), (0, 1));
        assert_eq!(fs::read_to_string(base.join("projects/p/s.jsonl")).unwrap(), "newer\n");
        assert!(a.exists());
    }

    #[test]
    fn unsafe_paths_and_other_files_are_refused() {
        assert!(safe_rel("../etc/passwd").is_none() && safe_rel("/etc/passwd").is_none() && safe_rel("").is_none());
        assert!(safe_rel("projects/p/s.jsonl").is_some());
        let d = tmp("bad");
        let f = d.join("x.claybroom.zst");
        fs::write(&f, zstd::encode_all(&b"not an archive at all"[..], 3).unwrap()).unwrap();
        assert!(open(&f).is_err());
        assert!(archives_in(&d).is_empty());
    }
}
