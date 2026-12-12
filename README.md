# Render Bridge

A self-hosted image MCP server that lets your agents do the work in ComfyUI. Your agent can pick a preset, run a workflow, track the queue, and return the result as a signed download link. ComfyUI runs the pipeline on your own machine. Render Bridge is an independent integration by BlackRune LLC.

Render Bridge runs locally and sends no telemetry or crash reports to BlackRune. [Privacy and network use](PRIVACY.md)

[Outgoing network calls](#outgoing-network-calls) · [Release notes](CHANGELOG.md) · [Support](#support)

Agents on the render host can also list, describe, and call MCP tools with the installed app's [local command line](docs/connections.md#use-the-local-command-line).

[Download for Windows x64 (unsigned)](https://github.com/BlackRune-LLC/render-mcp-bridge/releases/latest/download/RenderBridgeSetup.exe) · [Install from source](#install-from-source) · [Ask your agent to set it up](#ask-your-agent-to-set-it-up) · [Windows control panel](#windows-control-panel) · [Connect an MCP client](#connect-an-mcp-client) · [Set up your first pipeline](docs/pipelines.md#recommended-first-pipeline)

## Why Render Bridge

ComfyUI gives you the visual workflow editor and runs models. Comfy Desktop helps you install and manage ComfyUI instances. Render Bridge lets your agents send rendering jobs to a machine running ComfyUI, either locally or over a trusted private connection.

- **Hand a job to an agent.** Give it a prompt, image, or workflow. It can pick an installed preset, submit a background job, check progress, and retrieve the result.
- **Move files between the agent and the render host.** Signed upload and download links move inputs and outputs. Project context and asset history stay on the host.
- **Keep control of the GPU.** Gaming Mode pauses new Render Bridge jobs and can request a model unload when ComfyUI is idle. Local LLM Mode does the same for language models you run on this computer, and Render Bridge can ask Ollama and LM Studio to unload theirs before an image job.

Comfy Org also offers agent tools through Comfy MCP. Render Bridge focuses on a self-hosted HTTP endpoint with bearer-token authentication, signed file transfers, project records, and Gaming Mode. [Official Comfy MCP](https://github.com/Comfy-Org/comfy-mcp)

## Install and run

Start here if Python, ComfyUI, and your agent client are all new to this machine. Render Bridge needs a full Python 3.11 or newer installation with virtual environment support, plus a local ComfyUI build on the same computer. Its standard setup runs without Docker. Allow internet access for the installers, Python packages, and any model weights you choose.

### First-time prerequisites

#### 1. Install Python for Render Bridge

Comfy Desktop and ComfyUI Portable manage Python for their own builds. Install a full Python distribution for Render Bridge so it can create its own virtual environment.

- **Windows.** If the wizard offers **Install Python with WinGet**, review its request to install Python for all users. Select **Request administrator approval** and follow the Windows prompts. WinGet selects the latest available Python 3.13 package from Microsoft's official feed. To install it yourself, choose **Get Python for Windows** or download the [official Python install manager](https://www.python.org/downloads/windows/). Run its installer, then open PowerShell and run `py install 3.13`. Open a fresh PowerShell window and check `py -3 --version` and `py -3 -c "import venv, ensurepip"`. [Using Python on Windows](https://docs.python.org/3/using/windows.html) · [WinGet install command](https://learn.microsoft.com/en-us/windows/package-manager/winget/install)
- **macOS.** Run the signed universal2 `.pkg` from the [Python macOS downloads page](https://www.python.org/downloads/macos/). Open a fresh Terminal window and check `python3 --version` and `python3 -c "import venv, ensurepip"`. [Using Python on macOS](https://docs.python.org/3/using/mac.html)
- **Linux.** Use your distribution's packages for Python and virtual environments. On Debian or Ubuntu, run `sudo apt update` and `sudo apt install python3 python3-venv`. Check `python3 --version` and `python3 -c "import venv, ensurepip"`. If the default Python is older than 3.11, look for a newer version and its matching `venv` package from your distribution, such as `python3.13` and `python3.13-venv`. Install them alongside the default Python and select the newer interpreter in the wizard. [Debian's virtual environment package](https://packages.debian.org/bookworm/python3-venv) · [Using Python on Linux](https://docs.python.org/3/using/unix.html)

#### 2. Install and start ComfyUI

Get [Comfy Desktop from Comfy Org](https://comfy.org/download), complete its first-run setup to install a **local build**, and wait for it to start. Check the hardware and free disk space shown in its setup screen. Comfy Desktop offers Windows x64, Windows ARM64 with NVIDIA, Apple silicon macOS, and Linux x64 installers. [Comfy Desktop setup](https://docs.comfy.org/installation/desktop/overview)

Use [ComfyUI Portable for Windows](https://docs.comfy.org/installation/comfyui_portable_windows) if you prefer a portable installation, or use [ComfyUI's manual setup](https://docs.comfy.org/installation/manual_install) for hardware or platforms that need another path. Follow ComfyUI's upstream instructions for your GPU, drivers, and launch command. Keep the local build running while using Render Bridge.

#### 3. Choose your agent client and first pipeline

Choose a client with authenticated Streamable HTTP support on the device where your agent will run. The connection guide includes Claude Code, Codex, VS Code Copilot, OpenCode, Gemini CLI, and Google Antigravity. Complete any client sign-in in its own app or terminal. You can set up the Bridge and check its connection before downloading models. Before your first render, choose a starter pipeline and download its listed weights. [Client setup](docs/connections.md) · [Starter pipelines](docs/pipelines.md#recommended-first-pipeline) · [Accounts for gated models and hosted nodes](docs/pipelines.md#accounts-and-credentials)

### Desktop installer

[Download Render Bridge Setup for Windows x64](https://github.com/BlackRune-LLC/render-mcp-bridge/releases/latest/download/RenderBridgeSetup.exe). The executable is unsigned. Verify it against the published SHA-256 before opening setup. [Release notes, checksum, and third-party notices](https://github.com/BlackRune-LLC/render-mcp-bridge/releases/latest)

If you are using v0.1.0, complete the prerequisites before opening its original wizard. If that version reports a missing Visual C++ runtime, install the [x64 Redistributable from Microsoft](https://aka.ms/vc14/vc_redist.x64.exe). The steps below describe the current wizard.

1. Open the wizard. On **Prerequisites**, check Python or follow the official download links. After installing Python, choose **Check Python again**. If it still isn't detected, use **Select Python executable** or reopen the wizard so it sees your updated PATH. Install and start a local ComfyUI build, then continue. On the **ComfyUI** screen, choose your build if several are detected. If its paths cannot be confirmed from its launch settings, copy the port from the build's **Overview** and its input and output locations from **Folders**. [Comfy Desktop build settings](https://docs.comfy.org/installation/desktop/usage/instance-management)
2. Select **Check ComfyUI**. The wizard compares reported folders and checks starter model files. If the API cannot report absolute paths, as with a typical Windows portable launch, browse to the inner `ComfyUI` folder. Setup checks whether ComfyUI can read a temporary marker in each selected folder and removes the markers afterward. Open **Separate input and output folders** when your build uses different locations. If the wizard still cannot confirm the pairing, verify the paths manually or explicitly continue offline.
3. On **Models**, choose a pack and select **Download missing files**. Setup shows the download size and model folder, then refreshes the active library. You can also download packs later. On **Install**, choose the Render Bridge installation folder and select **Install Render Bridge** to set up its runtime. If an update fails or is cancelled, the previous runtime stays usable with the same token. On Windows, setup installs one program called `RenderBridge.exe`. The setup download is removed after a successful finish. If you cancel or setup fails, you can run the same download again. Select **Create a Gaming Mode shortcut** if you want one. [Download models](docs/pipelines.md#download-models-in-render-bridge)
4. On **Connect**, select **Start & Verify**, then **Copy agent setup prompt**. Paste it into the agent you want to connect. If it needs to reload its configuration, open a fresh client session. After downloading the starter pack, use **First render** to try a test from your agent. On Windows, choose **Finish and keep running** to close setup and leave the installed panel in charge of your server. **Open Render Bridge now**, next to it and on by default, opens the Render Bridge app as setup closes, or brings it forward if it is already running. [Connect an MCP client](#connect-an-mcp-client)

**Start & Verify** checks the authenticated MCP connection, the selected ComfyUI build, and saved settings for selected Claude Code or Codex clients. Enter your named Codex profile if you use one. After downloading the first model pack, verify that your agent can call the tools and retrieve an output.

For a first-render test in setup, copy **First render**'s test prompt into the connected agent. After the test, paste only its signed PNG link into **Verify test PNG**. Setup checks that the file came from this installation and opens as a 512 × 512 PNG.

Use **Open existing setup** on **Prerequisites** to return to **Connect**. If you installed in a custom location, use **Browse for an installation** and select its Render Bridge installation folder. To upgrade a v0.1.0 installation, go through **Install Render Bridge** again with the same user data directory and ComfyUI build. The installer prepares the updated runtime and keeps your existing token. Open **ComfyUI Jobs** from **ComfyUI** or **Connect** to check the selected build's queue inside the wizard.

When you open a saved installation in the Render Bridge panel, it checks the configured local ComfyUI port and starts a supported build if that port is free. On Windows, closing the panel hides it in the tray. Use **Exit** from the tray to quit the app.

On Windows, quitting stops the server process trees the window started. A busy queue, an unavailable queue, or an active model download opens a quit prompt first. On macOS, a busy or unavailable queue keeps the server processes running.

To keep the Bridge running after closing setup, use **Shutdown and terminal commands** to copy the start command. Press **Ctrl+C** in that terminal when you want to stop it.

#### Windows control panel

In the installer built from current source, choose **Open Render Bridge** on **Connect** to launch the compact panel. It also has a per-user **Render Bridge** entry in the Windows Start menu. **Settings** opens in a separate resizable window. Dark is the default. Choose **Light**, **Dark**, or **System** to follow Windows appearance.

- **Jobs** shows running and queued jobs for the local ComfyUI address selected in setup. When ComfyUI sends progress for a running stage, the panel shows its step count and percentage.
- **Models** has **Installed**, **Packs**, and **Downloads**. Search the installed library or choose a pack and review its size and destination. Render Bridge refreshes the list after a download. [Download models](docs/pipelines.md#download-models-in-render-bridge)
- **Pipelines** compares Wan Animate 2 variants and lets you add, edit, and save named ComfyUI API workflows. Select an installed model and choose **Use in pipeline** to see compatible loader slots. Copy the graph for your agent, export it, or queue a local test. **Nodes** shows what the selected build reports and lets you review and manage custom node packs for a supported local installation. [Edit workflows and manage nodes](docs/pipelines.md#review-pipelines-and-nodes)
- **Start server** starts Render Bridge using your saved installation. When the server is running, the muted button remains clickable to confirm its status. The red **Stop server** button stops the session started by this panel after you review the queue and confirm.
- **ComfyUI at startup.** The panel can launch a Windows portable checkout with its bundled Python or a checkout with a local `.venv` or `venv`. It runs `main.py` with the saved loopback address, port, input folder and output folder. For Comfy Desktop, HTTPS or a custom Python installation, use that build's own launcher. A listener already on the configured port is left running.
- **ComfyUI when idle.** After 10 minutes without work, the panel stops the engine process it launched to free system RAM. It checks ComfyUI's queue and recent history, including work sent directly to ComfyUI. The engine keeps running while work is active or the queue cannot be verified. The Bridge stays available. An engine-dependent MCP call, agent job, or the `cli wake` command starts the engine and waits for its API. `server_status` reports an idle stop without waking it. [Idle timeout setting](docs/configuration.md#managed-engine-idle-timeout) · [Local command line](docs/connections.md#use-the-local-command-line)
- **Exit on Windows.** An empty queue lets the app close immediately. With work in the queue, choose **Keep running**, **Finish jobs, then quit**, or **Stop jobs and quit**. The tray tracks the current count, including new jobs. Use **Don't quit** to cancel. After one hour the app ends the wait and asks again if it still cannot confirm an empty queue. If the queue check fails, you can check again or choose **Quit anyway**. **Pause and quit** keeps partial model files for a transfer you resume later. Windows shutdown and sign-out stop the app's process trees without opening a prompt. External servers stay running. Render Bridge sends a Windows notification naming their ports as it exits. If Windows declines the notification, Render Bridge shows the same message for up to three seconds and exits automatically.
- **Hide to tray** keeps Render Bridge in the Windows notification area. Click its icon to reopen the panel. If the icon is in the overflow, open **Show hidden icons** first.
- Select **Connect** to reopen **Connect an agent**, copy connection details, or rotate the token after stopping the server. [Connect after installation](docs/connections.md#connect-after-installation)
- In **Settings → Startup**, turn **Start Render Bridge when I sign in** on to open the app in the Windows notification area after sign-in, or off to stop it from launching at sign-in. In Windows v0.2.0, look for **Start hidden when I sign in** below the theme preview in **Settings → Appearance**.
- In **Settings → Appearance**, **Custom theme** edits, imports, and exports color palettes. Use **Start server** in the panel when you want the Render Bridge MCP server to run. [Theme plugins](docs/configuration.md#theme-plugins)
- Select **Update** to check the official GitHub repository for a stable Windows build. When a build is available, select **Install unsigned build** to install it from the app, or **Open GitHub download** and follow the manual update steps. The panel also detects a published build that differs from your preview, even if both have the same version number. [Update manually on Windows](#update-manually-on-windows)

#### Update manually on Windows

1. Download `RenderBridgeSetup.exe` and its SHA-256 checksum from the [official GitHub release](https://github.com/BlackRune-LLC/render-mcp-bridge/releases/latest). Windows releases are unsigned. In PowerShell, run `Get-FileHash -Algorithm SHA256 .\RenderBridgeSetup.exe` in your download folder and compare the result with the published checksum before opening setup.
2. Let active jobs finish, stop the Render Bridge server, and exit the Render Bridge app from its notification-area menu.
3. Run setup, select the same ComfyUI build, and choose **Install Render Bridge**. Setup selects the installation already on this computer and says **Updating your existing installation**. If it does not, choose **Update the installation in** with your folder, or set **Install folder** to it. Reopen the panel and check the new version and agent connection. The update keeps your settings, ComfyUI address, and token.

**Install unsigned build** in the update window downloads the installer from the GitHub release, checks that its size and SHA-256 match the release, refuses to continue while jobs are running or queued, and starts setup on your installation. Release builds are not signed, so Windows cannot name the publisher; a signature that is present but does not verify still stops the install.

#### Storage and configuration

Choose an optional generated asset folder, backup folder, or both during installation. In the Windows panel, open **Settings → Storage** to change those choices. Select **Copy generated assets** when you want a copy of the configured ComfyUI output. The copy keeps subfolders, preserves the original files, and leaves existing destination files in place.

Use **Settings → Advanced → Open configuration file** to review the saved ComfyUI data root, URL, and any separate input or output paths. Stop Render Bridge before editing the file, then restart it and verify the connection. On Windows, use **Settings → Server** to let agents on other devices connect and to change the server's limits, such as the idle unload time. Render Bridge requests a model unload after 10 minutes of idle time by default; 0 turns it off. On other systems, or for a server you start yourself, set the same options as variables in the environment that starts Render Bridge. [Configuration reference](docs/configuration.md)

Use **Settings → Diagnostics → Open crash logs** to find local Render Bridge crash reports on Windows. [Local crash logs](docs/configuration.md#local-crash-logs)

To repair an existing Windows setup, run the setup wizard again. To uninstall, use Windows **Settings → Apps → Installed apps** or Render Bridge **Settings → Advanced → Uninstall Render Bridge**. [Windows installation, repair, and removal](docs/configuration.md#windows-installation-repair-and-removal)

#### Build the desktop installer

Install a current [Rust toolchain](https://www.rust-lang.org/tools/install) and your platform's native build tools. Download and extract the source archive or use [Git](https://git-scm.com/downloads) to clone the repository. Open a terminal in the extracted folder or checkout and start the wizard.

```sh
cargo run --locked --manifest-path installer/Cargo.toml
```

On Windows x64, use `./installer/build-windows.ps1` from PowerShell to build the standalone release executable at `installer/target/RenderBridgeSetup.exe`. On macOS or Linux, run `cargo build --release --locked --manifest-path installer/Cargo.toml` and find the binary in `installer/target/release/`. The packaged binary includes the bridge source and the pinned requirements. Installing those Python dependencies needs access to your configured package index.

Windows x64 has a downloadable installer. macOS and Linux use the native source build instructions below. See the [release checklist](docs/releases.md) for checksums and clean-machine verification.

**Windows source builds.** Install the MSVC C++ build tools and a Windows SDK alongside the x64 MSVC Rust toolchain. [Rust's Windows build prerequisites](https://rust-lang.github.io/rustup/installation/windows-msvc.html)

**macOS.** Build on the target Mac using its native Rust toolchain. Install the Xcode Command Line Tools with `xcode-select --install` if needed. Launch the installer from Terminal so it inherits your Python path. If setup cannot find your Python, set `RENDER_BRIDGE_PYTHON` to the absolute executable path in that terminal before launching. For ComfyUI Desktop, choose the shared directory that contains `input` and `output`, typically `~/ComfyUI-Shared`. [Rust macOS requirements](https://doc.rust-lang.org/rustc/platform-support/apple-darwin.html) · [ComfyUI Desktop on macOS](https://docs.comfy.org/installation/desktop/macos)

**Linux.** Use your distro's native build packages. On Debian or Ubuntu, follow the [eframe build prerequisites](https://github.com/emilk/egui/blob/0.33.3/crates/eframe/README.md). On a minimal X11 install, check for `libxcursor1`, `libxi6`, `libxrandr2`, and `libxkbcommon-x11-0`. Install `python3-venv` if you use the distro's Python and need virtual environment support. Run the wizard in an X11 or Wayland desktop session with OpenGL. The Browse button uses the desktop's file chooser portal. Install the portal backend for your desktop session if you need it, or enter the ComfyUI path directly. [Linux native dialogs](https://docs.rs/rfd/0.16.0/rfd/#xdg-desktop-portal-backend)

### Install from source

Install [Git](https://git-scm.com/downloads), complete the [first-time prerequisites](#first-time-prerequisites), and start a local ComfyUI build. The terminal installer creates its own Python virtual environment with the dependencies from the repository. Rust is needed only to [build the desktop installer](#build-the-desktop-installer).

In setup, enter the directory that owns the selected ComfyUI build's `input` and `output` folders and its local API address. The usual API address is `http://127.0.0.1:8188`. If the build uses separate folders, set `COMFY_INPUT_DIR` and `COMFY_OUTPUT_DIR` to their absolute paths before running the install command. [Configuration reference](docs/configuration.md#terminal-and-server-options)

**Windows PowerShell**

```powershell
git clone https://github.com/BlackRune-LLC/render-mcp-bridge.git
Set-Location render-mcp-bridge
py -3 .\setup_render_bridge.py install
```

After setup finishes, start the server in the same folder.

```powershell
py -3 .\setup_render_bridge.py start
```

**macOS or Linux**

```sh
git clone https://github.com/BlackRune-LLC/render-mcp-bridge.git
cd render-mcp-bridge
python3 setup_render_bridge.py install
```

After setup finishes, start the server in the same folder.

```sh
python3 setup_render_bridge.py start
```

If you already have a checkout, run the install and start commands from it. When using a custom Render Bridge data folder, pass `--data-dir` with the same folder before `install` and `start`. Keep the server terminal open while your agent uses Render Bridge. Use the private token file path printed by setup to [connect your client](docs/connections.md#paste-a-connection-prompt).

### Manual setup without the setup script

From the source folder, create a virtual environment and install the Python requirements. Replace the ComfyUI path and API URL with the values for your running local build.

**Windows PowerShell**

```powershell
py -3 -m venv .venv
.\.venv\Scripts\python.exe -m pip install -r requirements.txt
$env:COMFY_ROOT = 'C:\path\to\ComfyUI'
$env:COMFY_URL = 'http://127.0.0.1:8188'
.\.venv\Scripts\python.exe comfy_mcp_server.py
```

**macOS or Linux**

```sh
python3 -m venv .venv
.venv/bin/python -m pip install -r requirements.txt
export COMFY_ROOT="/path/to/ComfyUI"
export COMFY_URL="http://127.0.0.1:8188"
.venv/bin/python comfy_mcp_server.py
```

Set `COMFY_INPUT_DIR` and `COMFY_OUTPUT_DIR` before starting the server if the selected ComfyUI build uses separate folders. Keep the terminal open and verify the server below. [Configuration reference](docs/configuration.md)

### Verify the server

Leave both processes running and check `http://127.0.0.1:8189/health`. Both `mcp` and `comfyui` should report `ok`. On first run, Render Bridge creates a bearer token. Its default path is `%LOCALAPPDATA%\Render Bridge\token.txt` on Windows or `${XDG_DATA_HOME:-$HOME/.local/share}/render-bridge/token.txt` on macOS and Linux. Installations from before 0.3.0 keep `comfy-mcp` as the folder name until they move. Keep the token in the server's private token file and your MCP client's user-scope config.

For custom ComfyUI folders, a different local port, or signed links for other devices, see the [configuration reference](docs/configuration.md).

If ComfyUI is already set up on the destination computer, reuse a `settings.json` file to prefill setup or fill missing values during a reinstall. [Reuse a setup config](docs/configuration.md#reuse-a-setup-config-on-another-computer)

## Connect an MCP client

Use an agent client that supports **Streamable HTTP** and a bearer token or custom HTTP header. Render Bridge and ComfyUI run together on the render host. The agent can run on that host or on another device with a network route to Render Bridge.

1. On **Connect** in the Windows installer, start Render Bridge and select **Copy agent setup prompt**. After installation, open **Connect** in the Render Bridge panel and use **Copy agent setup prompt** under **Any agent**. For a managed server that is offline, select **Start server** first. Paste the local prompt into a client on the render host.
2. For a client on another device, set up its [private connection and credentials](docs/connections.md#connect-from-another-device) and choose **Another device** in the installed panel. For a remote client or an attached server, fill in the prompt's reachable MCP URL and private credential reference. For terminal setup, use the [connection prompt for terminal users](docs/connections.md#paste-a-connection-prompt).
3. Verify with `server_status` in the intended client session. If the client needs to reload its MCP configuration, reopen it and run the check there.

For manual setup, follow the [client examples](docs/connections.md#configure-the-client). Use the same endpoint and authentication requirements for other compatible clients.

## Make your first render

After installing the [Z-Image Turbo starter files](docs/pipelines.md#recommended-first-pipeline), refresh the model list in ComfyUI and try this in your connected MCP client. The starter files are public. Sign in to a service only if the model you choose requires access or your workflow uses a paid provider. [Accounts and credentials](docs/pipelines.md#accounts-and-credentials)

> Call `server_status`, `list_jobs`, and `list_models` on Render Bridge. If ComfyUI is reachable, Gaming Mode is off, and the `z_image_turbo` preset is available, use `generate_image` to make one 512 × 512 PNG of a small watercolor lighthouse with transparency off. Give me its signed download link. If a prerequisite is missing, tell me which one.

Open the downloaded PNG to verify your first render. Then try video or 3D with an image suited to the pipeline.

- **Video.** Download **Wan Animate 2** in **Models**. Give your agent a character image and a short driving MP4 or MOV that shows the motion you want. Ask it to run `animate_from_clip` in default quality with `transparent=false` and return the signed `video.url`. Download and play the MP4. [Make your first video](docs/pipelines.md#make-your-first-video)
- **3D.** Configure a compatible image-to-3D workflow and its weights. Give `image_to_3d` an image of one centered object and import the returned GLB into a 3D viewer. [Image-to-3D setup](docs/pipelines.md#image-to-3d)

For longer jobs, submit through `start_job` and use `get_job` to retrieve the signed file links. If the agent is on another device, open the file using a link reachable from that device. [Remote connections and file transfer](docs/connections.md#connect-from-another-device)

To stop the active render, select the red square next to its progress bar in **Jobs**. Render Bridge checks that the same render is still running before it sends the stop request.

## Render Bridge Gaming Mode

Select **Gaming Mode · Off** in the Jobs panel or on **Connect** to pause new GPU work. The controller button turns bright green and reads **Gaming Mode · On** while the pause is active. Select it again to resume. If you selected **Create a Gaming Mode shortcut**, open **Render Bridge Gaming Mode** from the Windows or macOS desktop or from your Linux application menu. If you have an older shortcut that toggles Gaming Mode immediately, rename or remove it before creating the new shortcut.

With Gaming Mode on, Render Bridge asks ComfyUI to unload its models once both the running and pending queues are empty. If the queue is busy or ComfyUI is unreachable, the running Render Bridge server checks again in the background. The ComfyUI process and its baseline memory use remain.

For terminal control, go to **Connect → Shutdown and terminal commands → Turn Gaming Mode off** and run the copied command. Use **Copy status command** to check it in a terminal or replace the final `off` with `on` to enable it. In the v0.1.0 download, copy the start command and replace the final `start` with `gaming-mode off`.

If you used the terminal installer, open a second terminal in the repo and use the same Python launcher you used for setup (`py -3` on Windows or `python3` on macOS and Linux).

```sh
python3 setup_render_bridge.py gaming-mode on
python3 setup_render_bridge.py gaming-mode status
python3 setup_render_bridge.py gaming-mode off
```

For manual setup, use `comfy_mcp_server.py gaming-mode on|off|status` with the virtual environment's Python and the same `COMFY_URL` and `RENDER_BRIDGE_DATA_DIR` settings as the running server.

The pause persists across restarts. Check `server_status` from your MCP client to confirm it, then turn Gaming Mode off when you are ready to generate again. If Render Bridge is stopped while the queue clears, start it or run `gaming-mode on` again to request the unload.

## Share the GPU with local language models

One GPU rarely holds an image model and a local language model at the same time. Render Bridge has a switch for what the GPU is for, next to Gaming Mode in **Jobs** and on **Connect**:

- **Images mode** (both switches off): agents can start image, video, and 3D jobs.
- **Local LLM Mode · On**: the GPU is kept for language models in Ollama, LM Studio, or another app. Like Gaming Mode, it pauses new Render Bridge jobs and asks ComfyUI to unload its models once its queue is empty. Agents that try to render are told to ask you to switch back.
- **Gaming Mode · On**: the same pause, for games.

Select the mode that is on to go back to Images mode. `server_status` reports the mode as `gpu_mode` (`images`, `local-llm`, or `gaming`). From a terminal, run `gpu-mode images`, `gpu-mode local-llm`, `gpu-mode gaming`, or `gpu-mode status` the same way as the Gaming Mode commands above.

To go the other way automatically, select **Unload local LLM models before each image job** in **Settings → Server**, or in **Server options** during setup. Before each image job, and when you switch to Images mode, Render Bridge then asks Ollama (`127.0.0.1:11434`) and LM Studio 0.4 or newer (`127.0.0.1:1234`) to unload the models they have loaded. They load a model again on the next chat, which takes a moment. A server that is not running, or that needs its own API token, is skipped. Set `UNLOAD_LOCAL_LLMS=1` in the environment for a server you start yourself.

### Memory safety net

Running out of GPU memory in the middle of a job wastes the job and can leave ComfyUI in a bad state. Render Bridge checks before each job, in **Settings → Server → Memory safety net**:

1. It reads from ComfyUI how much GPU memory other programs leave for it, and how much system RAM is free. ComfyUI's own cached models count as free, because ComfyUI unloads them by itself when a job needs the room. If at least **Keep this much VRAM free** (2 GB by default) is left, the job starts. While ComfyUI is already running or has queued another prompt, the check is skipped and the job waits its turn.
2. If not, it asks Ollama and LM Studio to unload their models, and checks again for up to 10 seconds.
3. If the GPU is still below its floor, the existing fallback allows the job through when **run the job partly in system RAM** is on, at least **Keep this much RAM free** (8 GiB by default) is available, and ComfyUI has no `--gpu-only` or `--highvram` flag. Otherwise the Bridge refuses the job before queueing it. Fallback remains on by default to preserve workloads that already use it.
4. If ComfyUI still runs out of memory during a job, Render Bridge frees memory, ComfyUI's cached models included, and runs it once more. A second failure is reported.

Before an MCP or CLI render is sent to ComfyUI, the Bridge estimates whether named model files fit in current free GPU memory and the system RAM available for spill. Only free RAM above the configured reserve counts toward that budget, and only when fallback is enabled and the reported engine mode supports offload. The estimate can warn that the combined budget is too small, and the Bridge still submits the job if the existing VRAM floor permits it. A VRAM floor of `0` turns the safety net and estimate off.

Check `server_status` under `memory_safety` for the latest estimate and estimates for running prompts. Background job status includes its `memory_estimate`. ComfyUI decides actual placement and reports its launch mode as `comfyui_memory_mode`. The Bridge's RAM reserve is part of the estimate. It does not cap ComfyUI allocations. [Option and status reference](docs/configuration.md#model-memory-estimates)

An already managed local MCP endpoint can share Gaming Mode with the Windows tray. Set `PAUSE_FLAG` in the installed `settings.json` to the endpoint's absolute `gaming_mode.flag` path. In the installation data folder, set `mcp-port` to the existing port and create an empty `attach-only` file. The tray follows the listener and retains its Jobs and Gaming Mode controls. Use the credentials from the existing MCP endpoint to connect your agents.

On Windows, you can enable tray Start and Stop for an attached local server. In the installation data folder, add `attached-mcp.json` with a numeric `port` matching `mcp-port` and an absolute `launcher` path to the server's existing `start_mcp_server.bat`. Keep this registration in the local installation. Start uses that launcher, which must bind the registered MCP port. Stop ends the process tree launched by this panel. ComfyUI keeps running. With **Start Render Bridge when I sign in** on, the app starts this server too when it opens at sign-in, unless you stopped it from the tray, so you need no separate startup entry. When you update a verified older installation, setup replaces its dedicated attached-server sign-in shortcut with the Render Bridge entry and respects your saved Stop. A start waits up to 2 minutes while the launcher runs, so a launcher that first waits for Tailscale or Wi-Fi is not stopped early.

## Control the render host from an MCP client

Authenticated clients can call `get_gpu_mode` and `set_gpu_mode` with `images`, `local-llm`, or `gaming`. The tools share the desktop switches' pause state and unload behavior.

When the desktop app started Render Bridge, clients can also call `start_comfyui`, `stop_comfyui`, and `restart_comfyui`. The app uses its saved local ComfyUI configuration and stops only processes it started. Stop and restart refuse when work is running or queued, or when the queue cannot be verified. [Host controls and status](docs/connections.md#control-the-render-host)

## Ask your agent to set it up

Paste this into an agent with terminal access on the computer where ComfyUI runs. If Render Bridge is already installed, use the [connection prompt](docs/connections.md#paste-a-connection-prompt).

```text
Install Render Bridge from source on this computer and connect my MCP client.
Use https://github.com/BlackRune-LLC/render-mcp-bridge and read its README and AGENTS.md.
Reuse an existing checkout if appropriate. Otherwise clone the official repository.
Check for Python 3.11 or newer with venv support and find my running local ComfyUI build.
Use setup_render_bridge.py install and setup_render_bridge.py start with py -3 on Windows or python3 on macOS and Linux. Reuse the intended Render Bridge data directory and ComfyUI settings if already configured. Preserve my existing files and client settings.
Configure a user-scoped server with Streamable HTTP using the saved MCP address and private token file. Keep the name of an existing entry for this endpoint. For a new entry, pick a name allowed by my client, such as render-bridge. Keep the token out of chat, logs, and command lines.
Call server_status to verify the MCP connection. If this session cannot reload its settings, tell me to open a fresh session and verify there. Tell me how to start and stop this installation.
Ask before installing system software, model weights, or nodes, and before submitting a render. Leave administrator prompts and account sign-ins to me.
```

## Use the desktop catalog from MCP

When the desktop app starts Render Bridge, an authenticated client can inspect nodes and the current staged pack, manage the progress of an existing model transfer, edit and test saved workflows, copy finished assets to configured destinations, and verify a signed first-render receipt. [Desktop tools and arguments](docs/connections.md#desktop-catalog-tools)

An authenticated client can also check desktop health, read configured storage folders, change the Windows theme and start-at-sign-in preferences, and check for a stable app update. The update check fetches release metadata only. [Desktop settings tools](docs/connections.md#desktop-settings-tools)

## Outgoing network calls

Render Bridge sends no telemetry, analytics, crash reports or usage data, and it never contacts a BlackRune server. Each internet connection below follows a desktop action, an authenticated model transfer or update check, or a setup step. [Privacy and network use](PRIVACY.md)

### Internet connections

| What you do | Who it contacts | What is sent | How to avoid or control it |
| --- | --- | --- | --- |
| Run setup, or apply an update (setup runs again) | The pip package index, PyPI by default (`pypi.org`, `files.pythonhosted.org`) | Package names and the versions pinned in `requirements.txt`, with pip's usual platform details (OS, CPU, Python version). | Set `PIP_INDEX_URL`, or `PIP_NO_INDEX=1` with `PIP_FIND_LINKS` for an offline wheelhouse. pip also honors proxy variables and `pip.ini`. |
| Select **Install Tailscale** in **Settings → Server** or setup's **Server options** | Microsoft's WinGet source (`cdn.winget.microsoft.com`) and Tailscale's installer host | WinGet's own requests for the `Tailscale.Tailscale` package. Windows asks for administrator approval first. Signing in to Tailscale happens in your browser, between you and Tailscale. | Download Tailscale yourself from the link shown, or don't use it. |
| Select **Sign in to Tailscale** | Tailscale's sign-in server, contacted by Tailscale's own service | Render Bridge runs Tailscale's `tailscale login`, and Tailscale prepares its sign-in page for your browser. Render Bridge sends nothing itself and never sees your sign-in. | Sign in from the Tailscale app instead, or don't use Tailscale. |
| Choose **Request administrator approval** to install Python with WinGet | Microsoft's WinGet source (`cdn.winget.microsoft.com`) and the python.org installer host | WinGet's own requests. Windows asks for administrator approval first. | Install Python yourself instead, from the link setup shows. |
| Select **Update** in the panel or call `check_app_update` from an authenticated MCP client | `api.github.com` (this repository's latest release metadata) | `User-Agent: RenderBridge`. No token or local configuration data. | Leave **Update** and `check_app_update` unused. Checks are on demand. |
| Select **Install unsigned build** in the update window | `github.com` release download, then GitHub's asset hosts (`release-assets.githubusercontent.com`, `objects.githubusercontent.com`) | `User-Agent: RenderBridge`. The download's size and SHA-256 are checked against the release. Windows then checks for a signature, and may contact certificate revocation services if the installer has one. | Download the installer in your browser instead. |
| Look up a public Hugging Face model for agent-requested approval | `huggingface.co/api/models/` | The requested repository and commit, plus `User-Agent: Render-Bridge`. Render Bridge reads the source licence, file size and checksum before showing the confirmation. | Use locally installed models. |
| Download, repair, or resume a paused model transfer | `huggingface.co` at a pinned commit, then Hugging Face's download hosts | `User-Agent: Render-Bridge`, the pinned model file, and a byte range when resuming a partial file. `HF_TOKEN`, if you set it, is sent only to `huggingface.co` and only after it refuses an anonymous request, never to download hosts. | Use locally installed models. |
| Stage a custom node pack for review | `codeload.github.com` (a zip of the repository and commit you enter) | The repository and commit you chose. No token. The pack's dependencies are not installed. | Don't stage packs; install nodes through ComfyUI instead. |
| Select a documentation, download or model link | The site the link names, in your browser | Whatever your browser sends. | Don't select the link. |

The update check and every download (GitHub releases, Hugging Face, node packs) honor `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY`. All local connections ignore proxies. Every internet connection uses HTTPS only, with fixed hosts, checked redirects, size limits and timeouts.

### Connections on your own computer

- **Render Bridge command line to its MCP server.** The installed app's `cli` commands send MCP initialization, tool discovery and requested tool calls to `127.0.0.1` on the installation's MCP port. Each request includes the private bearer token. Tool calls also send the tool name and JSON arguments. The CLI ignores proxy settings and blocks redirects. Tools invoked this way have the same network behavior as when called by another MCP client. [Local command line](docs/connections.md#use-the-local-command-line)
- **Render Bridge server to ComfyUI.** The server only talks to a ComfyUI address on this computer (`127.0.0.1`, `::1` or `localhost`). It submits jobs, reads the queue, history and models, uploads inputs and fetches outputs. Before submitting a workflow with named weights, its memory estimate reads `/internal/folder_paths` and `/system_stats` without sending filenames or workflow data in those requests. It checks file sizes locally. Every 15 seconds it checks whether ComfyUI is idle, and after `IDLE_UNLOAD_MIN` minutes (default 10, `0` turns it off) it asks ComfyUI to unload models.
- **Desktop app to ComfyUI and the server.** At launch or wake the panel opens a TCP connection to the configured loopback port to see if it is occupied. It sends no request data in this probe. While open it checks the ComfyUI queue every 2 seconds and keeps a WebSocket open to ComfyUI for job progress. Wide Jobs views can display up to 12 pending job IDs from the same queue response. For its own engine, it checks the local MCP listener and reads MCP `/health` for active work, then reads ComfyUI's queue and latest history entry. It repeats those checks before an idle stop. It also reads the server's `/health` and looks for ComfyUI on its usual local ports. When you request quit on Windows, the app looks up configured loopback addresses in the local TCP listener table, reads the ComfyUI queue and checks local MCP health for configured running servers. If you choose to finish jobs first, it repeats those checks until the queue is empty or the wait ends. A forced quit only reads the local listener table. Windows shutdown skips these calls. To prepare a model confirmation, the app can wake its managed build, read `/system_stats`, and inspect registered model folders over loopback. A ComfyUI build the panel launches can make its own requests, for example through installed custom nodes.
- **Render Bridge server to its desktop app.** Authenticated MCP lifecycle, catalog, settings, diagnostics, and update-check requests reach the desktop app over a temporary IPv4 loopback port. Engine-dependent calls and valid signed downloads can request a wake. The MCP status tool can query whether the app stopped its engine after idle. The server polls ComfyUI's local `/system_stats` for readiness after a wake. On Windows the app can reopen the same control port when it regains control of its original server process. The app sends a random challenge, and the server returns the action, any arguments, and a proof made with a per-launch secret. Replies can include status, preferences, configured folder paths, inventory metadata, or an exported workflow. The MCP bearer token stays on the client connection. Catalog calls read the local ComfyUI node registry, model inventory, and registered folder routes as needed.
- **Desktop checks requested through MCP or CLI.** `check_prerequisites` runs the local Python readiness probe and reads candidate loopback ComfyUI `/system_stats` endpoints. For the selected API it reads starter model availability from `/object_info/{node}`. When the API does not report its asset folders, the app verifies them with `/view` requests for short-lived marker files it creates and removes. `inspect_comfy_queue` reads `/api/jobs` with a status filter and falls back to `/queue`. The Bridge passes known prompt IDs to the app to classify the results. `list_installed_models` and `verify_model_pack` read local `/models`, `/models/{category}` and `/internal/folder_paths`. Verification reads the registered local model files to compare size and checksum. These checks keep ComfyUI in its current lifecycle state. Setup export and custom theme tools use the private desktop channel and local files. [Desktop tools over the command line](docs/connections.md#use-the-local-command-line)
- **Desktop actions requested through MCP or CLI.** Before copying finished assets, the app checks the configured ComfyUI queue and asset folder pairing, which may send temporary filenames and file types to local `/view`. Pipeline validation, saves, and tests query the configured local `/object_info/{node}` routes with the required node names. A guarded test checks the queue, sends the saved graph to local `/prompt`, and reads its result from local `/history/{job_id}`. The first-render verifier reads a signed output from this Bridge's configured loopback `/files/` route and returns a thumbnail. The link query carries its scoped signature. The verifier keeps the bearer token local. Inspecting or discarding a staged pack uses the app's local stage files and returns upstream references as data.
- **Render Bridge server to local language model servers.** When you turn on **Unload local LLM models before each image job**, before each image job and when you switch to Images mode, and when the memory safety net finds the GPU short, it asks Ollama at `127.0.0.1:11434` and LM Studio at `127.0.0.1:1234` which models are loaded and asks them to unload those. Nothing else is sent.
- **Desktop app to Tailscale.** **Settings → Server**, setup's **Server options**, and authenticated `get_network_state` run Tailscale's own `tailscale status --json` on this computer. The MCP tool returns the local status and eligible private adapter addresses. **Sign in to Tailscale** runs `tailscale login`, and **Open Tailscale** opens its app. Render Bridge never changes Tailscale's settings.
- **Agent tools can reach further through ComfyUI.** `run_workflow` sends the graph an agent supplies to ComfyUI. If that graph uses Partner (API) nodes or custom nodes that go online, ComfyUI makes those calls, not Render Bridge. The desktop workflow test run refuses such nodes.

### What listens for connections

The Render Bridge server listens on `127.0.0.1:8189` by default (`MCP_HOST`, `MCP_PORT`). It also listens on a private network address of this computer when you turn on network access in **Settings → Server**, which saves it in `server.json`. A server started from a terminal reads the same `server.json`, so it listens on that saved address too, unless `MCP_HOST` is set in its environment. Any other address beyond loopback in `MCP_HOST` needs both `MCP_ALLOW_REMOTE=1` and `PUBLIC_URLS`. `/mcp` needs the bearer token. `/files/` and `/upload/` need a signed link that expires. `/health` answers without a token. It reports whether the server is up and whether ComfyUI is up, stopped or paused, plus a session ID when the setup wizard or panel started the server. To a request that carries a challenge, which the desktop app uses to recognize its own server, it also returns the ComfyUI address and proofs computed from the token. It never returns the token or your folder paths. When the desktop app launches the Bridge, its private ComfyUI control channel listens on an ephemeral 127.0.0.1 port. [Device connections](docs/connections.md#connect-from-another-device)

## Support

For setup or runtime problems, include the Render Bridge version, operating system, ComfyUI build, and the step that failed. On Windows, **Settings** shows the version and can open your local crash logs. Review anything you attach and keep tokens, signed file links, and private paths out of the issue. [Open a support issue](https://github.com/BlackRune-LLC/render-mcp-bridge/issues/new)

Use the private reporting instructions for security issues. [Security reporting](SECURITY.md)

## License

Render Bridge's source and documentation are MIT licensed. Selected graph builders adapt settings from Comfy Org's MIT-licensed [workflow templates](https://github.com/Comfy-Org/workflow_templates). ComfyUI is a separate application distributed under [GPL-3.0](https://github.com/Comfy-Org/ComfyUI/blob/master/LICENSE). Models and custom nodes have their own upstream terms.
