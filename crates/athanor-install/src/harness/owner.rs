use super::config::{HarnessLaunch, HarnessRegistry, HarnessSpec, detail};
use ::protocol::harness::{HarnessCommand, HarnessLifecycle, HarnessStatus};
use anyhow::{Context, Result, bail};
use interactive_process::{InteractiveChild, InteractiveCommand};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

pub const STOP_TIMEOUT: Duration = Duration::from_secs(15);

/// One shape of child: a console process this Athanor started and waits on.
/// The OMP keeper is one of these, supervised by program and arguments like
/// any other; it owns its own console and its own OMP child.
struct OwnedChild {
    child: InteractiveChild,
    pid: u32,
}

#[derive(Default)]
struct OwnedState {
    children: BTreeMap<String, OwnedChild>,
    failures: BTreeMap<String, String>,
    shutting_down: bool,
}

enum Observation {
    Alive,
    Absent,
    Ended(Option<String>),
}

pub struct HarnessOwner {
    registry: HarnessRegistry,
    token: String,
    state: Mutex<OwnedState>,
    cutover_state_root: Option<PathBuf>,
}

impl HarnessOwner {
    pub fn new(registry: HarnessRegistry, token: String) -> Self {
        Self {
            registry,
            token,
            state: Mutex::new(OwnedState::default()),
            cutover_state_root: None,
        }
    }

    /// While a deployment holds a cutover marker under `state_root`
    /// (omp_keeper::cutover), shutdown releases keeper harnesses instead of
    /// stopping them: the keeper pauses itself, and its OMP session stays open.
    pub fn with_cutover_state_root(mut self, state_root: PathBuf) -> Self {
        self.cutover_state_root = Some(state_root);
        self
    }

    pub fn registry(&self) -> &HarnessRegistry {
        &self.registry
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn authorized(&self, token: &str) -> bool {
        constant_time_eq(&self.token, token)
    }

    pub fn dispatch(&self, command: &HarnessCommand) -> Result<Vec<HarnessStatus>> {
        match command {
            HarnessCommand::List {} => Ok(self.list()),
            HarnessCommand::Start { harness_id } => self.start(harness_id),
            HarnessCommand::Stop { harness_id } => self.stop(harness_id),
            HarnessCommand::Restart { harness_id } => self.restart(harness_id),
        }
    }

    pub fn list(&self) -> Vec<HarnessStatus> {
        let mut state = self.state.lock().unwrap();
        self.registry
            .specs()
            .map(|spec| status(&mut state, spec))
            .collect()
    }

    pub fn start(&self, harness_id: &str) -> Result<Vec<HarnessStatus>> {
        let spec = self.spec(harness_id)?;
        let mut state = self.state.lock().unwrap();
        if state.shutting_down {
            bail!("Athanor is shutting down; cannot start harness {harness_id:?}");
        }
        observe(&mut state, harness_id);
        if state.children.contains_key(harness_id) {
            bail!("harness {harness_id:?} is already running");
        }
        self.adopt(&mut state, harness_id, spec)?;
        Ok(vec![status(&mut state, spec)])
    }

    pub fn stop(&self, harness_id: &str) -> Result<Vec<HarnessStatus>> {
        let spec = self.spec(harness_id)?;
        let mut state = self.state.lock().unwrap();
        observe(&mut state, harness_id);
        stop_owned(&mut state, harness_id)?;
        Ok(vec![status(&mut state, spec)])
    }

    pub fn restart(&self, harness_id: &str) -> Result<Vec<HarnessStatus>> {
        let spec = self.spec(harness_id)?;
        let mut state = self.state.lock().unwrap();
        if state.shutting_down {
            bail!("Athanor is shutting down; cannot restart harness {harness_id:?}");
        }
        observe(&mut state, harness_id);
        if state.children.contains_key(harness_id) {
            stop_owned(&mut state, harness_id)?;
        }
        self.adopt(&mut state, harness_id, spec)?;
        Ok(vec![status(&mut state, spec)])
    }

    pub fn shutdown(&self) {
        let cutover = self
            .cutover_state_root
            .as_deref()
            .and_then(omp_keeper::cutover::active);
        let mut state = self.state.lock().unwrap();
        state.shutting_down = true;
        let owned: Vec<String> = state.children.keys().cloned().collect();
        for harness_id in owned {
            let keeper = self
                .registry
                .get(&harness_id)
                .is_some_and(|spec| spec.launch.keeper_config().is_some());
            if let (Some(cutover_id), true) = (&cutover, keeper) {
                match release_owned(&mut state, &harness_id, cutover_id) {
                    Ok(()) => continue,
                    Err(error) => eprintln!(
                        "athanor: harness {harness_id:?} could not be released for cutover {cutover_id}, so it stops: {error:#}"
                    ),
                }
            }
            if let Err(error) = stop_owned(&mut state, &harness_id) {
                eprintln!("athanor: harness {harness_id:?} did not stop cleanly: {error:#}");
            }
        }
    }

    fn spec(&self, harness_id: &str) -> Result<&HarnessSpec> {
        self.registry
            .get(harness_id)
            .with_context(|| format!("unknown harness {harness_id:?}"))
    }

    fn adopt(&self, state: &mut OwnedState, harness_id: &str, spec: &HarnessSpec) -> Result<()> {
        if let Some(config_path) = spec.launch.keeper_config() {
            match omp_keeper::keeper::try_hold_lock(&config_path)
                .with_context(|| format!("check keeper lock for {}", config_path.display()))?
            {
                None => {
                    state.failures.remove(harness_id);
                    return Ok(());
                }
                Some(file) => drop(file),
            }
        }
        let started = start_process(&spec.launch).map(|child| {
            let pid = child.id();
            OwnedChild { child, pid }
        });
        match started {
            Ok(owned) => {
                state.failures.remove(harness_id);
                state.children.insert(harness_id.to_owned(), owned);
                Ok(())
            }
            Err(error) => {
                state
                    .failures
                    .insert(harness_id.to_owned(), detail(format!("{error:#}")));
                Err(error)
            }
        }
    }
}

fn observe(state: &mut OwnedState, harness_id: &str) {
    let observation = match state.children.get_mut(harness_id) {
        None => Observation::Absent,
        Some(owned) => match owned.child.try_wait() {
            Ok(None) => Observation::Alive,
            Ok(Some(status)) if status.success() => Observation::Ended(None),
            Ok(Some(status)) => Observation::Ended(Some(detail(format!("exited with {status}")))),
            Err(error) => {
                Observation::Ended(Some(detail(format!("exit status unavailable: {error}"))))
            }
        },
    };
    if let Observation::Ended(failure) = observation {
        state.children.remove(harness_id);
        match failure {
            Some(text) => state.failures.insert(harness_id.to_owned(), text),
            None => state.failures.remove(harness_id),
        };
    }
}

fn status(state: &mut OwnedState, spec: &HarnessSpec) -> HarnessStatus {
    observe(state, &spec.harness_id);
    let pid = state.children.get(&spec.harness_id).map(|owned| owned.pid);
    let mut failure = state.failures.get(&spec.harness_id).cloned();
    let mut held_elsewhere = false;
    if pid.is_none() {
        if let Some(config_path) = spec.launch.keeper_config() {
            match omp_keeper::keeper::try_hold_lock(&config_path) {
                Ok(None) => {
                    held_elsewhere = true;
                    failure = Some("held by another owner".to_owned());
                }
                Ok(Some(file)) => drop(file),
                Err(error) => {
                    failure = Some(detail(format!(
                        "check keeper lock for {}: {error}",
                        config_path.display()
                    )));
                }
            }
        }
    }
    let lifecycle = match (pid.is_some() || held_elsewhere, failure.is_some()) {
        (true, _) => HarnessLifecycle::Running,
        (false, true) => HarnessLifecycle::Failed,
        (false, false) => HarnessLifecycle::Stopped,
    };
    HarnessStatus {
        harness_id: spec.harness_id.clone(),
        label: spec.label.clone(),
        lifecycle,
        pid,
        detail: failure,
    }
}

fn stop_owned(state: &mut OwnedState, harness_id: &str) -> Result<()> {
    let owned = state
        .children
        .get_mut(harness_id)
        .with_context(|| format!("this Athanor owns no running harness for {harness_id:?}"))?;
    stop_process(owned, harness_id)?;
    state.children.remove(harness_id);
    state.failures.remove(harness_id);
    Ok(())
}

fn release_owned(state: &mut OwnedState, harness_id: &str, cutover_id: &str) -> Result<()> {
    let owned = state
        .children
        .get_mut(harness_id)
        .with_context(|| format!("this Athanor owns no running harness for {harness_id:?}"))?;
    owned
        .child
        .release_on_drop()
        .with_context(|| format!("clear the kill-on-close limit of harness {harness_id:?}"))?;
    println!(
        "athanor: harness {harness_id:?} (PID {}) keeps running through cutover {cutover_id}",
        owned.pid
    );
    state.children.remove(harness_id);
    state.failures.remove(harness_id);
    Ok(())
}

fn start_process(launch: &HarnessLaunch) -> Result<InteractiveChild> {
    let mut command = InteractiveCommand::new(&launch.program);
    command
        .args(&launch.arguments)
        .current_dir(&launch.workspace);
    command
        .spawn()
        .with_context(|| format!("start harness {}", launch.program.display()))
}

fn stop_process(owned: &mut OwnedChild, harness_id: &str) -> Result<()> {
    if owned.child.try_wait()?.is_none() {
        if let Err(error) = owned.child.terminate() {
            if owned.child.try_wait()?.is_none() {
                return Err(error).with_context(|| format!("stop harness {harness_id:?}"));
            }
        }
    }
    let deadline = Instant::now() + STOP_TIMEOUT;
    while owned.child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            bail!("harness {harness_id:?} is still alive after the stop request");
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

fn constant_time_eq(expected: &str, provided: &str) -> bool {
    let (expected, provided) = (expected.as_bytes(), provided.as_bytes());
    if expected.len() != provided.len() {
        return false;
    }
    let mut difference = 0_u8;
    for (left, right) in expected.iter().zip(provided) {
        difference |= left ^ right;
    }
    difference == 0
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn start_reports_external_keeper_without_spawning() {
        let temp = tempfile::tempdir().unwrap();
        let config_path = temp.path().join("omp-keeper.json");
        let registry_path = temp.path().join("harnesses.json");
        std::fs::write(
            &registry_path,
            serde_json::json!({
                "format": 1,
                "harnesses": [{
                    "harnessId": "held", "label": "held",
                    "program": temp.path().join("must-not-spawn.exe"),
                    "arguments": ["keeper", "--config", config_path],
                    "workspace": temp.path(), "console": "new_window"
                }]
            })
            .to_string(),
        )
        .unwrap();
        let registry =
            HarnessRegistry::parse(&std::fs::read_to_string(registry_path).unwrap()).unwrap();
        let held = omp_keeper::keeper::try_hold_lock(&config_path)
            .unwrap()
            .unwrap();
        let owner = HarnessOwner::new(registry, "test".into());
        let statuses = owner.start("held").unwrap();
        assert_eq!(statuses[0].lifecycle, HarnessLifecycle::Running);
        assert_eq!(statuses[0].detail.as_deref(), Some("held by another owner"));
        assert_eq!(statuses[0].pid, None);
        assert_eq!(owner.list()[0].lifecycle, HarnessLifecycle::Running);
        drop(held);
        assert_eq!(owner.list()[0].lifecycle, HarnessLifecycle::Stopped);
        assert!(owner.start("held").is_err());
    }

    #[test]
    fn shutdown_stops_owned_children_and_leaves_external_processes_alone() {
        let program = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let workspace = std::env::temp_dir();
        let entry = |id: &str| {
            serde_json::json!({
                "harnessId": id, "label": id, "program": program,
                "arguments": ["-NoProfile", "-Command", "Start-Sleep -Seconds 60"],
                "workspace": workspace, "console": "new_window"
            })
        };
        let registry = HarnessRegistry::parse(
            &serde_json::json!({
                "format": 1, "harnesses": [entry("owned"), entry("external")]
            })
            .to_string(),
        )
        .unwrap();
        let mut external = start_process(&registry.get("external").unwrap().launch).unwrap();
        let owner = HarnessOwner::new(registry, "test".into());
        let result = (|| -> Result<()> {
            owner.start("owned")?;
            owner.shutdown();
            let statuses = owner.list();
            assert_eq!(
                statuses
                    .iter()
                    .find(|status| status.harness_id == "owned")
                    .unwrap()
                    .lifecycle,
                HarnessLifecycle::Stopped
            );
            assert!(external.try_wait()?.is_none());
            assert!(
                owner
                    .start("external")
                    .unwrap_err()
                    .to_string()
                    .contains("shutting down")
            );
            Ok(())
        })();
        external.terminate().unwrap();
        external.wait().unwrap();
        result.unwrap();
    }

    #[test]
    fn cutover_shutdown_preserves_only_keeper_harnesses() {
        fn wait_until(message: &str, mut ready: impl FnMut() -> bool) {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !ready() {
                assert!(Instant::now() < deadline, "{message}");
                thread::sleep(Duration::from_millis(20));
            }
        }

        for cutover in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let program = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32/WindowsPowerShell/v1.0/powershell.exe");
            // Removal releases both fixtures, including a detached keeper on panic.
            let hold = tempfile::NamedTempFile::new_in(temp.path()).unwrap();
            let gate = hold.path().file_name().unwrap().to_str().unwrap();
            let fixture = |id: &str| {
                format!(
                    "& {{ Set-Content -LiteralPath '{id}-ready' -Value ready; \
                     while (Test-Path -LiteralPath '{gate}') {{ Start-Sleep -Milliseconds 20 }}; \
                     Set-Content -LiteralPath '{id}-completed' -Value finished }}"
                )
            };
            let registry = HarnessRegistry::parse(
                &serde_json::json!({
                    "format": 1,
                    "harnesses": [
                        {
                            "harnessId": "keeper", "label": "keeper", "program": program,
                            "arguments": ["-NoProfile", "-NonInteractive", "-Command", fixture("keeper"), "--config", "keeper.json"],
                            "workspace": temp.path(), "console": "new_window"
                        },
                        {
                            "harnessId": "ordinary", "label": "ordinary", "program": program,
                            "arguments": ["-NoProfile", "-NonInteractive", "-Command", fixture("ordinary")],
                            "workspace": temp.path(), "console": "new_window"
                        }
                    ]
                })
                .to_string(),
            )
            .unwrap();
            let owner = HarnessOwner::new(registry, "test".into())
                .with_cutover_state_root(temp.path().to_path_buf());
            let start = |id: &str| {
                let pid = owner.start(id).unwrap()[0].pid.unwrap();
                let watch = interactive_process::ProcessWatch::open(pid).unwrap();
                let ready = temp.path().join(format!("{id}-ready"));
                wait_until(&format!("{id} fixture did not become ready"), || {
                    assert!(!watch.has_exited().unwrap(), "{id} exited before shutdown");
                    ready.try_exists().unwrap()
                });
                watch
            };
            let keeper = start("keeper");
            let ordinary = start("ordinary");
            if cutover {
                let marker = omp_keeper::cutover::marker_path(temp.path());
                std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
                std::fs::write(marker, br#"{"cutoverId":"test-cutover"}"#).unwrap();
            }

            owner.shutdown();
            // A kill-on-close job could hide a missed stop if we dropped the owner first.
            assert!(ordinary.has_exited().unwrap(), "ordinary survived shutdown");
            assert!(!temp.path().join("ordinary-completed").try_exists().unwrap());
            let completed = temp.path().join("keeper-completed");
            if cutover {
                drop(owner);
                assert!(!keeper.has_exited().unwrap(), "cutover killed its keeper");
                assert!(!completed.try_exists().unwrap(), "keeper completed before release");
                hold.close().unwrap();
                wait_until("released keeper did not exit after the gate opened", || {
                    keeper.has_exited().unwrap()
                });
                assert!(completed.try_exists().unwrap(), "released keeper did not complete");
            } else {
                assert!(keeper.has_exited().unwrap(), "keeper survived shutdown");
                assert!(!completed.try_exists().unwrap());
            }
        }
    }
}
