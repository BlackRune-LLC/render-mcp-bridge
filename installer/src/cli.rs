use crate::setup;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "Usage: Render Bridge cli [--data-dir PATH] wake | list | describe TOOL | call TOOL [JSON | --stdin]";
const PROTOCOL: &str = "2025-11-25";
const TOKEN_LIMIT: u64 = 4096;
const MESSAGE_LIMIT: u64 = 64 * 1024 * 1024;
const INVALID_RESPONSE: &str = "The local MCP server returned an invalid response.";

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> ExitCode {
    #[cfg(windows)]
    attach_parent_console();

    match execute(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let _ = writeln!(io::stderr().lock(), "{message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn attach_parent_console() {
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    };

    // Release builds use the Windows GUI subsystem. Attach to an existing
    // console only for CLI invocations that need standard handles.
    unsafe {
        let handles = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|kind| {
            (
                kind,
                GetStdHandle(kind)
                    .ok()
                    .filter(|handle| !handle.is_invalid()),
            )
        });
        if handles.iter().any(|(_, handle)| handle.is_none())
            && AttachConsole(ATTACH_PARENT_PROCESS).is_ok()
        {
            for (kind, handle) in handles {
                if let Some(handle) = handle {
                    let _ = SetStdHandle(kind, handle);
                }
            }
        }
    }
}

fn execute(mut args: impl Iterator<Item = OsString>) -> Result<(), String> {
    let first = args.next().ok_or(USAGE)?;
    let (directory, command) = if first == "--data-dir" {
        let path = args.next().filter(|path| !path.is_empty()).ok_or(USAGE)?;
        let directory = setup::resolve_path(&PathBuf::from(path))
            .map_err(|_| "The Render Bridge data directory could not be resolved.")?;
        (Some(directory), args.next().ok_or(USAGE)?)
    } else {
        (None, first)
    };
    let args: Vec<_> = args
        .map(|arg| arg.into_string().map_err(|_| USAGE))
        .collect::<Result<_, _>>()?;
    let action = match (command.to_str(), args.as_slice()) {
        (Some("list"), []) => Action::List,
        (Some("wake"), []) => Action::Call("start_comfyui", json!({})),
        (Some("describe"), [name]) if !name.is_empty() => Action::Describe(name),
        (Some("call"), [name]) if !name.is_empty() => Action::Call(name, json!({})),
        (Some("call"), [name, input]) if !name.is_empty() => {
            Action::Call(name, parse_arguments(input)?)
        }
        _ => return Err(USAGE.into()),
    };

    let directory = match directory {
        Some(path) => path,
        None => default_directory()?,
    };
    let token_path = setup::mcp_token_path(&directory)?;
    let mut token = String::new();
    File::open(token_path)
        .and_then(|file| file.take(TOKEN_LIMIT + 1).read_to_string(&mut token))
        .map_err(|_| "The private MCP token file is missing or unreadable.")?;
    let credential = token.trim();
    if token.len() as u64 > TOKEN_LIMIT
        || credential.len() < 32
        || !credential
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("The private MCP token file is invalid.".into());
    }

    let port = setup::mcp_port(&directory)?;
    let mut client = Client::new(port, credential);
    let output = serde_json::to_string(&client.perform(action)?)
        .map_err(|_| "The MCP result could not be encoded as JSON.")?;
    if output.contains(credential) {
        return Err("The MCP response contained the private token.".into());
    }
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{output}")
        .and_then(|_| stdout.flush())
        .map_err(|_| "The MCP result could not be written to stdout.".into())
}

fn default_directory() -> Result<PathBuf, String> {
    #[cfg(windows)]
    if cfg!(render_bridge_app)
        && !setup::data_dir_overridden()
        && let Some(data) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.parent()?.to_path_buf()))
        && crate::update_handoff::is_installed_monitor(&data)
    {
        return Ok(data);
    }
    setup::data_dir()
}

enum Action<'a> {
    List,
    Describe(&'a str),
    Call(&'a str, Value),
}

fn parse_arguments(input: &str) -> Result<Value, &'static str> {
    const INVALID: &str = "Tool arguments must be a JSON object.";
    let value: Value = if input == "--stdin" {
        serde_json::from_reader(io::stdin().lock().take(MESSAGE_LIMIT + 1))
    } else {
        serde_json::from_str(input)
    }
    .map_err(|_| INVALID)?;
    value.is_object().then_some(value).ok_or(INVALID)
}

struct Client<'a> {
    agent: ureq::Agent,
    url: String,
    token: &'a str,
    protocol: String,
}

impl<'a> Client<'a> {
    fn new(port: u16, token: &'a str) -> Self {
        Self {
            agent: setup::loopback_agent(Duration::from_secs(120)),
            url: format!("http://127.0.0.1:{port}/mcp"),
            token,
            protocol: PROTOCOL.into(),
        }
    }

    fn perform(&mut self, action: Action<'_>) -> Result<Value, String> {
        let init = self.post(
            "initialize",
            Some(1),
            json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": {"name": "render-bridge-cli", "version": env!("CARGO_PKG_VERSION")}
            }),
        )?;
        self.protocol = init["protocolVersion"]
            .as_str()
            .filter(|version| {
                version.len() == 10
                    && version.bytes().enumerate().all(|(index, byte)| {
                        if matches!(index, 4 | 7) {
                            byte == b'-'
                        } else {
                            byte.is_ascii_digit()
                        }
                    })
            })
            .ok_or(INVALID_RESPONSE)?
            .into();
        self.post("notifications/initialized", None, json!({}))?;
        match action {
            Action::List => Ok(json!({ "tools": self.tools()? })),
            Action::Describe(name) => self
                .tools()?
                .into_iter()
                .find(|tool| tool["name"].as_str() == Some(name))
                .ok_or_else(|| "No MCP tool has that name.".into()),
            Action::Call(name, arguments) => {
                let confirms = matches!(
                    name,
                    "download_model"
                        | "download_model_pack"
                        | "repair_model_pack"
                        | "resume_model_pack"
                ) || (name == "set_start_at_sign_in"
                    && arguments["enabled"] == true);
                if confirms {
                    self.agent = setup::loopback_agent(Duration::from_secs(320));
                }
                let result = self.post(
                    "tools/call",
                    Some(2),
                    json!({ "name": name, "arguments": arguments }),
                )?;
                if result["isError"].as_bool() == Some(true) {
                    if confirms {
                        let message = result["content"][0]["text"].as_str().unwrap_or_default();
                        // Only surface known confirmation outcomes. Other errors can contain private paths.
                        for status in [
                            "Denied by the user.",
                            "The confirmation expired.",
                            "The desktop app is unavailable.",
                            "The desktop app is closing.",
                            "The desktop app closed before confirming the operation.",
                            "The confirmation queue is full.",
                            "The agent disconnected.",
                        ] {
                            if message.contains(status) {
                                return Err(status.into());
                            }
                        }
                    }
                    return Err(
                        "The MCP tool reported an error. Check the tool name, arguments, and server status.".into(),
                    );
                }
                Ok(result)
            }
        }
    }

    fn tools(&self) -> Result<Vec<Value>, &'static str> {
        let mut tools = Vec::new();
        let mut seen = HashSet::new();
        let mut params = json!({});
        loop {
            let result = self.post("tools/list", Some(2), params)?;
            tools.extend(
                result["tools"]
                    .as_array()
                    .ok_or(INVALID_RESPONSE)?
                    .iter()
                    .cloned(),
            );
            let Some(cursor) = result.get("nextCursor").filter(|value| !value.is_null()) else {
                return Ok(tools);
            };
            let cursor = cursor.as_str().ok_or(INVALID_RESPONSE)?;
            if seen.len() >= 100 || !seen.insert(cursor.to_owned()) {
                return Err(INVALID_RESPONSE);
            }
            params = json!({ "cursor": cursor });
        }
    }

    fn post(&self, method: &str, id: Option<u32>, params: Value) -> Result<Value, &'static str> {
        let mut request = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if let Some(id) = id {
            request["id"] = json!(id);
        }
        let mut response = self.agent
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", &self.protocol)
            .send_json(request)
            .map_err(|error| match error {
                ureq::Error::StatusCode(401 | 403) => "The local MCP server rejected the private token.",
                ureq::Error::StatusCode(_) => "The local MCP server rejected the request.",
                _ => "Could not complete the request to the local MCP server. Check that Render Bridge is running.",
            })?;

        let Some(id) = id else {
            return (response.status() == 202)
                .then(|| json!({}))
                .ok_or(INVALID_RESPONSE);
        };
        if response.status() != 200 {
            return Err(INVALID_RESPONSE);
        }
        let kind = response
            .headers()
            .get("Content-Type")
            .and_then(|header| header.to_str().ok())
            .and_then(|header| header.split(';').next());
        let message: Value = match kind {
            Some("application/json") => response
                .body_mut()
                .with_config()
                .limit(MESSAGE_LIMIT)
                .read_json()
                .map_err(|_| INVALID_RESPONSE)?,
            Some("text/event-stream") => read_event(
                BufReader::new(
                    response
                        .body_mut()
                        .with_config()
                        .limit(MESSAGE_LIMIT)
                        .reader(),
                ),
                id,
            )?,
            _ => return Err(INVALID_RESPONSE),
        };
        if message["id"].as_u64() != Some(u64::from(id)) || message["jsonrpc"] != "2.0" {
            return Err(INVALID_RESPONSE);
        }
        if message.get("error").is_some() {
            return Err("The local MCP server reported a protocol error.");
        }
        message
            .get("result")
            .filter(|result| result.is_object())
            .cloned()
            .ok_or(INVALID_RESPONSE)
    }
}

fn read_event(mut reader: impl BufRead, id: u32) -> Result<Value, &'static str> {
    let mut line = String::new();
    let mut data = String::new();
    while reader.read_line(&mut line).map_err(|_| INVALID_RESPONSE)? != 0 {
        let field = line.trim_end_matches(['\r', '\n']);
        if let Some(chunk) = field.strip_prefix("data:") {
            data.push_str(chunk.strip_prefix(' ').unwrap_or(chunk));
            data.push('\n');
        } else if field.is_empty() && !data.is_empty() {
            let message: Value = serde_json::from_str(&data).map_err(|_| INVALID_RESPONSE)?;
            if message["id"].as_u64() == Some(u64::from(id)) {
                return Ok(message);
            }
            data.clear();
        }
        line.clear();
    }
    Err(INVALID_RESPONSE)
}
