# Connect agents to Render Bridge

Run Render Bridge and ComfyUI on the render host. Run your MCP client on that machine or on another device with a route to Render Bridge. The client needs Streamable HTTP and either a bearer-token field or custom HTTP request headers. Choose **HTTP** or **Streamable HTTP** in clients that offer several transport types. [MCP transport specification](https://modelcontextprotocol.io/specification/latest/basic/transports)

## Let your agent connect

### During installation

1. In the Windows installer, open **Connect**. If setup manages the server, select **Start & Verify**. Select **Copy agent setup prompt**.
2. Paste the prompt into the client you want to configure. For a server managed by setup, the prompt includes the exact local MCP URL and the path to the private token file. The agent can use the file through its private client settings. If you attached to an existing listener, replace the placeholders with the MCP URL and private credential reference that the client can use.
3. Approve any requested edit to your user-scope client config. If the client needs to reload its configuration, reopen it and ask it to call `server_status`.
4. For a managed installation, use **First render** for an optional PNG test. **Finish setup** stops the server processes the wizard started. In the installed Windows panel, select **Start server** to reconnect your agent. For an attached server, select **Close setup**.

### Connect after installation

1. Open **Render Bridge** from Windows Start or its notification-area icon. For a managed server that is offline, select **Start server**.
2. Select **Connect** to open **Connect an agent**. Use **Copy agent setup prompt** under the default **Any agent** choice to connect a client on the render host. A managed server's prompt supplies its local MCP URL and private token file path. For manual setup, use **Copy address** and the private token file path from the prompt.
3. For a client on another device, choose **Another device** and select **Copy agent setup prompt**. Replace the placeholders with the URL and private credential reference that the agent can use. Use the same approach when the panel is attached to an existing listener. [Connect from another device](#connect-from-another-device)
4. Verify the connection with `server_status` in the client. Open a fresh session if it needs to reload its MCP configuration. For a managed server, open **Connect → First render test** for a PNG check after starting the server.

To return to **Connect** in the setup wizard, reopen the wizard and choose **Open existing setup** on **Prerequisites**. For a custom installation folder, choose **Browse for an installation** and select that folder.

### Use the local command line

On the render host, run the installed Render Bridge executable with the
`cli` subcommands while its local MCP server is running. The executable
uses the installation's MCP port and reads its private token file. Use
`cli --data-dir PATH ...` to select another local data directory explicitly.
For a server started with a custom port or token file, set `MCP_PORT`
(unless the data directory already has a saved port) or `MCP_TOKEN_FILE`
to match that server. `MCP_TOKEN_FILE` holds the file path.

In PowerShell 7, set `$bridge` to the path of the installed
`RenderBridge.exe`, then use a pipeline to wait for the windowed
executable and capture its output.

```powershell
$tools = & $bridge cli list | ConvertFrom-Json
$tool = & $bridge cli describe server_status | ConvertFrom-Json
$status = & $bridge cli call server_status | ConvertFrom-Json
$awake = & $bridge cli wake | ConvertFrom-Json
$pipeline = '{"name":"My workflow"}' | & $bridge cli call export_pipeline --stdin | ConvertFrom-Json
```

`list` returns an object with a `tools` array. `describe` returns the
selected tool definition, including its `inputSchema`. `call` returns the
MCP tool result, including its `content` and, when the tool supplies it,
`structuredContent`. Pass an optional JSON object as one argument, or use
`--stdin` and pipe a UTF-8 JSON object to avoid shell quoting. Omit the
argument for an empty object. Success writes one JSON value to stdout.
Failure writes a diagnostic to stderr and exits nonzero. In PowerShell,
check `$LASTEXITCODE`. From an interactive cmd prompt, use
`cmd /d /s /c ""%BRIDGE_EXE%" cli list"` with `BRIDGE_EXE` set to the app
path and check `%ERRORLEVEL%`. A spawned process can capture stdout and
stderr directly. Treat results containing
signed links, prompts, or private paths accordingly.

When the Windows desktop app started the active Bridge, these authenticated MCP
tools are available through `cli call` as well.

| Tool | What it does |
| --- | --- |
| `check_prerequisites` | Checks Python and WinGet availability, detects running local ComfyUI builds, and checks the configured build's API, asset-folder pairing, launch support, and starter model availability. It returns readiness and local ports without executable or asset paths. |
| `get_server_options`, `get_network_state` | Read saved options and refresh the current listener, eligible private IPv4 addresses and Tailscale status. The network result identifies a public URL override by presence only. |
| `set_memory_options` | Save the RAM fallback switch and optionally the amount of system RAM to reserve. The Bridge uses the new settings on its next start. |
| `inspect_comfy_queue` | Returns running and pending counts, up to 100 IDs in each list, and node progress when available. `external_or_untracked` identifies jobs outside this Bridge's recent and active job records. |
| `list_installed_models` | Refreshes installed model identifiers, reported local folders and matching catalog links. Pass `next_offset` as `offset` for the next page. |
| `verify_model_pack` | Starts a read-only size and checksum check for the exact `name` from `list_model_packs`. Poll `model_pack_status` with the returned `transfer_id` for progress, verified count, missing files and mismatches. |
| `export_setup_config` | Returns reusable setup JSON under `settings`, including the configured local paths. |
| `get_custom_theme`, `export_custom_theme` | Return the saved custom palette as `theme`, or null when using the default palette. |
| `apply_custom_theme`, `import_custom_theme`, `reset_custom_theme` | Apply or import a version 1 theme object under `theme`, or remove it and restore the default colors. Theme objects use `name` and optional `dark` and `light` maps of color roles to `#RRGGBB` values. |

These calls leave ComfyUI's lifecycle unchanged. Queue and model checks need
the configured ComfyUI API to be reachable. Setup and theme exports return data
for the caller to save. Theme import takes JSON data from the caller.

For example, to allow fallback with a 12 GiB system RAM reserve, pass the same JSON as an MCP tool argument or through the CLI.

```powershell
'{"ram_fallback":true,"min_free_ram_gb":12}' | & $bridge cli call set_memory_options --stdin
```

Omit `min_free_ram_gb` to keep the saved reserve. Read the active settings and spill estimate in `server_status`. [Memory estimate reference](configuration.md#model-memory-estimates)

### Rotate the connection token

1. Stop Render Bridge for the installation you want to rotate. Use **Stop server** if the panel started it, or stop the server in the terminal that launched it.
2. Stop every Render Bridge instance that uses this token file. In the installed panel, open **Connect**, choose **Rotate token**, then **Confirm rotation**. The replacement goes into the installation's private token file.
3. Start Render Bridge again. Update each client's private token or secret from that file, including the secret provisioned on any other device. Reopen clients that need to reload their configuration and call `server_status` to verify access.

After restart, the old token and previously signed upload and download URLs are invalid. Request new file URLs when needed. For a terminal installation, stop Render Bridge and run `setup_render_bridge.py rotate-token --confirm` with your usual Python launcher and the server's data directory, listen address, port, and token file settings.

### Paste a connection prompt

For terminal setup, start Render Bridge, replace the two bracketed values below, and paste the prompt into the intended client. The default MCP URL on the render host is `http://127.0.0.1:8189/mcp`. For a client on another device, establish its [secure connection](#connect-from-another-device) and provision the token privately on that device first. Use that device's reachable URL and its own token file path or secret name.

```text
Connect this MCP client to Render Bridge at [MCP URL] using Streamable HTTP. On this device, the bearer token is available from [private token file path or configured secret name].

Use the token through this client's private authentication settings. Add or update a user-scoped server and preserve my other settings. Keep the name of an existing entry for this endpoint. For a new entry, choose a name allowed by my client, such as render-bridge. Ask me first if you need permission to edit my settings. Keep the token out of chat, logs, and command-line arguments.

Verify the connection with the read-only server_status tool. If this session can't reload its MCP configuration, tell me to restart the client or open a fresh session and run the same check.
```

## Configure the client

1. Start Render Bridge so it creates its private token file. Setup displays its path. The default is `%LOCALAPPDATA%\Render Bridge\token.txt` on Windows or `${XDG_DATA_HOME:-$HOME/.local/share}/render-bridge/token.txt` on macOS and Linux. Installations from before 0.3.0 use `comfy-mcp` as the folder name until they move.
2. Add a user-scoped server with a unique name your client accepts, such as `render-bridge`. If an entry already points to this endpoint, keep its name. Use the Render Bridge URL ending in `/mcp`. The default on the render host is `http://127.0.0.1:8189/mcp`. For a client on another device, use the URL from [Connect from another device](#connect-from-another-device).
3. If the client asks for a bearer token, supply the token value. If it asks for a header, use `Authorization` with value `Bearer <token>`. Give that credential to trusted agents with access to the server's tools and asset records. Keep it in the client's secret storage, environment, or private user settings.

The environment-based examples below read `RENDER_BRIDGE_TOKEN` from the client's environment. Use the client's secret manager if it provides environment variables. To use a private token file on the client device, substitute its path in one of the commands below and launch the client from the same shell.

```powershell
$env:RENDER_BRIDGE_TOKEN = (Get-Content -LiteralPath 'C:\path\to\private-token.txt' -Raw).Trim()
```

```sh
export RENDER_BRIDGE_TOKEN="$(cat /path/to/private-token.txt)"
```

An IDE, remote workspace, or hosted agent may run its MCP client in a separate environment. Provide the secret and network route there.

### Claude Code

Merge the `render_bridge` entry into the existing `mcpServers` object in your user configuration, typically `~/.claude.json` or `%USERPROFILE%\.claude.json`. For a custom profile, edit the corresponding user config. Open Claude Code and check the connection with `/mcp`. [Claude Code MCP configuration](https://code.claude.com/docs/en/mcp#user-scope)

```json
{
  "mcpServers": {
    "render_bridge": {
      "type": "http",
      "url": "http://127.0.0.1:8189/mcp",
      "headers": { "Authorization": "Bearer ${RENDER_BRIDGE_TOKEN}" }
    }
  }
}
```

### Codex

Add the table to your user `config.toml`, typically under `~/.codex` or `%USERPROFILE%\.codex`. If you set `CODEX_HOME`, use that directory. Check the entry with `codex mcp list` and verify it in a fresh session. [Codex MCP configuration](https://learn.chatgpt.com/docs/extend/mcp?surface=cli)

```toml
[mcp_servers.render_bridge]
url = "http://127.0.0.1:8189/mcp"
bearer_token_env_var = "RENDER_BRIDGE_TOKEN"
tool_timeout_sec = 600.0
```

### VS Code Copilot

For the Copilot harness, merge the entry into the Copilot user MCP configuration, typically `~/.copilot/mcp-config.json` or `%USERPROFILE%\.copilot\mcp-config.json`. Use `COPILOT_HOME` when configured. Select the server's tools in the intended session. [VS Code MCP configuration reference](https://code.visualstudio.com/docs/agents/reference/mcp-configuration)

```json
{
  "mcpServers": {
    "render_bridge": {
      "type": "http",
      "url": "http://127.0.0.1:8189/mcp",
      "headers": { "Authorization": "Bearer ${RENDER_BRIDGE_TOKEN}" },
      "tools": ["*"]
    }
  }
}
```

### OpenCode, Gemini CLI, and Antigravity

Use the same MCP address and bearer value with the fields below. Merge the entry into your private user configuration and keep your existing settings.

| Client | User configuration | Streamable HTTP and bearer fields |
| --- | --- | --- |
| OpenCode | Add your server under `mcp.servers` in `~/.config/opencode/opencode.json` or `opencode.jsonc`. OpenCode V1 used `mcp` directly. | Set `type` to `"remote"`, set `url` to your MCP address, set `oauth` to `false`, and set `headers.Authorization` to `"Bearer {env:RENDER_BRIDGE_TOKEN}"`. Check with `opencode mcp list`. [OpenCode MCP configuration](https://opencode.ai/docs/mcp-servers/#remote) · [OpenCode V1 configuration](https://opencode.ai/docs/migrate-v1/#mcp-servers) |
| Gemini CLI | Add `render-bridge` under `mcpServers` in `~/.gemini/settings.json`. Use a name without an underscore so Gemini's policy engine can identify the server. | Set `httpUrl` to your MCP address and `headers.Authorization` to `"Bearer ${RENDER_BRIDGE_TOKEN}"`. Check with `gemini mcp list`. [Gemini CLI HTTP headers](https://geminicli.com/docs/tools/mcp-server/#http-based-mcp-server-with-custom-headers) · [Gemini CLI settings](https://geminicli.com/docs/reference/configuration/) |
| Google Antigravity | Add your server under `mcpServers` in your private `mcp_config.json`. In the App, open **Customizations → Installed → MCP Servers** and use **Copy Config File Path**. The standard CLI and IDE user config is `~/.gemini/config/mcp_config.json`. | Set `serverUrl` to your MCP address and supply `headers.Authorization` as `"Bearer <token>"`, replacing the placeholder privately. [Google Antigravity MCP configuration](https://antigravity.google/docs/mcp#custom-headers) |

Open a fresh session if the client needs to reload its settings, then call `server_status`. If a client requires HTTPS, use the private HTTPS setup below.

## Local and subscription model apps

Apps that run language models on this computer can use Render Bridge's tools too. In the app, open **Connect**, choose **Model apps**, and choose the app: Connect shows its steps and a configuration to copy with this installation's address. The configuration never contains the token: paste the contents of the private token file where the steps say, and keep it out of anything you share. Choose a model that supports tool calling. Local models plan tool calls more slowly than hosted ones, so start with `server_status` and a small render. If the language model and ComfyUI share one GPU, see [Share the GPU with local language models](../README.md#share-the-gpu-with-local-language-models).

### LM Studio

Use LM Studio 0.3.17 or newer. In the right sidebar, open **Program**, choose **Install**, then **Edit mcp.json**, and add this entry inside `mcpServers`. LM Studio asks before each tool call. [LM Studio MCP](https://lmstudio.ai/docs/app/mcp)

```json
"render-bridge": {
  "url": "http://127.0.0.1:8189/mcp",
  "headers": { "Authorization": "Bearer PASTE_TOKEN_HERE" }
}
```

### OpenCode with Ollama or another local server

OpenCode is a coding agent that can use Ollama's models. This is the OpenCode 2 configuration, saved as `opencode.json` in `.config\opencode` in your user profile. Set `RENDER_BRIDGE_TOKEN` in your user environment to the token, then start OpenCode from a new terminal and pick a model with `/models`. For LM Studio, vLLM, llama.cpp, or another OpenAI-style server, add it as a provider with that server's address ending in `/v1` instead of Ollama. [OpenCode providers](https://opencode.ai/docs/providers/) · [OpenCode MCP servers](https://opencode.ai/docs/mcp-servers/)

```json
{
  "$schema": "https://opencode.ai/config.json",
  "providers": {
    "ollama": { "settings": { "baseURL": "http://127.0.0.1:11434/v1" } }
  },
  "mcp": {
    "servers": {
      "render-bridge": {
        "type": "remote",
        "url": "http://127.0.0.1:8189/mcp",
        "headers": { "Authorization": "Bearer {env:RENDER_BRIDGE_TOKEN}" },
        "oauth": false
      }
    }
  }
}
```

### Open WebUI

Use Open WebUI 0.6.32 or newer, as an administrator. Open **Settings → Integrations** (**External Tools** in older versions), add a connector of type **MCP (Streamable HTTP)**, enter the MCP address, choose **Bearer**, and paste the token as the key. In a chat, turn Render Bridge on under **Tools**. If Open WebUI runs in Docker, `127.0.0.1` is the container itself: turn on network access below and use the **Network MCP endpoint**. [Open WebUI MCP](https://docs.openwebui.com/features/mcp)

### Claude Desktop

Claude Desktop reaches a server on this computer through the `mcp-remote` bridge, which needs Node.js 18 or newer. Claude Desktop starts it with `npx -y`, which downloads the `mcp-remote` package from the npm registry, without asking, when npm does not already have it cached. Render Bridge does not start it. Open **Settings → Developer → Edit Config**, add this entry inside `mcpServers`, replace the placeholder, and restart Claude Desktop fully. The header has no space after the colon because Claude Desktop on Windows does not keep spaces inside arguments. [Connect local servers](https://modelcontextprotocol.io/docs/develop/connect-local-servers) · [mcp-remote](https://github.com/geelen/mcp-remote)

```json
"render-bridge": {
  "command": "npx",
  "args": ["-y", "mcp-remote", "http://127.0.0.1:8189/mcp", "--transport", "http-only",
           "--allow-http", "--header", "Authorization:${RENDER_BRIDGE_AUTH}"],
  "env": { "RENDER_BRIDGE_AUTH": "Bearer PASTE_TOKEN_HERE" }
}
```

### Subscription plans

- **Claude Code** signed in with a Claude plan and **Codex** signed in with a ChatGPT plan use the same configuration as with an API key: see [Claude Code](#claude-code) and [Codex](#codex).
- **Claude Desktop** uses your Claude plan through the entry above.
- **Custom connectors in claude.ai and ChatGPT** connect from those companies' servers, so they cannot reach `127.0.0.1` or a private address. They need a public HTTPS address, which Render Bridge does not provide. Use one of the apps above instead.

## Connect from another device

Choose a LAN or private VPN route to Render Bridge from the environment running the client. Keep ComfyUI's backend API, usually on port 8188, on the render host.

### Network access from the app

On Windows, open **Settings → Server** (or **Server options** in setup), select **Let agents on other devices connect**, and choose one of this computer's private addresses: a home or office network address such as `192.168.x.x` or `10.x.x.x`, or a Tailscale `100.x.x.x` address. Setup picks the Tailscale address when there is one, and the list marks it. Save, then stop and start the server. **Connect** shows the **Network MCP endpoint**, under **This computer** and **Another device**, such as `http://192.168.1.20:8189/mcp`. Give the client that address and the same bearer token. Signed file links then use the network address first, so they work on both devices.

The server keeps listening on `127.0.0.1` too, and every request still needs the token. If this computer does not have the saved address when the server starts, for example before Wi-Fi or Tailscale connects at sign-in, the server serves this computer at once and keeps trying the address, every 2 seconds for a minute and every 30 seconds after that. `server_status` reports `network_listening`, and signed links leave out the network address until it works. To keep a home network address from changing, reserve it for this computer in your router. Requests on a home or office network are not encrypted, so use one you trust, or a Tailscale address, which encrypts the connection. Other `100.x.x.x` addresses, which some internet providers use, are not Tailscale and get the same caution. If Windows asks whether Python may use the network, allow private networks only. Public addresses are refused.

### Tailscale

Tailscale is a free private network for your own devices. Each device signs in with the same account and gets a `100.x.x.x` address, and traffic between them is encrypted, so an agent on your laptop can reach this computer from home, work, or a phone hotspot. [Tailscale on Windows](https://tailscale.com/kb/1022/install-windows)

1. On this computer, open **Settings → Server** (or **Server options** in setup). The **Tailscale** section shows whether it is installed and connected.
2. If it is not installed, select **Install Tailscale** and approve the administrator prompt, or use **Download from tailscale.com**.
3. Select **Sign in to Tailscale** and sign in in your browser, then **Check again**. If Tailscale is installed but off, select **Open Tailscale** and connect it.
4. Select **Use the Tailscale address**, save, and stop and start the server.
5. On the other device, install Tailscale and sign in with the same account. Give its agent the **Network MCP endpoint** from **Connect**, such as `http://100.101.102.103:8189/mcp`, and the token.

### SSH tunnel for one device

If the render host already runs an SSH server reachable on your LAN or private VPN, leave Render Bridge bound to `127.0.0.1:8189`. On the client device, replace `user@render-host` with your SSH destination and keep the command running. Use the same available port at both ends so the default signed file URLs also work on the client device. [OpenSSH port forwarding](https://man.openbsd.org/ssh.1#L)

```sh
ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:8189:127.0.0.1:8189 user@render-host
```

Configure a client that accepts loopback HTTP with `http://127.0.0.1:8189/mcp`. The SSH tunnel encrypts the connection between the two devices.

### HTTPS on a private network

1. Give the reverse proxy a hostname reachable by the client and a TLS certificate the client trusts, such as `render.example.com`. Restrict reachability to your LAN or private network using the proxy host's firewall or that network's access controls.
2. Route `/mcp`, `/files/`, and `/upload/` to Render Bridge at `http://127.0.0.1:8189` on the render host. Set the upstream `Host` to `127.0.0.1:8189`, or your configured loopback host and port. Preserve the HTTP method, authentication and MCP headers, paths, and query strings. Stream MCP responses without proxy buffering, allow the intended upload size, and omit signed query strings and authorization headers from proxy logs. [NGINX proxy directives](https://nginx.org/en/docs/http/ngx_http_proxy_module.html)
3. Set `PUBLIC_URLS` to the client-facing **base URL** in the environment that starts Render Bridge. To run this setup from a terminal, stop any Render Bridge session on that port and run the launcher from the source directory with the same user data directory you set up. Replace the example hostname with yours.

**Windows PowerShell**

```powershell
$env:MCP_HOST = '127.0.0.1'
$env:MCP_PORT = '8189'
$env:PUBLIC_URLS = 'private=https://render.example.com,local=http://127.0.0.1:8189'
py -3 .\setup_render_bridge.py start
```

**macOS or Linux**

```sh
MCP_HOST=127.0.0.1 MCP_PORT=8189 PUBLIC_URLS='private=https://render.example.com,local=http://127.0.0.1:8189' python3 setup_render_bridge.py start
```

Add `https://render.example.com/mcp` to the client. Keep the terminal launcher running while the client uses it. The same access requirements apply to a hosted agent. Use an approved connector or a runtime on the private network if the service cannot reach your private endpoint directly.

The server supports explicit direct binding using `MCP_ALLOW_REMOTE=1`, a specific listen address in `MCP_HOST`, and a client-visible `PUBLIC_URLS`. Keep that listener inside an encrypted, access-controlled network. Use the loopback-and-HTTPS proxy setup for TLS at the client-facing endpoint.

## Verify access and transfer files

Open a fresh session in the intended client and call `server_status`, `list_jobs`, then `list_models`. Use the client's server or tools panel to confirm the tools are available. Verify a connection with actual tool calls if you use a secret store or environment-variable authentication. The installer's saved-configuration check can recognize the address without resolving the client's secret.

- **File downloads.** Use the `url` returned by the tool, or choose a reachable entry in `urls`. Render Bridge uses the first `PUBLIC_URLS` entry for the default link. Signed links include their own credential and expire.
- **File uploads.** Call `upload_link` with the local file's name. Send the file with an HTTP `PUT` that includes its length, such as the `curl -T` command returned by the tool. Use the returned filename and subfolder with `source="input"` for tools that take a file reference. Each upload link works once. Use the entire signed URL, including its query string, and keep it private.
- **Endpoint or authentication error.** From the render host, check `http://127.0.0.1:8189/health`. It reports process and ComfyUI status. If the client gets HTTP 401 from `/mcp`, check the bearer value, secret environment, and proxy header forwarding. If the client times out, check the tunnel, private route, and firewall from the client's environment.
- **Tools work but file links fail.** Check that the link uses an address reachable by the device downloading or uploading the file. Set `PUBLIC_URLS` on the terminal launcher and restart it if the advertised address is wrong. Check expiration, query-string forwarding, and upload limits at the proxy.
- **ComfyUI is stopped or paused.** Use the host controls below, or open the ComfyUI launcher and check the GPU mode on the render host. Check `COMFY_URL` if the Bridge is listening but the backend fails.

## Control the render host

These tools use the same bearer-authenticated `/mcp` endpoint as the render tools. A client on another device uses its configured private connection. The desktop control channel stays on the render host.

| Tool | What it does |
| --- | --- |
| `get_gpu_mode` | Read `images`, `local-llm`, or `gaming`. |
| `set_gpu_mode(mode)` | Use the same state as the app's mode switches. Local LLM and Gaming modes pause new image work and let running and queued ComfyUI work finish before models unload. Images mode allows new renders and asks configured local LLM servers to unload if that option is enabled. |
| `start_comfyui` | Wait for the configured engine API. Returns `running` after a successful launch or `already_running` when the engine is already available. The local `cli wake` command calls this tool. |
| `stop_comfyui` | Stop ComfyUI if the app owns it and both the Bridge and ComfyUI are idle. An already stopped build returns `stopped`. |
| `restart_comfyui` | Apply the stop safeguards, then launch the saved build. An already stopped build can be launched directly. |

Start, stop and restart require a Bridge launched by the desktop app. A terminal or attached Bridge can read and set its own GPU mode. Use the original launcher for an externally started ComfyUI. Stop and restart refuse while a queue check is unavailable or work is active. Direct clients of ComfyUI can submit independently of Render Bridge, so coordinate with anyone using ComfyUI directly before changing its lifecycle.

With the desktop app and its Bridge running, a render job or tool that needs ComfyUI wakes an idle engine automatically. `server_status` returns `comfyui_state` set to `"idle_stopped"` after an automatic stop, so checking status leaves it asleep. Switch to Images mode before requesting a wake.

## Desktop catalog tools

These tools use the bearer-authenticated `/mcp` endpoint and require Render Bridge to be launched by the desktop app. Use the names returned by the list tools.

| Tool | What it does |
| --- | --- |
| `list_nodes(offset=0)` | Read loaded node names, titles, origins, categories, modules, and versions from the active ComfyUI build. Pass back `next_offset` to page through the inventory. |
| `list_node_packs()` | Read the desktop app's managed node packs, their repositories and commits, and whether each is enabled. |
| `list_model_packs()` | List the model packs available in the Models catalog, their licenses, and their files and sizes. |
| `download_model_pack(name)` | Start downloading missing files from the named pack. |
| `repair_model_pack(name)` | Verify installed files in the named pack, replace mismatches with catalog copies, and keep backups. Use download to fetch absent files. |
| `model_pack_status(transfer_id=None)` | Check the current or most recent model transfer for this installation. Reports phase, bytes processed, total bytes, and the result when it finishes. |
| `cancel_model_pack(transfer_id)` | Request cancellation of the named transfer ID. Poll its status until it settles. Completed files and resumable partial files stay on disk. |
| `list_pipelines()` | List saved workflow names and built-in pipeline revisions. |
| `export_pipeline(name, builtin=False, revision=None)` | Return a saved workflow as ComfyUI API JSON. Use `builtin=True` for Wan Animate 2 to export its MCP tool and arguments. Omit the revision for the latest saved options or the defaults if none are saved. |
| `copy_finished_assets(destination)`, `asset_copy_status(copy_id)` | Copy from the active output folder to the configured `library` or `backup`. Start with an idle ComfyUI queue. The copy preserves existing files and reports progress, skips, and problems. |
| `pause_model_pack(transfer_id)`, `resume_model_pack(transfer_id)` | Pause an in-progress MCP download or repair. Poll `model_pack_status` until it reports `paused`, then resume the same ID and target plan. Partial files stay on disk. |
| `inspect_staged_node_pack()`, `discard_staged_node_pack(stage_id)` | Read the current Nodes workspace stage, its pinned revision, file count, dependency and startup-hook findings, and upstream references. Supply its stage ID to discard it. Stage and install source from the desktop app. |
| `open_pipeline(name)`, `validate_pipeline_draft(workflow)`, `save_pipeline(name, workflow, revision=None)` | Open a named API graph and get its revision. Edit, assign model names, or undo in your local draft. Validate against the running engine. Pass the revision to replace the same name, or omit it and use a new name to import or duplicate. |
| `validate_builtin_pipeline(variant, options=None)`, `save_builtin_pipeline_revision(variant, options=None)` | Validate dependencies and typed options for Wan Animate 2. Save a ready `distilled` or `full-quality` draft to a numbered revision. |
| `test_pipeline(name, revision)`, `pipeline_test_status(job_id)` | Test the exact saved graph with Images mode on and the engine running and idle. Test runs accept a limited set of built-in local image nodes and registered input or model names. Poll for status and output references. |
| `first_render_challenge()`, `verify_first_render_receipt(signed_path)` | Get the setup challenge and starter render arguments. After the render, pass the signed `/files/…` path and query from that render. Verification returns a 96 × 96 preview as hex RGBA pixels. |

Model transfers use the desktop downloader's pinned catalog URLs, size and SHA-256 checks, and existing local folders registered with ComfyUI. A download or repair returns a transfer ID immediately. Start one transfer at a time and use status to follow scanning, verification and downloads. After resuming, byte totals reflect the files still to finish. The desktop app retains the latest transfer and asset copy status for the active installation. It retains the 32 most recent test IDs while open. Workspace operations that validate dependencies or inspect the queue require a running engine. [Model and pipeline guide](pipelines.md)

## Desktop settings tools

These tools require an authenticated connection to a Bridge started by the Windows desktop app. The app must still be running and connected to that installation. Sign-in preferences and update checks are available from the installed panel.

| Tool | What it does |
| --- | --- |
| `get_app_diagnostics()` | Returns app version, service status, running and queued counts when available, and whether local crash logs exist. Log contents, job IDs, addresses, paths, and credentials are omitted. |
| `get_appearance()` | Reads the saved theme preference as `dark`, `light`, or `system`. |
| `set_appearance(theme)` | Saves and applies one of those three preferences. |
| `get_start_at_sign_in()` | Reads whether Windows has a sign-in shortcut for this installation. |
| `set_start_at_sign_in(enabled)` | Enables or disables the verified shortcut for this installation. Supply a JSON boolean. |
| `check_app_update()` | Checks the official stable release metadata and returns the installed version, whether an update is available, its version, and whether it is a different build of the same version. |
| `get_storage_folders()` | Returns the Bridge data folder, ComfyUI root, input and output, default and selected model roots, and optional asset library and backup folders. Unset selections are `null`. ComfyUI can register additional per-category model folders. |

Update checks fetch release metadata without fetching an installer. Storage results include local directory names and may reveal account names. The tools take no destination path or release URL. App installation, updates, repair, uninstall, custom node changes, network and server changes, token rotation, and changes to storage locations are desktop actions.

## Confirm an agent action

Render Bridge asks in the desktop app before an agent can download, repair, or
resume a model transfer, or turn on **Start at sign-in**. When the app is in the
notification area, click the notification or open the app to answer. Requests
expire after five minutes. The tool returns the decision and, for an approved
transfer, a transfer ID you can follow with `model_pack_status`. The same
confirmation applies to MCP and `cli call`. Set your MCP client's tool timeout
to allow at least five minutes if you want it to wait for the full countdown.

Use `download_model_pack` for built-in packs or `download_model` for a public,
root-level Hugging Face `.safetensors` file. Provide the repository, full commit
ID, filename and a model category registered with ComfyUI. Render Bridge checks registered folders before prompting. It wakes app-managed
ComfyUI when needed. Start attached builds through their usual launcher. The app reads the source's
licence, size and checksum before showing the download prompt.
