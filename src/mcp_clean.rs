//! Cleaning over MCP (Cargo feature `mcp-clean`, off until the ship gates in docs/mcp-design.md
//! are met). The AI tool never names a path: it picks item ids from a scan this server holds,
//! `plan_clean` freezes them into a short-lived plan, and `commit_clean` re-checks every item
//! before removing it. The safety doesn't depend on the model:
//! - nothing is removed unless the person turned on Settings › "Let AI tools clean junk";
//! - only regenerable junk is then removed without asking; personal files, emptying the Trash and
//!   browser history or cookies need the person's yes in an MCP prompt each time (fails closed);
//! - personal files always go to the Trash; passwords, autofill, apps, startup items and
//!   Photos-library photos are never cleaned here.
use crate::mcp::{Found, Out, Server, out, slug, text, token, unknown};
use crate::{clean, schedule};
use rmcp::handler::server::tool::{InputResponses, RequestState};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock, ElicitRequest, ElicitRequestParams, ElicitationSchema, InputRequest, InputRequests, InputRequiredResult, ProtocolVersion};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

pub const PLAN_SECS: u64 = 600;
pub const MAX_BYTES: u64 = 20_000_000_000;
pub const MAX_ITEMS: usize = 2000;
pub const COMMIT_GAP_SECS: u64 = 30;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tier {
    /// Rebuilt by apps: deleted for good, no prompt once the person allowed AI cleaning.
    Junk,
    /// The person's files (to the Trash) or browser history and cookies: a yes every time.
    Personal,
    /// Emptying the Trash: permanent, a yes every time, never with Trash-bound items.
    EmptyTrash,
}

/// What an AI tool may do with a category. Default-deny: a title not named here (saved passwords,
/// autofill, anything new) is never cleaned over MCP.
pub fn tier(title: &str, path: &Path) -> Option<Tier> {
    match title {
        "App caches" | "Log Files" | "Developer leftovers" | "Web cache" => Some(Tier::Junk),
        // A drive's .Trashes is that drive's Trash; the rest is macOS helper files.
        // Drive Trash is listed under "Trash"; this stays in case an older scan still mixes it in.
        "Junk on external drives" if clean::in_drive_trash(path) => Some(Tier::EmptyTrash),
        "Junk on external drives" => Some(Tier::Junk),
        "Trash" => Some(Tier::EmptyTrash),
        "Downloads" | "Large Files" | "Browsing history" | "Cookies" | "Duplicates" | "Photos" => Some(Tier::Personal),
        _ => None,
    }
}

/// Folders that are never removed as a whole, whatever a scan says.
fn denied(p: &Path) -> bool {
    let home = clean::home();
    let named = ["Documents", "Desktop", "Downloads", "Library", "Pictures", "Movies", "Music", "Applications"];
    p == home
        || p.parent() == Some(home.as_path()) && p.file_name().is_some_and(|n| named.iter().any(|x| n == *x))
        || ["/Applications", "/Library", "/Users", "/Volumes", "/private", "/var", "/opt"].iter().any(|x| p == Path::new(x))
        || p.parent() == Some(Path::new("/Volumes"))
}

#[derive(Default)]
pub struct State {
    plans: Mutex<HashMap<String, Plan>>,
    last_commit: Mutex<Option<Instant>>,
}

struct Entry {
    item: clean::Item,
    title: String,
    browser: bool,
    tier: Tier,
    /// The canonical parent folder when planned: the item must still be there at commit.
    root: PathBuf,
    is_dir: bool,
    mtime: Option<SystemTime>,
    /// Duplicates and look-alike photos: the other copies. One must still exist at commit, so two
    /// plans can't remove every copy between them.
    keep: Vec<PathBuf>,
}

impl Entry {
    /// Personal files that aren't browser databases go to the Trash, whatever the settings say.
    fn to_trash(&self) -> bool {
        self.tier == Tier::Personal && !self.browser
    }
}

struct Plan {
    scan_id: String,
    made: Instant,
    entries: Vec<Entry>,
    /// A 2026-07-28 client was sent the confirmation form for this plan (MRTR); only then does a
    /// retry with the person's answer count.
    asked: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct PlanClean {
    scan_id: String,
    /// Junk category ids from scan_summary (e.g. "app_caches"): their recommended items are added.
    categories: Option<Vec<String>>,
    /// Item ids from list_items, list_duplicates or list_photos.
    item_ids: Option<Vec<String>>,
    /// Add every duplicate copy Claybroom suggests removing (one copy of each group is always kept).
    suggested_duplicates: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
pub struct PlanRef {
    plan_id: String,
}

/// The prompt the person answers before personal items are removed.
#[derive(Deserialize, JsonSchema)]
struct Confirm {
    /// Remove the items described above.
    remove: bool,
}
rmcp::elicit_safe!(Confirm);

#[tool_router(router = clean_router, vis = "pub(crate)")]
impl Server {
    #[tool(description = "Turn a selection from a finished scan into a cleaning plan (valid 10 minutes). Select junk category ids (their recommended items), item ids from the list_* tools, and/or suggested_duplicates. Returns what would be deleted or moved to the Trash, what was refused and why, and whether the person must confirm. Changes nothing on disk.", annotations(read_only_hint = true, open_world_hint = false))]
    fn plan_clean(&self, Parameters(a): Parameters<PlanClean>) -> Out {
        let (entries, refused) = {
            let found = {
                let scans = self.scans.lock().unwrap();
                scans.get(&a.scan_id).ok_or_else(unknown)?.found.clone()
            };
            let guard = found.lock().unwrap();
            let f = guard.as_ref().ok_or("The scan is still running: wait with scan_status.")?;
            select(f, &a)?
        };
        if entries.is_empty() {
            return out(json!({ "plan_id": null, "message": "Nothing to clean in this selection.", "refused": refused }));
        }
        allowed_together(&entries)?;
        let total = |f: &dyn Fn(&Entry) -> bool| {
            let v: Vec<&Entry> = entries.iter().filter(|e| f(e)).collect();
            json!({ "items": v.len(), "bytes": v.iter().map(|e| e.item.size).sum::<u64>(), "size": clean::fmt_size(v.iter().map(|e| e.item.size).sum()) })
        };
        let v = json!({
            "expires_in_s": PLAN_SECS,
            "delete_forever": total(&|e| !e.to_trash() && !e.browser),
            "browser_data": total(&|e| e.browser),
            "to_trash": total(&|e| e.to_trash()),
            "confirmation": confirmation(&entries, schedule::read_settings().mcp_clean),
            "refused": refused,
        });
        let id = format!("plan_{}", token());
        let mut plans = self.clean.plans.lock().unwrap();
        plans.retain(|_, p| p.made.elapsed().as_secs() < PLAN_SECS);
        plans.insert(id.clone(), Plan { scan_id: a.scan_id, made: Instant::now(), entries, asked: false });
        let mut v = v;
        v["plan_id"] = json!(id);
        out(v)
    }

    #[tool(description = "Carry out a plan from plan_clean (once). Every item is checked again first. Junk is deleted; personal files go to the Trash. If the plan has personal files, the Trash or browser history or cookies, the person is asked to confirm in a prompt; without a yes nothing is removed.", annotations(destructive_hint = true, idempotent_hint = true, open_world_hint = false))]
    async fn commit_clean(
        &self,
        Parameters(a): Parameters<PlanRef>,
        RequestState(state): RequestState,
        InputResponses(answers): InputResponses,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        Ok(match self.commit_clean_inner(&a.plan_id, state, answers, &ctx).await {
            Ok(Reply::Done(text)) => CallToolResult::success(vec![ContentBlock::text(text)]).into(),
            Ok(Reply::Ask(form)) => form.into(),
            Err(text) => CallToolResult::error(vec![ContentBlock::text(text)]).into(),
        })
    }

    #[tool(description = "Throw away a plan from plan_clean without cleaning.", annotations(idempotent_hint = true, open_world_hint = false))]
    fn cancel_plan(&self, Parameters(a): Parameters<PlanRef>) -> Out {
        let had = self.clean.plans.lock().unwrap().remove(&a.plan_id).is_some();
        out(json!({ "cancelled": had }))
    }
}

/// Plan-wide rules: never empty the Trash in the same clean that fills it, and stay under the limits.
fn allowed_together(entries: &[Entry]) -> Result<(), String> {
    if entries.iter().any(|e| e.tier == Tier::EmptyTrash) && entries.iter().any(Entry::to_trash) {
        return Err("Emptying the Trash can't be in the same plan as files moved to the Trash: make two plans.".into());
    }
    let bytes: u64 = entries.iter().map(|e| e.item.size).sum();
    if bytes > MAX_BYTES || entries.len() > MAX_ITEMS {
        return Err(format!("Too much for one plan (limit {} and {MAX_ITEMS} items): select less, or use the Claybroom window.", clean::fmt_size(MAX_BYTES)));
    }
    Ok(())
}

/// What commit_clean answers: a finished result, or (2026-07-28 clients) the confirmation form.
enum Reply {
    Done(String),
    Ask(InputRequiredResult),
}

const NO_PROMPT: &str = "This needs the person's yes, but this AI tool can't show a confirmation prompt (MCP elicitation). Nothing was removed: the person can clean these in the Claybroom window.";
const NOT_CONFIRMED: &str = "The person didn't confirm, so nothing was removed.";

impl Server {
    async fn commit_clean_inner(&self, plan_id: &str, state: Option<String>, answers: Option<rmcp::model::InputResponses>, ctx: &RequestContext<RoleServer>) -> Result<Reply, String> {
        let done = |v: Value| Ok(Reply::Done(serde_json::to_string(&v).unwrap_or_default()));
        // Any failure below uses the plan up: the agent has to plan again.
        let take = || self.clean.plans.lock().unwrap().remove(plan_id);
        {
            let plans = self.clean.plans.lock().unwrap();
            let plan = plans.get(plan_id).ok_or("Unknown, used or expired plan_id: make a new plan.")?;
            let (expired, scan_id) = (plan.made.elapsed().as_secs() >= PLAN_SECS, plan.scan_id.clone());
            drop(plans);
            if expired {
                take();
                return Err("This plan expired: make a new one.".into());
            }
            if !self.scans.lock().unwrap().contains_key(&scan_id) {
                take();
                return Err("The plan's scan was replaced by a newer one: plan again from the new scan.".into());
            }
        }
        let s = schedule::read_settings();
        if !s.mcp_clean {
            take();
            return Err("Cleaning by AI tools is off. The person can turn it on in Claybroom › Settings › General › \"Let AI tools clean junk\". Until then, the person can clean in the Claybroom window.".into());
        }
        if let Some(t) = *self.clean.last_commit.lock().unwrap()
            && t.elapsed().as_secs() < COMMIT_GAP_SECS
        {
            // The plan stays: the agent can commit the same plan once the wait is over.
            let wait = COMMIT_GAP_SECS - t.elapsed().as_secs();
            return Err(format!("One clean per {COMMIT_GAP_SECS} seconds: commit this same plan again in {wait} seconds."));
        }
        let needs_person = self.clean.plans.lock().unwrap().get(plan_id).is_some_and(|p| p.entries.iter().any(|e| e.tier != Tier::Junk));
        let mrtr = ctx.protocol_version().is_some_and(|v| v >= ProtocolVersion::V_2026_07_28);
        let how = if !needs_person {
            "setting"
        } else if mrtr {
            // 2026-07-28: no server-to-client requests. First call: send the form and keep the plan;
            // the client retries with the person's answer (multi round-trip request).
            match state {
                None => {
                    let can_ask = ctx.client_capabilities().is_some_and(|c| c.elicitation.is_some());
                    if !can_ask {
                        take();
                        return Err(NO_PROMPT.into());
                    }
                    let mut plans = self.clean.plans.lock().unwrap();
                    let Some(plan) = plans.get_mut(plan_id) else { return Err("Unknown, used or expired plan_id: make a new plan.".into()) };
                    plan.asked = true;
                    let msg = prompt_text(&plan.entries, |p| self.place(p));
                    let schema = ElicitationSchema::from_type::<Confirm>().map_err(|e| e.to_string())?;
                    let mut ask = InputRequests::new();
                    ask.insert("confirm".into(), InputRequest::Elicitation(ElicitRequest::new(ElicitRequestParams::FormElicitationParams { meta: None, message: msg, requested_schema: schema })));
                    return Ok(Reply::Ask(InputRequiredResult::new(Some(ask), Some(plan_id.to_string()))));
                }
                Some(st) => {
                    // The echoed state is untrusted: it must name this plan, and this plan must
                    // have been sent the form. The answer counts only as the protocol's inputResponses.
                    let plan = take().ok_or("Unknown, used or expired plan_id: make a new plan.")?;
                    if st != plan_id || !plan.asked {
                        return Err("This confirmation doesn't belong to this plan: nothing was removed. Make a new plan.".into());
                    }
                    if !accepted(answers.as_ref()) {
                        return done(json!({ "removed": 0, "message": NOT_CONFIRMED }));
                    }
                    return self.run(plan, &s, "prompt", ctx, plan_id);
                }
            }
        } else {
            // Older clients: ask through a server-to-client request while the call waits.
            let plan = take().ok_or("Unknown, used or expired plan_id: make a new plan.")?;
            let msg = prompt_text(&plan.entries, |x| self.place(x));
            return match ctx.peer.elicit_with_timeout::<Confirm>(msg, Some(Duration::from_secs(300))).await {
                Ok(Some(Confirm { remove: true })) => self.run(plan, &s, "prompt", ctx, plan_id),
                Ok(_) | Err(rmcp::service::ElicitationError::UserDeclined) | Err(rmcp::service::ElicitationError::UserCancelled) => done(json!({ "removed": 0, "message": NOT_CONFIRMED })),
                Err(_) => Err(NO_PROMPT.into()),
            };
        };
        let plan = take().ok_or("Unknown, used or expired plan_id: make a new plan.")?;
        self.run(plan, &s, how, ctx, plan_id)
    }

    /// Clean a confirmed plan under the clean lock.
    fn run(&self, plan: Plan, s: &clean::Settings, how: &str, ctx: &RequestContext<RoleServer>, plan_id: &str) -> Result<Reply, String> {
        let _lock = clean::CleanLock::take().ok_or("Claybroom is already cleaning: try again in a minute.")?;
        *self.clean.last_commit.lock().unwrap() = Some(Instant::now());
        let client = ctx.client_info().map(|i| i.name).unwrap_or_default();
        Ok(Reply::Done(serde_json::to_string(&commit(plan, s, how, &client, plan_id)).unwrap_or_default()))
    }
}

/// Only an accepted form with `remove: true` counts as the person's yes.
fn accepted(answers: Option<&rmcp::model::InputResponses>) -> bool {
    answers.and_then(|a| a.get("confirm")).is_some_and(|r| r["action"] == "accept" && r["content"]["remove"] == true)
}

fn confirmation(entries: &[Entry], allowed: bool) -> &'static str {
    match () {
        _ if !allowed => "off: the person must first turn on Claybroom › Settings › General › \"Let AI tools clean junk\"",
        _ if entries.iter().all(|e| e.tier == Tier::Junk) => "none: allowed in Claybroom's settings",
        _ => "prompt: the person is asked to confirm when you call commit_clean",
    }
}

/// Resolve a selection into plan entries; refused ones come back with a reason.
fn select(f: &Found, a: &PlanClean) -> Result<(Vec<Entry>, Vec<Value>), String> {
    let mut picked: Vec<(clean::Item, String, bool, Vec<PathBuf>)> = vec![];
    let mut refused: Vec<Value> = vec![];
    let cats = f.junk.as_deref().unwrap_or_default();
    for want in a.categories.iter().flatten() {
        let Some(c) = cats.iter().find(|c| &slug(&c.title) == want) else {
            refused.push(json!({ "category": text(want, 60), "reason": "unknown category in this scan" }));
            continue;
        };
        picked.extend(c.items.iter().filter(|i| i.selected).map(|i| (i.clone(), c.title.clone(), c.browser, vec![])));
    }
    let dups = f.dups.as_deref().unwrap_or_default();
    // (group, copy) of every duplicate picked, to make sure one copy of each group stays.
    let mut dup_picks: Vec<(usize, usize)> = vec![];
    if a.suggested_duplicates == Some(true) {
        for (g, grp) in dups.iter().enumerate() {
            dup_picks.extend(grp.files.iter().enumerate().filter(|(_, c)| c.selected).map(|(i, _)| (g, i)));
        }
    }
    let photos = f.photos.as_ref();
    let mut photo_picks: Vec<(Option<usize>, usize)> = vec![];
    for id in a.item_ids.iter().flatten() {
        let mut bad = || refused.push(json!({ "id": text(id, 40), "reason": "unknown id in this scan" }));
        let nums: Vec<usize> = id.get(1..).unwrap_or("").split('.').filter_map(|n| n.parse().ok()).collect();
        match (id.chars().next(), nums.as_slice()) {
            (Some('j'), [c, i]) => match cats.get(*c).and_then(|cat| cat.items.get(*i).map(|it| (cat, it))) {
                Some((cat, it)) => picked.push((it.clone(), cat.title.clone(), cat.browser, vec![])),
                None => bad(),
            },
            (Some('d'), [g, i]) if dups.get(*g).is_some_and(|x| *i < x.files.len()) => dup_picks.push((*g, *i)),
            (Some('w'), [i]) if photos.is_some_and(|r| *i < r.bad.len()) => photo_picks.push((None, *i)),
            (Some('s'), [g, i]) if photos.is_some_and(|r| r.similar.get(*g).is_some_and(|x| *i < x.len())) => photo_picks.push((Some(*g), *i)),
            _ => bad(),
        }
    }
    dup_picks.sort();
    dup_picks.dedup();
    for (g, grp) in dups.iter().enumerate() {
        let mine: Vec<usize> = dup_picks.iter().filter(|x| x.0 == g).map(|x| x.1).collect();
        if mine.is_empty() {
            continue;
        }
        // Copies left after this plan, counting only ones still on disk (an earlier clean may have taken some).
        let keep: Vec<PathBuf> = grp.files.iter().enumerate().filter(|(i, c)| !mine.contains(i) && c.path.exists()).map(|(_, c)| c.path.clone()).collect();
        if keep.is_empty() {
            refused.push(json!({ "group": format!("d{g}"), "reason": "that would remove every copy: at least one is always kept" }));
            continue;
        }
        for i in mine {
            let c = &grp.files[i];
            picked.push((clean::Item { path: c.path.clone(), size: grp.size, selected: true, ..Default::default() }, "Duplicates".into(), false, keep.clone()));
        }
    }
    photo_picks.sort();
    photo_picks.dedup();
    if let Some(r) = photos {
        for (g, i) in &photo_picks {
            let (ph, keep) = match g {
                Some(g) => {
                    let mine: Vec<usize> = photo_picks.iter().filter(|x| x.0 == Some(*g)).map(|x| x.1).collect();
                    let keep: Vec<PathBuf> = r.similar[*g].iter().enumerate().filter(|(k, p)| !mine.contains(k) && p.path.exists()).map(|(_, p)| p.path.clone()).collect();
                    if keep.is_empty() {
                        refused.push(json!({ "id": format!("s{g}.{i}"), "reason": "that would remove every photo of the group: at least one is always kept" }));
                        continue;
                    }
                    (&r.similar[*g][*i], keep)
                }
                None => (&r.bad[*i], vec![]),
            };
            if ph.library_id.is_some() {
                refused.push(json!({ "id": format!("{}{i}", g.map_or("w".to_string(), |g| format!("s{g}."))), "reason": "in the Photos library: remove it in the Claybroom window" }));
                continue;
            }
            picked.push((clean::Item { path: ph.path.clone(), size: ph.size, selected: true, ..Default::default() }, "Photos".into(), false, keep));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut entries = vec![];
    for (mut item, title, browser, keep) in picked {
        if !seen.insert(item.path.clone()) {
            continue;
        }
        let Some(tier) = tier(&title, &item.path) else {
            refused.push(json!({ "category": slug(&title), "reason": "never cleaned by AI tools: the person can do it in the Claybroom window" }));
            continue;
        };
        let Ok(m) = fs::symlink_metadata(&item.path) else { continue };
        let Some(root) = item.path.parent().and_then(|p| p.canonicalize().ok()) else { continue };
        if m.file_type().is_symlink() || clean::protected(&item.path) || denied(&item.path) {
            refused.push(json!({ "category": slug(&title), "reason": "a link or a protected folder" }));
            continue;
        }
        item.selected = true;
        entries.push(Entry { item, title, browser, tier, root, is_dir: m.is_dir(), mtime: m.modified().ok(), keep });
    }
    refused.dedup();
    refused.truncate(50);
    Ok((entries, refused))
}

/// Is the item still what was planned? Junk changes all the time, so only personal items must be untouched.
fn still_ok(e: &Entry) -> Result<(), &'static str> {
    let m = fs::symlink_metadata(&e.item.path).map_err(|_| "gone already")?;
    if m.file_type().is_symlink() || m.is_dir() != e.is_dir {
        return Err("changed into something else");
    }
    if e.item.path.parent().and_then(|p| p.canonicalize().ok()).as_deref() != Some(e.root.as_path()) {
        return Err("its folder moved");
    }
    if clean::protected(&e.item.path) || denied(&e.item.path) {
        return Err("a protected folder");
    }
    if e.tier != Tier::Junk && m.modified().ok() != e.mtime {
        return Err("changed since the plan");
    }
    if !e.keep.is_empty() && !e.keep.iter().any(|k| k.exists()) {
        return Err("no other copy is left");
    }
    Ok(())
}

fn commit(plan: Plan, s: &clean::Settings, how: &str, client: &str, plan_id: &str) -> Value {
    let p = clean::Progress::default();
    let mut skipped: Vec<Value> = vec![];
    let mut ok: Vec<Entry> = vec![];
    for e in plan.entries {
        match still_ok(&e) {
            Ok(()) => ok.push(e),
            Err(why) => skipped.push(json!({ "category": slug(&e.title), "reason": why })),
        }
    }
    // Rebuild categories of what's left; Trash-bound personal files are forced to the Trash.
    let mut cats: Vec<clean::Category> = vec![];
    for e in &ok {
        let to_trash = e.to_trash();
        match cats.iter_mut().find(|c| c.title == e.title) {
            Some(c) => c.items.push(e.item.clone()),
            None => cats.push(clean::Category { title: e.title.clone(), tip: "", items: vec![e.item.clone()], to_trash, open: false, browser: e.browser }),
        }
    }
    let (cats, closed) = clean::without_running(&cats);
    let r = clean::clean_categories_with(&cats, &p, &schedule::browser_opts(s));
    let t = schedule::now();
    let log: Vec<(u64, String, u64, u64)> = r.by_cat.iter().filter(|c| c.3 > 0).map(|(title, browser, b, n)| {
        // Duplicates and Photos have their own Statistics rows, as in the app.
        let key = if matches!(title.as_str(), "Duplicates" | "Photos") { title.as_str() } else { crate::stat_key(title, *browser) };
        (t, key.to_string(), *b, *n as u64)
    }).collect();
    schedule::append_log("mcp-log.json", log);
    audit(t, client, plan_id, how, &cats, &r);
    json!({
        "freed_bytes": r.freed, "freed": clean::fmt_size(r.freed), "removed": r.removed, "failed": r.failed,
        "moved_to_trash": cats.iter().filter(|c| c.to_trash).map(|c| c.items.len()).sum::<usize>(),
        "skipped": skipped, "skipped_running_browsers": closed,
        "needs_admin": r.needs_admin.len(), "notes": r.notes,
    })
}

/// One line per commit, then one per item, in `<config>/claybroom/mcp-audit.jsonl`. Never leaves the computer.
fn audit(t: u64, client: &str, plan_id: &str, how: &str, cats: &[clean::Category], r: &clean::CleanReport) {
    let _ = fs::create_dir_all(schedule::dir());
    let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(schedule::dir().join("mcp-audit.jsonl")) else { return };
    let head = json!({ "time": t, "client": text(client, 80), "plan": plan_id, "confirmed_by": how, "freed": r.freed, "removed": r.removed, "failed": r.failed });
    let _ = writeln!(f, "{head}");
    for c in cats {
        for i in &c.items {
            let how = if c.to_trash { "trash" } else { "delete" };
            let _ = writeln!(f, "{}", json!({ "plan": plan_id, "path": i.path.to_string_lossy(), "bytes": i.size, "how": how }));
        }
    }
}

/// The confirmation text, built here from sizes and sanitised names, never from what the model sent.
fn prompt_text(entries: &[Entry], place: impl Fn(&Path) -> Option<String>) -> String {
    let sum = |f: &dyn Fn(&Entry) -> bool| {
        let v: Vec<&Entry> = entries.iter().filter(|e| f(e)).collect();
        (v.len(), v.iter().map(|e| e.item.size).sum::<u64>())
    };
    let mut lines = vec!["An AI tool asks Claybroom to clean:".to_string()];
    for (label, (n, b)) in [
        ("move to the Trash", sum(&|e| e.to_trash())),
        ("empty from the Trash (for good)", sum(&|e| e.tier == Tier::EmptyTrash)),
        ("delete browser history or cookies", sum(&|e| e.browser && e.tier == Tier::Personal)),
        ("delete junk (rebuilt by apps)", sum(&|e| e.tier == Tier::Junk)),
    ] {
        if n > 0 {
            lines.push(format!("• {label}: {n} item(s), {}", clean::fmt_size(b)));
        }
    }
    let mut big: Vec<&Entry> = entries.iter().collect();
    big.sort_by(|a, b| b.item.size.cmp(&a.item.size));
    for e in big.iter().take(5) {
        if let Some(where_) = place(&e.item.path) {
            lines.push(format!("  {} ({})", text(&where_, 100), clean::fmt_size(e.item.size)));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_has_a_deliberate_tier() {
        let p = Path::new("/x/y");
        for t in ["App caches", "Log Files", "Developer leftovers", "Web cache", "Junk on external drives"] {
            assert_eq!(tier(t, p), Some(Tier::Junk), "{t}");
        }
        for t in ["Downloads", "Large Files", "Browsing history", "Cookies", "Duplicates", "Photos"] {
            assert_eq!(tier(t, p), Some(Tier::Personal), "{t}");
        }
        assert_eq!(tier("Trash", p), Some(Tier::EmptyTrash));
        assert_eq!(tier("Junk on external drives", Path::new("/Volumes/USB/.Trashes/501/a")), Some(Tier::EmptyTrash));
        for t in [clean::AUTOFILL, clean::PASSWORDS, "Something new", "Caches"] {
            assert_eq!(tier(t, p), None, "{t} must never be cleaned over MCP");
        }
    }

    #[test]
    fn whole_personal_folders_are_denied() {
        let h = clean::home();
        assert!(denied(&h));
        assert!(denied(&h.join("Documents")));
        assert!(denied(Path::new("/Applications")));
        assert!(denied(Path::new("/Volumes/USB")));
        assert!(!denied(&h.join("Documents/old.zip")));
        assert!(!denied(&h.join("Library/Caches/com.example")));
    }

    #[test]
    fn never_categories_and_last_copies_are_refused() {
        let root = std::env::temp_dir().join(format!("claybroom-mcp-select-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let file = |n: &str| {
            let p = root.join(n);
            fs::write(&p, [7u8; 10]).unwrap();
            p
        };
        let item = |p: PathBuf| clean::Item { path: p, size: 10, ..Default::default() };
        let cat = |title: &str, items| clean::Category { title: title.into(), tip: "", items, to_trash: false, open: false, browser: false };
        let copy = |p: PathBuf| clean::DupFile { path: p, modified: SystemTime::now(), selected: true };
        let mut f = Found::default();
        f.junk = Some(vec![cat(clean::PASSWORDS, vec![item(file("Login Data"))]), cat("Downloads", vec![item(file("a.zip"))]), cat("Trash", vec![item(file("old"))])]);
        f.dups = Some(vec![clean::DupGroup { size: 10, kind: clean::Kind::Documents, files: vec![copy(file("x.pdf")), copy(file("x copy.pdf"))] }]);
        let pick = |ids: &[&str], dups: bool| PlanClean { scan_id: String::new(), categories: None, item_ids: Some(ids.iter().map(|s| s.to_string()).collect()), suggested_duplicates: Some(dups) };

        // Saved passwords, picked by id, are refused; so is removing both copies.
        let (e, refused) = select(&f, &pick(&["j0.0", "d0.0", "d0.1"], false)).unwrap();
        assert!(e.is_empty(), "nothing may be planned");
        assert_eq!(refused.len(), 2, "{refused:?}");
        // All suggested copies (both ticked here) are refused too.
        assert!(select(&f, &pick(&[], true)).unwrap().0.is_empty());
        // One copy is fine, until the other copy is gone.
        let (e, _) = select(&f, &pick(&["d0.0"], false)).unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(still_ok(&e[0]), Ok(()));
        fs::remove_file(root.join("x copy.pdf")).unwrap();
        assert_eq!(still_ok(&e[0]), Err("no other copy is left"));
        assert!(select(&f, &pick(&["d0.0"], false)).unwrap().0.is_empty(), "the last copy left can't be planned");
        // Emptying the Trash and filling it don't go in one plan.
        let (e, _) = select(&f, &pick(&["j1.0", "j2.0"], false)).unwrap();
        assert_eq!(e.len(), 2);
        assert!(allowed_together(&e).is_err());
        assert!(allowed_together(&e[..1]).is_ok());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_planned_item_swapped_for_a_link_is_refused() {
        let root = std::env::temp_dir().join(format!("claybroom-mcp-clean-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let f = root.join("old.zip");
        fs::write(&f, [0u8; 10]).unwrap();
        let m = fs::symlink_metadata(&f).unwrap();
        let e = Entry {
            item: clean::Item { path: f.clone(), size: 10, ..Default::default() },
            title: "Downloads".into(),
            browser: false,
            tier: Tier::Personal,
            root: root.canonicalize().unwrap(),
            is_dir: false,
            mtime: m.modified().ok(),
            keep: vec![],
        };
        assert_eq!(still_ok(&e), Ok(()));
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&f, [1u8; 12]).unwrap();
        assert_eq!(still_ok(&e), Err("changed since the plan"));
        fs::remove_file(&f).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", &f).unwrap();
            assert_eq!(still_ok(&e), Err("changed into something else"));
        }
        let _ = fs::remove_dir_all(&root);
    }
}
