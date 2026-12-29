//! Cleaning over MCP (Cargo feature `mcp-clean`, on by default and in releases since v0.1.13;
//! it does nothing until the person turns on the Settings switch). The AI tool never names a path: it picks item ids from a scan this server holds,
//! `plan_clean` freezes them into a short-lived plan, and `commit_clean` re-checks every item
//! before removing it. The safety doesn't depend on the model:
//! - nothing is removed unless the person turned on Settings › "Let AI tools clean junk";
//! - only regenerable junk is then removed without asking; personal files, emptying the Trash and
//!   browser history or cookies need the person's yes in an MCP prompt each time (fails closed);
//! - personal files always go to the Trash; passwords, autofill, apps, startup items, AI models,
//!   app data (`~/Library`, `AppData`) and the Photos library are never cleaned here;
//! - one copy of every duplicate or look-alike group always stays, however the copies were picked.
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
        "App caches" | "Log Files" | "Developer leftovers" | "Web cache" | "AI tools" => Some(Tier::Junk),
        // A drive's .Trashes is that drive's Trash; the rest is macOS helper files.
        // Drive Trash is listed under "Trash"; this stays in case an older scan still mixes it in.
        "Junk on external drives" if clean::in_drive_trash(path) => Some(Tier::EmptyTrash),
        "Junk on external drives" => Some(Tier::Junk),
        "Trash" => Some(Tier::EmptyTrash),
        "Downloads" | "Large Files" | "Browsing history" | "Cookies" | "Duplicates" | "Photos" => Some(Tier::Personal),
        // "AI models" stays in the window: an Ollama model is several files (Item.also), more than
        // still_ok re-checks, and models are gigabytes to download again.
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
}

/// When the last AI clean ran, in Claybroom's folder: shared by every `--mcp` process and broker
/// connection, so the gap between cleans holds across them (not just within one server).
fn last_commit_file(dir: &Path) -> PathBuf {
    dir.join("mcp-last-commit")
}

/// Seconds still to wait before the next AI clean, if any.
fn gap_left(dir: &Path) -> Option<u64> {
    let t: u64 = fs::read_to_string(last_commit_file(dir)).ok()?.trim().parse().ok()?;
    let since = schedule::now().saturating_sub(t);
    (since < COMMIT_GAP_SECS).then(|| COMMIT_GAP_SECS - since)
}

fn mark_commit(dir: &Path) {
    let _ = fs::create_dir_all(dir);
    let _ = fs::write(last_commit_file(dir), schedule::now().to_string());
}

/// What an item looked like when planned: newest modification time inside it, file count and
/// bytes. A folder's own date changes only when its direct entries do, so edits deeper inside
/// must count too.
fn stamp(p: &Path) -> Option<(SystemTime, u64, u64)> {
    let m = fs::symlink_metadata(p).ok()?;
    if !m.is_dir() {
        return Some((m.modified().ok()?, 1, m.len()));
    }
    let mut newest = m.modified().ok()?;
    let (mut n, mut bytes) = (0u64, 0u64);
    for e in walkdir::WalkDir::new(p).follow_links(false).into_iter().filter_map(Result::ok).skip(1) {
        let Ok(em) = e.metadata() else { continue };
        if let Ok(t) = em.modified() {
            newest = newest.max(t);
        }
        n += 1;
        bytes += em.len();
    }
    Some((newest, n, bytes))
}

struct Entry {
    item: clean::Item,
    title: String,
    browser: bool,
    tier: Tier,
    /// The canonical parent folder when planned: the item must still be there at commit.
    root: PathBuf,
    is_dir: bool,
    /// See `stamp`: personal items must be unchanged at commit.
    stamp: Option<(SystemTime, u64, u64)>,
    /// Duplicates and look-alike photos, however they were picked (a duplicate, a download, a
    /// large file, a photo): the group's copies not in this plan. One must still exist at commit,
    /// so neither one plan nor two can remove every copy.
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
    /// Item ids from list_items, list_duplicates or list_photos ("j0.3", "d2.1", "w4", "s1.2"), or a
    /// group id ("d2", "s1") for the copies Claybroom suggests removing in that group.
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

    #[tool(description = "Carry out a plan from plan_clean (once). Every item is checked again first. Junk is deleted; personal files go to the Trash. If the plan has personal files, the Trash or browser history or cookies, the person is asked to confirm in a prompt; without a yes nothing is removed.", annotations(destructive_hint = true, idempotent_hint = false, open_world_hint = false))]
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
const OFF: &str = "Cleaning by AI tools is off. The person can turn it on in Claybroom › Settings › AI tools › \"Let AI tools clean junk\". Until then, the person can clean in the Claybroom window.";

/// A plan can be committed for PLAN_SECS after it was made.
fn plan_alive(made: Instant) -> bool {
    made.elapsed().as_secs() < PLAN_SECS
}

/// A 2026-07-28 retry counts only for the plan it names, and only if that plan was sent the form.
fn answer_belongs(state: &str, plan_id: &str, asked: bool) -> bool {
    state == plan_id && asked
}

impl Server {
    async fn commit_clean_inner(&self, plan_id: &str, state: Option<String>, answers: Option<rmcp::model::InputResponses>, ctx: &RequestContext<RoleServer>) -> Result<Reply, String> {
        let done = |v: Value| Ok(Reply::Done(serde_json::to_string(&v).unwrap_or_default()));
        // Any failure below uses the plan up: the agent has to plan again.
        let take = || self.clean.plans.lock().unwrap().remove(plan_id);
        {
            let plans = self.clean.plans.lock().unwrap();
            let plan = plans.get(plan_id).ok_or("Unknown, used or expired plan_id: make a new plan.")?;
            let (expired, scan_id) = (!plan_alive(plan.made), plan.scan_id.clone());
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
        if !schedule::read_settings().mcp_clean {
            take();
            return Err(OFF.into());
        }
        if let Some(wait) = gap_left(&schedule::dir()) {
            // The plan stays: the agent can commit the same plan once the wait is over.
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
                    if !answer_belongs(&st, plan_id, plan.asked) {
                        return Err("This confirmation doesn't belong to this plan: nothing was removed. Make a new plan.".into());
                    }
                    if !accepted(answers.as_ref()) {
                        return done(json!({ "removed": 0, "message": NOT_CONFIRMED }));
                    }
                    return self.run(plan, "prompt", ctx, plan_id);
                }
            }
        } else {
            // Older clients: ask through a server-to-client request while the call waits.
            let plan = take().ok_or("Unknown, used or expired plan_id: make a new plan.")?;
            let msg = prompt_text(&plan.entries, |x| self.place(x));
            return match ctx.peer.elicit_with_timeout::<Confirm>(msg, Some(Duration::from_secs(300))).await {
                Ok(Some(Confirm { remove: true })) => self.run(plan, "prompt", ctx, plan_id),
                Ok(_) | Err(rmcp::service::ElicitationError::UserDeclined) | Err(rmcp::service::ElicitationError::UserCancelled) => done(json!({ "removed": 0, "message": NOT_CONFIRMED })),
                Err(_) => Err(NO_PROMPT.into()),
            };
        };
        let plan = take().ok_or("Unknown, used or expired plan_id: make a new plan.")?;
        self.run(plan, how, ctx, plan_id)
    }

    /// Clean a confirmed plan under the clean lock. Everything that can change while the person
    /// answers (up to 5 minutes) is checked again here: the switch, the plan's age, the gap.
    fn run(&self, mut plan: Plan, how: &str, ctx: &RequestContext<RoleServer>, plan_id: &str) -> Result<Reply, String> {
        let s = schedule::read_settings();
        if !s.mcp_clean {
            return Err(OFF.into());
        }
        if !plan_alive(plan.made) {
            return Err("This plan expired while waiting: make a new one.".into());
        }
        // Busy or too soon: put the plan back so the same plan can be committed again (the person
        // is asked again: a yes isn't kept for later).
        let lock = clean::CleanLock::take();
        let wait = gap_left(&schedule::dir());
        if lock.is_none() || wait.is_some() {
            plan.asked = false;
            self.clean.plans.lock().unwrap().insert(plan_id.to_string(), plan);
            return Err(match wait {
                Some(w) if lock.is_some() => format!("One clean per {COMMIT_GAP_SECS} seconds: commit this same plan again in {w} seconds."),
                _ => "Claybroom is already cleaning: commit this same plan again in a minute.".into(),
            });
        }
        mark_commit(&schedule::dir());
        let client = ctx.client_info().map(|i| i.name).unwrap_or_default();
        Ok(Reply::Done(serde_json::to_string(&commit(plan, &s, how, &client, plan_id)).unwrap_or_default()))
    }
}

/// Only an accepted form with `remove: true` counts as the person's yes.
fn accepted(answers: Option<&rmcp::model::InputResponses>) -> bool {
    answers.and_then(|a| a.get("confirm")).is_some_and(|r| r["action"] == "accept" && r["content"]["remove"] == true)
}

fn confirmation(entries: &[Entry], allowed: bool) -> &'static str {
    match () {
        _ if !allowed => "off: the person must first turn on Claybroom › Settings › AI tools › \"Let AI tools clean junk\"",
        _ if entries.iter().all(|e| e.tier == Tier::Junk) => "none: allowed in Claybroom's settings",
        _ => "prompt: the person is asked to confirm when you call commit_clean",
    }
}

/// Resolve a selection into plan entries; refused ones come back with a reason.
fn select(f: &Found, a: &PlanClean) -> Result<(Vec<Entry>, Vec<Value>), String> {
    let mut picked: Vec<(clean::Item, String, bool)> = vec![];
    let mut refused: Vec<Value> = vec![];
    let cats = f.junk.as_deref().unwrap_or_default();
    for want in a.categories.iter().flatten() {
        let Some(c) = cats.iter().find(|c| &slug(&c.title) == want) else {
            refused.push(json!({ "category": text(want, 60), "reason": "unknown category in this scan" }));
            continue;
        };
        picked.extend(c.items.iter().filter(|i| i.selected).map(|i| (i.clone(), c.title.clone(), c.browser)));
    }
    let dups = f.dups.as_deref().unwrap_or_default();
    let photos = f.photos.as_ref();
    let dup = |g: usize, i: usize| (clean::Item { path: dups[g].files[i].path.clone(), size: dups[g].size, selected: true, ..Default::default() }, "Duplicates".to_string(), false);
    if a.suggested_duplicates == Some(true) {
        for (g, grp) in dups.iter().enumerate() {
            picked.extend(grp.files.iter().enumerate().filter(|(_, c)| c.selected).map(|(i, _)| dup(g, i)));
        }
    }
    let mut photo_picks: Vec<(String, &crate::photos::Photo)> = vec![];
    for id in a.item_ids.iter().flatten() {
        let mut bad = || refused.push(json!({ "id": text(id, 40), "reason": "unknown id in this scan" }));
        // Every part must be a number: "j0.x.1" is not "j0.1".
        let Some(nums) = id.get(1..).filter(|r| !r.is_empty()).and_then(|r| r.split('.').map(|n| n.parse::<usize>().ok()).collect::<Option<Vec<_>>>()) else {
            bad();
            continue;
        };
        match (id.chars().next(), nums.as_slice()) {
            (Some('j'), [c, i]) => match cats.get(*c).and_then(|cat| cat.items.get(*i).map(|it| (cat, it))) {
                Some((cat, it)) => picked.push((it.clone(), cat.title.clone(), cat.browser)),
                None => bad(),
            },
            (Some('d'), [g, i]) if dups.get(*g).is_some_and(|x| *i < x.files.len()) => picked.push(dup(*g, *i)),
            // A group id: the copies Claybroom suggests removing in it.
            (Some('d'), [g]) if *g < dups.len() => picked.extend(dups[*g].files.iter().enumerate().filter(|(_, c)| c.selected).map(|(i, _)| dup(*g, i))),
            (Some('w'), [i]) if photos.is_some_and(|r| *i < r.bad.len()) => photo_picks.push((id.clone(), &photos.unwrap().bad[*i])),
            (Some('s'), [g, i]) if photos.is_some_and(|r| r.similar.get(*g).is_some_and(|x| *i < x.len())) => photo_picks.push((id.clone(), &photos.unwrap().similar[*g][*i])),
            (Some('s'), [g]) if photos.is_some_and(|r| *g < r.similar.len()) => {
                photo_picks.extend(photos.unwrap().similar[*g].iter().enumerate().filter(|(_, p)| p.selected).map(|(i, p)| (format!("s{g}.{i}"), p)))
            }
            _ => bad(),
        }
    }
    for (id, ph) in photo_picks {
        if ph.library_id.is_some() {
            refused.push(json!({ "id": id, "reason": "in the Photos library: remove it in the Claybroom window" }));
            continue;
        }
        picked.push((clean::Item { path: ph.path.clone(), size: ph.size, selected: true, ..Default::default() }, "Photos".into(), false));
    }
    // One copy of every duplicate or look-alike group stays, whichever list each copy was picked
    // from (a duplicate, a download, a large file, a photo): a group whose every copy is picked,
    // or whose only other copies are already gone, is refused; the rest keep the copies left.
    let picked_paths: std::collections::HashSet<PathBuf> = picked.iter().map(|p| p.0.path.clone()).collect();
    let groups = dups.iter().enumerate().map(|(g, d)| (format!("d{g}"), d.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>()));
    let similar = photos.into_iter().flat_map(|r| r.similar.iter().enumerate().map(|(g, s)| (format!("s{g}"), s.iter().map(|p| p.path.clone()).collect::<Vec<_>>())));
    let mut keep: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    let mut dropped: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for (gid, members) in groups.chain(similar) {
        if !members.iter().any(|m| picked_paths.contains(m)) {
            continue;
        }
        let left: Vec<PathBuf> = members.iter().filter(|m| !picked_paths.contains(*m) && m.exists()).cloned().collect();
        if left.is_empty() {
            refused.push(json!({ "group": gid, "reason": "that would remove every copy: at least one is always kept" }));
            dropped.extend(members.iter().filter(|m| picked_paths.contains(*m)).cloned());
            continue;
        }
        for m in members.iter().filter(|m| picked_paths.contains(*m)) {
            keep.entry(m.clone()).or_default().extend(left.iter().cloned());
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut entries = vec![];
    for (mut item, title, browser) in picked {
        if dropped.contains(&item.path) || !seen.insert(item.path.clone()) {
            continue;
        }
        let Some(tier) = tier(&title, &item.path) else {
            refused.push(json!({ "category": slug(&title), "reason": "never cleaned by AI tools: the person can do it in the Claybroom window" }));
            continue;
        };
        if item.temp == clean::Temp::InUse {
            refused.push(json!({ "category": slug(&title), "reason": "a temp folder that changed in the last days, so a program may still use it: the person can clean it in the Claybroom window" }));
            continue;
        }
        if tier == Tier::Personal && !browser && clean::app_data(&item.path) {
            refused.push(json!({ "category": slug(&title), "reason": "app data or the Photos library: the person can do it in the Claybroom window" }));
            continue;
        }
        let Ok(m) = fs::symlink_metadata(&item.path) else { continue };
        let Some(root) = item.path.parent().and_then(|p| p.canonicalize().ok()) else { continue };
        if m.file_type().is_symlink() || clean::protected(&item.path) || denied(&item.path) {
            refused.push(json!({ "category": slug(&title), "reason": "a link or a protected folder" }));
            continue;
        }
        item.selected = true;
        let stamp = if tier == Tier::Junk { None } else { stamp(&item.path) };
        let keep = keep.remove(&item.path).unwrap_or_default();
        entries.push(Entry { item, title, browser, tier, root, is_dir: m.is_dir(), stamp, keep });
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
    if e.tier != Tier::Junk && stamp(&e.item.path) != e.stamp {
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
        "moved_to_trash": r.trashed.len(),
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
    // What really happened to each item: still there means it failed (a kept folder was emptied).
    for c in cats {
        for i in &c.items {
            let how = match () {
                _ if r.trashed.iter().any(|t| t.path == i.path) => "trash",
                _ if i.keep_dir => "emptied",
                _ if fs::symlink_metadata(&i.path).is_ok() => "failed",
                _ => "delete",
            };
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
    let shown: Vec<String> = big.iter().take(5).filter_map(|e| place(&e.item.path).map(|w| format!("  {} ({})", text(&w, 100), clean::fmt_size(e.item.size)))).collect();
    if shown.is_empty() && entries.iter().any(|e| e.tier != Tier::Junk) {
        // Minimal privacy: no names travel through the AI tool, not even in this prompt.
        lines.push("File names are hidden (Claybroom › Settings › AI tools: sizes and counts only). To see them first, say no and clean in the Claybroom window.".into());
    }
    lines.extend(shown);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_has_a_deliberate_tier() {
        let p = Path::new("/x/y");
        for t in ["App caches", "Log Files", "Developer leftovers", "Web cache", "Junk on external drives", "AI tools"] {
            assert_eq!(tier(t, p), Some(Tier::Junk), "{t}");
        }
        for t in ["Downloads", "Large Files", "Browsing history", "Cookies", "Duplicates", "Photos"] {
            assert_eq!(tier(t, p), Some(Tier::Personal), "{t}");
        }
        assert_eq!(tier("Trash", p), Some(Tier::EmptyTrash));
        assert_eq!(tier("Junk on external drives", Path::new("/Volumes/USB/.Trashes/501/a")), Some(Tier::EmptyTrash));
        for t in [clean::AUTOFILL, clean::PASSWORDS, "Something new", "Caches", "AI models"] {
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
        // A temp folder in use, picked by id, is refused; a quiet one can go.
        let temp = |n: &str, temp| clean::Item { temp, ..item(file(n)) };
        let mut t = Found::default();
        t.junk = Some(vec![cat("App caches", vec![temp("busy", clean::Temp::InUse), temp("quiet", clean::Temp::Quiet)])]);
        let (e, refused) = select(&t, &pick(&["j0.0", "j0.1"], false)).unwrap();
        assert!(e.len() == 1 && e[0].item.path.ends_with("quiet") && refused.len() == 1, "{refused:?}");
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
        let e = Entry {
            item: clean::Item { path: f.clone(), size: 10, ..Default::default() },
            title: "Downloads".into(),
            browser: false,
            tier: Tier::Personal,
            root: root.canonicalize().unwrap(),
            is_dir: false,
            stamp: stamp(&f),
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

    /// A scratch folder with files, and a scan holding a Downloads category and one duplicate pair.
    fn scan_with_dup(tag: &str) -> (PathBuf, Found) {
        let root = std::env::temp_dir().join(format!("claybroom-mcp-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Downloads")).unwrap();
        fs::create_dir_all(root.join("Documents")).unwrap();
        let (a, b) = (root.join("Documents/big.pdf"), root.join("Downloads/big.pdf"));
        fs::write(&a, [7u8; 10]).unwrap();
        fs::write(&b, [7u8; 10]).unwrap();
        let mut f = Found::default();
        f.junk = Some(vec![clean::Category { title: "Downloads".into(), tip: "", items: vec![clean::Item { path: b.clone(), size: 10, ..Default::default() }], to_trash: true, open: false, browser: false }]);
        let copy = |p: &PathBuf, sel| clean::DupFile { path: p.clone(), modified: SystemTime::now(), selected: sel };
        f.dups = Some(vec![clean::DupGroup { size: 10, kind: clean::Kind::Documents, files: vec![copy(&a, false), copy(&b, true)] }]);
        (root, f)
    }

    fn ids(ids: &[&str]) -> PlanClean {
        PlanClean { scan_id: String::new(), categories: None, item_ids: Some(ids.iter().map(|s| s.to_string()).collect()), suggested_duplicates: None }
    }

    #[test]
    fn one_copy_stays_however_the_copies_are_picked() {
        let (root, f) = scan_with_dup("keep");
        // One plan: a duplicate pick plus the other copy picked as a download.
        let (e, refused) = select(&f, &ids(&["d0.0", "j0.0"])).unwrap();
        assert!(e.is_empty() && refused.iter().any(|r| r["group"] == "d0"), "{refused:?}");
        // Two plans: each alone is fine, and each keeps the other copy...
        let (first, _) = select(&f, &ids(&["d0.0"])).unwrap();
        let (second, _) = select(&f, &ids(&["j0.0"])).unwrap();
        assert_eq!(second[0].keep, vec![root.join("Documents/big.pdf")], "a download that's a duplicate keeps its twin");
        assert_eq!((still_ok(&first[0]), still_ok(&second[0])), (Ok(()), Ok(())));
        // ...so once the first plan removed its copy, the second refuses the last one.
        fs::remove_file(root.join("Documents/big.pdf")).unwrap();
        assert_eq!(still_ok(&second[0]), Err("no other copy is left"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ids_are_strict_and_group_ids_pick_the_suggested_copies() {
        let (root, f) = scan_with_dup("ids");
        for bad in ["j0.x.0", "j0..0", "j", "d0.0.0", "w", "x0"] {
            let (e, refused) = select(&f, &ids(&[bad])).unwrap();
            assert!(e.is_empty() && refused.iter().any(|r| r["reason"] == "unknown id in this scan"), "{bad}: {refused:?}");
        }
        let (e, _) = select(&f, &ids(&["d0"])).unwrap();
        assert_eq!(e.iter().map(|x| x.item.path.clone()).collect::<Vec<_>>(), vec![root.join("Downloads/big.pdf")], "the suggested copy, never both");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn app_data_and_photos_library_items_are_refused() {
        let h = clean::home();
        let item = |p: &str| clean::Item { path: h.join(p), size: 10, ..Default::default() };
        let mut f = Found::default();
        f.junk = Some(vec![clean::Category {
            title: "Large Files".into(),
            tip: "",
            items: vec![item("Library/Mail/V10/big.emlx"), item("Pictures/Photos Library.photoslibrary/originals/A/1.mov")],
            to_trash: true,
            open: false,
            browser: false,
        }]);
        let (e, refused) = select(&f, &ids(&["j0.0", "j0.1"])).unwrap();
        assert!(e.is_empty(), "never planned");
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert!(refused[0]["reason"].as_str().unwrap().contains("Photos library"));
        // Photos picked from the photo lists: the library's are refused too.
        let mut f = Found::default();
        f.photos = Some(crate::photos::PhotoResults { bad: vec![crate::photos::Photo::test(h.join("Pictures/x.jpg"), 10, true, Some("uuid/L0/001".into()))], similar: vec![] });
        let (e, refused) = select(&f, &ids(&["w0"])).unwrap();
        assert!(e.is_empty() && refused[0]["reason"].as_str().unwrap().contains("Photos library"), "{refused:?}");
    }

    #[test]
    fn links_protected_and_denied_paths_are_refused_when_planning() {
        let root = std::env::temp_dir().join(format!("claybroom-mcp-deny-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mut items = vec![clean::Item { path: clean::home().join("Documents"), size: 10, ..Default::default() }];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", root.join("link")).unwrap();
            items.push(clean::Item { path: root.join("link"), size: 10, ..Default::default() });
        }
        let n = items.len();
        let mut f = Found::default();
        f.junk = Some(vec![clean::Category { title: "Downloads".into(), tip: "", items, to_trash: true, open: false, browser: false }]);
        let want: Vec<String> = (0..n).map(|i| format!("j0.{i}")).collect();
        let (e, refused) = select(&f, &ids(&want.iter().map(String::as_str).collect::<Vec<_>>())).unwrap();
        assert!(e.is_empty(), "{refused:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deep_changes_and_moved_folders_are_caught_at_commit() {
        let root = std::env::temp_dir().join(format!("claybroom-mcp-deep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Downloads/Project/sub")).unwrap();
        fs::write(root.join("Downloads/Project/sub/report.docx"), "v1").unwrap();
        let dir = root.join("Downloads/Project");
        let e = Entry {
            item: clean::Item { path: dir.clone(), size: 2, ..Default::default() },
            title: "Downloads".into(),
            browser: false,
            tier: Tier::Personal,
            root: root.join("Downloads").canonicalize().unwrap(),
            is_dir: true,
            stamp: stamp(&dir),
            keep: vec![],
        };
        assert_eq!(still_ok(&e), Ok(()));
        // An edit two levels down doesn't change Project's own date, but is caught.
        fs::write(root.join("Downloads/Project/sub/report.docx"), "v2, longer").unwrap();
        assert_eq!(still_ok(&e), Err("changed since the plan"));
        // The folder holding it moved.
        let e2 = Entry { stamp: stamp(&dir), ..e };
        fs::rename(root.join("Downloads"), root.join("Elsewhere")).unwrap();
        fs::create_dir_all(root.join("Downloads/Project/sub")).unwrap();
        // A different folder now sits at the same path. (A byte-identical copy made in the same clock tick
        // can't be told apart, and Linux file dates tick in ~4 ms steps; it would hold the same files anyway.)
        fs::write(root.join("Downloads/Project/sub/report.docx"), "someone else's file").unwrap();
        assert!(still_ok(&e2).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn plans_expire_answers_belong_to_their_plan_and_cleans_keep_their_gap() {
        assert!(plan_alive(Instant::now()));
        assert!(!plan_alive(Instant::now() - Duration::from_secs(PLAN_SECS)));
        assert!(answer_belongs("plan_a", "plan_a", true));
        assert!(!answer_belongs("plan_b", "plan_a", true), "another plan's answer");
        assert!(!answer_belongs("plan_a", "plan_a", false), "a plan that was never sent the form");
        let dir = std::env::temp_dir().join(format!("claybroom-mcp-gap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(gap_left(&dir), None);
        mark_commit(&dir);
        assert!(gap_left(&dir).is_some_and(|w| w <= COMMIT_GAP_SECS && w > 0), "shared by every process through this file");
        fs::write(last_commit_file(&dir), (schedule::now() - COMMIT_GAP_SECS).to_string()).unwrap();
        assert_eq!(gap_left(&dir), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plans_have_limits() {
        let one = |size| Entry { item: clean::Item { size, ..Default::default() }, title: "App caches".into(), browser: false, tier: Tier::Junk, root: PathBuf::new(), is_dir: false, stamp: None, keep: vec![] };
        assert!(allowed_together(&[one(MAX_BYTES)]).is_ok());
        assert!(allowed_together(&[one(MAX_BYTES + 1)]).is_err());
        let many: Vec<Entry> = (0..=MAX_ITEMS).map(|_| one(1)).collect();
        assert!(allowed_together(&many).is_err());
    }

    #[test]
    fn a_minimal_privacy_prompt_names_no_files_and_says_so() {
        let e = Entry { item: clean::Item { path: clean::home().join("Downloads/secret-plan.pdf"), size: 10, ..Default::default() }, title: "Downloads".into(), browser: false, tier: Tier::Personal, root: PathBuf::new(), is_dir: false, stamp: None, keep: vec![] };
        let minimal = prompt_text(std::slice::from_ref(&e), |_| None);
        assert!(!minimal.contains("secret-plan") && minimal.contains("File names are hidden"), "{minimal}");
        let names = prompt_text(std::slice::from_ref(&e), |p| Some(p.display().to_string()));
        assert!(names.contains("secret-plan") && !names.contains("hidden"), "{names}");
    }
}
