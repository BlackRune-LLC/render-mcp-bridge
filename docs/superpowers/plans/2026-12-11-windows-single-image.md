# Windows app migration implementation plan

**Goal:** Ship a single Windows image under the existing updater asset name and install those same bytes as RenderBridge.exe.

PR #40 merged the first change, including the Windows cleanup regression.

1. Extend the three existing Windows upgrade fixtures to expect links to RenderBridge.exe and retained data and sign-in choices after migration.
2. Detect only verified previous installations and historical attached sign-in links. For a migration, write the shortcut intent before applying changes. Stage links beside their destinations and move only the opened, verified former links. Recover interruption from the verified backups and the persisted intent.
3. Update the Installed apps entry after shell changes. Retire the verified old executable and marker after committing the shell entries. Keep and report the exact path when Windows still holds the old image. Show the two migration checks in the completed update window only when proved.
4. Run the Windows Rust suite and Python unittest discovery with isolated paths. Run a separate headless profile check where isolation is available and request independent review before merging into release/next.
