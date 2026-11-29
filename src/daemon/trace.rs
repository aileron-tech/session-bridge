//! The requirements trace kept per project (REQ-044 stage 3). A refresh
//! runs off the message loop, one at a time per project: it lists the files
//! git tracks (read only, nothing is written in the project folder), and
//! rebuilds the trace only when the requirements, the issues, HEAD or a
//! tracked file's size or time changed. The page reads what there is and
//! never waits; the CLI and the tool wait for a current trace.
use super::{Control, now};
use crate::{
    requirements::{Requirement, label::Links, register},
    trace::{self, Input, IssueRef, Trace, files},
};
use anyhow::{Context, Result};
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::watch;

/// A trace and what it was built from.
#[derive(Debug)]
pub(super) struct Built {
    pub trace: Trace,
    pub as_of: u64,
    key: u64,
}

/// What a project's slot publishes.
#[derive(Debug, Clone, Default)]
pub(super) struct Snapshot {
    pub last: Option<Arc<Built>>,
    /// Why the last refresh failed; cleared by the next that succeeds.
    pub failed: Option<String>,
    pub refreshing: bool,
    completed: u64,
    checked: Option<Instant>,
}

pub(super) type Slots = Arc<std::sync::Mutex<BTreeMap<PathBuf, Arc<watch::Sender<Snapshot>>>>>;

/// How often a page poll may check whether the trace is stale.
const RECHECK: Duration = Duration::from_secs(3);
/// How long the CLI and the tool wait for a current trace: less than the
/// client's 30 s reply timeout, so the caller always gets an answer.
const WAIT: Duration = Duration::from_secs(25);

impl Control {
    fn trace_slot(&self, folder: &Path) -> Result<Arc<watch::Sender<Snapshot>>> {
        let mut slots = self
            .traces
            .lock()
            .map_err(|_| anyhow::anyhow!("The trace slots are unavailable"))?;
        Ok(slots
            .entry(folder.to_owned())
            .or_insert_with(|| Arc::new(watch::channel(Snapshot::default()).0))
            .clone())
    }

    /// Starts a refresh unless one runs (or, without `force`, one ran in
    /// the last few seconds). Its outcome is published on the slot.
    fn start_refresh(&self, folder: &Path, slot: &Arc<watch::Sender<Snapshot>>, force: bool) {
        let mut start = false;
        slot.send_if_modified(|s| {
            let recent = s.checked.is_some_and(|c| c.elapsed() < RECHECK);
            start = !s.refreshing && (force || !recent);
            if start {
                s.refreshing = true;
                s.checked = Some(Instant::now());
            }
            start
        });
        if !start {
            return;
        }
        let (me, slot, folder) = (self.clone(), slot.clone(), folder.to_owned());
        tokio::spawn(async move {
            let last = slot.borrow().last.as_ref().map(|b| b.key);
            let t87 = std::time::Instant::now();
            eprintln!("T87 trace start");
            let outcome = me.build_trace(&folder, last).await;
            eprintln!("T87 trace end {:?} ok={}", t87.elapsed(), outcome.is_ok());
            slot.send_modify(|s| {
                s.refreshing = false;
                s.completed += 1;
                match outcome {
                    Ok(Some(built)) => {
                        s.last = Some(Arc::new(built));
                        s.failed = None;
                    }
                    Ok(None) => s.failed = None,
                    Err(e) => s.failed = Some(format!("{e:#}")),
                }
            });
        });
    }

    /// The project's trace as it is now; a stale one starts a refresh.
    pub(super) fn trace_now(&self, folder: &Path) -> Result<Snapshot> {
        let slot = self.trace_slot(folder)?;
        self.start_refresh(folder, &slot, false);
        Ok(slot.borrow().clone())
    }

    /// A trace no older than this call: waits for a refresh started after
    /// it, up to `WAIT`.
    pub(super) async fn trace_fresh(&self, folder: &Path) -> Result<Arc<Built>> {
        let slot = self.trace_slot(folder)?;
        let mut seen = slot.subscribe();
        // A refresh already running may have read the project before this
        // call: wait for it, then for one of our own.
        let mut rounds = if seen.borrow().refreshing { 2 } else { 1 };
        self.start_refresh(folder, &slot, true);
        let mut base = seen.borrow_and_update().completed;
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            tokio::time::timeout_at(deadline, seen.changed())
                .await
                .map_err(|_| anyhow::anyhow!("the trace is still building; try again"))?
                .context("the trace stopped")?;
            let s = seen.borrow_and_update().clone();
            if s.refreshing || s.completed == base {
                continue;
            }
            rounds -= 1;
            if rounds > 0 {
                base = s.completed;
                self.start_refresh(folder, &slot, true);
                continue;
            }
            if let Some(failed) = s.failed {
                anyhow::bail!("the trace failed: {failed}");
            }
            return s.last.context("the trace failed");
        }
    }

    /// The project's trace, or none when nothing changed since `last`.
    async fn build_trace(&self, folder: &Path, last: Option<u64>) -> Result<Option<Built>> {
        let requirements: Vec<Requirement> = self
            .with_requirements(folder, false, |store| {
                store.all().map_err(|e| anyhow::anyhow!("{e}"))
            })
            .await?
            .unwrap_or_default();
        let issues = self.project_issues(folder).await?;
        let tracked = files::tracked_files(folder).await?;
        let head = files::head(folder).await;
        let (stats, tracked) = {
            let (owned, list) = (folder.to_owned(), tracked);
            tokio::task::spawn_blocking(move || (files::stats(&owned, &list), list))
                .await
                .context("the trace stopped")?
        };
        let mut hasher = DefaultHasher::new();
        for r in &requirements {
            (r.id.0, r.version()).hash(&mut hasher);
        }
        for i in &issues {
            (i.number, i.version()).hash(&mut hasher);
        }
        (head, stats).hash(&mut hasher);
        let key = hasher.finish();
        if last == Some(key) {
            return Ok(None);
        }
        // G-8 compares the committed register (HEAD's), not the working
        // copy, with the export as it is now, links included (AC-28).
        let links =
            Links::from_issues(issues.iter().map(|i| (i.number, i.requirements.as_slice())));
        let register_differs = files::committed(folder, "docs/requirements.md")
            .await
            .map(|text| text != register::export_with(&requirements, &links));
        let (mode, scan) = {
            let owned = folder.to_owned();
            tokio::task::spawn_blocking(move || {
                let mode = files::mode(&owned, &tracked, files::wingbox_on_path());
                (mode, files::scan_files(&owned, &tracked))
            })
            .await
            .context("the scan stopped")?
        };
        let input = Input {
            requirements: requirements.iter().map(Into::into).collect(),
            scan,
            issues: Some(
                issues
                    .iter()
                    .map(|i| IssueRef {
                        number: i.number,
                        state: i.state.as_str().to_owned(),
                        requirements: i.requirements.clone(),
                    })
                    .collect(),
            ),
            register_differs,
        };
        Ok(Some(Built {
            trace: trace::build(&input, mode),
            as_of: now()?,
            key,
        }))
    }
}
