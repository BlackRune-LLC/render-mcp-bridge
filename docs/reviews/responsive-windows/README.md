# Render Bridge resize review

## Contact sheets

The eight sheets contain 2,016 frames of 42 views. Each row shows the same view at its minimum, narrow, short, default, 4K, and ultrawide sizes. The labels below each image show the measured client size in pixels. Select a sheet to view it at full size.

| Effective scale | B2 Dark | B4 Light |
| --- | --- | --- |
| 100% | [Dark at 100%](dark-100.png) | [Light at 100%](light-100.png) |
| 125% | [Dark at 125%](dark-125.png) | [Light at 125%](light-125.png) |
| 150% | [Dark at 150%](dark-150.png) | [Light at 150%](light-150.png) |
| 200% | [Dark at 200%](dark-200.png) | [Light at 200%](light-200.png) |

The review includes the Jobs sizes and queue states, workspace inventory and empty states, the pipeline dialogs, Settings, quit and its waiting states, agent confirmation, uninstall and its results, the setup wizard and Python approval, first render, and the update windows and transfer states. [Measured capture sizes](capture-sizes.csv)

## Large-window comparisons

Jobs, Models, and Pipelines share the same fixture data on both sides of each comparison. The images show 100% effective scaling. The sheets above include all four scales.

| Client size | B2 Dark | B4 Light |
| --- | --- | --- |
| 3840 × 2160 | [4K dark before and after](wide-dark-4k.png) | [4K light before and after](wide-light-4k.png) |
| 3440 × 1440 | [Ultrawide dark before and after](wide-dark-ultrawide.png) | [Ultrawide light before and after](wide-light-ultrawide.png) |

- Jobs keeps the running job readable alongside a wider queue. Large windows show up to 12 pending jobs in columns, using the existing queue response. The compact view still shows two pending jobs and the remaining count.
- Models uses up to three file columns and shows more rows in tall windows. Nodes lays out its inventory groups side by side when there is room.
- Pipelines gives the graph more height and width while keeping the inspector readable.
- Connect, Settings, and setup center their content and limit line length. The standalone agent confirmation and update progress group their details and actions in centered dialogs on large windows.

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

The captures come from the native Windows client on private desktops, with programmatic window resizes and fixture data. The harness changes egui's effective pixels per point to exercise the four scaling factors. The operating system's display settings stay in place. 4K and ultrawide targets are 3840 × 2160 and 3440 × 1440 client pixels. Windows owns the file picker, elevation prompt, and notification layout.

All 34 targeted tests passed. The layout test renders the same size matrix without a window and checks that selected headings and actions are visible and do not overlap. Separate checks cover wide queue and model columns, graph expansion, centered forms, and scrolling at minimum size while actions stay visible. The existing 4.5:1 contrast test covers the built-in text colors in both themes.

To reproduce the captures, build the test binary with `cargo test --locked --manifest-path installer/Cargo.toml --no-run`, then pass it to `tools/capture-responsive.ps1 -TestBinary <test-executable> -Out <captures>`. Assemble the sheets with `python tools/responsive-contact-sheets.py <captures> <review-output>`. Use `-Screen`, `-Size`, and `-FullSize` to capture specific client frames.

For the large-window comparison sheets, capture `jobs-large`, `models`, and `pipelines` at `-Scale 100 -Size 4k,ultrawide -FullSize` from both versions with the same fixture jobs and models. Supply the two capture folders to the sheet script with `--compare-wide <before> <after>`.
