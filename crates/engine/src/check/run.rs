//! Running modules in rooms and recording what each run saw.

use super::{ModuleResult, Report, Request, Seen, now_ms};
use crate::{Engine, EngineError, Progress, Watch, reading::Project};
use rustcry_core::{
    finding::{Examined, RunStatus},
    gaps::Gaps,
    inventory::{EntryKind, Status},
};
use rustcry_intake::input_digest;
use rustcry_modules::{Module, Produces, Run, RunError};
use rustcry_rooms::Podman;
use rustcry_store::{Check, FindingChanges, Mark, Memory, Started};
use std::{collections::BTreeMap, path::Path, time::Instant};

impl Engine {
    /// Runs the installed tools on a copy of the folder, in closed rooms. With
    /// `only`, runs that module and answers about it alone.
    pub fn check(&self, path: &Path, only: Option<&str>) -> Result<Report, EngineError> {
        self.check_watched(path, only, &Watch::silent())
    }

    /// Like [`Engine::check`], saying what it does and stopping when asked. A
    /// check that was stopped is an error: it never answers as if it had looked.
    pub fn check_watched(
        &self,
        path: &Path,
        only: Option<&str>,
        watch: &Watch<'_>,
    ) -> Result<Report, EngineError> {
        // Taken before listing: what another check records from here on may be
        // about files this one never sees, so this one must not drop it.
        let since = self.mark(path)?;
        watch.tell(Progress::Reading);
        let project = self.read(path)?;
        rustcry_modules::cleanup(&self.data);
        let available = self.load_modules()?;
        // A check of everything also reads how the project is made, so that
        // nobody has to know there is such a step.
        let readers: Vec<Module> = match only {
            Some(_) => Vec::new(),
            None => available
                .modules
                .iter()
                .filter(|m| m.produces == Produces::Facts)
                .cloned()
                .collect(),
        };
        let selected = match only {
            Some(name) => {
                let module = Self::named(available, name)?;
                if module.produces == Produces::Facts {
                    return Err(EngineError::NotAChecker(module.name));
                }
                vec![module]
            }
            None => available
                .modules
                .into_iter()
                .filter(|m| m.produces == Produces::Findings)
                .collect(),
        };
        let podman = Podman::find()
            .ok_or(EngineError::NoContainerEngine)?
            .stopping(watch.stop_flag());
        podman
            .require_rootless()
            .map_err(EngineError::ContainerEngine)?;
        let (mut installed, mut missing, mut why) = (Vec::new(), Vec::new(), Vec::new());
        for module in selected {
            match rustcry_modules::missing(&podman, &module, &self.data)
                .map_err(EngineError::ContainerEngine)?
            {
                None => installed.push(module),
                Some(what) => {
                    why.push(format!("{}: {what}", module.name));
                    missing.push(module);
                }
            }
        }
        if installed.is_empty() {
            return Err(EngineError::NeedsInstall(why));
        }
        let mut memory = self.memory(&project)?;
        let (ran, seen) =
            self.run_modules(&podman, &installed, &project, since, &mut memory, watch)?;
        // A reader that is not installed or gives no result shows up in what
        // was not covered; the findings stand without it.
        let mut changes = Vec::new();
        for module in &readers {
            if watch.stopped() {
                break;
            }
            self.read_with(Some(&podman), module, &project, &mut memory, &mut changes)?;
        }
        if watch.stopped() {
            return Err(EngineError::Cancelled);
        }
        let request = Request { only, seen };
        let mut report = self.collect_report(&project, &memory, Some(&request))?;
        report.ran = ran;
        report.not_installed = missing.into_iter().map(|m| m.name).collect();
        Ok(report)
    }

    /// What memory holds about the folder before it is listed. A path that is
    /// not a folder is refused by the listing itself.
    fn mark(&self, path: &Path) -> Result<Mark, EngineError> {
        match path.canonicalize() {
            Ok(root) if root.is_dir() => Ok(Memory::open(&self.data, &root)?.mark()?),
            _ => Ok(Mark::default()),
        }
    }

    fn run_modules(
        &self,
        podman: &Podman,
        installed: &[Module],
        project: &Project,
        since: Mark,
        memory: &mut Memory,
        watch: &Watch<'_>,
    ) -> Result<(Vec<ModuleResult>, BTreeMap<String, Seen>), EngineError> {
        let data = &self.data;
        let entries = &project.opened.entries;
        let gaps = Gaps::new(entries, &project.opened.report.limits);
        let key = memory.anchor_key()?;
        let mut results = Vec::new();
        let mut seen = BTreeMap::new();
        for (number, module) in installed.iter().enumerate() {
            if watch.stopped() {
                break;
            }
            watch.tell(Progress::Started {
                module: module.name.clone(),
                number: number + 1,
                of: installed.len(),
            });
            let timer = Instant::now();
            let mut check = Check {
                module: module.name.clone(),
                module_version: Some(module.version),
                image: Some(module.tool.image.clone()),
                fingerprint: rustcry_modules::fingerprint(data, module),
                input_digest: input_digest(entries),
                started_ms: now_ms(),
                duration_ms: None,
                status: RunStatus::Failed,
                category: None,
                exit_code: None,
                reason: None,
                files: None,
                left_out: 0,
                all_read: false,
            };
            // If this process dies, what stays is that the module was started.
            let started = memory.start_run(&check, since)?;
            let root = &project.opened.root;
            let outcome = rustcry_modules::run(podman, module, root, entries, data, &key);
            check.duration_ms = i64::try_from(timer.elapsed().as_millis()).ok();
            let (result, saw) = match outcome {
                Ok(run) => record_result(memory, started, module, check, run, project, &gaps)?,
                Err(error) => record_failure(memory, started, check, &error)?,
            };
            watch.tell(Progress::Ended {
                module: module.name.clone(),
                status: result.status,
            });
            results.push(result);
            seen.insert(module.name.clone(), saw);
        }
        Ok((results, seen))
    }
}

/// Why a run that produced a result does not cover everything.
fn reasons(module: &Module, run: &Run, gaps: &Gaps) -> Vec<String> {
    let mut reasons = run.incomplete.clone();
    if run.troubled > 0 {
        reasons.push(format!("{} file(s) could not be read whole", run.troubled));
    }
    reasons.extend(gaps.notes().iter().cloned());
    if run.changed > 0 {
        reasons.push(format!(
            "{} file(s) changed while being copied; the newer content was looked at",
            run.changed
        ));
    }
    if run.left_out > 0 {
        reasons.push(format!(
            "{} file(s) not given to it ({})",
            run.left_out,
            run.why_left_out.join(", ")
        ));
    }
    if module.partial {
        reasons.push(module.scope.clone());
    }
    reasons
}

fn record_result(
    memory: &mut Memory,
    started: Started,
    module: &Module,
    mut check: Check,
    run: Run,
    project: &Project,
    gaps: &Gaps,
) -> Result<(ModuleResult, Seen), EngineError> {
    let reasons = reasons(module, &run, gaps);
    check.status = if reasons.is_empty() {
        RunStatus::Complete
    } else {
        RunStatus::Partial
    };
    check.reason = (!reasons.is_empty()).then(|| reasons.join("; "));
    // A tool that did not end as it should is not a failed one: what it did
    // report is kept, and the answer is not a success.
    let category = run.unfinished.then_some("unfinished");
    check.category = category.map(str::to_owned);
    check.fingerprint = run.fingerprint.clone();
    check.files = Some(run.files);
    check.left_out = run.left_out;
    let entries = &project.opened.entries;
    check.all_read = !run.unfinished
        && run.incomplete.is_empty()
        && entries
            .iter()
            .filter(|e| e.kind == EntryKind::File && e.status == Status::Read)
            .all(|e| run.given.get(&e.path) == e.sha256.as_ref());
    let gone = |path: &_| gaps.confirms_gone(entries, path);
    let examined = Examined {
        fingerprint: &run.fingerprint,
        whole: run.incomplete.is_empty(),
        everything: run.left_out == 0 && gaps.notes().is_empty(),
        given: &run.given,
        gone: &gone,
    };
    let FindingChanges { new, gone, kept } = memory.record_run(
        started,
        &check,
        &run.observations,
        &run.suppressions,
        &|r| examined.drops(&r.observation.finding.path, &r.fingerprint),
    )?;
    let result = ModuleResult {
        module: check.module.clone(),
        status: check.status,
        error: None,
        category,
        reasons,
        files: run.files,
        left_out: run.left_out,
        new,
        no_longer_reported: gone,
        to_confirm: kept,
    };
    let seen = Seen {
        check,
        observations: run.observations,
        suppressions: run.suppressions,
    };
    Ok((result, seen))
}

fn record_failure(
    memory: &mut Memory,
    started: Started,
    mut check: Check,
    error: &RunError,
) -> Result<(ModuleResult, Seen), EngineError> {
    // The message is written by the engine: nothing the tool said is in it.
    let message = error.to_string();
    check.category = Some(error.category().to_owned());
    check.exit_code = error.exit_code();
    check.reason = Some(message.clone());
    memory.record_run(started, &check, &[], &[], &|_| false)?;
    let result = ModuleResult {
        module: check.module.clone(),
        status: RunStatus::Failed,
        error: Some(message),
        category: Some(error.category()),
        reasons: Vec::new(),
        files: 0,
        left_out: 0,
        new: 0,
        no_longer_reported: 0,
        to_confirm: 0,
    };
    let seen = Seen {
        check,
        observations: Vec::new(),
        suppressions: Vec::new(),
    };
    Ok((result, seen))
}
