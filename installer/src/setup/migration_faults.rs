//! Fault injection for the Windows migration. Every fallible effect in
//! `windows_migration` is a numbered fault point. These tests fail or stop
//! each point in turn, alone and in pairs, check what the fixture folders and
//! data hold after each run, then resume and check the finished state.
//!
//! A stop unwinds the run. That models a process that ended at the point,
//! except that unwinding also removes temporary files that were not yet
//! published, which a killed process would leave with an inert `.tmp` name.

use super::upgrade_fixtures::{Fixture, stage_fixture_runtime};
use super::*;
use crate::shortcuts;
use crate::startup;
use crate::windows_migration::{LEGACY_STARTUP, faults};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::net::TcpListener;

const BACKUP: &str = ".render-bridge-previous";
const STAGED: &str = ".render-bridge-next";
const REGISTRATION: &str = "fixture-installed-apps";
const RECORD: &str = "render-bridge-legacy-migration.json";
const SKIPPED: &str = "Render Bridge kept the old app layout.";
const UNFINISHED: &str = "Render Bridge could not finish undoing an earlier change";

#[derive(Clone, Copy, Debug)]
enum Shape {
    /// 0.2.0 attach-only with only the historical attached sign-in link.
    Attached020,
    /// 0.2.1 managed in a custom folder with Start and sign-in links.
    Managed021,
    /// 0.4.1 managed with Start and Gaming Mode links, sign-in off.
    Managed041,
    /// 0.4.1 attach-only with every link, both sign-in entries, and
    /// unrelated links in a Programs subfolder and the taskbar pins.
    AttachedEverything,
}

/// What a run did: its result, or `None` when it stopped.
type RunResult = Option<Result<Vec<String>, String>>;

/// The shell entries and the migration record, to tell whether a run changed them.
type State = (BTreeMap<PathBuf, Vec<u8>>, Option<Vec<u8>>);

struct Case {
    shape: Shape,
    fixture: Fixture,
    app: PathBuf,
    attached: bool,
    shell: BTreeMap<PathBuf, Vec<u8>>,
    kept: BTreeMap<PathBuf, Vec<u8>>,
    outside: BTreeMap<PathBuf, Vec<u8>>,
    wanted: Vec<(PathBuf, Vec<OsString>)>,
    sign_in_before: usize,
    _outside: tempfile::TempDir,
    _listener: Option<TcpListener>,
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
            } else {
                found.insert(entry.path(), fs::read(entry.path()).unwrap());
            }
        }
    }
    found
}

/// The data files the migration must leave exactly as they were.
fn kept_files(data: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    files(data)
        .into_iter()
        .filter(|(path, _)| {
            let top = path
                .strip_prefix(data)
                .unwrap()
                .components()
                .next()
                .unwrap();
            let top = top.as_os_str().to_str().unwrap();
            !(top.starts_with(RUNTIME_PREFIX)
                || top.starts_with(".tmp")
                || [
                    "monitor",
                    crate::app_image::NAME,
                    RECORD,
                    ACTIVE_RUNTIME,
                    "install.lock",
                    REGISTRATION,
                ]
                .contains(&top))
        })
        .collect()
}

fn with_tray(mut args: Vec<OsString>) -> Vec<OsString> {
    args.push("--start-in-tray".into());
    args
}

impl Case {
    fn new(shape: Shape) -> Self {
        let outside = tempfile::tempdir().unwrap();
        let (folder, release, attached) = match shape {
            Shape::Attached020 => ("Attached Bridge", "0.2.0", true),
            Shape::Managed021 => ("Custom Bridge Install", "0.2.1", false),
            Shape::Managed041 => ("Render Bridge", "0.4.1", false),
            Shape::AttachedEverything => ("Everything", "0.4.1", true),
        };
        let pause = outside.path().join(GAMING_FLAG);
        let fixture = Fixture::new(folder, release, attached.then_some(pause.as_path()));
        let data = fixture.data.clone();
        let mut listener = None;
        if attached {
            let launcher = outside.path().join("start_mcp_server.bat");
            fs::write(&launcher, b"rem Fixture launcher; never executed\n").unwrap();
            fs::write(
                outside.path().join("token.txt"),
                b"fixture-attached-token\n",
            )
            .unwrap();
            let bound = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = bound.local_addr().unwrap().port();
            listener = Some(bound);
            fs::write(data.join(MCP_PORT_FILE), format!("{port}\n")).unwrap();
            fs::write(data.join(ATTACH_ONLY), []).unwrap();
            fs::write(
                data.join("attached-mcp.json"),
                serde_json::json!({"port": port, "launcher": launcher}).to_string(),
            )
            .unwrap();
            fs::write(data.join(format!("attached-mcp-{port}.stopped")), []).unwrap();
        } else {
            fs::write(data.join("token.txt"), b"fixture-managed-token\n").unwrap();
            fs::write(
                data.join("server.json"),
                br#"{"idle_unload_min":9.0,"upload_max_mb":32.0}"#,
            )
            .unwrap();
        }

        let open = fixture.open_args();
        let start = fixture.link_path("Programs", "Render Bridge.lnk");
        let desktop = fixture.link_path("Desktop", "Render Bridge Gaming Mode.lnk");
        let sign_in = fixture.link_path("Startup", "Render Bridge.lnk");
        let dedicated = fixture.link_path("Startup", LEGACY_STARTUP);
        let dedicated_args = vec![
            OsString::from("--start-attached-if-enabled"),
            data.clone().into_os_string(),
        ];
        // Create every shortcut folder, including the taskbar pins.
        fixture.shell_folders();
        let mut wanted = vec![(start.clone(), open.clone())];
        match shape {
            Shape::Attached020 => {
                fixture.write_link(&dedicated, &dedicated_args);
                wanted.push((sign_in, with_tray(open)));
            }
            Shape::Managed021 => {
                fixture.write_link(&start, &open);
                fixture.write_link(&sign_in, &with_tray(open.clone()));
                wanted.push((sign_in, with_tray(open)));
            }
            Shape::Managed041 => {
                fixture.write_link(&start, &open);
                fixture.write_link(&desktop, &open);
                wanted.push((desktop, open));
            }
            Shape::AttachedEverything => {
                fixture.write_link(&start, &open);
                fixture.write_link(&desktop, &open);
                fixture.write_link(&sign_in, &with_tray(open.clone()));
                fixture.write_link(&dedicated, &dedicated_args);
                let other = outside.path().join("Other tool.exe");
                fs::write(&other, b"unrelated").unwrap();
                let nested = start.with_file_name("Tools").join("Other tool.lnk");
                fs::create_dir(nested.parent().unwrap()).unwrap();
                shortcuts::write_windows_link(&nested, &other, outside.path(), "", "").unwrap();
                let pin = fixture.link_path("Pinned", "Other tool.lnk");
                shortcuts::write_windows_link(&pin, &other, outside.path(), "", "").unwrap();
                wanted.push((desktop, open.clone()));
                wanted.push((sign_in, with_tray(open)));
            }
        }
        let app = data.join(crate::app_image::NAME);
        fs::write(&app, b"fixture app image").unwrap();
        let mut case = Self {
            shape,
            shell: BTreeMap::new(),
            kept: kept_files(&data),
            outside: files(outside.path()),
            fixture,
            app,
            attached,
            wanted,
            sign_in_before: 0,
            _outside: outside,
            _listener: listener,
        };
        case.shell = case.shell_files();
        case.sign_in_before = case.sign_in_entries();
        case
    }

    fn folders(&self) -> [PathBuf; 4] {
        let shell = self.fixture.shell_folders();
        [
            shell.programs,
            shell.desktop,
            shell.startup,
            shell.pinned.unwrap(),
        ]
    }

    fn shell_files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        self.folders()
            .iter()
            .flat_map(|folder| files(folder))
            .collect()
    }

    fn sign_in_entries(&self) -> usize {
        let legacy = &self.fixture.monitor;
        fs::read_dir(&self.folders()[2])
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension().is_some_and(|extension| extension == "lnk")
                    && matches!(startup::read_entry(path).unwrap(),
                        entry if entry.targets(legacy) || entry.targets(&self.app))
            })
            .count()
    }

    fn state(&self) -> State {
        (
            self.shell_files(),
            fs::read(self.fixture.data.join(RECORD)).ok(),
        )
    }

    fn phase(&self) -> Option<String> {
        let bytes = fs::read(self.fixture.data.join(RECORD)).ok()?;
        let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        Some(record["phase"].as_str().unwrap().to_owned())
    }

    fn migrate(&self) -> Result<Vec<String>, String> {
        self.fixture.migrate(&self.app, self.attached, || {
            fs::write(
                self.fixture.data.join(REGISTRATION),
                self.app.as_os_str().as_encoded_bytes(),
            )
            .map_err(|error| error.to_string())
        })
    }

    /// One update: the locked runtime activation with the migration inside.
    fn update(
        &self,
        faults: &[usize],
    ) -> (
        faults::Outcome<Result<Vec<String>, String>>,
        PathBuf,
        PathBuf,
    ) {
        let data = &self.fixture.data;
        let _lock = lock_install(data).unwrap();
        let previous = active_runtime(data).unwrap();
        let staging = tempfile::Builder::new()
            .prefix(RUNTIME_PREFIX)
            .tempdir_in(data)
            .unwrap();
        stage_fixture_runtime(staging.path());
        let staged = staging.path().to_path_buf();
        let outcome = faults::run(faults, faults::Mode::Fail, || {
            let mut warnings = Vec::new();
            activate_windows_runtime(data, staging, &self.fixture.settings, || {
                warnings = self.migrate()?;
                Ok(())
            })
            .map(|()| warnings)
        });
        (outcome, previous, staged)
    }

    /// The migration alone, stopped by unwinding at the given points.
    fn stopped(&self, faults: &[usize]) -> faults::Outcome<Result<Vec<String>, String>> {
        faults::run(faults, faults::Mode::Stop, || self.migrate())
    }

    /// What must hold after any run, whatever it hit. `before` is the state
    /// the run started from, when it resumed an earlier one.
    fn check(
        &self,
        label: &str,
        result: &RunResult,
        runtimes: Option<(&Path, &Path)>,
        before: Option<&State>,
    ) {
        let data = &self.fixture.data;
        let legacy = &self.fixture.monitor;
        let context = format!("{:?} {label}: {result:?}", self.shape);

        // Nothing of the user's data, settings or attached server changed.
        assert_eq!(kept_files(data), self.kept, "{context}");
        assert_eq!(files(self._outside.path()), self.outside, "{context}");
        let installed = existing_install_at(data).unwrap();
        assert!(
            saved_install_settings(&installed).unwrap() == self.fixture.settings,
            "{context}"
        );
        // One installation and its new app.
        let installations = fs::read_dir(data.parent().unwrap()).unwrap().count();
        assert_eq!(installations, 1, "{context}");
        assert!(self.app.is_file(), "{context}");

        // No link, backup or staged file names a missing program.
        for path in self.shell_files().keys() {
            let entry = startup::read_entry(path).unwrap();
            if entry.targets(legacy) {
                assert!(
                    legacy.is_file(),
                    "{context}: {} names a removed monitor",
                    path.display()
                );
            }
            if entry.targets(&self.app) {
                assert!(self.app.is_file(), "{context}");
            }
        }
        if let Ok(registered) = fs::read(data.join(REGISTRATION)) {
            let registered = PathBuf::from(String::from_utf8(registered).unwrap());
            assert!(
                registered.is_file(),
                "{context}: Installed apps names a missing file"
            );
        }
        // One Start entry, and never more sign-in entries than before.
        let start_entries = fs::read_dir(&self.folders()[0])
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension().is_some_and(|extension| extension == "lnk")
                    && matches!(startup::read_entry(path).unwrap(),
                        entry if entry.targets(legacy) || entry.targets(&self.app))
            })
            .count();
        assert!(
            start_entries <= 1,
            "{context}: {start_entries} Start entries"
        );
        assert!(
            self.sign_in_entries() <= self.sign_in_before,
            "{context}: more sign-in entries than before"
        );

        let phase = self.phase();
        if matches!(phase.as_deref(), Some("committed" | "retired")) {
            for (path, args) in &self.wanted {
                assert!(
                    startup::matches_existing_link(path, &self.app, args).unwrap(),
                    "{context}: committed without {}",
                    path.display()
                );
            }
        }
        if phase.as_deref() == Some("retired") {
            assert!(!legacy.exists(), "{context}");
            assert!(
                !shortcuts::legacy_monitor_marker(data).exists(),
                "{context}"
            );
        }
        if !legacy.exists() {
            assert!(
                matches!(phase.as_deref(), Some("committed" | "retired")),
                "{context}: the monitor was removed before the commit"
            );
        }
        match phase.as_deref() {
            None => assert_eq!(self.shell_files(), self.shell, "{context}: not rolled back"),
            Some("prepared") => {
                // Every former link is still there, or moved aside unchanged.
                let now = self.shell_files();
                for (path, bytes) in &self.shell {
                    let mut backup = path.clone().into_os_string();
                    backup.push(BACKUP);
                    assert!(
                        now.get(path) == Some(bytes)
                            || now.get(&PathBuf::from(backup)) == Some(bytes),
                        "{context}: lost {}",
                        path.display()
                    );
                }
            }
            _ => {}
        }

        match result {
            Some(Ok(warnings)) => {
                let lines = |start: &str| {
                    warnings
                        .iter()
                        .filter(|line| line.starts_with(start))
                        .count()
                };
                let first =
                    |start: &str| warnings.first().is_some_and(|line| line.starts_with(start));
                let (skipped, unfinished) = (lines(SKIPPED), lines(UNFINISHED));
                match phase.as_deref() {
                    Some("committed" | "retired") => assert_eq!(
                        (skipped, unfinished),
                        (0, 0),
                        "{context}: committed with a skip line"
                    ),
                    // A skipped migration changed nothing and says so once.
                    None => assert!(
                        first(SKIPPED) && (skipped, unfinished) == (1, 0),
                        "{context}: succeeded without a commit or a skip line"
                    ),
                    // An earlier run it could not finish undoing, said once.
                    Some(_) => assert!(
                        first(UNFINISHED) && (skipped, unfinished) == (0, 1),
                        "{context}: kept a prepared record without saying so"
                    ),
                }
            }
            // An error leaves no commit of its own. A run that resumed a
            // committed migration may stop with an error only before it
            // changed anything, as when its record cannot be read.
            Some(Err(_)) => assert!(
                matches!(phase.as_deref(), None | Some("prepared"))
                    || before.is_some_and(|before| *before == self.state()),
                "{context}: an error after the commit"
            ),
            None => {}
        }
        if let (Some(result), Some((previous, staged))) = (result, runtimes) {
            let active = active_runtime(data).unwrap();
            let expected = if result.is_ok() { staged } else { previous };
            assert_eq!(active, expected, "{context}: runtime and entries disagree");
        }
    }

    /// Resume with a clean update and check the finished migration.
    fn finish(&self, label: &str) {
        let (outcome, previous, staged) = self.update(&[]);
        let result = outcome.result;
        self.check(
            &format!("{label}, resumed"),
            &result,
            Some((&previous, &staged)),
            None,
        );
        let context = format!("{:?} {label}, resumed: {result:?}", self.shape);
        assert_eq!(result, Some(Ok(Vec::new())), "{context}");
        assert_eq!(self.phase().as_deref(), Some("retired"), "{context}");
        assert!(
            !self.fixture.monitor.parent().unwrap().exists(),
            "{context}"
        );
        let now = self.shell_files();
        for path in now.keys() {
            let name = path.to_string_lossy();
            assert!(
                !name.ends_with(BACKUP) && !name.ends_with(STAGED),
                "{context}: left {name}"
            );
        }
        let dedicated = self.folders()[2].join(LEGACY_STARTUP);
        for (path, bytes) in &self.shell {
            if *path != dedicated && !self.wanted.iter().any(|(wanted, _)| wanted == path) {
                assert_eq!(
                    now.get(path),
                    Some(bytes),
                    "{context}: changed {}",
                    path.display()
                );
            }
        }
        assert!(!dedicated.exists(), "{context}");
        let mut expected: Vec<&PathBuf> = self
            .shell
            .keys()
            .filter(|path| **path != dedicated)
            .chain(self.wanted.iter().map(|(path, _)| path))
            .collect();
        expected.sort();
        expected.dedup();
        assert_eq!(
            now.keys().collect::<Vec<_>>(),
            expected,
            "{context}: unexpected shortcut files"
        );
        assert_eq!(
            self.sign_in_entries(),
            self.sign_in_before.min(1),
            "{context}: sign-in choice changed"
        );
        assert_eq!(
            fs::read(self.fixture.data.join(REGISTRATION)).unwrap(),
            self.app.as_os_str().as_encoded_bytes(),
            "{context}"
        );
    }
}

/// The fault points of a clean update of one shape, in order.
struct Points {
    names: Vec<String>,
    /// Where the support checks start. A fault from here to `create` skips.
    locate: usize,
    /// Where the record is written.
    create: usize,
    /// Where the record commits: its first advance.
    commit: usize,
}

impl Points {
    fn of(shape: Shape) -> Self {
        let _apartment = shortcuts::ComApartment::initialize().unwrap();
        let case = Case::new(shape);
        let (outcome, ..) = case.update(&[]);
        assert_eq!(outcome.result, Some(Ok(Vec::new())), "{shape:?}");
        let names = outcome.passed;
        let find = |name: &str| {
            names
                .iter()
                .position(|passed| passed == name)
                .unwrap_or_else(|| panic!("{shape:?} passed no point {name:?}"))
        };
        let locate = find("locate the shortcut folders");
        let create = find("create the migration record");
        let commit = find("advance the migration record");
        assert!(
            names.len() > 25,
            "{shape:?} passed only {} fault points",
            names.len()
        );
        Self {
            names,
            locate,
            create,
            commit,
        }
    }

    /// The points where the record exists and the links are switching.
    fn switching(&self) -> Vec<usize> {
        (self.create + 1..=self.commit).collect()
    }

    /// The points after the commit.
    fn after_commit(&self) -> Vec<usize> {
        (self.commit + 1..self.names.len()).collect()
    }
}

/// Run `body(index)` for each index, spread over a few threads. Each thread
/// keeps one COM apartment, as the update window's worker thread does.
fn each(count: usize, body: impl Fn(usize) + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |count| count.get().min(16));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let _apartment = shortcuts::ComApartment::initialize().unwrap();
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if index >= count {
                        break;
                    }
                    body(index);
                }
            });
        }
    });
}

/// Fail each point alone, then resume. A fault in the support checks or the
/// record's creation skips the migration with one line and the update goes
/// on. Any other fault before the commit is written errs.
fn each_point_fails(shape: Shape) {
    let points = Points::of(shape);
    each(points.names.len(), |index| {
        let case = Case::new(shape);
        let (outcome, previous, staged) = case.update(&[index]);
        let label = format!("fail {index} {:?}", outcome.hits);
        assert_eq!(outcome.hits, [points.names[index].clone()], "{label}");
        let skipped = (points.locate..=points.create).contains(&index);
        let failed = matches!(outcome.result, Some(Err(_)));
        assert_eq!(
            failed,
            !skipped && index <= points.commit,
            "{label}: {:?}",
            outcome.result
        );
        if failed {
            // One failure undoes everything and keeps no record: only a
            // stopped run or a second failure leaves it at prepared.
            assert_eq!(case.phase(), None, "{label}: {:?}", outcome.result);
        }
        if skipped {
            let warnings = outcome.result.clone().unwrap().unwrap();
            assert_eq!(warnings.len(), 1, "{label}: {warnings:?}");
            assert!(warnings[0].starts_with(SKIPPED), "{label}: {warnings:?}");
            assert_eq!(case.phase(), None, "{label}");
            assert!(case.fixture.data.join(REGISTRATION).exists(), "{label}");
        }
        case.check(&label, &outcome.result, Some((&previous, &staged)), None);
        case.finish(&label);
    });
}

/// Stop at each point alone, then resume. A stop leaves no record before the
/// record is written, a prepared one until the commit, and a committed one after.
fn each_point_stops(shape: Shape) {
    let points = Points::of(shape);
    each(points.names.len(), |index| {
        let case = Case::new(shape);
        let outcome = case.stopped(&[index]);
        let label = format!("stop {index} {:?}", outcome.hits);
        assert_eq!(outcome.result, None, "{label}");
        let expected = if index <= points.create {
            None
        } else if index <= points.commit {
            Some("prepared")
        } else {
            Some("committed")
        };
        assert_eq!(case.phase().as_deref(), expected, "{label}");
        case.check(&label, &outcome.result, None, None);
        case.finish(&label);
    });
}

/// The first faults to pair with a second: all of them for the full matrix,
/// or the first, middle and last for the everyday run.
fn chosen(firsts: Vec<usize>, full: bool) -> Vec<usize> {
    if full || firsts.len() <= 3 {
        return firsts;
    }
    vec![
        firsts[0],
        firsts[firsts.len() / 2],
        firsts[firsts.len() - 1],
    ]
}

/// Pair each first fault with the second faults `seconds` finds for it.
fn pairs(firsts: &[usize], seconds: impl Fn(usize) -> Vec<usize> + Sync) -> Vec<(usize, usize)> {
    let found = std::sync::Mutex::new(Vec::new());
    each(firsts.len(), |index| {
        let first = firsts[index];
        let mut pairs: Vec<(usize, usize)> = seconds(first)
            .into_iter()
            .map(|second| (first, second))
            .collect();
        found.lock().unwrap().append(&mut pairs);
    });
    let mut found = found.into_inner().unwrap();
    found.sort();
    found
}

/// Run each (first, second) pair on its own case: `first` leaves a state,
/// then a run that resumes it fails at `second`, then a clean run resumes.
fn resume_pairs(
    shape: Shape,
    pairs: &[(usize, usize)],
    first: impl Fn(&Case, usize) -> (String, RunResult, Option<(PathBuf, PathBuf)>) + Sync,
) {
    each(pairs.len(), |index| {
        let (first_point, second) = pairs[index];
        let case = Case::new(shape);
        let (label, result, runtimes) = first(&case, first_point);
        let runtimes = runtimes
            .as_ref()
            .map(|(previous, staged)| (previous.as_path(), staged.as_path()));
        case.check(&label, &result, runtimes, None);
        let before = case.state();
        let (outcome, previous, staged) = case.update(&[second]);
        let label = format!("{label}, then fail {second} {:?}", outcome.hits);
        assert_eq!(outcome.hits.len(), 1, "{label}");
        case.check(
            &label,
            &outcome.result,
            Some((&previous, &staged)),
            Some(&before),
        );
        case.finish(&label);
    });
}

/// A second fault in a run that is already rolling back.
fn rollback_faults(full: bool) {
    let shape = Shape::AttachedEverything;
    let firsts = chosen(Points::of(shape).switching(), full);
    let pairs = pairs(&firsts, |first| {
        let (outcome, ..) = Case::new(shape).update(&[first]);
        (first + 1..outcome.passed.len()).collect()
    });
    assert!(!pairs.is_empty());
    each(pairs.len(), |index| {
        let (first, second) = pairs[index];
        let case = Case::new(shape);
        let (outcome, previous, staged) = case.update(&[first, second]);
        let label = format!("fail {first} and {second} {:?}", outcome.hits);
        assert_eq!(outcome.hits.len(), 2, "{label}");
        case.check(&label, &outcome.result, Some((&previous, &staged)), None);
        case.finish(&label);
    });
}

/// A fault after the commit, then a fault in the run that resumes it.
fn resume_after_commit_faults(full: bool) {
    let shape = Shape::AttachedEverything;
    let firsts = chosen(Points::of(shape).after_commit(), full);
    let pairs = pairs(&firsts, |first| {
        let case = Case::new(shape);
        case.update(&[first]);
        let (outcome, ..) = case.update(&[]);
        (0..outcome.passed.len()).collect()
    });
    resume_pairs(shape, &pairs, |case, first| {
        let (outcome, previous, staged) = case.update(&[first]);
        (
            format!("fail {first} {:?}", outcome.hits),
            outcome.result,
            Some((previous, staged)),
        )
    });
}

/// A run stopped while it switches the links, then a fault in the run that
/// resumes it, which then rolls back from a partly switched state. The
/// everyday run fails the resumed run only up to its commit; after that it is
/// the same as a single fault after the commit.
fn resume_stopped_switch_faults(full: bool) {
    let shape = Shape::AttachedEverything;
    let firsts = chosen(Points::of(shape).switching(), full);
    let pairs = pairs(&firsts, |first| {
        let case = Case::new(shape);
        case.stopped(&[first]);
        let (outcome, ..) = case.update(&[]);
        let passed = outcome.passed;
        let end = match full {
            true => passed.len(),
            false => {
                passed
                    .iter()
                    .position(|name| name == "advance the migration record")
                    .expect("the resumed run commits")
                    + 1
            }
        };
        (0..end).collect()
    });
    resume_pairs(shape, &pairs, |case, first| {
        let outcome = case.stopped(&[first]);
        (
            format!("stop {first} {:?}", outcome.hits),
            outcome.result,
            None,
        )
    });
}

#[test]
fn every_fault_point_of_the_020_attached_migration_fails_safely() {
    each_point_fails(Shape::Attached020);
}

#[test]
fn every_fault_point_of_the_021_managed_migration_fails_safely() {
    each_point_fails(Shape::Managed021);
}

#[test]
fn every_fault_point_of_the_041_managed_migration_fails_safely() {
    each_point_fails(Shape::Managed041);
}

#[test]
fn every_fault_point_of_a_migration_with_every_link_fails_safely() {
    each_point_fails(Shape::AttachedEverything);
}

#[test]
fn a_migration_stopped_at_any_point_resumes() {
    for shape in [
        Shape::Attached020,
        Shape::Managed021,
        Shape::Managed041,
        Shape::AttachedEverything,
    ] {
        each_point_stops(shape);
    }
}

#[test]
fn a_rollback_left_unfinished_is_finished_by_the_next_run() {
    let shape = Shape::AttachedEverything;
    let points = Points::of(shape);
    let _apartment = shortcuts::ComApartment::initialize().unwrap();
    let case = Case::new(shape);

    // The commit fails, and then the first step of its rollback fails too.
    let faults = [points.commit, points.commit + 1];
    let (outcome, previous, staged) = case.update(&faults);
    let label = format!("fail {faults:?} {:?}", outcome.hits);
    assert_eq!(outcome.hits.len(), 2, "{label}");
    case.check(&label, &outcome.result, Some((&previous, &staged)), None);
    assert_eq!(case.phase().as_deref(), Some("prepared"), "{label}");
    let error = outcome.result.clone().unwrap().unwrap_err();
    assert!(
        error.contains("could not undo every shortcut change yet")
            && error.contains("It will finish the next time setup or an update runs."),
        "{label}: {error}"
    );

    // A run that cannot finish undoing it says so in one line, keeps the
    // record, and the update goes on.
    let before = case.state();
    let (outcome, previous, staged) = case.update(&[1]);
    let label = format!("{label}, then fail 1 {:?}", outcome.hits);
    assert_eq!(
        outcome.hits,
        ["locate the shortcut folders to undo"],
        "{label}"
    );
    case.check(
        &label,
        &outcome.result,
        Some((&previous, &staged)),
        Some(&before),
    );
    let warnings = outcome.result.unwrap().unwrap();
    assert_eq!(warnings.len(), 1, "{label}: {warnings:?}");
    assert!(warnings[0].starts_with(UNFINISHED), "{label}: {warnings:?}");
    assert_eq!(case.state(), before, "{label}");

    // The next clean run finishes undoing it first, then migrates.
    let (outcome, previous, staged) = case.update(&[]);
    let label = format!("{label}, then resumed");
    case.check(&label, &outcome.result, Some((&previous, &staged)), None);
    assert_eq!(outcome.result, Some(Ok(Vec::new())), "{label}");
    let at = |name: &str| {
        outcome
            .passed
            .iter()
            .position(|passed| passed == name)
            .unwrap_or_else(|| panic!("{label}: passed no point {name:?}"))
    };
    assert!(
        at("locate the shortcut folders to undo") < at("restore the sign-in shortcut")
            && at("restore the sign-in shortcut") < at("create the migration record"),
        "{label}: {:?}",
        outcome.passed
    );
    case.finish(&label);
}

#[test]
fn a_folder_linked_after_a_stopped_run_is_undone_then_skipped() {
    let shape = Shape::Managed041;
    let points = Points::of(shape);
    let _apartment = shortcuts::ComApartment::initialize().unwrap();
    let case = Case::new(shape);

    // Stop after the Start link was staged in Programs.
    let stop = points
        .names
        .iter()
        .position(|name| name == "build the Gaming Mode desktop shortcut")
        .unwrap();
    let outcome = case.stopped(&[stop]);
    let label = format!("stop {stop} {:?}", outcome.hits);
    assert_eq!(case.phase().as_deref(), Some("prepared"), "{label}");
    let programs = &case.folders()[0];
    assert!(
        programs.join(format!("Render Bridge.lnk{STAGED}")).exists(),
        "{label}"
    );

    // The Desktop becomes a junction before the next update.
    let desktop = case.folders()[1].clone();
    let target = desktop.with_file_name("Desktop target");
    fs::rename(&desktop, &target).unwrap();
    super::upgrade_fixtures::junction(&desktop, &target);
    let (outcome, previous, staged) = case.update(&[]);
    let label = format!("{label}, then linked");
    case.check(&label, &outcome.result, Some((&previous, &staged)), None);
    let warnings = outcome.result.clone().unwrap().unwrap();
    assert_eq!(warnings.len(), 1, "{label}: {warnings:?}");
    assert!(
        warnings[0].starts_with(SKIPPED) && warnings[0].contains(desktop.to_str().unwrap()),
        "{label}: {warnings:?}"
    );
    assert_eq!(case.phase(), None, "{label}");
    assert_eq!(case.shell_files(), case.shell, "{label}");

    // Once the Desktop is an ordinary folder again, the next update migrates.
    fs::remove_dir(&desktop).unwrap();
    fs::rename(&target, &desktop).unwrap();
    case.finish(&label);
}

#[test]
fn a_fault_during_rollback_keeps_every_former_link() {
    rollback_faults(false);
}

#[test]
fn a_fault_while_resuming_after_the_commit_never_undoes_it() {
    resume_after_commit_faults(false);
}

#[test]
fn a_fault_while_resuming_a_stopped_switch_keeps_a_consistent_state() {
    resume_stopped_switch_faults(false);
}

// The full double-fault matrices take several minutes. The release gate runs
// them with `--include-ignored`.

#[test]
#[ignore = "full double-fault matrix; the release gate runs it"]
fn every_fault_during_rollback_keeps_every_former_link() {
    rollback_faults(true);
}

#[test]
#[ignore = "full double-fault matrix; the release gate runs it"]
fn every_fault_while_resuming_after_the_commit_never_undoes_it() {
    resume_after_commit_faults(true);
}

#[test]
#[ignore = "full double-fault matrix; the release gate runs it"]
fn every_fault_while_resuming_a_stopped_switch_keeps_a_consistent_state() {
    resume_stopped_switch_faults(true);
}
