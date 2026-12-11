# Windows memory comparison

Use `compare.ps1` to compare release monitor binaries and their matching Python servers against an idle loopback stub and an unreachable loopback port. The comparison starts the monitors on private Windows desktops and uses fresh fixture data for every server and monitor. It does not need an installed Render Bridge, ComfyUI, or an existing credential. The managed fixture servers create their own credentials in the output directory.

Build app-role binaries in scratch from the revisions you want to compare, with the x64 MSVC toolchain. Keep each binary under a different name and keep its matching source checkout. Use the same Python executable and dependencies for every variant when their requirement files match.

```powershell
$env:RENDER_BRIDGE_ROLE = 'app'
$env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'target-feature=+crt-static') -join [char]31
cargo build --release --locked --target x86_64-pc-windows-msvc --manifest-path installer/Cargo.toml --target-dir C:\scratch\target
```

Pass the path to a Windows virtual environment's `Scripts\python.exe` to record the launcher separately. `-Dependencies` points at that environment's `Lib\site-packages` after installing `requirements.txt`, or a separate directory installed with `python -m pip install --target <directory> -r requirements.txt`.

```powershell
./tools/memory-soak/compare.ps1 -Out C:\scratch\memory -Minutes 35 -IntervalSeconds 30 `
    -Python C:\scratch\venv\Scripts\python.exe -Dependencies C:\scratch\venv\Lib\site-packages `
    -Builds 'old=C:\scratch\bin\old.exe=C:\scratch\old-source', 'new=C:\scratch\bin\new.exe=C:\scratch\new-source'
```

`summary.csv` reports private memory, working set, and private-memory growth from the first sample at or after five minutes through the end of the run. Short runs use a shorter warm-up. `soak.csv` has every sample, including process handles, threads, and CPU time. Module lists and private allocation maps help explain startup differences. Graphics drivers and other software on the host affect these measurements, so compare repeated runs and private allocation profiles before attributing a difference to code.

After the comparison exits, remove its output directory, including the disposable credentials, and the scratch binaries when you are done with them.

## Managed engine smoke test

Run `managed_idle.py` with the scratch virtual environment that has the pinned dependencies. Pass a separate app-role build and an existing scratch directory.

```powershell
& <scratch-venv-python> -B tools/memory-soak/managed_idle.py <app-binary> <scratch-directory>
```

The test launches a disposable installation on a private Windows desktop and uses a loopback engine stand-in. It checks that work and unknown queues prevent idle stop, that MCP and CLI requests wake a single ready engine, and that startup failures can be retried. It also checks an externally launched process and samples the private memory and working set of the entire app process tree while the engine is stopped. The test removes its disposable profile after it exits.

Pass `--tray-regression` to register a notification area on that private desktop and verify that the app has a registered tray window and a hidden panel. This mode keeps the engine through busy and unknown queue states, verifies it stops after a continuous idle window, then wakes it once via the CLI. It submits no prompts.
