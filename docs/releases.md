# Installer releases

Build the wizard on the target platform with the pinned Cargo lockfile. Run the tests on that exact revision before packaging. Verify that the setup app opens on a clean user profile before Python, ComfyUI, or an agent client is installed. Follow the [first-time prerequisites](../README.md#first-time-prerequisites) to complete the smoke test.

Set the release version in `installer/Cargo.toml` and refresh the lockfile and [changelog](../CHANGELOG.md). Update the version fields in `installer/assets/render-bridge.rc` and regenerate its resource from that directory with the Windows SDK command `rc /nologo /fo render-bridge.res render-bridge.rc`. The Windows build checks the version and product fields of the one image used by setup and the installed app. [Windows version resources](https://learn.microsoft.com/en-us/windows/win32/menurc/versioninfo-resource)

Inspect the source archive for the exact release commit. The public root `AGENTS.md` guides users' agents. Check that the archive excludes internal agent instructions, `.agents`, `.claude`, `.codex`, local settings, and credentials.

```sh
cargo test --locked --manifest-path installer/Cargo.toml -- --include-ignored
python -m pip install -r requirements.txt
python -B -m unittest discover
```

The ignored Rust tests read this computer's shortcuts and Installed apps entries, check that its shortcut folders are ones the Windows migration supports, run its Tailscale, and run the full double-fault matrices of the Windows migration, which take several minutes. On a profile the migration does not support, such as one whose Desktop OneDrive backs up, the folder check fails and names the folder. Run the Python commands inside an isolated virtual environment. Have the clean-machine check cover missing prerequisite guidance, detection after installation, instance selection, fresh install, an interrupted upgrade, and **Start & Verify**. Check the full upgrade path from v0.1.0 using its existing data directory and confirm that setup preserves the token. Choose **Open Render Bridge** from the wizard and check the optional Gaming Mode shortcut separately. Confirm that **Keep Bridge running** cancels a stop request and that the app asks before stopping when work is active or the queue is unavailable. Use a simulated ComfyUI backend for the connection and installer checks.

Verify generation on a clean render host with a supported GPU and an actual MCP client. Start without weights and confirm that setup distinguishes a live connection from missing model files. Install the approved weights and nodes. Generate one 512 × 512 PNG with `generate_image`, one playable MP4 with the catalog's Wan Animate 2 pack and `animate_from_clip`, and one importable GLB with `image_to_3d`. Use a character image and a short driving clip for the video test. Open each file from its signed link on the client device. Record the installer version and SHA-256, ComfyUI version, GPU, model choices, and results. [First-render walkthrough](../README.md#make-your-first-render)

Exercise **Models** in setup and after installation. Check inventory against the active backend, download across separate registered model folders, and verify the free-space check for each destination drive. Pause and resume a transfer and confirm its final size and checksum. Use **Verify installed files** on a deliberately damaged copy and confirm that repair keeps the original as a backup. Verify that the library refreshes and the same ComfyUI build reports the new weights.

On Windows, check the candidate with Comfy Desktop and Portable separately. From **Connect**, start and verify the server, connect an actual agent, and select **Finish setup**. Confirm the wizard stops the server process tree it started. Reopen the app and start the server to verify the agent can reconnect. Check that **Start & Verify** rejects listeners with a different installation token, backend address, or asset folders. Verify that an existing terminal-launched server with matching settings stays available and setup shows **Finish setup**.

After installing dependencies, disconnect internet access and verify local startup, MCP authentication, queue status, and a file transfer against a simulated ComfyUI backend. Repeat the terminal check with an HTTP proxy configured and confirm the local backend still receives the requests directly. From a clean profile, check that opening the app and leaving it idle creates no internet requests from Render Bridge. Check intentional downloads and Update separately against the [privacy disclosure](../PRIVACY.md) and the [outgoing network calls](../README.md#outgoing-network-calls) list, and confirm that list still matches the code.

## Windows x64

Run `./installer/build-windows.ps1` from PowerShell to build the release executable with the Visual C++ runtime linked statically. Find it at `installer/target/RenderBridgeSetup.exe`. Open it on a clean Windows system before adding a separate Visual C++ redistributable for other software. Check that declining the administrator request leaves the manual Python link available. Then approve the WinGet install and verify the wizard can detect Python.

Check the compact panel on that Windows profile with the optional Gaming Mode shortcut left off.

1. Finish setup with **Open Render Bridge now** selected on **Connect**, then reopen the panel from the per-user **Render Bridge** entry in Windows Start. Confirm both open the same panel for the selected local ComfyUI build.
2. In **Jobs**, check running, queued, idle, and unavailable queue states. At the minimum Jobs window width, check that the title and actions fit. Supply a progress event for a running job and verify the step and percentage for the current node. Confirm that 100% for a node still shows the job as running until the queue reports completion. On first launch verify the Dark default. Open **Settings** and check that the separate window fits the display and that Appearance, Storage, Advanced, and Diagnostics are reachable at high scaling. Verify that **Done** is always reachable and closing Settings leaves Jobs open. Choose **Light**, then reopen the panel to verify the preference is saved. Check the layout and both Gaming Mode states in each theme. Choose **System** and confirm that the panel follows Windows appearance.
3. Use **Start server** to start a Render Bridge session from the panel. Once the panel confirms it is running, verify that the muted **Start server** button can still be clicked and keeps the existing session. Use the red **Stop server** button to review the queue, cancel once, and then confirm. Verify that the stop applies to the panel's session and that ComfyUI continues running. In a separate check, start Render Bridge in a terminal first and verify that the panel leaves it running.
4. Hide the panel to the Windows notification area and reopen it from the icon. In **Settings → Startup**, enable **Start Render Bridge when I sign in**. Sign out and back in and confirm the panel starts in the notification area. Turn the setting off and reopen Settings to confirm it remains off. Sign out and back in again and confirm the panel stays closed. Open **Render Bridge** from the Windows Start menu to confirm manual launch still works.
5. Select **Update** with an eligible newer stable release available, with the installed version current, and with the release service unavailable. Verify that the panel offers **Open GitHub download**, confirms the current version, or shows a retryable error. From a local preview with the same version number as the published installer, verify that the panel offers the release when its executable checksum differs. Check that the request starts on click and sends only information needed to retrieve public release metadata.
6. Follow the [manual Windows update steps](../README.md#update-manually-on-windows). Confirm the existing installation keeps its data folder, saved settings, token, and sign-in preference. Reopen from Start and verify the new version and agent connection. From 0.4.0 the update is manual: its **Install signed build** refuses the unsigned installer. From a release that has **Install unsigned build**, or an installed build of the current source whose version is older than the published release, update a second copy with that button and confirm the same. Check that a download whose SHA-256 does not match the release is refused and leaves the existing installation usable.
7. From such a build, verify that **Install unsigned build** protects running and queued jobs and checks its own server session before replacing files. Cancel an installer download while it is in progress. Check that the transfer stops and the installer does not launch. Check that independently launched Render Bridge and ComfyUI processes keep running.
8. Install into a custom directory. Exit the tray, stop its Bridge server, and repair in place after removing a runtime program file in the clean test profile. Uninstall from a standalone copy of the wizard. Verify it removes its owned app files and matching shortcuts, preserves user settings and assets, and can reinstall in the same directory.
9. In **Settings → Server**, turn on network access with a private address of this computer and connect an agent from another device with the token. Install Tailscale, sign in, and use its address. Check that a request with another `Host` is refused and that a start before the address exists still serves this computer.
10. Switch between Images mode, **Local LLM Mode**, and Gaming Mode and check `gpu_mode` in `server_status`. With Ollama or LM Studio holding a model, turn on **Unload local LLM models before each image job** and start a job. Separately, leave too little free VRAM and confirm the existing memory safety net unloads them and applies its fallback rule. Save a different RAM reserve through `set_memory_options`, restart the Bridge, and confirm the effective value and advisory estimates. For any real spill trial, compare the estimate with ComfyUI's measured memory use and the system RAM remaining during the workload.
11. With an attached server registered in `attached-mcp.json` and **Start Render Bridge when I sign in** on, sign out and back in and confirm the app starts that server once, with no separate startup entry. Press **Start** or **Stop** while that start is still running and confirm the app says the server is busy.

Run `python -B tools/test_windows_setup_cleanup.py <debug-build-path>` to exercise the actual cleanup helper on a private Windows desktop. This test holds the source executable's image open past process exit and checks both successful removal and the reported retained path.

### Test on a clean Windows PC

Share the release installer and checksum with the tester. Ask them to confirm the SHA-256 before opening the file. Test a fresh profile and a separate profile with v0.1.0 installed so the upgrade can be verified independently.

1. **Fresh install.** On Windows x64 without Python, ComfyUI, or an agent already installed, follow the [first-time prerequisites](../README.md#first-time-prerequisites). Run the wizard, start the local ComfyUI build, and connect an agent. Select **Finish setup** with **Open Render Bridge now** checked. In the installed app, select **Start server** and confirm the agent can reconnect.
2. **In-place upgrade.** Stop Render Bridge and exit its tray app if present. Run the same release installer, select the existing ComfyUI build and Render Bridge installation folder, then choose **Install Render Bridge**. Check the installed version, settings, and agent connection. [Windows update steps](../README.md#update-manually-on-windows)
3. **Report the result.** Include the Windows and Render Bridge versions, ComfyUI type and version, the install or upgrade step, and what happened. If a step fails, include the exact error or a redacted screenshot. Keep tokens, private paths, and raw logs out of public feedback.

### Package the release

Build from the source commit intended for release. Pass `-DocsCommit (git rev-parse HEAD)` to `./installer/build-windows.ps1` so the installer opens guides from that commit. Make the source commit available in the public repository before sharing the installer.

Copy the release installer to `RenderBridgeSetup.exe` and calculate its checksum. The clean PC checks use those same executable bytes.

```powershell
Get-FileHash -Algorithm SHA256 RenderBridgeSetup.exe
```

Create a draft GitHub release and attach the unsigned executable, its checksum, and third-party notices. Label the installer unsigned in the release notes. Verify that the draft installer matches the file tested on the clean Windows PC, and check every draft asset before publishing. GitHub locks the release tag and assets on publication. After publishing, verify that the [latest release](https://github.com/BlackRune-LLC/render-mcp-bridge/releases/latest) and [stable installer link](https://github.com/BlackRune-LLC/render-mcp-bridge/releases/latest/download/RenderBridgeSetup.exe) point to the new version. [GitHub immutable releases](https://docs.github.com/en/code-security/how-tos/secure-your-supply-chain/establish-provenance-and-integrity/prevent-release-changes)

## macOS and Linux

Run `cargo build --release --locked --manifest-path installer/Cargo.toml` on the target platform.

Build on Apple silicon macOS and test the packaged app from Finder and Terminal. Verify the optional `.command` shortcut and wizard-owned process shutdown. Use Developer ID signing and notarization for a public macOS download. [Apple distribution guidance](https://developer.apple.com/developer-id/)

Build the Linux x64 installer against the oldest distribution you plan to support. Test startup, the folder chooser, the application-menu shortcut, and shutdown in a normal desktop session. Record the distro, display session, and runtime-library requirements with the asset. Include a checksum and third-party notices.
