# Handoff: Render Bridge app memory (Windows)

The next job on this branch is to make the Render Bridge app (the Windows panel, `--job-monitor`) as light on memory as it can be. This note says where the branch stands, what the app's memory is made of as far as it was measured, and where to look first. It was written on 2026-12-10, when the leak fix was finished and the work changed hands.

## Where the branch stands

- `4186de2` fixes the leak. The app started a new thread every few seconds: `setup::loopback_agent` used ureq's default resolver, which starts a thread per request when a timeout is set, and `load_controls` in `main.rs` started a thread for every Render Bridge server check. With an OpenGL context open, the NVIDIA driver keeps about 51 KB for every thread the process starts, so the app grew without end. The fix resolves loopback hosts on the calling thread (`setup::LoopbackResolver`) and runs the server check on one reused worker (`BridgeProbe` in `main.rs`). The test `poll_thread_tests::monitor_polling_reuses_its_threads` counts thread starts with a TLS callback and fails on the old code (75 thread starts in 25 polls).
- `bc4d54b` sets the version to 0.4.2 (Cargo, lockfile, both `.rc` files and the regenerated `.res` files). It was committed before the plan changed and was left as it is.
- The 0.4.2 changelog entry describes the leak fix.
- Not done: the Windows installer build and the pull request.
- Gates on `bc4d54b` with the changelog entry: `cargo test --locked -- --include-ignored` 201 passed; `cargo fmt --check` clean; `cargo clippy --all-targets` shows only the warnings that were already there (none in changed lines); `python -B -m unittest discover` 113 OK in a fresh virtual environment.

## Soak numbers

35 minutes, all four side by side, each minimized on its own hidden desktop with a fresh fixture data folder. "Reachable" points at a running ComfyUI (status reads only, no jobs). "Unreachable" points at an unused port. Private memory in MB; growth per hour is taken from minute 5 to the end, after warm-up.

| Build | ComfyUI | 1 min | 5 min | 35 min | Growth per hour |
|---|---|---|---|---|---|
| 0.4.1 (`4a9d9ba`) | reachable | 87.4 | 114.7 | 265.3 | 301 MB/h |
| 0.4.1 (`4a9d9ba`) | unreachable | 87.0 | 111.0 | 240.2 | 258 MB/h |
| fixed (`4186de2`) | reachable | 136.5 | 141.4 | 144.9 | 7 MB/h |
| fixed (`4186de2`) | unreachable | 136.3 | 140.8 | 143.6 | 6 MB/h |

The fixed build is flat apart from one step of about 2 MB in each run (reachable near minute 18, unreachable near minute 33). A soak of several hours would show whether those steps settle or are a slow drift. The installed 0.4.1 app that prompted this work held 7.4 GB after about 26 hours, which matches about 300 MB/h.

## What the fixed build's ~140 MB is made of

### Measured

- Private bytes: 136 MB at 1 minute, about 141 MB from minute 3 on.
- Committed private memory (`VirtualQueryEx`, `MEM_PRIVATE`), fixed build, reachable, at 30 minutes, 135 MB in all:
  - one region with a 1 GB reservation: 45 MB committed. In 0.4.1 the same kind of region is where the leak goes (41 MB at 150 s, 190 MB at 30 minutes), and it grows with thread starts.
  - three regions with 32 MB reservations: 32 MB, most of it in one region of about 29 MB. Present and flat in both builds.
  - 36 regions with 1 to 30 MB reservations: 52 MB. 0.4.1 has only 14 to 15 MB here. The fixed build has regions 0.4.1 does not, about 36 MB together: 15.7 MB and 3.2 MB (each in a 15.8 MB reservation), 8 MB, a second 4 MB, two more of 2 MB, and one of 0.9 MB. They are the same at 150 s and at 30 minutes, so they come early and do not grow. Who allocates them is not known (see the first idea below).
  - about 30 small regions: 1.7 MB.
  - 17 or 18 thread stacks.
- The other ~10 MB of private bytes is outside `MEM_PRIVATE` (written pages of loaded modules).
- Rust heap, live bytes, measured with a counting global allocator in an instrumented build of the 0.4.1 code: about 6.6 MB and flat. It includes the two Segoe UI faces the app reads from the Windows fonts folder (`theme.rs`, about 1.9 MB together). The same instrument in the fixed build showed a flat heap, but its level was not recorded, so the fixed build's heap size is not known.
- Graphics modules loaded (96 modules in all): `opengl32`, `nvoglv64`, `nvgpucomp64`, `nvspcap64` (NVIDIA), `d3d11`, `dxgi`, `D3D10Warp`, `Microsoft.Internal.WarpPal`, `dwrite`, `uxtheme`, `Comctl32`.
- A standalone probe with only a hidden window and a live OpenGL context grew 123 MB in 120 s while starting threads (about 51 KB per thread). The same probe without a GL context, and the GL probe without thread starts, stayed flat.

### Estimated, not measured

- Most of the 1 GB and 32 MB regions (about 77 MB together) belong to the NVIDIA OpenGL driver (heaps, command buffers, shader compiler state), because in 0.4.1 they are not Rust heap and they react to thread starts only when a GL context exists.
- The fixed build's extra ~36 MB has an unknown owner and is probably heap memory. Its reservations (1, 2, 4, 8, then two of 15.8 MB) are the shape of a Windows heap growing segment by segment, and the fully committed 2, 4 and 8 MB blocks look like single large allocations. It may be the app's own Rust heap (for example a large buffer kept per check) and not the driver, which is why it is the first thing to check below.
- On 0.4.1 code, about 80 MB of the ~90 MB early level is graphics driver and OS memory, and less than 10 MB is the app's own Rust data.

## Ideas, most promising first

1. **Find the ~40 MB the fixed build holds over 0.4.1 from the first minute** (136 vs 87 MB at 1 minute, 141 vs 115 MB at 5 minutes, and the extra regions above). First, wrap the fixed build's global allocator in a counter of live and peak bytes (a few lines around `std::alloc::System`) and log them every minute: if the live or peak heap is tens of MB, the extra is the app's own allocations, and a heap profile of one queue check and one server check will name them. If the heap stays near 6 MB, build `4186de2` twice, once with only the `setup.rs` change and once with only the `main.rs` change, soak each for 5 minutes next to 0.4.1, and name the regions with a read-only tool such as Sysinternals VMMap. Check: private bytes at 3 minutes near 100 MB, with `monitor_polling_reuses_its_threads` still passing.
2. **Hold no graphics context while the panel is hidden.** Most of the memory is the OpenGL driver. When the panel is hidden to the notification area, the app could close the eframe window and run the tray and the queue check without a GL context, creating the window again only when it is opened. This is the biggest saving, perhaps 100 MB or more while hidden, but it changes how the app's window lives, so it belongs with the UI upgrade. Check: soak with the panel hidden; private bytes should fall to the 20 to 40 MB range.
3. **Try eframe's wgpu renderer instead of glow.** `installer/Cargo.toml` enables `glow`. With wgpu on Windows the app would use Direct3D 12 (or Vulkan) and not load `nvoglv64`. It may be lighter or heavier, and it is a bigger dependency, so measure before deciding. It might also remove the per-thread driver cost. Check: the same 35-minute soak, plus the thread-churn probe.
4. **Smaller app data.** Fonts (two Segoe UI faces plus egui's default fonts), the glyph atlas and texture sizes, and fewer long-lived threads (each one has a stack). Small gains of a few MB. Check: the counting allocator and the region map.
5. **Keep the leak closed.** Any new timer or periodic work in the app must not start a thread per tick: `monitor_polling_reuses_its_threads` should stay green, and new periodic paths should be added to it.

## How to build and run the soak

The soak lives in `tools/memory-soak/`: `soak.ps1`, `HiddenDesktop.cs` (starts a program on a desktop that is never shown, so no window or tray icon appears on yours; the tray icon fails to register there, which is expected) and `VmMap.cs` (read-only map of committed private memory by allocation base).

Build an app-role binary into a scratch folder of your own, from PowerShell in the repository:

```powershell
$env:RENDER_BRIDGE_ROLE = 'app'
$env:CARGO_ENCODED_RUSTFLAGS = "-C`u{1f}target-feature=+crt-static"
cargo build --release --locked --target x86_64-pc-windows-msvc --manifest-path installer/Cargo.toml --target-dir <scratch>\target
Copy-Item <scratch>\target\x86_64-pc-windows-msvc\release\render-bridge-setup.exe <scratch>\bin\new.exe
```

For the 0.4.1 comparison, `git archive 4a9d9ba` into another scratch folder and build it the same way. `installer/build-windows.ps1` builds the same app binary on its way to the installer.

Run it with PowerShell 7:

```powershell
pwsh tools/memory-soak/soak.ps1 -Out <scratch>\soak -Name soak35 -Minutes 35 -IntervalSeconds 60 -Runs `
  'old-up=<scratch>\bin\old.exe=http://127.0.0.1:8188=7', 'old-down=<scratch>\bin\old.exe=http://127.0.0.1:47613=7', `
  'new-up=<scratch>\bin\new.exe=http://127.0.0.1:8188=7', 'new-down=<scratch>\bin\new.exe=http://127.0.0.1:47613=7'
```

Each run is `label=exe=comfyUrl=show`; show 7 is minimized, 4 a normal window. It writes `<Name>.csv` (private and working set MB, handles, threads, CPU seconds per sample), `<Name>.log` (PIDs and desktops), a module list at 60 s, and region maps at `-SnapshotAt` seconds and at the end. It stops only the PIDs it started, pass or fail. Run long soaks in the background and read the CSV at the end.

- Each run gets a fresh fixture data folder under `-Out` and an unused MCP port (47614). Never point it at a real installation.
- For the reachable case use a ComfyUI that is already running and do not queue jobs on it; the app only reads its queue and status. Do not start ComfyUI on a shared machine without the owner's word.
- Delete the `-Out` folder and your scratch builds when you are done.
