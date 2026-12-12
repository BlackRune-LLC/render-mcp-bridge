# Render Bridge screen themes

Select an image to view it at full size. These Windows captures use fixture data from the native app on a private desktop.

| Screen | B2 Lifted graphite | B4 Light graphite |
| --- | --- | --- |
| Models | [![Models in B2](dark-models.png)](dark-models.png) | [![Models in B4](light-models.png)](light-models.png) |
| Pipelines | [![Pipelines in B2](dark-pipelines.png)](dark-pipelines.png) | [![Pipelines in B4](light-pipelines.png)](light-pipelines.png) |
| Nodes | [![Nodes in B2](dark-nodes.png)](dark-nodes.png) | [![Nodes in B4](light-nodes.png)](light-nodes.png) |
| Connect | [![Connect in B2](dark-connect.png)](dark-connect.png) | [![Connect in B4](light-connect.png)](light-connect.png) |
| Settings | [![Settings in B2](dark-settings.png)](dark-settings.png) | [![Settings in B4](light-settings.png)](light-settings.png) |
| Quit | [![Quit in B2](dark-quit.png)](dark-quit.png) | [![Quit in B4](light-quit.png)](light-quit.png) |
| Agent confirmation | [![Confirmation in B2](dark-confirm.png)](dark-confirm.png) | [![Confirmation in B4](light-confirm.png)](light-confirm.png) |
| First-run setup | [![First-run setup in B2](dark-first-run.png)](dark-first-run.png) | [![First-run setup in B4](light-first-run.png)](light-first-run.png) |
| First render | [![First render in B2](dark-first-render.png)](dark-first-render.png) | [![First render in B4](light-first-render.png)](light-first-render.png) |
| Update available | [![Update available in B2](dark-update.png)](dark-update.png) | [![Update available in B4](light-update.png)](light-update.png) |
| Applying an update | [![Applying an update in B2](dark-update-apply.png)](dark-update-apply.png) | [![Applying an update in B4](light-update-apply.png)](light-update-apply.png) |
| Update finished | [![Update finished in B2](dark-update-complete.png)](dark-update-complete.png) | [![Update finished in B4](light-update-complete.png)](light-update-complete.png) |

The palette tests require a minimum contrast ratio of 4.5:1 for enabled text, including body text, navigation, links, hints, status messages, and action labels. To reproduce the captures, build the test executable with `cargo test --locked --manifest-path installer/Cargo.toml --no-run` and pass its path to `tools/capture-screens.ps1` with an output directory.
