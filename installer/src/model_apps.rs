//! Setup steps and configuration for apps that run local language models
//! and use Render Bridge as an MCP server. The private token is never put in
//! a copied configuration: each one asks the user to supply it.

/// An app that can use Render Bridge's tools with a local or subscription
/// model.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ModelApp {
    #[default]
    LmStudio,
    OpenCode,
    OpenWebUi,
    ClaudeDesktop,
}

pub(crate) const ALL: [ModelApp; 4] = [
    ModelApp::LmStudio,
    ModelApp::OpenCode,
    ModelApp::OpenWebUi,
    ModelApp::ClaudeDesktop,
];

/// The placeholder a copied configuration uses for the token.
pub(crate) const TOKEN_PLACEHOLDER: &str = "PASTE_TOKEN_HERE";

impl ModelApp {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::LmStudio => "LM Studio",
            Self::OpenCode => "OpenCode with Ollama",
            Self::OpenWebUi => "Open WebUI",
            Self::ClaudeDesktop => "Claude Desktop",
        }
    }

    /// The guide section for this app.
    pub(crate) fn anchor(self) -> &'static str {
        match self {
            Self::LmStudio => "lm-studio",
            Self::OpenCode => "opencode-with-ollama-or-another-local-server",
            Self::OpenWebUi => "open-webui",
            Self::ClaudeDesktop => "claude-desktop",
        }
    }

    /// What to do in the app, in order.
    pub(crate) fn steps(self) -> &'static [&'static str] {
        match self {
            Self::LmStudio => &[
                "Use LM Studio 0.3.17 or newer and a model that supports tool use.",
                "In the right sidebar, open the Program tab, choose Install, then Edit mcp.json.",
                "Add the render-bridge entry below inside mcpServers and save.",
                "Replace PASTE_TOKEN_HERE with the contents of the private token file.",
                "LM Studio asks before each tool call. Allow Render Bridge's tools when it asks.",
            ],
            Self::OpenCode => &[
                "Install Ollama and pull a model that supports tools, such as a recent Qwen or Llama.",
                "Save the configuration below as opencode.json in the .config\\opencode folder of your user profile, or merge it into the one you have. It is for OpenCode 2.",
                "Set RENDER_BRIDGE_TOKEN in your user environment to the contents of the private token file, then start OpenCode from a new terminal.",
                "For LM Studio or another OpenAI-style server, change baseURL to that server's address ending in /v1.",
                "Choose an Ollama model with /models, then ask the agent to call server_status.",
            ],
            Self::OpenWebUi => &[
                "Use Open WebUI 0.6.32 or newer, signed in as an administrator.",
                "Open Settings, then Integrations (External Tools in older versions), and add a connector of type MCP (Streamable HTTP).",
                "Paste the address below. Choose Bearer authentication and paste the contents of the private token file as the key.",
                "If Open WebUI runs in Docker, it cannot reach 127.0.0.1 on this computer: turn on network access in Settings, Server and use the Network MCP endpoint instead.",
                "In a chat, turn on Render Bridge under Tools. Models with native tool calling work best.",
            ],
            Self::ClaudeDesktop => &[
                "Install Node.js 18 or newer. Claude Desktop starts the small mcp-remote bridge with it.",
                "In Claude Desktop, open Settings, Developer, Edit Config, and add the render-bridge entry below inside mcpServers.",
                "Replace PASTE_TOKEN_HERE with the contents of the private token file, keeping the word Bearer and the space before it.",
                "Quit Claude Desktop completely and open it again.",
                "This uses your Claude subscription. Custom connectors in Settings, Connectors cannot reach this computer: they connect from Anthropic's servers.",
            ],
        }
    }

    /// The configuration to paste, for the MCP address `url`.
    pub(crate) fn config(self, url: &str) -> String {
        let url = json_string(url);
        let token = TOKEN_PLACEHOLDER;
        match self {
            Self::LmStudio => format!(
                r#"{{
  "mcpServers": {{
    "render-bridge": {{
      "url": {url},
      "headers": {{ "Authorization": "Bearer {token}" }}
    }}
  }}
}}"#
            ),
            Self::OpenCode => format!(
                r#"{{
  "$schema": "https://opencode.ai/config.json",
  "providers": {{
    "ollama": {{ "settings": {{ "baseURL": "http://127.0.0.1:11434/v1" }} }}
  }},
  "mcp": {{
    "servers": {{
      "render-bridge": {{
        "type": "remote",
        "url": {url},
        "headers": {{ "Authorization": "Bearer {{env:RENDER_BRIDGE_TOKEN}}" }},
        "oauth": false
      }}
    }}
  }}
}}"#
            ),
            Self::OpenWebUi => serde_json::from_str::<String>(&url).unwrap_or_default(),
            Self::ClaudeDesktop => format!(
                r#"{{
  "mcpServers": {{
    "render-bridge": {{
      "command": "npx",
      "args": ["-y", "mcp-remote", {url}, "--transport", "http-only",
               "--allow-http", "--header", "Authorization:${{RENDER_BRIDGE_AUTH}}"],
      "env": {{ "RENDER_BRIDGE_AUTH": "Bearer {token}" }}
    }}
  }}
}}"#
            ),
        }
    }
}

fn json_string(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configurations_are_valid_json_with_the_address_and_no_token() {
        let url = "http://127.0.0.1:8189/mcp";
        for app in ALL {
            let config = app.config(url);
            if app == ModelApp::OpenWebUi {
                assert_eq!(config, url);
                continue;
            }
            let value: serde_json::Value = serde_json::from_str(&config).unwrap();
            let text = value.to_string();
            assert!(text.contains(url), "{app:?}");
            assert!(!app.steps().is_empty());
            match app {
                ModelApp::LmStudio => {
                    assert_eq!(value["mcpServers"]["render-bridge"]["url"], url);
                    assert_eq!(
                        value["mcpServers"]["render-bridge"]["headers"]["Authorization"],
                        format!("Bearer {TOKEN_PLACEHOLDER}")
                    );
                }
                ModelApp::OpenCode => {
                    let server = &value["mcp"]["servers"]["render-bridge"];
                    assert_eq!(server["type"], "remote");
                    assert_eq!(server["oauth"], false);
                    assert_eq!(
                        server["headers"]["Authorization"],
                        "Bearer {env:RENDER_BRIDGE_TOKEN}"
                    );
                }
                ModelApp::ClaudeDesktop => {
                    let server = &value["mcpServers"]["render-bridge"];
                    assert_eq!(server["args"][2], url);
                    assert_eq!(server["args"][7], "Authorization:${RENDER_BRIDGE_AUTH}");
                    assert_eq!(
                        server["env"]["RENDER_BRIDGE_AUTH"],
                        format!("Bearer {TOKEN_PLACEHOLDER}")
                    );
                }
                ModelApp::OpenWebUi => unreachable!(),
            }
        }
    }

    #[test]
    fn an_unusual_address_stays_valid_json() {
        let config = ModelApp::LmStudio.config("http://host\"x/mcp");
        let value: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert_eq!(
            value["mcpServers"]["render-bridge"]["url"],
            "http://host\"x/mcp"
        );
    }
}
