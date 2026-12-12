# Render Bridge configuration

In the Windows control panel, open **Settings** to change appearance, sign-in behavior, or storage. In **Advanced**, **Open configuration file** opens the active Render Bridge JSON settings. Stop the server before editing, keep a copy of the original, then start it again to verify the updated ComfyUI connection.

## Reuse a setup config on another computer

In Render Bridge for Windows, open **Settings → Advanced → Export setup config**. You can also prepare `settings.json` by hand for a computer that already runs ComfyUI. Fill in the paths and address for that computer, then place the file there. Use absolute paths or `~/` paths relative to that computer's user home.

```json
{
  "COMFY_ROOT": "C:\\AI\\ComfyUI",
  "COMFY_URL": "http://127.0.0.1:8188",
  "COMFY_INPUT_DIR": "D:\\RenderInputs",
  "COMFY_OUTPUT_DIR": "D:\\RenderOutputs"
}
```

Omit the optional input and output fields to use the `input` and `output` directories below `COMFY_ROOT`. The URL must point to ComfyUI on the computer running setup. Folder paths must refer to that same computer.

- In the desktop installer, choose **Load setup config**, or launch `RenderBridgeSetup.exe --config "C:\path\to\settings.json"`. Add `--data-dir "C:\path\to\Render Bridge"` to select an existing or new absolute installation folder.
- From source, run `python setup_render_bridge.py install --config "C:\path\to\settings.json"`. Pass `--data-dir` before `install` to choose the installation folder.
- Review the effective paths, then confirm setup. Setup preserves filled values in the selected installation and uses the supplied file to fill gaps. On a fresh installation, it uses the supplied values before falling back to defaults. To change an existing value intentionally, use **Open configuration file** in Settings and restart Render Bridge after saving.

The portable config carries the ComfyUI address and folders. Tokens, MCP listener settings, model files, generated outputs, appearance, and asset library and backup preferences are stored separately. Set up the destination's MCP client separately using its own token. Leave secrets out of the copied file.

## Theme plugins

On Windows, open **Settings → Appearance → Custom theme** to edit a color and select **Apply theme**. Edit Dark and Light palettes separately. **System** uses the palette that matches Windows appearance. **Export theme** saves a shareable JSON file and **Import theme** applies an existing file to this installation. **Reset to defaults** restores the built-in colors.

A theme plugin contains a name and color overrides. Each value is a six-digit hex color. Omitted colors use the built-in palette. Export an edited theme to use as a starting point.

```json
{
  "version": 1,
  "name": "Lilac",
  "dark": { "primary": "#9F7AFB", "destructive": "#A23243" },
  "light": { "accent": "#533585" }
}
```

Both palettes support `background`, `surface`, `rail`, `selection`, `rail_text`, `text`, `muted`, `border`, `accent`, `primary`, `success`, `warning`, `error`, `destructive`, and `logo`.

Render Bridge reads the file locally and saves the active palette as `appearance-palette.json` in its installation folder. The file changes colors only and contains no executable code.

To keep your runtime, shortcuts, and token when reinstalling, select the existing Render Bridge installation directory. Use **Storage** to choose where to copy generated assets or their backups. To change where ComfyUI writes the originals or searches for models, configure that ComfyUI build. [ComfyUI folder settings](https://docs.comfy.org/installation/desktop/usage/instance-management) · [Model storage](pipelines.md#store-models-on-another-drive)

## Windows installation, repair, and removal

On the wizard's **Install** step, choose a **Render Bridge installation folder** or accept the default, `%LOCALAPPDATA%\Render Bridge`. Select an empty folder for a new install. The **Settings → Advanced** panel shows the folder for an installed copy. Setup installs the Render Bridge app into that folder and lists it as **Render Bridge** in the Start menu and in **Settings → Apps → Installed apps**. The setup program itself is not installed.

Installations from before 0.3.0 used `%LOCALAPPDATA%\comfy-mcp`. When you update one in that default folder, setup moves it to `%LOCALAPPDATA%\Render Bridge` and repoints its Start menu, sign-in, and Gaming Mode shortcuts. Exit the tray app and stop its server first: if anything still has files open in the old folder, setup leaves the installation where it is and updates it in place. When setup or the update finishes, it lists anything it could not update, such as a shortcut. After a move, copy the agent setup prompt from **Connect** again, because the token file path changed. A sign-in task or script you set up yourself, such as one that runs `start_mcp_server.bat`, still names the old folder: point it at the new one. Setup names the sign-in shortcuts it finds that still point there. An installation in a folder you chose, or chosen with `RENDER_BRIDGE_DATA_DIR`, is never moved.

Versions 0.2.0 to 0.4.1 ran the app as `monitor\RenderBridgeMonitor.exe` in the installation folder. When you update one, setup points its Start menu, sign-in, and Gaming Mode desktop shortcuts, and an attached server's own sign-in shortcut, at `RenderBridge.exe`, and keeps your token, settings, pipelines, attach-only mode, and sign-in choice. If the update stops partway, the next setup or update finishes it. Setup then lists the app in Installed apps and removes the old monitor, but only when no shortcut in the Start menu, on the Desktop, in Startup, or pinned to the taskbar can still start it. Setup or the update names a shortcut that still does, and removes the old monitor at a later update once that shortcut is gone or opens `RenderBridge.exe`.

Setup checks the following before it changes anything, and moves the installation only in a supported setup:

- **Supported:** one installation from 0.2.0 to 0.4.1 on the computer, with the Start menu, Desktop, Startup, and taskbar pin folders in their usual place in your Windows profile on a local drive, and ordinary shortcut files in them.
- **Not supported:** a second installation from 0.2.0 to 0.4.1; a shortcut folder that is a symbolic link or junction, or is inside one; a shortcut folder on a network share or in a network profile; a shortcut folder moved from its usual place, for example by folder redirection or OneDrive backup of the Desktop; a shortcut file that is damaged, too large, or a link, or a linked folder in the Start menu; and a Render Bridge shortcut that opens another installation or another program.

In a setup that is not supported, setup keeps the old app layout and changes no shortcut, says so in one line when it finishes, and completes the rest of the update. Your shortcuts keep opening the old app, which keeps offering the same update; each update checks again and says the same. To use `RenderBridge.exe` instead, [finish the move by hand](#finish-the-move-by-hand).

If an update could not undo all of its own shortcut changes, for example because Windows stopped it or a shortcut was locked, setup says so. It keeps a record in the installation folder and undoes those changes at the next setup or update, before it tries the move again. These checks run before a move starts: a move already under way is finished, or undone, at the next setup or update even if a shortcut folder changed since.

On Windows, setup looks for installations already on the computer: Installed apps entries, the folders the Start menu, sign-in, and Gaming Mode shortcuts open, and the default folder. Unless `--data-dir`, `RENDER_BRIDGE_DATA_DIR`, or `COMFY_MCP_DATA_DIR` chooses the folder, it selects the first one it finds and updates it in place, keeping its settings, token, attach-only mode, pipelines, and sign-in choice. To update another, choose **Update the installation in** with its folder. Choosing a different **Install folder** creates a second installation with its own token and server, and setup says so before you install.

To repair Render Bridge, exit the tray app and stop that installation's Render Bridge server. Run the standard setup wizard again, select the same ComfyUI build, and choose the same Render Bridge installation folder. Setup checks a replacement runtime before activating it.

To uninstall, find **Render Bridge** under **Settings → Apps → Installed apps** or **Control Panel → Programs and Features**, and choose **Uninstall**. From the app, open **Settings → Advanced → Uninstall Render Bridge**. A setup wizard running outside the installation also has **Uninstall Render Bridge** under **Prerequisites**.

Confirm to close Render Bridge, stop the servers it started, and remove its verified program files, Windows shortcuts, and sign-in entry. Jobs on those servers will stop. Saved settings and logs are kept by default. Select **Delete saved settings and logs** to remove them from the selected installation. Models, outputs, workflows, credentials, and ComfyUI folders stay available. If an older installation has no ownership information, repair it in place first.

### Finish the move by hand

Do this only when setup or the update said that Render Bridge kept the old app layout. **Settings → Advanced** shows the installation folder.

1. Exit Render Bridge from the notification area.
2. Check that the installation folder holds `RenderBridge.exe`.
3. Point each shortcut that opens `monitor\RenderBridgeMonitor.exe` in that folder at `RenderBridge.exe`: right-click it, choose **Properties**, and in **Target** replace `monitor\RenderBridgeMonitor.exe` with `RenderBridge.exe`, keeping the arguments after it. Check the **Render Bridge** Start menu entry (right-click it, then **Open file location**), the **Render Bridge Gaming Mode** shortcut on the Desktop, and the **Render Bridge** shortcut in your Startup folder (type `shell:startup` in **Run**). For a taskbar pin, unpin it and pin the Start menu entry again.
4. If your Startup folder has a **ComfyUI MCP server** shortcut, delete it, open Render Bridge from the Start menu, turn on **Start Render Bridge when I sign in** in **Settings**, and exit Render Bridge again.
5. Delete the `monitor` folder in the installation folder.

With two installations from 0.2.0 to 0.4.1, these shortcuts can open only one of them: point them at the installation you use.

## Local crash logs

In the Windows control panel, use **Settings → Diagnostics → Open crash logs** after a report exists. You can also open the folder directly after a crash.

- **Windows** The installation's `crash-logs` folder, typically `%LOCALAPPDATA%\Render Bridge\crash-logs`
- **macOS and Linux** `${XDG_DATA_HOME:-$HOME/.local/share}/render-bridge/crash-logs`

Render Bridge keeps the latest JSON report for each component. On Windows, the installed desktop app and the server it manages save reports in that installation. Setup, standalone servers, and other platforms use the default user data location. Earlier Windows versions also wrote reports to the default location, so uninstalling a custom installation leaves any earlier shared reports there. The desktop app uses `desktop.json` for panics and window errors. The server and terminal installer use `server.json` and `terminal-installer.json` for unexpected Python errors. The reports contain basic diagnostics and omit exception messages, full file paths, credentials, prompts, and memory dumps. Fatal operating system errors and forced termination can prevent a report from being written. Sending a report for support is up to you. [Privacy and network use](../PRIVACY.md)

If your operating system redirects or syncs your user profile, the reports follow that profile's storage settings.

## Terminal and server options

For desktop setup, choose the ComfyUI build and folders in the wizard. The terminal installer saves the same pairing. Set `COMFY_INPUT_DIR` or `COMFY_OUTPUT_DIR` before running `setup_render_bridge.py install` if the build uses separate folders. For a manual server launch, set the pairing variables before starting `comfy_mcp_server.py`. Render Bridge connects directly to ComfyUI on loopback and bypasses system HTTP proxies.

Set other environment variables on the render host before starting Render Bridge. For clients on another device, configure the MCP listener and signed file URLs for that connection. [Remote connections](connections.md#connect-from-another-device)

| Option | Purpose |
| --- | --- |
| `COMFY_ROOT` | The ComfyUI data directory, default `~/ComfyUI` in the terminal installer and manual setup. |
| `COMFY_INPUT_DIR`, `COMFY_OUTPUT_DIR` | Absolute folders used by the selected ComfyUI build. Default `input` and `output` under `COMFY_ROOT`. |
| `COMFY_URL` | Loopback HTTP or HTTPS API address for ComfyUI, default `http://127.0.0.1:8188`. Set this if your build uses a different local port. |
| `RENDER_BRIDGE_DATA_DIR` | Choose a private runtime and data location. The desktop installer can also choose one. The pre-0.3.0 name `COMFY_MCP_DATA_DIR` still works when this is unset. |
| `MCP_PORT` | MCP endpoint port, default `8189`. Setup remembers a custom port in the installation's `mcp-port` file so shortcuts and updates reuse it. To change a saved port, stop Render Bridge, edit or remove that file, and update your MCP client or tunnel. |
| `MCP_TOKEN_FILE` | Private file containing the MCP bearer token. Keep it outside shared folders. |
| `PUBLIC_URLS` | Comma-separated named base URLs for signed uploads and downloads. Defaults to loopback at the MCP port. Example `local=http://127.0.0.1:8189,private=https://render.example.net`. |
| `MCP_HOST`, `MCP_ALLOW_REMOTE` | MCP listen address, default `127.0.0.1`, and explicit opt-in for a terminal listener on another address. A private SSH tunnel or HTTPS proxy can keep the listener on loopback. |
| `IDLE_UNLOAD_MIN` | Minutes before requesting model unload after confirmed inactivity. Defaults to 10. Set to 0 to disable. |
| `JOB_TIMEOUT_MIN`, `QUEUE_WAIT_MAX_MIN`, `COMFY_BUSY_WAIT_S` | Time to run a job, wait in the queue, and wait for a busy backend. Defaults are 15 minutes, 240 minutes, and 60 seconds. |
| `UPLOAD_MAX_MB`, `DOWNLOAD_LINK_DAYS` | Upload size limit and lifetime for signed downloads, default 2048 MiB and one day. |
| `MIN_FREE_VRAM_GB`, `MIN_FREE_RAM_GB`, `RAM_FALLBACK` | Free GPU memory floor (2 GiB by default, `0` disables the safety net), system RAM reserve (8 GiB by default), and whether the Bridge allows fallback below the VRAM floor (`1` by default, `0` to disable). |
| `UNLOAD_LOCAL_LLMS` | `1` asks Ollama and LM Studio on this computer to unload their models before each image job. Off by default. |
| `PAUSE_FLAG`, `PROVENANCE_DIR` | Optional local paths for Gaming Mode state and asset provenance. |
| `COMFY_3D_WORKFLOW`, `GLTF_TRANSFORM_CLI` | Optional 3D workflow and GLB processing integrations. |

On Windows, **Settings → Server** saves the network address, the idle unload, job time, queue wait, upload size, and download link options, the memory safety net, and the local LLM unload in the installation's `server.json`. The server reads that file at every start, from the app or the terminal command setup shows. A limit variable from the table, or `PUBLIC_URLS`, set in the environment that starts it still wins over the file; Settings → Server says so when one of them is set in your Windows environment. The app's launches and the terminal command clear `MCP_HOST` and `MCP_ALLOW_REMOTE`, so `server.json` decides where the server listens. Fields left empty use the defaults above. A `server.json` with an unknown setting, a value out of range, or a network address that is not a private IPv4 address stops the server with a message saying which.

Use `server_status` after a restart to check the backend, queue, and idle unload timeout. Verify a remote connection on the device where the client runs. [Remote connections](connections.md#connect-from-another-device)

### Model memory estimates

In `server.json`, `ram_fallback` is a boolean and `min_free_ram_gb` is the reserve in GiB (0 to 1024). They use the same values as the existing RAM settings in the desktop app. When the Windows desktop app started the Bridge, an authenticated client can save them with `set_memory_options`. Changes apply the next time the Bridge starts. Launch environment overrides still take precedence. [CLI example](connections.md#use-the-local-command-line)

The estimate adds the on-disk sizes of distinct named model files it can identify in the prompt and resolve in ComfyUI's registered local model folders. It subtracts the greater of the Bridge VRAM floor and ComfyUI's reported `--reserve-vram` from free VRAM. Available RAM for spill is free system RAM above the reserve, if fallback is enabled and the reported engine mode supports offload. The estimate uses CUDA-reported devices and skips CPU and Apple unified-memory devices to avoid adding shared memory twice.

`server_status` exposes `memory_safety.last_estimate` and `memory_safety.running_estimates`. `get_job` and `list_jobs` include `memory_estimate` for prompts that have reached preflight. The result includes byte counts and one of these states.

- `within_gpu_budget` means the named file sizes fit the GPU budget at the time of the check.
- `spill_expected` means the named file sizes need some of the allowed system RAM in the estimate.
- `over_budget` warns that the estimated spill exceeds the allowed RAM. The warning does not change the queue decision.
- `unavailable` means there was no usable estimate, for example when a file could not be resolved or the backend did not report usable memory figures. `disabled` means the VRAM floor is zero.

Model file sizes can differ from loaded sizes. The check does not measure activations, dtype conversions, hidden custom-node weights, allocator overhead, or changes while queued. ComfyUI can offload weights in compatible modes even when Bridge fallback is off. Its `/system_stats` supplies aggregate memory figures, so the status describes predicted spill and does not measure the placement or the system RAM available during execution.

### Managed engine idle timeout

Add `"idle_stop_min": 10` to the installation's `server.json` to set how long the desktop app keeps its ComfyUI process running without work. The default is 10 minutes. Values from 0 to 1440 are valid, and 0 disables automatic stop. The app reads the setting when it launches or recovers the engine. It preserves the value when you save other server options.

The timeout starts when the desktop app verifies that ComfyUI's queue and the Bridge are idle. It restarts when work appears or queue verification fails. This timeout controls the engine process and is separate from `idle_unload_min`, which controls cached models. A build you started from its own launcher continues running. The app also keeps its engine running for a separately launched Bridge, since that Bridge cannot wake it.
