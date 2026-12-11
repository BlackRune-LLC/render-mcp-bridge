# One Windows image implementation plan

**Goal:** Ship a single Windows image under the existing updater asset name and install those same bytes as RenderBridge.exe.

**First change:** Use one Render Bridge resource and select setup or app from the executable path and verified installation ownership. Keep the legacy update command and its recognized previous executable. Keep repair and uninstall available in the installed image.

1. In `installer/src/shortcuts.rs`, add a Windows fixture for the direct installed path, matching bytes and an unrelated destination. In `installer/src/main.rs`, cover argument-free setup and app launch using the same identity checks.
2. Change `installer/build.rs`, Windows product resources and `installer/build-windows.ps1` to build one image. Preserve the stable release asset name. Run a scratch debug build and check its Windows version resource.
3. Cover successful cleanup, identity mismatch and unverifiable paths in a headless Windows fixture. Reuse verified file handles for setup, update and uninstall cleanup. Keep download files on cancellation or failure and display a retained path if cleanup cannot finish.
4. Run the Windows suite with host diagnostics excluded and Python unittest discovery in isolation. Request an independent review against this change and the approved layout. Stop after review and report the PR before starting transactional migration, entry repointing and the completed update screen.
