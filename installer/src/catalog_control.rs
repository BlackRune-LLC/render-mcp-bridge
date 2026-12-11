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
    DownloadModel {
        repository: String,
        revision: String,
        filename: String,
        category: String,
    },
    DownloadModelPack {
        name: String,
    },
    RepairModelPack {
        name: String,
    },
    VerifyModelPack {
        name: String,
    },
    ListInstalledModels {
        offset: usize,
    },
    ModelPackStatus {
        transfer_id: Option<u64>,
    },
    CancelModelPack {
        transfer_id: u64,
    },
    PauseModelPack {
        transfer_id: u64,
    },
    ResumeModelPack {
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
    pack: String,
    catalog_pack: Option<&'static Pipeline>,
    license: String,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    file_progress: Arc<model_download::FileProgress>,
    result: Receiver<Result<Value, String>>,
    outcome: Option<Result<Value, String>>,
    action: PackAction,
    pause: bool,
    resumable: Arc<Mutex<TransferPlan>>,
    backend: String,
    model_root: PathBuf,
    destination: Option<PathBuf>,
}

#[derive(Default)]
struct TransferPlan {
    targets: Option<Vec<ModelTarget>>,
    verified: usize,
    installed: model_download::InstallOutcome,
}

struct Progress {
    phase: &'static str,
    bytes: u64,
    total: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PackAction {
    Download,
    Repair,
    Verify,
}

fn pack(name: &str) -> Result<&'static Pipeline, String> {
    DOWNLOAD_PIPELINES
        .iter()
        .find(|pack| pack.name == name)
        .ok_or_else(|| "Unknown catalog model pack. Use list_model_packs for exact names.".into())
}

impl Catalog {
    pub(crate) fn confirmation(
        &mut self,
        operation: Operation,
        installed: Installed,
        settings: Settings,
        wake: bool,
    ) -> Result<
        impl FnOnce(&AtomicBool) -> Result<crate::confirmation::Prompt, String> + Send + 'static,
        String,
    > {
        use Operation::*;
        self.update();
        let selected = model_library::load_destination(&installed.data_dir);
        let request = match operation {
            ResumeModelPack { transfer_id } => {
                let transfer = self.transfer.as_ref().filter(|transfer| {
                    transfer.id == transfer_id && transfer.data_dir == installed.data_dir
                        && transfer.pause
                        && matches!(&transfer.outcome, Some(Err(error)) if error == model_download::ABORTED)
                        && transfer.destination == selected
                        && transfer.backend == settings.comfy_url
                        && transfer.model_root == Path::new(&settings.comfy_root).join("models")
                }).ok_or("No matching paused model transfer for the current destination.")?;
                let plan = transfer
                    .resumable
                    .lock()
                    .map_err(|_| "The paused transfer plan is unavailable.")?;
                ModelRequest::Resume {
                    id: transfer_id,
                    name: transfer.pack.clone(),
                    license: transfer.license.clone(),
                    targets: plan
                        .targets
                        .clone()
                        .ok_or("The paused transfer has no approved file targets.")?,
                    repair: transfer.action == PackAction::Repair,
                }
            }
            DownloadModelPack { ref name } | RepairModelPack { ref name } => {
                let action = if matches!(operation, RepairModelPack { .. }) {
                    PackAction::Repair
                } else {
                    PackAction::Download
                };
                ModelRequest::Pack(pack(name)?, action)
            }
            DownloadModel {
                repository,
                revision,
                filename,
                category,
            } => ModelRequest::External(crate::external_model::Request::validate(
                repository, revision, filename, category,
            )?),
            _ => return Err("Unknown model confirmation action.".into()),
        };
        Ok(move |cancel: &AtomicBool| {
            if wake {
                wait_for_comfy(&installed, &settings, cancel)?;
            }
            request.prepare(installed, settings, selected, cancel)
        })
    }

    pub(crate) fn downloading(&self) -> bool {
        self.transfer
            .as_ref()
            .is_some_and(|transfer| transfer.outcome.is_none())
    }

    #[cfg(windows)]
    pub(crate) fn quit_progress(&self) -> Option<(String, u64, u64)> {
        let transfer = self.transfer.as_ref()?;
        if let Some(file) = transfer
            .file_progress
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
        {
            return Some(file);
        }
        let progress = transfer
            .progress
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        Some((transfer.pack.clone(), progress.bytes, progress.total))
    }

    pub(crate) fn cancel(&self) {
        if let Some(transfer) = &self.transfer {
            transfer.cancel.store(true, Ordering::Relaxed);
        }
    }

    #[cfg(windows)]
    pub(crate) fn pause_for_quit(&mut self) {
        self.update();
        if let Some(transfer) = &mut self.transfer {
            if transfer.action == PackAction::Verify {
                transfer.cancel.store(true, Ordering::Relaxed);
            } else {
                let _ = transfer.pause();
            }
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
        if !matches!(&transfer.outcome, Some(Err(error)) if error == model_download::ABORTED) {
            transfer.pause = false;
        }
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
                if let Some(transfer) = self.transfer.as_mut().filter(|transfer| {
                    transfer.id == transfer_id && transfer.data_dir == installed.data_dir
                }) {
                    transfer.pause = false;
                }
                self.status(&installed.data_dir, Some(transfer_id), true)
            }
            PauseModelPack { transfer_id } => self.pause(&installed.data_dir, transfer_id),
            ResumeModelPack { .. }
            | DownloadModelPack { .. }
            | RepairModelPack { .. }
            | DownloadModel { .. } => {
                Err("This action requires an answer in the desktop app.".into())
            }
            VerifyModelPack { ref name } => pack(name).and_then(|pack| {
                if desktop_transfer
                    || self.downloading()
                    || self
                        .transfer
                        .as_ref()
                        .is_some_and(|transfer| transfer.pause)
                {
                    return Err("A model transfer is already in progress.".into());
                }
                self.start(
                    Some(pack),
                    pack.name.into(),
                    pack.license.into(),
                    PackAction::Verify,
                    installed.clone(),
                    settings,
                    ctx,
                    None,
                    model_library::load_destination(&installed.data_dir),
                )
            }),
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

    fn pause(&mut self, data_dir: &Path, id: u64) -> Result<Value, String> {
        self.update();
        let transfer = self
            .transfer
            .as_mut()
            .filter(|transfer| transfer.data_dir == data_dir && transfer.id == id)
            .ok_or("Unknown model transfer ID.")?;
        transfer.pause()?;
        Ok(transfer.snapshot())
    }

    fn resume(
        &mut self,
        id: u64,
        installed: Installed,
        settings: Settings,
        desktop_transfer: bool,
        ctx: &egui::Context,
    ) -> Result<Value, String> {
        self.update();
        if desktop_transfer {
            return Err("Another model transfer is already in progress.".into());
        }
        let transfer = self
            .transfer
            .as_mut()
            .filter(|transfer| transfer.data_dir == installed.data_dir && transfer.id == id)
            .ok_or("Unknown model transfer ID.")?;
        if !transfer.pause
            || !matches!(&transfer.outcome, Some(Err(error)) if error == model_download::ABORTED)
        {
            return Err("Wait for the transfer to reach paused before resuming.".into());
        }
        if transfer.backend != settings.comfy_url
            || transfer.model_root != Path::new(&settings.comfy_root).join("models")
            || transfer.destination != model_library::load_destination(&installed.data_dir)
        {
            return Err("The active model destination or ComfyUI build changed.".into());
        }
        transfer.spawn(settings, ctx)?;
        Ok(transfer.snapshot())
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
        pack: Option<&'static Pipeline>,
        name: String,
        license: String,
        action: PackAction,
        installed: Installed,
        settings: Settings,
        ctx: &egui::Context,
        prepared: Option<TransferPlan>,
        destination: Option<PathBuf>,
    ) -> Result<Value, String> {
        let (_sender, result) = mpsc::channel();
        let mut transfer = Transfer {
            id: self
                .next_id
                .checked_add(1)
                .ok_or("No model transfer IDs remain.")?,
            data_dir: installed.data_dir.clone(),
            pack: name,
            catalog_pack: pack,
            license,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(Progress {
                phase: "scanning",
                bytes: 0,
                total: 0,
            })),
            file_progress: Arc::default(),
            result,
            outcome: None,
            action,
            pause: false,
            resumable: Arc::new(Mutex::new(prepared.unwrap_or_default())),
            backend: settings.comfy_url.clone(),
            model_root: Path::new(&settings.comfy_root).join("models"),
            destination,
        };
        transfer.spawn(settings, ctx)?;
        let reply = transfer.snapshot();
        self.next_id = transfer.id;
        self.transfer = Some(transfer);
        Ok(reply)
    }
}

impl Transfer {
    fn pause(&mut self) -> Result<(), String> {
        if self.pause {
            return Ok(());
        }
        if self.action == PackAction::Verify
            || self.outcome.is_some()
            || self.cancel.load(Ordering::Relaxed)
        {
            return Err("Only an active model download or repair can be paused.".into());
        }
        self.pause = true;
        self.cancel.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn spawn(&mut self, settings: Settings, ctx: &egui::Context) -> Result<(), String> {
        let (sender, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let progress = self.progress.clone();
        let file_progress = Arc::new(model_download::FileProgress::default());
        let worker_file = file_progress.clone();
        let data_dir = self.data_dir.clone();
        let resumable = self.resumable.clone();
        let destination = self.destination.clone();
        let action = self.action;
        let pack = self.catalog_pack;
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("agent-model-transfer".into())
            .spawn(move || {
                let mut plan = resumable.lock().unwrap();
                let result = transfer_pack(
                    pack,
                    action,
                    &data_dir,
                    &settings,
                    destination.as_deref(),
                    &worker_cancel,
                    &progress,
                    &mut plan,
                    Some(&worker_file),
                );
                let _ = sender.send(result);
                ctx.request_repaint();
            })
            .map_err(|_| "Could not start the model transfer.")?;
        self.cancel = cancel;
        self.file_progress = file_progress;
        self.result = result;
        self.outcome = None;
        self.pause = false;
        Ok(())
    }

    fn snapshot(&self) -> Value {
        let progress = self
            .progress
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (status, result, error) = match &self.outcome {
            Some(Ok(result)) => ("completed", Some(result), None),
            Some(Err(error)) if self.pause && error == model_download::ABORTED => {
                ("paused", None, None)
            }
            Some(Err(error)) if error == model_download::ABORTED => ("cancelled", None, None),
            Some(Err(error)) => ("failed", None, Some(error)),
            None if self.pause => ("pausing", None, None),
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

fn wait_for_comfy(
    installed: &Installed,
    settings: &Settings,
    cancel: &AtomicBool,
) -> Result<(), String> {
    use std::time::{Duration, Instant};

    let origin = crate::setup::validate_comfy_url(&settings.comfy_url)?;
    let agent = crate::setup::loopback_agent(Duration::from_secs(2));
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(model_download::ABORTED.into());
        }
        if installed.pause_flag.exists() {
            return Err(
                "Switch Render Bridge to Images mode before preparing a model transfer.".into(),
            );
        }
        if crate::setup::fetch_json(&agent, &origin, "/system_stats").is_some() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(
                "ComfyUI did not become ready. Check the selected build and try again.".into(),
            );
        }
        thread::sleep(Duration::from_millis(250));
    }
}

enum ModelRequest {
    Pack(&'static Pipeline, PackAction),
    External(crate::external_model::Request),
    Resume {
        id: u64,
        name: String,
        license: String,
        targets: Vec<ModelTarget>,
        repair: bool,
    },
}

impl ModelRequest {
    fn prepare(
        self,
        installed: Installed,
        settings: Settings,
        selected: Option<PathBuf>,
        cancel: &AtomicBool,
    ) -> Result<crate::confirmation::Prompt, String> {
        let (name, license, pack, action, resume, targets, verified) = match self {
            Self::Pack(pack, action) => {
                let (targets, _) = resolve_targets(
                    pack,
                    action,
                    &installed.data_dir,
                    &settings,
                    selected.as_deref(),
                    cancel,
                )?;
                let (targets, verified) = if action == PackAction::Repair {
                    let report = model_download::verify(&targets, cancel, |_, _| {})?;
                    (report.repair, report.verified)
                } else {
                    (targets, 0)
                };
                (
                    pack.name.into(),
                    pack.license.into(),
                    Some(pack),
                    action,
                    None,
                    targets,
                    verified,
                )
            }
            Self::External(request) => {
                let (name, license, target) = request.resolve(&settings, selected.as_deref())?;
                (
                    name,
                    license,
                    None,
                    PackAction::Download,
                    None,
                    vec![target],
                    0,
                )
            }
            Self::Resume {
                id,
                name,
                license,
                targets,
                repair,
            } => {
                let action = if repair {
                    PackAction::Repair
                } else {
                    PackAction::Download
                };
                (name, license, None, action, Some(id), targets, 0)
            }
        };
        let (title, button) = if resume.is_some() {
            ("Resume a model transfer?", "Resume")
        } else if action == PackAction::Repair {
            ("Repair a model pack?", "Repair")
        } else {
            ("Download a model?", "Download")
        };
        let mut facts = vec![
            ("Model".into(), name.clone()),
            ("Licence".into(), license.clone()),
        ];
        if let Some(id) = resume {
            facts.push(("Transfer".into(), id.to_string()));
        }
        if targets.is_empty() {
            facts.push(("Files".into(), "No files need to be transferred.".into()));
        }
        for target in &targets {
            facts.push(target.confirmation_facts()?);
        }
        Ok(crate::confirmation::Prompt {
            title,
            button,
            facts,
            warning: (action == PackAction::Repair)
                .then_some("Mismatched files will be replaced. Render Bridge keeps backups."),
            run: Box::new(move |app, ctx| {
                let (active, current) = app.active_control_installation()?;
                if app.worker.is_some()
                    || app.update_in_progress()
                    || active.data_dir != installed.data_dir
                    || current.comfy_url != settings.comfy_url
                    || current.comfy_root != settings.comfy_root
                    || model_library::load_destination(&active.data_dir) != selected
                {
                    return Err(
                        "The desktop installation or model destination changed. Ask again.".into(),
                    );
                }
                let desktop_transfer = app.model_manager.desktop_transfer_active();
                let catalog = &mut app.model_manager.catalog;
                let mut reply = if let Some(id) = resume {
                    catalog.resume(id, installed, settings, desktop_transfer, ctx)?
                } else {
                    if desktop_transfer
                        || catalog.downloading()
                        || catalog
                            .transfer
                            .as_ref()
                            .is_some_and(|transfer| transfer.pause)
                    {
                        return Err("A model transfer is already in progress.".into());
                    }
                    let plan = TransferPlan {
                        targets: Some(targets),
                        verified,
                        ..TransferPlan::default()
                    };
                    catalog.start(
                        pack,
                        name,
                        license,
                        action,
                        installed,
                        settings,
                        ctx,
                        Some(plan),
                        selected,
                    )?
                };
                reply["confirmation"] = json!("allowed");
                Ok(reply)
            }),
        })
    }
}

fn resolve_targets(
    pack: &Pipeline,
    action: PackAction,
    data_dir: &Path,
    settings: &Settings,
    selected: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<(Vec<ModelTarget>, Vec<&'static str>), String> {
    let inspected = model_library::inspect(&settings.comfy_url);
    if cancel.load(Ordering::Relaxed) {
        return Err(model_download::ABORTED.into());
    }
    let mut library = inspected?;
    library.require_registered_folders()?;
    if model_library::load_destination(data_dir).as_deref() != selected {
        return Err("The configured model destination changed.".into());
    }
    let root = Path::new(&settings.comfy_root).join("models");
    let mut targets = Vec::new();
    let mut missing = Vec::new();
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
        let path = if action != PackAction::Download {
            if !library.has(file) {
                missing.push(file.filename);
                continue;
            }
            library
                .installed_path(selected, &root, file)?
                .ok_or_else(|| {
                    format!("Could not locate {} in a registered folder.", file.filename)
                })?
        } else {
            if library.has(file) {
                continue;
            }
            library
                .destination(selected, &root, file)?
                .join(file.filename)
        };
        targets.push(ModelTarget::new(file.clone(), path));
    }
    Ok((targets, missing))
}

fn transfer_pack(
    pack: Option<&Pipeline>,
    action: PackAction,
    data_dir: &Path,
    settings: &Settings,
    selected: Option<&Path>,
    cancel: &AtomicBool,
    progress: &Mutex<Progress>,
    plan: &mut TransferPlan,
    file_progress: Option<&model_download::FileProgress>,
) -> Result<Value, String> {
    let update = |phase, bytes, total| {
        *progress.lock().unwrap_or_else(|error| error.into_inner()) = Progress {
            phase,
            bytes,
            total,
        };
    };
    if action == PackAction::Verify {
        let (targets, missing) = resolve_targets(
            pack.ok_or("The model verification plan is missing.")?,
            action,
            data_dir,
            settings,
            selected,
            cancel,
        )?;
        let report = model_download::verify(&targets, cancel, |done, total| {
            update("verifying", done, total)
        })?;
        return Ok(verification_summary(report, &missing));
    }
    let targets = plan
        .targets
        .as_deref()
        .ok_or("The approved model transfer plan is missing.")?;
    model_download::install_into(
        targets,
        cancel,
        |done, total| update("downloading", done, total),
        &mut plan.installed,
        file_progress,
    )?;
    Ok(
        json!({"files_saved": plan.installed.files, "files_verified": plan.verified, "backups_kept": plan.installed.backups.len()}),
    )
}

fn verification_summary(report: model_download::Verification, missing: &[&str]) -> Value {
    json!({
        "files_verified": report.verified,
        "missing": missing,
        "mismatched": report.repair.iter().filter_map(|target| {
            target.path.file_name().and_then(|name| name.to_str())
        }).collect::<Vec<_>>(),
    })
}

fn read_catalog(
    operation: Operation,
    installed: &Installed,
    settings: &Settings,
) -> Result<Value, String> {
    match operation {
        Operation::ListNodes { offset } => node_view::inventory_page(&settings.comfy_url, offset),
        Operation::ListInstalledModels { offset } => {
            let library = model_library::inspect(&settings.comfy_url)?;
            Ok(library.inventory_page(offset))
        }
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
    fn model_confirmation_preparation_waits_for_managed_backend_readiness() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let fixture = thread::spawn({
            let listener = listener.try_clone().unwrap();
            move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                assert!(request.starts_with("GET /system_stats "));
                loop {
                    request.clear();
                    if reader.read_line(&mut request).unwrap() == 0 || request == "\r\n" {
                        break;
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                )
                .unwrap();
            }
        });
        let settings = Settings {
            comfy_url: format!("http://{}", listener.local_addr().unwrap()),
            ..Settings::default()
        };
        let installed = Installed {
            data_dir: dir.path().into(),
            app_dir: dir.path().join("app"),
            token_path: dir.path().join("unused-fixture-credential"),
            pause_flag: dir.path().join("pause"),
            attach_only: false,
            mcp_url: "http://127.0.0.1:8191/mcp".into(),
            start_command: String::new(),
            warnings: Vec::new(),
        };
        wait_for_comfy(&installed, &settings, &AtomicBool::new(false)).unwrap();
        fixture.join().unwrap();
        std::fs::write(&installed.pause_flag, "fixture").unwrap();
        let error = wait_for_comfy(&installed, &settings, &AtomicBool::new(false)).unwrap_err();
        assert!(error.contains("Images mode"));
    }

    #[test]
    fn a_transfer_without_the_captured_target_plan_cannot_write() {
        let data = tempfile::tempdir().unwrap();
        let progress = Mutex::new(Progress {
            phase: "scanning",
            bytes: 0,
            total: 0,
        });
        let error = transfer_pack(
            Some(pack("Z-Image Turbo").unwrap()),
            PackAction::Download,
            data.path(),
            &Settings::default(),
            None,
            &AtomicBool::new(false),
            &progress,
            &mut TransferPlan::default(),
            None,
        )
        .unwrap_err();
        assert_eq!(error, "The approved model transfer plan is missing.");
        assert!(std::fs::read_dir(data.path()).unwrap().next().is_none());
    }

    #[test]
    fn verify_only_reports_missing_and_mismatched_without_writing() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        use std::time::{Duration, Instant};

        let data = tempfile::tempdir().unwrap();
        let model_folder = data.path().join("diffusion_models");
        std::fs::create_dir(&model_folder).unwrap();
        let pack = pack("Z-Image Turbo").unwrap();
        let model = &pack.files[0];
        let path = model_folder.join(model.filename);
        std::fs::write(&path, b"bad checksum fixture").unwrap();
        let responses = [
            (
                "/models",
                json!(["diffusion_models", "text_encoders", "vae"]),
            ),
            ("/models/diffusion_models", json!([model.filename])),
            ("/models/text_encoders", json!([])),
            ("/models/vae", json!([])),
            (
                "/internal/folder_paths",
                json!({"diffusion_models": [model_folder]}),
            ),
        ];
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let fixture = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            for (endpoint, response) in responses {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("{error}"),
                    }
                };
                // Windows can inherit non-blocking mode from the listener.
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = String::new();
                let mut reader = BufReader::new(&stream);
                reader.read_line(&mut request).unwrap();
                assert_eq!(request.split_whitespace().nth(1), Some(endpoint));
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                        break;
                    }
                }
                let body = response.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let progress = Mutex::new(Progress {
            phase: "scanning",
            bytes: 0,
            total: 0,
        });
        let result = transfer_pack(
            Some(pack),
            PackAction::Verify,
            data.path(),
            &Settings {
                comfy_root: data.path().to_string_lossy().into_owned(),
                comfy_url: format!("http://{address}"),
                ..Settings::default()
            },
            None,
            &AtomicBool::new(false),
            &progress,
            &mut TransferPlan::default(),
            None,
        )
        .unwrap();
        fixture.join().unwrap();
        assert_eq!(
            result,
            json!({
                "files_verified": 0,
                "missing": [pack.files[1].filename, pack.files[2].filename],
                "mismatched": [model.filename],
            })
        );
        assert_eq!(progress.lock().unwrap().phase, "verifying");
        assert_eq!(std::fs::read(&path).unwrap(), b"bad checksum fixture");
        assert_eq!(std::fs::read_dir(&model_folder).unwrap().count(), 1);
    }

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
                pack: "Z-Image Turbo".into(),
                catalog_pack: Some(pack("Z-Image Turbo").unwrap()),
                license: String::new(),
                cancel: Arc::new(AtomicBool::new(false)),
                file_progress: Arc::default(),
                progress: Arc::new(Mutex::new(Progress {
                    phase: "downloading",
                    bytes: 5,
                    total: 10,
                })),
                result,
                outcome: None,
                action: PackAction::Download,
                pause: false,
                resumable: Arc::default(),
                backend: String::new(),
                model_root: PathBuf::new(),
                destination: None,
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

    #[test]
    fn resumes_the_same_paused_transfer_with_its_original_plan() {
        let dir = tempfile::tempdir().unwrap();
        let installed = Installed {
            data_dir: dir.path().to_owned(),
            app_dir: dir.path().join("app"),
            token_path: dir.path().join("token"),
            pause_flag: dir.path().join("pause"),
            attach_only: false,
            mcp_url: "http://127.0.0.1:8191/mcp".into(),
            start_command: String::new(),
            warnings: Vec::new(),
        };
        let settings = Settings {
            comfy_root: dir.path().display().to_string(),
            comfy_url: "http://127.0.0.1:9".into(),
            ..Settings::default()
        };
        let (sender, result) = mpsc::channel();
        let mut catalog = Catalog {
            next_id: 1,
            transfer: Some(Transfer {
                id: 1,
                data_dir: installed.data_dir.clone(),
                pack: "Z-Image Turbo".into(),
                catalog_pack: Some(pack("Z-Image Turbo").unwrap()),
                license: String::new(),
                cancel: Arc::default(),
                file_progress: Arc::default(),
                progress: Arc::new(Mutex::new(Progress {
                    phase: "downloading",
                    bytes: 42,
                    total: 100,
                })),
                result,
                outcome: None,
                action: PackAction::Download,
                pause: false,
                resumable: Arc::new(Mutex::new(TransferPlan {
                    targets: Some(Vec::new()),
                    verified: 2,
                    ..TransferPlan::default()
                })),
                backend: settings.comfy_url.clone(),
                model_root: dir.path().join("models"),
                destination: None,
            }),
            ..Catalog::default()
        };
        let ctx = egui::Context::default();
        assert!(catalog.pause(dir.path(), 2).is_err());
        #[cfg(windows)]
        {
            catalog.pause_for_quit();
            assert_eq!(
                catalog.status(dir.path(), Some(1), false).unwrap()["status"],
                "pausing"
            );
        }
        assert_eq!(catalog.pause(dir.path(), 1).unwrap()["status"], "pausing");
        assert!(
            catalog
                .resume(1, installed.clone(), settings.clone(), false, &ctx)
                .is_err()
        );
        sender.send(Err(model_download::ABORTED.into())).unwrap();
        assert!(catalog.update());
        assert_eq!(
            catalog.status(dir.path(), Some(1), false).unwrap()["status"],
            "paused"
        );
        let mut changed = settings.clone();
        changed.comfy_root.push_str("-other");
        assert!(
            catalog
                .resume(1, installed.clone(), changed, false, &ctx)
                .is_err()
        );
        let reply = catalog.resume(1, installed, settings, false, &ctx).unwrap();
        assert_eq!(reply["transfer_id"], 1);
        let transfer = catalog.transfer.unwrap();
        let result = transfer
            .result
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(result["files_verified"], 2);
    }
}
