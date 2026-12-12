# Render Bridge resize review

## Contact sheets

The eight sheets contain 2,016 frames of 42 views. Each row shows the same view at its minimum, narrow, short, default, 4K, and ultrawide sizes. The labels show the measured client size and the effective UI scale. Select a sheet to view it at full size.

| Windows display scale | B2 Dark | B4 Light |
| --- | --- | --- |
| 100% | [Dark at 100%](dark-100.png) | [Light at 100%](light-100.png) |
| 125% | [Dark at 125%](dark-125.png) | [Light at 125%](light-125.png) |
| 150% | [Dark at 150%](dark-150.png) | [Light at 150%](light-150.png) |
| 200% | [Dark at 200%](dark-200.png) | [Light at 200%](light-200.png) |

The review includes the Jobs sizes and queue states, workspace inventory and empty states, the pipeline dialogs, Settings, quit and its waiting states, agent confirmation, uninstall and its results, the setup wizard and Python approval, first render, and the update windows and transfer states. [Measured capture sizes](capture-sizes.csv)

## Large-window comparisons

Each comparison shows Jobs, Models, Pipelines, Connect, and Settings with the same fixture data. The before images come from PR #44 at 100% Windows display scale. The after images use the same display scale and Render Bridge automatically draws at 2.25 pixels per point on 4K and 2.125 on ultrawide. Text, buttons, rows, and graph labels scale together.

| Client size | B2 Dark | B4 Light |
| --- | --- | --- |
| 3840 × 2160 | [4K dark before and after](wide-dark-4k.png) | [4K light before and after](wide-light-4k.png) |
| 3440 × 1440 | [Ultrawide dark before and after](wide-dark-ultrawide.png) | [Ultrawide light before and after](wide-light-ultrawide.png) |

- Jobs keeps the running job readable alongside a wider queue. 4K and ultrawide show up to 12 pending jobs in columns. The compact view shows two pending jobs and the remaining count.
- Models uses up to three file columns and shows more rows in tall windows. Nodes lays out its inventory groups side by side when there is room.
- Pipelines gives the graph more height and width while keeping the inspector readable.
- Connect, Settings, and setup center their content and limit line length. Each native window scales independently. A compact Settings or confirmation window keeps its own scale while the main workspace is maximized.

The existing Ctrl+Plus and Ctrl+Minus shortcuts adjust scale in the focused window. Ctrl+0 resumes automatic scaling in that window.

## Findings and fixes

| Where | What changed | Evidence |
| --- | --- | --- |
| Settings on a short window | The side rail previously cut off the bottom tabs. Short windows put every tab above the scrollable page, and the minimum height is 320 logical pixels. | [Before](before-settings-short.png) · [After](after-settings-short.png) |
| Update at minimum size | The title and lower action row extended past the edges. The title and explanatory copy now scroll above two reserved action rows. | [Before](before-update-minimum.png) · [After](after-update-minimum.png) |
| Applying an update in a short window | The old minimum height could hide the progress message. The minimum is now 260 logical pixels high, and the title uses a compact treatment on short, narrow windows. | [Before](before-update-apply-minimum.png) · [After](after-update-apply-minimum.png) |
| Uninstall at minimum size | The bottom edge of the confirmation was cut off. The body now scrolls above the complete Cancel and Uninstall buttons, with a visible scrollbar when needed. | [Before](before-uninstall-minimum.png) · [After](after-uninstall-minimum.png) |
| Agent confirmation | Longer facts and warning text could push actions down. The details scroll while the Allow and Don't allow buttons and countdown sit in a separate footer. | [Long confirmation at minimum size](after-confirm-minimum.png) |
| Jobs and quit dialogs | Their explanatory text and queue details scroll above the actions when vertical space is limited. | Contact sheets |
| Pipelines and compact workspaces | The graph retains readable node labels with horizontal scrolling. Short workspaces leave more vertical room for content by omitting the repeated header description. | Contact sheets |

The standalone windows retain their native resize behavior. Embedded dialogs follow the size of their host window.

## Verification

The captures come from the native Windows client on private desktops, with fixture data and programmatic client resizes. The harness simulates four Windows display scales and uses the same automatic scaling code as the app. 4K and ultrawide targets are 3840 × 2160 and 3440 × 1440 client pixels. Windows controls the file picker, elevation prompt, and notification layout.

All 2,016 native frames reached their requested client dimensions within two pixels. The 20 large-window frames captured again after the keyboard zoom fix matched the earlier Auto frames pixel for pixel.

The layout test renders the same size matrix without a window and checks that selected headings and actions are visible and do not overlap. Separate checks cover wide queue and model columns, graph expansion, centered forms, and scrolling at minimum size while actions stay visible. The scale tests check the cap, the Windows display scale floor, and independent viewport and pointer coordinates. The existing 4.5:1 contrast test covers the built-in text colors in both themes.

To reproduce the captures, build the test binary with `cargo test --locked --manifest-path installer/Cargo.toml --no-run`, then pass it to `tools/capture-responsive.ps1 -TestBinary <test-executable> -Out <captures>`. Assemble the sheets with `python tools/responsive-contact-sheets.py <captures> <review-output>`. Use `-Screen`, `-Size`, and `-FullSize` to capture specific client frames.

For the large-window comparison sheets, capture `jobs-large`, `models`, `pipelines`, `connect`, and `settings` at `-Scale 100 -Size 4k,ultrawide -FullSize` from both versions. Supply the two capture folders to the sheet script with `--compare-wide <before> <after>`.
