# Render Bridge changelog

## 0.4.2

- On Windows, updating a supported installation running 0.2.0 through 0.4.1 moves it to the single `RenderBridge.exe` app. Setup points the Start menu, sign-in, and Gaming Mode desktop shortcuts at the app. If the attached server has its own sign-in shortcut, setup replaces it with the app's sign-in entry. It keeps your token, settings, pipelines, attach-only mode, and sign-in choice. Setup removes the old `monitor\RenderBridgeMonitor.exe` once Windows releases it and no remaining shortcut or Installed apps entry points to it. An update that stops partway is finished by the next setup or update.
- The move supports one installation from 0.2.0 to 0.4.1, with the Start menu, Desktop, Startup, and taskbar shortcut folders in their usual place on a local drive and ordinary shortcut files in them. Setup checks this before it changes anything. A second old installation, a linked, networked, or relocated shortcut folder, a damaged, oversized, or linked shortcut, or a Render Bridge shortcut that points to another installation or app can prevent the move. In those cases setup keeps the old app layout, says so, and finishes the rest of the update. Your shortcuts keep opening the old app, which keeps offering this update, and you can finish the move by hand. [Supported setups](docs/configuration.md#windows-installation-repair-and-removal) · [Finish the move by hand](docs/configuration.md#finish-the-move-by-hand)
- If an update could not undo its own shortcut changes, for example because Windows stopped it, setup says so and undoes them at the next setup or update before it moves the installation again.
- Uninstall Render Bridge from Windows **Installed apps** or from **Settings → Advanced → Uninstall Render Bridge** in the app. Uninstall removes the app files and shortcuts and keeps your token, pipelines, and assets.
- On Windows, **Finish setup** stops the server processes the setup wizard started. Use **Start server** in the installed app to continue using Render Bridge after setup closes.
- The Windows Jobs panel fits compact windows and shows more queue detail as you widen it. Dark, Light, and System themes apply across Jobs, setup, Settings, and the other app windows. **Ctrl+Plus**, **Ctrl+Minus**, and **Ctrl+0** adjust or reset zoom in the active window.
- On Windows, Render Bridge can stop an idle ComfyUI process that it started and wake it when a job or another engine-dependent request arrives. An unavailable queue or active work keeps the engine running. When work is active, you can keep Render Bridge running, finish jobs and then quit, or stop jobs and quit.
- Use the installed app's `cli` command to list, describe, or call authenticated MCP tools from the render host. Agents can also check setup readiness, inspect jobs and installed models, manage pipelines, and copy finished assets. Agent requests to enable start at Windows sign-in or start a new model download require confirmation in the desktop app. [Local command line](docs/connections.md#use-the-local-command-line)
- Before running a workflow with named model weights, the memory safety net can estimate how much system RAM ComfyUI may need if GPU memory is short. It compares the estimate with the memory available above the configured RAM reserve and reports when the estimate exceeds that budget.
- On Windows, the Render Bridge app reuses threads for queue and server checks. This fixes a leak on NVIDIA OpenGL that could add about 300 MB per hour while the app was open.
- The desktop panel uses a smaller font atlas to reduce idle memory. The MCP server loads Pillow when an image operation first needs it, so queue and health checks can run without loading it.
- The Windows x64 installer is unsigned.

## 0.4.1

- On Windows, the update window's **Install signed build** is now **Install unsigned build** and installs the release build. Release builds are unsigned, so the old button always failed. It still checks that the download's size and SHA-256 match the GitHub release and that no jobs are running, and a signature that is present but does not verify still stops the install. Updating from 0.4.0 still takes the manual download once.
- On Windows, setup's **Connect** page has **Open Render Bridge now**, on by default. When setup closes, it opens the Render Bridge app, or brings it forward if it is already running, so the app runs right after an install or update.

## 0.4.0

- On Windows, Start or Stop for an attached server pressed while the sign-in start, another Start or Stop, or setup is still running now says the server is busy, instead of asking you to close a setup wizard.
- On Windows, the app's own sign-in entry also starts an attached server, so one startup entry does both. A separate `--start-attached-if-enabled` entry is no longer needed.
- Starting an attached server now waits up to 2 minutes while its launcher runs, instead of 15 seconds. A launcher that waits for Tailscale after sign-in was stopped before it could start the server.
- On Windows, the server the app manages can be configured without a terminal. **Settings → Server**, and **Server options** in setup, let agents on other devices connect through a private network address of this computer (a home or office network or Tailscale), and set the idle unload time, job time limit, longest queue wait, download link lifetime, and largest upload. Connect shows the network address to copy.
- The options are saved in the installation's `server.json`, which every start of the server reads, from the app or from the terminal command setup shows. A limit variable or `PUBLIC_URLS` set in the environment that starts the server still wins. The app's launches and that terminal command now clear `MCP_HOST` and `MCP_ALLOW_REMOTE`, so `server.json` decides where the server listens.
- A GPU switch next to Gaming Mode: **Local LLM Mode** keeps the GPU for language models in Ollama, LM Studio, or another app by pausing new image work and unloading ComfyUI's models. `server_status` reports `gpu_mode`, and `gpu-mode images|local-llm|gaming|status` sets it from a terminal.
- **Unload local LLM models before each image job**, in Settings, Server, asks Ollama and LM Studio on this computer to unload their models before Render Bridge starts an image job. It is off by default.
- Connect has a **Model apps** choice with steps and a configuration to copy for LM Studio, OpenCode with Ollama, Open WebUI, and Claude Desktop. The guide explains which subscription apps can connect.
- A memory safety net checks before each job how much GPU memory other programs leave for ComfyUI, asks Ollama and LM Studio to unload when it is short, and runs the job partly in system RAM or refuses it with a clear message when the GPU is still short. After an out-of-memory failure it frees memory and retries once. Settings, Server sets the floors and also gives the ComfyUI launch flag for low VRAM or reserved VRAM; `server_status` reports both.
- Settings, Server and setup find Tailscale, install it with WinGet after administrator approval, help you sign in, and use its address for network access in one click.
- When this computer does not have the saved network address yet, the server still starts for this computer and listens on the address once it appears.
- The server accepts requests addressed to its saved network address or a configured `PUBLIC_URLS` host. It still refuses other `Host` headers on a loopback listener and still requires the token.

## 0.3.0

- On Windows, setup installs a separate Render Bridge app. Windows shows it as **Render Bridge** in the Start menu, notification area settings, Task Manager, and sign-in startup apps. Setup is no longer installed as the app.
- Render Bridge appears in **Settings → Apps → Installed apps** and can be uninstalled there. Uninstall removes the program files, shortcuts, and the Installed apps entry, and keeps settings, the token, project records, and assets.
- New installations use the `%LOCALAPPDATA%\Render Bridge` data folder, or `${XDG_DATA_HOME:-$HOME/.local/share}/render-bridge` on macOS and Linux. Updating an installation in the old default `comfy-mcp` folder on Windows moves it and repoints its shortcuts. Copy the agent setup prompt again after the move.
- `RENDER_BRIDGE_DATA_DIR` chooses the data folder. `COMFY_MCP_DATA_DIR` still works when it is unset.
- If saved settings cannot be updated for the new folder, the move is undone. A shortcut that cannot be updated keeps its old target, and setup and the update window list anything left for you to check when they finish.
- If an uninstall stops partway, run it again from **Installed apps**.
- On Windows, setup finds an installation already on the computer, from Installed apps or the app's shortcuts, and updates it in place by default, even in a folder you chose. It keeps that installation's settings, token, server mode, pipelines, and sign-in choice. Installing in another folder now says it creates a second installation.
- After a move, setup names any other sign-in shortcut that still points to the old folder, such as one for an attached server.
- The MCP server reports its name as `render-bridge`. Existing client entries keep working, whatever name they use.
- The README lists every outgoing network call: what starts it, the host, what is sent, and how to avoid it. [Outgoing network calls](README.md#outgoing-network-calls)
- Custom node pack downloads no longer fail on slow connections and honor proxy settings like the other downloads.
- A model folder ComfyUI reports outside your chosen model folder is used only if it already exists and is not a Windows shell folder such as Startup or the Desktop.
- An upload link that was used stays used after the server restarts, until it expires.
- Windows helper programs are located through the system folder Windows reports. Large outputs are hashed without pausing the server.

## 0.2.1

- Windows has a dedicated **Settings → Startup** page. Turn off **Start Render Bridge when I sign in** to stop the app from opening at sign-in.

## 0.2.0

- Guided setup checks Python and finds the correct local ComfyUI instance. Choose an installation folder, an optional asset library and backup folder, and a separate model location.
- The Windows tray panel shows jobs and progress, has optional hidden sign-in startup, and provides server controls, Gaming Mode, and a resizable Settings window with theme choices.
- Windows setup starts the server through the installed panel and can close while the server keeps running. The Connect tab can verify a signed first PNG from the user's agent and rotate a stopped server's token.
- Any compatible MCP client can use the Connect setup prompt, including OpenCode, Gemini CLI, and Antigravity. Use the remote prompt when the client runs on another device.
- The Models page lists installed files, curated packs, licenses, and download destinations. It checks disk space, resumes transfers, and verifies or repairs installed files.
- Pipelines adds a visual graph, model variant switching, and a library of named workflows. Import or duplicate a pipeline, open a step’s dropdown, assign installed models to compatible loader slots, and save edits for future runs. Nodes shows the active ComfyUI inventory and lets you review compatible local node packs before installing them.
- Agents can use `add_pipeline` with a Windows server launched by the installed panel. The tool saves an API workflow to **Your pipelines** and reports missing or unverified models and nodes. The Custom nodes group now uses the available list height.
- The compact Jobs panel displays current-node progress. Settings supports reusable color palettes, and setup can reuse a configuration file while preserving the installation's saved choices.
- The Jobs panel can stop the active render. Gaming Mode pauses new GPU work and requests model unloading after the queue clears. An attached Windows tray can start and stop its registered MCP service.
- Setup stages a verified runtime before activating it. On Windows, the setup wizard can repair an installation in place or uninstall its registered app files and shortcuts while retaining user data.
- Windows builds display product and version information. **Update** checks GitHub and opens the official release download for manual installation. Automatic installation requires a valid Windows signature.
- Render Bridge documents local data and explicit network requests, disables server tracing export, and keeps sanitized crash reports locally.

## 0.1.0

- First public release with the Render Bridge MCP server and an unsigned Windows x64 setup app. [GitHub release](https://github.com/BlackRune-LLC/render-mcp-bridge/releases/tag/v0.1.0)
