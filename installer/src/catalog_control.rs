//! Catalog operations exposed through the authenticated desktop control channel.
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
use std::thread::{self, JoinHandle};

use eframe::egui;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    host_control::Reply,
    model_download::{self, Target as ModelTarget},
    model_library,
    models::{DOWNLOAD_PIPELINES, Pipeline},
    node_packages, node_view, pipeline,
    setup::{Installed, Settings},
};

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    ListNodes {
        offset: usize,
    },
    ListNodePacks,
    ListModelPacks,
    DownloadModelPack {
        name: String,
    },
    RepairModelPack {
        name: String,
    },
    ModelPackStatus {
        transfer_id: Option<u64>,
    },
    CancelModelPack {
        transfer_id: u64,
    },
    ListPipelines,
    ExportPipeline {
        name: String,
        builtin: bool,
        revision: Option<u32>,
    },
}

#[derive(Default)]
pub(crate) struct Catalog {
    reader: Option<JoinHandle<()>>,
    transfer: Option<Transfer>,
    next_id: u64,
}

struct Transfer {
    id: u64,
    data_dir: PathBuf,
    pack: &'static str,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    result: Receiver<Result<Value, String>>,
    outcome: Option<Result<Value, String>>,
}

struct Progress {
    phase: &'static str,
    bytes: u64,
    total: u64,
}

fn pack(name: &str) -> Result<&'static Pipeline, String> {
    DOWNLOAD_PIPELINES
        .iter()
        .find(|pack| pack.name == name)
        .ok_or_else(|| "Unknown catalog model pack. Use list_model_packs for exact names.".into())
}

impl Catalog {
    pub(crate) fn downloading(&self) -> bool {
        self.transfer
            .as_ref()
            .is_some_and(|transfer| transfer.outcome.is_none())
    }

    pub(crate) fn cancel(&self) {
        if let Some(transfer) = &self.transfer {
            transfer.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn update(&mut self) -> bool {
        let Some(transfer) = self
            .transfer
            .as_mut()
            .filter(|transfer| transfer.outcome.is_none())
        else {
            return false;
        };
        transfer.outcome = match transfer.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                Some(Err("Model transfer stopped unexpectedly.".into()))
            }
        };
        true
    }

    pub(crate) fn handle(
        &mut self,
        operation: Operation,
        installed: Installed,
        settings: Settings,
        desktop_transfer: bool,
        ctx: &egui::Context,
        reply: Reply,
    ) {
        use Operation::*;
        let result = match operation {
            ListModelPacks => Ok(json!({"packs": DOWNLOAD_PIPELINES.iter().map(|pack| json!({
                "name": pack.name, "description": pack.description, "license": pack.license,
                "files": pack.files.iter().map(|file| json!({
                    "name": file.filename, "folder": file.folder, "bytes": file.size
                })).collect::<Vec<_>>()
            })).collect::<Vec<_>>() })),
            ModelPackStatus { transfer_id } => self.status(&installed.data_dir, transfer_id, false),
            CancelModelPack { transfer_id } => {
                self.status(&installed.data_dir, Some(transfer_id), true)
            }
            DownloadModelPack { ref name } | RepairModelPack { ref name } => {
                pack(name).and_then(|pack| {
                    if desktop_transfer || self.downloading() {
                        return Err("A model transfer is already in progress.".into());
                    }
                    self.start(
                        pack,
                        matches!(operation, RepairModelPack { .. }),
                        installed,
                        settings,
                        ctx,
                    )
                })
            }
            read => {
                if self
                    .reader
                    .as_ref()
                    .is_some_and(|worker| !worker.is_finished())
                {
                    reply.send(Err(
                        "The desktop app is reading another inventory. Try again shortly.".into(),
                    ));
                    return;
                }
                self.reader = thread::Builder::new()
                    .name("read-render-bridge-catalog".into())
                    .spawn(move || reply.send(read_catalog(read, &installed, &settings)))
                    .ok();
                return;
            }
        };
        reply.send(result);
    }

    fn status(&self, data_dir: &Path, id: Option<u64>, cancel: bool) -> Result<Value, String> {
        let transfer = self.transfer.as_ref().filter(|transfer| {
            transfer.data_dir == data_dir && id.is_none_or(|id| id == transfer.id)
        });
        if let Some(transfer) = transfer {
            if cancel && transfer.outcome.is_none() {
                transfer.cancel.store(true, Ordering::Relaxed);
            }
            Ok(transfer.snapshot())
        } else if id.is_some() {
            Err("Unknown model transfer ID.".into())
        } else {
            Ok(json!({ "status": "idle" }))
        }
    }

    fn start(
        &mut self,
        pack: &'static Pipeline,
        repair: bool,
        installed: Installed,
        settings: Settings,
        ctx: &egui::Context,
    ) -> Result<Value, String> {
        let (sender, result) = mpsc::channel();
        let transfer = Transfer {
            id: self
                .next_id
                .checked_add(1)
                .ok_or("No model transfer IDs remain.")?,
            data_dir: installed.data_dir.clone(),
            pack: pack.name,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(Progress {
                phase: "scanning",
                bytes: 0,
                total: 0,
            })),
            result,
            outcome: None,
        };
        let cancel = transfer.cancel.clone();
        let progress = transfer.progress.clone();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("agent-model-transfer".into())
            .spawn(move || {
                let _ = sender.send(transfer_pack(
                    pack,
                    repair,
                    &installed.data_dir,
                    &settings,
                    &cancel,
                    &progress,
                ));
                ctx.request_repaint();
            })
            .map_err(|_| "Could not start the model transfer.")?;
        let reply = transfer.snapshot();
        self.next_id = transfer.id;
        self.transfer = Some(transfer);
        Ok(reply)
    }
}

impl Transfer {
    fn snapshot(&self) -> Value {
        let progress = self
            .progress
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (status, result, error) = match &self.outcome {
            Some(Ok(result)) => ("completed", Some(result), None),
            Some(Err(error)) if error == model_download::ABORTED => ("cancelled", None, None),
            Some(Err(error)) => ("failed", None, Some(error)),
            None if self.cancel.load(Ordering::Relaxed) => ("cancelling", None, None),
            None => ("running", None, None),
        };
        json!({
            "transfer_id": self.id, "name": self.pack, "status": status,
            "phase": progress.phase, "bytes_done": progress.bytes, "bytes_total": progress.total,
            "result": result, "message": error
        })
    }
}

fn transfer_pack(
    pack: &Pipeline,
    repair: bool,
    data_dir: &Path,
    settings: &Settings,
    cancel: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Result<Value, String> {
    let inspected = model_library::inspect(&settings.comfy_url);
    if cancel.load(Ordering::Relaxed) {
        return Err(model_download::ABORTED.into());
    }
    let mut library = inspected?;
    library.require_registered_folders()?;
    let selected = model_library::load_destination(data_dir);
    let root = Path::new(&settings.comfy_root).join("models");
    let mut targets = Vec::new();
    for file in pack.files {
        if cancel.load(Ordering::Relaxed) {
            return Err(model_download::ABORTED.into());
        }
        if !library.reports_category(file) {
            return Err(format!(
                "ComfyUI did not report the model category for {}.",
                file.filename
            ));
        }
        let path = if repair {
            if !library.has(file) {
                continue;
            }
            library
                .installed_path(selected.as_deref(), &root, file)?
                .ok_or_else(|| {
                    format!("Could not locate {} in a registered folder.", file.filename)
                })?
        } else {
            if library.has(file) {
                continue;
            }
            library
                .destination(selected.as_deref(), &root, file)?
                .join(file.filename)
        };
        targets.push(ModelTarget::new(file.clone(), path));
    }
    let update = |phase, bytes, total| {
        *progress.lock().unwrap_or_else(|error| error.into_inner()) = Progress {
            phase,
            bytes,
            total,
        };
    };
    let mut verified = 0;
    if repair {
        let report = model_download::verify(&targets, cancel, |done, total| {
            update("verifying", done, total)
        })?;
        verified = report.verified;
        targets = report.repair;
    }
    let result = model_download::install(&targets, cancel, |done, total| {
        update("downloading", done, total)
    })?;
    Ok(
        json!({"files_saved": result.files, "files_verified": verified, "backups_kept": result.backups.len()}),
    )
}

fn read_catalog(
    operation: Operation,
    installed: &Installed,
    settings: &Settings,
) -> Result<Value, String> {
    match operation {
        Operation::ListNodes { offset } => node_view::inventory_page(&settings.comfy_url, offset),
        Operation::ListNodePacks => {
            let target = node_packages::Target::from_installation(&settings.comfy_url, installed)?;
            let packs: Vec<_> = target.inventory()?.iter().map(|pack| json!({
                "repository": pack.source.repository(), "commit": pack.source.commit, "enabled": pack.enabled
            })).collect();
            Ok(json!({ "packs": packs }))
        }
        Operation::ListPipelines => {
            let saved: Vec<_> = pipeline::catalog(&installed.data_dir)?
                .into_iter()
                .map(|entry| entry.name)
                .collect();
            let revisions = pipeline::load(&installed.data_dir)?;
            Ok(json!({"saved": saved, "builtins": [{
                "name": "Wan Animate 2", "revisions": revisions
            }]}))
        }
        Operation::ExportPipeline {
            name,
            builtin,
            revision,
        } => export(&installed.data_dir, &name, builtin, revision),
        _ => Err("Unknown catalog read operation.".into()),
    }
}

fn export(
    data_dir: &Path,
    name: &str,
    builtin: bool,
    revision: Option<u32>,
) -> Result<Value, String> {
    if builtin {
        if name != "Wan Animate 2" {
            return Err("Unknown built-in pipeline.".into());
        }
        let history = pipeline::load(data_dir)?;
        let selected = match revision {
            Some(number) => Some(
                history
                    .iter()
                    .find(|entry| entry.number == number)
                    .ok_or("Unknown built-in pipeline revision.")?,
            ),
            None => history.last(),
        };
        let variant = selected.map_or_else(pipeline::Variant::default, |entry| entry.variant);
        let options = selected.map_or_else(pipeline::RunOptions::default, |entry| entry.options);
        let arguments: Value = serde_json::from_str(&variant.agent_args(options))
            .map_err(|_| "Could not export the built-in pipeline.")?;
        return Ok(json!({"name": name, "tool": "animate_from_clip", "arguments": arguments}));
    }
    if revision.is_some() {
        return Err("Only built-in pipelines have numbered revisions.".into());
    }
    let (graph, _) = pipeline::open_saved(data_dir, name)?;
    let workflow: Value = serde_json::from_str(&graph.api_json()?)
        .map_err(|_| "Could not export the saved pipeline.")?;
    Ok(json!({"name": name, "workflow": workflow}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_only_catalog_names_and_saved_workflow_json() {
        let temp = tempfile::tempdir().unwrap();
        assert!(pack("Z-Image Turbo").is_ok());
        for name in [
            "../Z-Image Turbo",
            r"C:\Models",
            "https://example.test/model",
        ] {
            assert!(pack(name).is_err());
            assert!(export(temp.path(), name, false, None).is_err());
        }
        let workflow = json!({"1": {"class_type": "FixtureNode", "inputs": {"value": 3}}});
        let mut graph = crate::workflow_editor::WorkflowEditor::default();
        graph.import_json(workflow.to_string().as_bytes()).unwrap();
        pipeline::save_new(temp.path(), "Fixture", &graph).unwrap();
        assert_eq!(
            export(temp.path(), "Fixture", false, None).unwrap()["workflow"],
            workflow
        );
        let number = pipeline::append(
            temp.path(),
            pipeline::Variant::FullQuality,
            pipeline::RunOptions::default(),
        )
        .unwrap();
        let built_in = export(temp.path(), "Wan Animate 2", true, Some(number)).unwrap();
        assert_eq!(built_in["tool"], "animate_from_clip");
        assert_eq!(built_in["arguments"]["quality"], true);
        assert!(export(temp.path(), "Wan Animate 2", true, Some(number + 1)).is_err());
    }

    #[test]
    fn cancels_only_the_matching_transfer_and_reports_the_worker_outcome() {
        let (sender, result) = mpsc::channel();
        let data_dir = PathBuf::from("fixture");
        let mut catalog = Catalog {
            transfer: Some(Transfer {
                id: 1,
                data_dir: data_dir.clone(),
                pack: "Z-Image Turbo",
                cancel: Arc::new(AtomicBool::new(false)),
                progress: Arc::new(Mutex::new(Progress {
                    phase: "downloading",
                    bytes: 5,
                    total: 10,
                })),
                result,
                outcome: None,
            }),
            ..Catalog::default()
        };
        assert!(catalog.status(&data_dir, Some(2), true).is_err());
        assert!(catalog.status(Path::new("other"), Some(1), true).is_err());
        assert_eq!(
            catalog.status(&data_dir, None, false).unwrap()["status"],
            "running"
        );
        assert_eq!(
            catalog.status(&data_dir, Some(1), true).unwrap()["status"],
            "cancelling"
        );
        assert!(catalog.downloading());
        sender.send(Err(model_download::ABORTED.into())).unwrap();
        assert!(catalog.update());
        assert_eq!(
            catalog.status(&data_dir, Some(1), false).unwrap()["status"],
            "cancelled"
        );
        assert!(!catalog.downloading());
    }
}
