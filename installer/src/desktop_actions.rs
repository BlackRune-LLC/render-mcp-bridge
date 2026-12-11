//! Authenticated actions on the desktop app's active installation.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::asset_folders::{self, AssetFolders};
use crate::host_control::Reply;
use crate::setup::{self, Installed, Settings};
use crate::{jobs, pipeline, workflow_editor};
use workflow_editor::WorkflowEditor;

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    CopyFinishedAssets {
        destination: Destination,
    },
    AssetCopyStatus {
        copy_id: u64,
    },
    PauseModelPack {
        transfer_id: u64,
    },
    ResumeModelPack {
        transfer_id: u64,
    },
    InspectStagedNodePack {},
    DiscardStagedNodePack {
        stage_id: String,
    },
    OpenPipeline {
        name: String,
    },
    ValidatePipelineDraft {
        workflow: Value,
    },
    SavePipeline {
        name: String,
        workflow: Value,
        revision: Option<String>,
    },
    ValidateBuiltinPipeline {
        variant: pipeline::Variant,
        options: pipeline::RunOptions,
    },
    SaveBuiltinPipelineRevision {
        variant: pipeline::Variant,
        options: pipeline::RunOptions,
    },
    TestPipeline {
        name: String,
        revision: String,
    },
    PipelineTestStatus {
        job_id: String,
    },
    FirstRenderChallenge {},
    VerifyFirstRenderReceipt {
        signed_path: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Destination {
    Library,
    Backup,
}

type Shared<T> = Arc<Mutex<T>>;

#[derive(Default)]
pub(crate) struct Actions {
    worker: Option<JoinHandle<()>>,
    copy: Option<CopyTask>,
    next_copy: u64,
    tests: Shared<VecDeque<TestJob>>,
}

struct CopyTask {
    id: u64,
    installation: Identity,
    worker: JoinHandle<()>,
    snapshot: Shared<Value>,
}

#[derive(PartialEq, Eq)]
struct Identity {
    data: std::path::PathBuf,
    bridge: String,
    backend: String,
}

impl Identity {
    fn new(installed: &Installed, settings: &Settings) -> Self {
        Self {
            data: installed.data_dir.clone(),
            bridge: installed.mcp_url.clone(),
            backend: settings.comfy_url.clone(),
        }
    }
}

struct TestJob {
    installation: Identity,
    id: String,
}

impl Actions {
    pub(crate) fn busy(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
            || self
                .copy
                .as_ref()
                .is_some_and(|copy| !copy.worker.is_finished())
    }

    pub(crate) fn handle(
        &mut self,
        operation: Operation,
        installed: Installed,
        settings: Settings,
        reply: Reply,
    ) {
        match operation {
            Operation::CopyFinishedAssets { destination } => {
                reply.send(self.start_copy(destination, installed, settings));
            }
            Operation::AssetCopyStatus { copy_id } => {
                reply.send(
                    self.copy
                        .as_ref()
                        .filter(|copy| {
                            copy.id == copy_id
                                && copy.installation == Identity::new(&installed, &settings)
                        })
                        .map(|copy| copy.snapshot.lock().unwrap().clone())
                        .ok_or_else(|| "Unknown asset copy ID.".into()),
                );
            }
            _ if self
                .worker
                .as_ref()
                .is_some_and(|worker| !worker.is_finished()) =>
            {
                reply.send(Err("Another desktop pipeline action is in progress.".into()));
            }
            _ => {
                let tests = self.tests.clone();
                self.worker = Some(thread::spawn(move || {
                    reply.send(pipeline_action(operation, &installed, &settings, &tests));
                }));
            }
        }
    }

    fn start_copy(
        &mut self,
        destination: Destination,
        installed: Installed,
        settings: Settings,
    ) -> Result<Value, String> {
        if self.busy() {
            return Err("A desktop copy or pipeline action is already in progress.".into());
        }
        let folders = copy_destination(&installed, destination)?;
        let id = self
            .next_copy
            .checked_add(1)
            .ok_or("No asset copy IDs remain.")?;
        let started = json!({"copy_id": id, "status": "checking"});
        let snapshot = Arc::new(Mutex::new(started.clone()));
        let progress = snapshot.clone();
        let installation = Identity::new(&installed, &settings);
        let worker = thread::Builder::new()
            .name("copy-agent-assets".into())
            .spawn(move || {
                let result = (|| {
                    require_idle(&settings.comfy_url)?;
                    if !setup::recheck_folders(&settings)? {
                        return Err("Could not verify the configured ComfyUI asset folders.".into());
                    }
                    check_current(&installed, &settings)?;
                    if copy_destination(&installed, destination)? != folders {
                        return Err("The configured asset destination changed.".into());
                    }
                    require_idle(&settings.comfy_url)?;
                    asset_folders::copy_generated_with_progress(
                        &setup::folder(&settings, "output"),
                        &setup::folder(&settings, "input"),
                        &installed.data_dir,
                        &folders,
                        |summary| {
                            *progress.lock().unwrap() =
                                json!({"copy_id": id, "status": "copying", "progress": summary});
                        },
                    )
                })();
                *progress.lock().unwrap() = match result {
                    Ok(summary) => json!({"copy_id": id, "status": "completed", "result": summary}),
                    Err(error) => json!({"copy_id": id, "status": "failed", "message": error}),
                };
            })
            .map_err(|_| "Could not start the asset copy.")?;
        self.next_copy = id;
        self.copy = Some(CopyTask {
            id,
            installation,
            worker,
            snapshot,
        });
        Ok(started)
    }
}

fn copy_destination(
    installed: &Installed,
    destination: Destination,
) -> Result<AssetFolders, String> {
    let configured = asset_folders::load(&installed.data_dir)?;
    let mut selected = AssetFolders::default();
    match destination {
        Destination::Library => selected.library = configured.library,
        Destination::Backup => selected.backup = configured.backup,
    }
    if selected == AssetFolders::default() {
        return Err("Configure the selected asset destination in the desktop app first.".into());
    }
    Ok(selected)
}

fn check_current(installed: &Installed, settings: &Settings) -> Result<(), String> {
    let current = setup::existing_install_at(&installed.data_dir);
    if current.as_ref().is_some_and(|current| {
        current.app_dir == installed.app_dir
            && current.mcp_url == installed.mcp_url
            && setup::saved_install_settings(current).is_ok_and(|latest| {
                latest.comfy_url == settings.comfy_url
                    && setup::folder(&latest, "input") == setup::folder(settings, "input")
                    && setup::folder(&latest, "output") == setup::folder(settings, "output")
            })
    }) {
        Ok(())
    } else {
        Err("The active Render Bridge installation changed.".into())
    }
}

fn require_idle(backend: &str) -> Result<(), String> {
    if jobs::check(backend)?.is_idle() {
        Ok(())
    } else {
        Err("Wait until the selected ComfyUI queue is idle.".into())
    }
}

fn draft(workflow: &Value) -> Result<WorkflowEditor, String> {
    let mut graph = WorkflowEditor::default();
    graph.import_json(&serde_json::to_vec(workflow).map_err(|_| "Invalid workflow JSON.")?)?;
    Ok(graph)
}

fn revision_bytes(revision: &str) -> Result<[u8; 32], String> {
    let invalid = || "Use the revision returned by open_pipeline.".to_owned();
    if revision.len() != 64 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let mut result = [0; 32];
    for (index, byte) in result.iter_mut().enumerate() {
        *byte =
            u8::from_str_radix(&revision[index * 2..index * 2 + 2], 16).map_err(|_| invalid())?;
    }
    Ok(result)
}

fn pipeline_data(name: &str, graph: &WorkflowEditor, revision: [u8; 32]) -> Result<Value, String> {
    let workflow: Value =
        serde_json::from_str(&graph.api_json()?).map_err(|_| "Invalid workflow JSON.")?;
    let revision = revision
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(json!({"name": name, "revision": revision, "workflow": workflow}))
}

fn pipeline_action(
    operation: Operation,
    installed: &Installed,
    settings: &Settings,
    tests: &Shared<VecDeque<TestJob>>,
) -> Result<Value, String> {
    let data = &installed.data_dir;
    let backend = &settings.comfy_url;
    match operation {
        Operation::OpenPipeline { name } => {
            let (graph, revision) = pipeline::open_saved(data, &name)?;
            pipeline_data(&name, &graph, revision)
        }
        Operation::ValidatePipelineDraft { workflow } => {
            let graph = draft(&workflow)?;
            let schema = workflow_editor::inspect(backend, &graph)?;
            let issues = graph.validate(&schema);
            Ok(
                json!({"ready": issues.is_empty(), "validation_issues": issues, "dependencies": graph.dependency_report(&schema)}),
            )
        }
        Operation::SavePipeline {
            name,
            workflow,
            revision,
        } => {
            let revision = revision.as_deref().map(revision_bytes).transpose()?;
            pipeline::check_name(&name)?;
            let graph = draft(&workflow)?;
            let schema = workflow_editor::inspect(backend, &graph)?;
            if let Some(issue) = graph.validate(&schema).into_iter().next() {
                return Err(issue);
            }
            #[cfg(windows)]
            let _data_pins = crate::uninstall::pin_local_directories(data)?;
            check_current(installed, settings)?;
            if let Some(revision) = revision {
                let new_revision = pipeline::save_existing(data, &name, &graph, revision)?;
                pipeline_data(&name, &graph, new_revision)
            } else {
                pipeline::save_new_checked(data, &name, &graph, || {
                    check_current(installed, settings)
                })?;
                let revision = pipeline::revision_of(graph.api_json()?.as_bytes());
                pipeline_data(&name, &graph, revision)
            }
        }
        Operation::ValidateBuiltinPipeline { variant, options }
        | Operation::SaveBuiltinPipelineRevision { variant, options } => {
            if !options.is_valid() {
                return Err("The pipeline options are outside the supported range.".into());
            }
            let dependencies = pipeline::validate(backend, variant)?;
            if matches!(operation, Operation::SaveBuiltinPipelineRevision { .. }) {
                if !dependencies.ready() {
                    return Err(
                        "Make the built-in pipeline dependencies ready before saving.".into(),
                    );
                }
                #[cfg(windows)]
                let _data_pins = crate::uninstall::pin_local_directories(data)?;
                check_current(installed, settings)?;
                let revision = pipeline::append(data, variant, options)?;
                return Ok(
                    json!({"name": "Wan Animate 2", "revision": revision, "variant": variant, "options": options}),
                );
            }
            let findings = |list: &[pipeline::Dependency]| {
                list.iter()
                    .map(|item| {
                        json!({
                            "name": item.name,
                            "status": match item.availability {
                                pipeline::Availability::Ready => "ready",
                                pipeline::Availability::Missing => "missing",
                                pipeline::Availability::Unknown => "unverified",
                            }
                        })
                    })
                    .collect::<Vec<_>>()
            };
            Ok(
                json!({"ready": dependencies.ready(), "nodes": findings(&dependencies.nodes), "models": findings(&dependencies.files)}),
            )
        }
        Operation::TestPipeline { name, revision } => {
            let expected = revision_bytes(&revision)?;
            let (graph, current) = pipeline::open_saved(data, &name)?;
            if current != expected {
                return Err("The saved pipeline changed. Open it again before testing.".into());
            }
            workflow_editor::check_agent_test(&graph)?;
            if crate::gaming_mode(installed) != Some(false) {
                return Err("Switch Render Bridge to Images mode before testing.".into());
            }
            require_idle(backend)?;
            let job_id = workflow_editor::submit_test(backend, &graph, || {
                require_idle(backend).is_ok()
                    && check_current(installed, settings).is_ok()
                    && pipeline::open_saved(data, &name).is_ok_and(|(_, actual)| actual == expected)
                    && crate::gaming_mode(installed) == Some(false)
            })?;
            let mut tests = tests.lock().unwrap();
            if tests.len() >= 32 {
                tests.pop_front();
            }
            tests.push_back(TestJob {
                installation: Identity::new(installed, settings),
                id: job_id.clone(),
            });
            Ok(json!({"job_id": job_id, "status": "queued"}))
        }
        Operation::PipelineTestStatus { job_id } => {
            let known = tests.lock().unwrap().iter().any(|job| {
                job.id == job_id && job.installation == Identity::new(installed, settings)
            });
            if !known {
                return Err("Unknown pipeline test job ID.".into());
            }
            test_status(backend, &job_id)
        }
        _ => Err("Unknown desktop pipeline action.".into()),
    }
}

fn test_status(backend: &str, job_id: &str) -> Result<Value, String> {
    let backend = setup::validate_comfy_url(backend)?;
    let agent = setup::loopback_agent(Duration::from_secs(3));
    let mut endpoint = url::Url::parse(&backend).map_err(|_| "Invalid ComfyUI address.")?;
    endpoint
        .path_segments_mut()
        .map_err(|_| "Invalid ComfyUI address.")?
        .clear()
        .push("history")
        .push(job_id);
    let history = setup::fetch_json(&agent, &backend, endpoint.path())
        .ok_or("Could not read the test result.")?;
    if let Some(entry) = history.get(job_id) {
        let status = match entry["status"]["status_str"].as_str() {
            Some("success") => "completed",
            Some("error") => "failed",
            _ => "unconfirmed",
        };
        let outputs = entry["outputs"].as_object().into_iter().flat_map(|outputs| outputs.values())
            .filter_map(|node| node["images"].as_array()).flatten()
            .filter(|image| image["type"] == "output")
            .filter_map(|image| Some(json!({
                "filename": image["filename"].as_str()?, "subfolder": image["subfolder"].as_str()?, "type": "output"
            }))).take(32).collect::<Vec<_>>();
        return Ok(json!({"job_id": job_id, "status": status, "outputs": outputs}));
    }
    let queue = jobs::check(&backend)?;
    let status = if queue.running_ids.iter().any(|id| id == job_id) {
        "running"
    } else if queue.pending_ids.iter().any(|id| id == job_id) {
        "queued"
    } else {
        "unconfirmed"
    };
    Ok(json!({"job_id": job_id, "status": status}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::time::Instant;

    fn installation(data: &Path, backend: &str) -> (Installed, Settings) {
        let app = data.join("app");
        for child in ["input", "output"] {
            fs::create_dir_all(data.join("comfy").join(child)).unwrap();
        }
        let python = setup::venv_python(&app);
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(python, b"fixture").unwrap();
        for (file, _) in setup::RUNTIME_FILES {
            fs::write(app.join(file), b"fixture").unwrap();
        }
        fs::write(data.join("settings.json"), json!({
                "COMFY_ROOT": data.join("comfy"), "COMFY_URL": backend, "PAUSE_FLAG": data.join("gaming_mode.flag")
        }).to_string()).unwrap();
        let installed = setup::existing_install_at(data).unwrap();
        let settings = setup::saved_install_settings(&installed).unwrap();
        (installed, settings)
    }

    #[test]
    fn saves_versioned_edits_and_tests_only_the_current_revision() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let backend = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let idle = json!({"jobs": [], "pagination": {"offset": 0, "total": 0, "has_more": false}});
        let image_loader = json!({"LoadImage": {
            "python_module": "nodes",
            "input": {"required": {"image": [["fixture.png"]]}},
            "output": ["IMAGE"]
        }});
        let saver = json!({"SaveImage": {
            "python_module": "nodes", "output_node": true,
            "input": {"required": {"images": ["IMAGE"], "filename_prefix": ["STRING"]}},
            "output": []
        }});
        let fixture = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            let responses = [
                ("GET /object_info/LoadImage ", image_loader.clone()),
                ("GET /object_info/SaveImage ", saver.clone()),
                ("GET /object_info/LoadImage ", image_loader.clone()),
                ("GET /object_info/SaveImage ", saver.clone()),
                ("GET /api/jobs?", idle.clone()),
                ("GET /object_info/LoadImage ", image_loader),
                ("GET /object_info/SaveImage ", saver),
                ("GET /api/jobs?", idle),
                ("POST /prompt ", json!({"prompt_id": "fixture-job"})),
                (
                    "GET /history/fixture-job ",
                    json!({"fixture-job": {
                        "status":{"status_str": "success"},
                        "outputs":{"1":{"images":[{"filename":"fixture.png","type":"output","subfolder":""}]}}
                    }}),
                ),
            ];
            for (route, body) in responses {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("Missing fixture request {route}: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(route), "{line}");
                let mut size = 0;
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        size = length.trim().parse().unwrap();
                    }
                }
                if route.starts_with("POST") {
                    let mut prompt = vec![0; size];
                    reader.read_exact(&mut prompt).unwrap();
                    assert_eq!(
                        serde_json::from_slice::<Value>(&prompt).unwrap()["prompt"]["2"]["inputs"]
                            ["filename_prefix"],
                        "second"
                    );
                }
                let body = body.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });

        let data = tempfile::tempdir().unwrap();
        let (installed, settings) = installation(data.path(), &backend);
        let tests = Shared::default();
        let call = |operation| pipeline_action(operation, &installed, &settings, &tests);
        let graph = |prefix| {
            json!({
                "1": {"class_type": "LoadImage", "inputs": {"image": "fixture.png"}},
                "2": {"class_type": "SaveImage", "inputs": {"images": ["1", 0], "filename_prefix": prefix}},
            })
        };
        let save = |workflow, revision| Operation::SavePipeline {
            name: "Fixture".into(),
            workflow,
            revision,
        };
        assert!(
            call(Operation::OpenPipeline {
                name: "../outside".into()
            })
            .is_err()
        );
        assert!(call(save(graph("first"), Some("../outside".into()))).is_err());
        let first = call(save(graph("first"), None)).unwrap();
        let revision = first["revision"].as_str().unwrap().to_owned();
        let second = call(save(graph("second"), Some(revision.clone()))).unwrap();
        let test = |revision| Operation::TestPipeline {
            name: "Fixture".into(),
            revision,
        };
        assert!(call(test(revision)).is_err());
        let revision = second["revision"].as_str().unwrap().to_owned();
        fs::write(&installed.pause_flag, "").unwrap();
        assert!(call(test(revision.clone())).is_err());
        fs::remove_file(&installed.pause_flag).unwrap();
        assert_eq!(call(test(revision)).unwrap()["job_id"], "fixture-job");
        assert!(
            call(Operation::PipelineTestStatus {
                job_id: "../other".into()
            })
            .is_err()
        );
        let result = call(Operation::PipelineTestStatus {
            job_id: "fixture-job".into(),
        })
        .unwrap();
        assert_eq!(result["status"], "completed");
        assert_eq!(result["outputs"][0]["filename"], "fixture.png");
        fixture.join().unwrap();
    }

    #[test]
    fn selects_only_the_requested_configured_asset_destination() {
        let data = tempfile::tempdir().unwrap();
        let (installed, _) = installation(data.path(), "http://127.0.0.1:9");
        let library = data.path().join("library-fixture");
        let backup = data.path().join("backup-fixture");
        fs::create_dir(&library).unwrap();
        fs::create_dir(&backup).unwrap();
        assert!(copy_destination(&installed, Destination::Library).is_err());
        asset_folders::save(
            data.path(),
            &AssetFolders {
                library: Some(library.clone()),
                backup: Some(backup.clone()),
            },
        )
        .unwrap();
        assert_eq!(
            copy_destination(&installed, Destination::Library).unwrap(),
            AssetFolders {
                library: Some(library),
                backup: None,
            }
        );
        assert_eq!(
            copy_destination(&installed, Destination::Backup).unwrap(),
            AssetFolders {
                library: None,
                backup: Some(backup),
            }
        );
    }

    #[test]
    fn rejects_agent_path_escape_and_untyped_builtin_options() {
        for file in [
            "../outside.png",
            "C:/windows.png",
            "http://example.invalid/file",
            "file.png [output]",
        ] {
            let graph =
                draft(&json!({"1":{"class_type":"LoadImage","inputs":{"image":file}}})).unwrap();
            assert!(workflow_editor::check_agent_test(&graph).is_err());
        }
        assert!(
            serde_json::from_value::<Operation>(json!({
                "operation": "save_builtin_pipeline_revision", "variant": "distilled",
                "options": {"source": "../outside"}
            }))
            .is_err()
        );
        for operation in ["inspect_staged_node_pack", "first_render_challenge"] {
            assert!(
                serde_json::from_value::<Operation>(json!({
                    "operation": operation, "path": "../outside"
                }))
                .is_err()
            );
        }
        assert!(
            serde_json::from_value::<Operation>(json!({
                "operation": "discard_staged_node_pack", "stage_id": "fixture", "path": "../outside"
            }))
            .is_err()
        );
    }
}
