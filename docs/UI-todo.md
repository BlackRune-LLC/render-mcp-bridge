# Render Bridge UI checklist

## Goal

Bring the approved Render Bridge concept to the installer, tray, desktop workspace, and utility dialogs.

## Design

Keep Jobs compact for use from the tray, with room to show the queue beside current work when the window is resized. Use a larger resizable workspace for Models, Pipelines, Nodes, and Connect. The built-in Dark and Light palettes use graphite and neutral surfaces with amber selection and primary actions. System mode follows Windows appearance when selected.

Model files, pipeline revisions, theme palettes, and node packages are separate resources. A pipeline revision can reference files and node types. A new render can use the copied options from a revision and running jobs keep their original inputs. Theme plugins are local JSON palettes with a versioned schema. They contain colors and a name and run no code.

## First implementation

- [x] **Theme system.** Centralize semantic color roles in `installer/src/theme.rs`. Validate a bounded, versioned JSON palette with optional dark and light overrides. Save it atomically per installation and expose import, color editing, export, and reset in Windows Settings. Keep automatic theme switching and legible action labels. Test local import, malformed palettes, reset, and system appearance.
- [x] **Models.** Rework `installer/src/model_ui.rs` into Installed, Packs, and Downloads with search and category filters where relevant. Reuse the existing download engine, registered storage locations, digest validation, and explicit repair. Keep downloads visible as users switch browsing tabs.
- [x] **Pipelines.** Add a workspace with a Wan Animate 2 graph, selectable nodes, and a swap inspector. Review Distilled and Full quality as known variants of this pipeline. Show weight, LoRA, and sampler changes while keeping shared encoders and the VAE visible. Check dependencies against the selected ComfyUI build. Save a validated local revision and copy its agent arguments.
- [x] **Nodes.** Add a searchable inventory using the selected ComfyUI build's node descriptions. Group known built-in and custom nodes. Show unreported origins separately. Keep inventory inspection read-only and surface source or version only if the build reports it.

The first implementation passed the Windows release build, 115 Rust tests, and 60 Python tests. The Windows tests used local fixtures, including the loader metadata for a backend without a model inventory route.

## Full app concept

- [x] **Workflow editing and node management.** Import and export ComfyUI API workflows. Map loaded model slots and graph ports, validate compatible alternatives, show dependency changes and required downloads, and add undo and a user-initiated test run. Let users inspect custom node sources and versions before approving an install. Keep existing saved workflows and submitted jobs stable.
- [x] **Jobs and Connect.** Apply the new navigation and compact queue presentation to the existing panel. Verify live stage progress, start and stop controls, Gaming Mode, agent setup, token rotation, and a signed first-render receipt.
- [x] **Settings and utilities.** Give Appearance, Storage, Advanced, and Diagnostics clear navigation. Apply the same styles to the tray menu, update and repair paths, uninstall, and confirmation dialogs. Keep file pickers and captions usable at small window sizes and high display scaling.
- [x] **Installer.** Carry the same palette and navigation through Prerequisites, ComfyUI, Models, Install, and Connect. Verify fresh install and in-place upgrade with the optional model downloads, tray handoff, and agent connection.
- [x] **Workspace visuals.** Align Models Installed, Packs, and Downloads, the built-in pipeline graph and swap panel, and the node inventory and details with the approved boards.
- [x] **Acceptance.** Run the Windows Rust and Python suites. Capture Dark and Light views of each screen at normal and high scaling. Exercise theme import and reset, downloads, node inventory, a pipeline revision, and restart persistence from a disposable installation.

## Verification results

The final Windows release build passed 134 Rust tests, 73 Python tests, and the Python dependency check. A fresh offline installation and an in-place upgrade used real Python environments made from cached wheels and an isolated ComfyUI fixture. Authenticated MCP and folder verification passed before and after the upgrade. The upgrade preserved the settings, listener port, and private token.

The native visual sweep captured 24 views in both themes at 100% and 125% UI scale. It used an isolated desktop and a loopback fixture for queue progress, model and node data, and the signed first-render sample. Tests exercised the download engine, theme plugins, workflow revisions, and safe resume without downloading full model packs or running a GPU render.

The Windows workflow and node milestone passed 131 Rust tests and 72 Python tests. Native Dark and Light captures at 125% covered Models, built-in pipelines, the workflow editor, node inventory, and pack management with local fixture data. Workflow submission and pack management tests used isolated fixtures.

Desktop and terminal setup now accept a reusable settings JSON file. Existing saved values take precedence per field. Setup aborts before activation if the selected saved configuration changes while preparing the runtime.

## Concept fidelity pass

The second visual pass uses larger headings, black workspaces, dark teal panels, and purple selection. It adds illustrated model packs, a wider pipeline graph and swap inspector, grouped node inventory, and a compact Jobs footer. Setup and Settings adopt the same navigation and visual hierarchy. Jobs shows queue data from the selected server, and Connect shows a first-render receipt after verification.

The Windows release build passed 137 Rust tests. Dark and Light native captures at 125% Windows scaling used an isolated installation and local fixture data. At the default window sizes, the Jobs controls and two queued items fit, pipeline labels stay within their nodes, Setup displays the model license and download action, and the Nodes list and source details are legible. The Workflow test action is visible in its toolbar.

## Review corrections

The Jobs header remains usable at the minimum window width and labels progress for the current node. Models shows the license and resolved folders before downloading. Pipeline revision actions stay above the graph, and input wires reach Animate without crossing the motion model. Setup distinguishes a verified first render from a pending one, exposes Python detection after a manual install, and labels uninstall separately from its repair instructions. Cancelling an update stops the download worker and discards its staged installer.

Repeated native checks at 125% Windows scaling covered Dark and Light on an isolated desktop with fixture data. The 408 × 360 Jobs minimum fits its controls and both queued rows, while 480 × 365 remains the default. The checks also covered exact selectable model destinations, the setup prerequisite and receipt states, the Pipeline toolbar and connections, and the updater cancellation dialog.

## Verification boundaries

Confirm missing and unknown resources separately when the backend is offline or returns incomplete data. Display current state after a backend switch and discard results from an earlier backend. Invalid theme files leave the previous appearance active. Keep theme files and saved revisions independent of the server token and user settings. Verify agent-facing pipeline arguments against the shipped tool schema.

To capture the Jobs window on Windows, run `cargo test --locked --manifest-path installer/Cargo.toml --no-run`. Pass the test executable Cargo prints to `pwsh -File tools/capture-jobs.ps1 -TestBinary <test-executable> -Out <new-output-directory>`. The script renders the running, empty, and error fixtures at 480 × 365 and 1000 × 680 logical pixels in both themes on a private desktop.

## Handoff

Keep concept work on the local UI branch until the owner requests the private repository handoff. The UI checklist is complete for the Windows review. The private branch transfer is a separate handoff.
