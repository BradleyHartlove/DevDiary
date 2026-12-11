//! A minimal Agent Client Protocol (ACP) client.
//!
//! We speak JSON-RPC 2.0 with the agent over one of two links:
//!
//! - **Command**: the app starts the agent as a child process, one message per
//!   line over stdin/stdout. This is the same contract the zip-ties bridge uses
//!   (`ZB_ACP_ARGV`), so the command can be a local agent (`claude-agent-acp`,
//!   `gemini --experimental-acp`) or a local bridge that relays elsewhere.
//! - **Remote**: a WebSocket, one message per text frame, authenticated with a
//!   bearer token. A zip-ties deployment serves this at
//!   `/api/v1/deployments/<id>/acp`; each socket is one session.
//!
//! We are the *client*. We send `initialize`, `session/new`, `session/prompt`
//! and `session/cancel`; the agent sends `session/update` notifications and
//! may ask us to `fs/read_text_file`, `fs/write_text_file` or
//! `session/request_permission`. File access goes through the `Host`, which
//! applies the workspace's rules.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest, http, Message};

use crate::error::{AppError, AppResult};
use crate::settings::{AgentKind, AgentProfile};

pub const PROTOCOL_VERSION: u64 = 1;

/// What the connection tells the UI.
#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AgentEvent {
    /// A `session/update` notification, passed through as-is.
    #[serde(rename_all = "camelCase")]
    Update { session_id: String, update: Value },
    /// The agent asks the user to approve something.
    #[serde(rename_all = "camelCase")]
    Permission {
        request_id: u64,
        session_id: String,
        tool_call: Value,
        options: Value,
    },
    /// A permission request the agent no longer needs answering (the turn was cancelled).
    #[serde(rename_all = "camelCase")]
    PermissionCancelled { request_id: u64 },
    /// The agent read or wrote a file through us.
    #[serde(rename_all = "camelCase")]
    FileAccess {
        path: String,
        write: bool,
        error: Option<String>,
    },
    /// A line the agent wrote to stderr (its log).
    Log { line: String },
    /// The agent process ended or the socket closed.
    #[serde(rename_all = "camelCase")]
    Exited {
        connection_id: u64,
        code: Option<i32>,
        /// Why, in words for the user, when we know (a remote agent's close).
        reason: Option<String>,
    },
}

/// What the connection needs from the app.
pub trait Host: Send + Sync + 'static {
    fn emit(&self, event: AgentEvent);
    fn read_text_file(&self, path: &str) -> AppResult<String>;
    fn write_text_file(&self, path: &str, content: &str) -> AppResult<()>;
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    /// Identifies this connection in `Exited` events.
    pub connection_id: u64,
    pub name: String,
    pub version: Option<String>,
    pub protocol_version: u64,
    pub load_session: bool,
    pub embedded_context: bool,
    pub image: bool,
    pub auth_methods: Value,
    /// Reached over a WebSocket: one session per connection, and it can only
    /// see files through us.
    pub remote: bool,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;
/// Open permission prompts: our request id → (session id, where to send the answer).
type Permissions = Arc<Mutex<HashMap<u64, (String, oneshot::Sender<Value>)>>>;

#[derive(Debug, Clone)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl From<RpcError> for AppError {
    fn from(e: RpcError) -> Self {
        if e.code == AUTH_REQUIRED {
            AppError::Agent("the agent needs you to sign in first".into())
        } else {
            AppError::Agent(e.message)
        }
    }
}

pub const AUTH_REQUIRED: i64 = -32000;
/// Ours, not the agent's: the link closed before the agent answered.
const CONNECTION_CLOSED: i64 = -32099;

static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// What arrives from the link.
enum Incoming {
    Message(String),
    Closed {
        code: Option<i32>,
        reason: Option<String>,
    },
}

/// What we hold to end the link.
enum Link {
    Process(Mutex<Option<Child>>),
    /// Sending (or dropping) closes the socket.
    Socket(Mutex<Option<oneshot::Sender<()>>>),
}

pub struct Connection {
    id: u64,
    pub remote: bool,
    out: mpsc::UnboundedSender<String>,
    link: Link,
    next_id: AtomicU64,
    pending: Pending,
    /// Set once the link is gone: why, for requests made after that.
    closed: Mutex<Option<String>>,
    permissions: Permissions,
    pub info: Mutex<Option<AgentInfo>>,
}

impl Connection {
    /// Opens the link to the agent and performs the `initialize` handshake.
    pub async fn start(
        profile: &AgentProfile,
        cwd: &std::path::Path,
        host: Arc<dyn Host>,
    ) -> AppResult<Arc<Connection>> {
        let (in_tx, mut in_rx) = mpsc::unbounded_channel();
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let remote = profile.kind == AgentKind::Remote;
        let link = if remote {
            open_socket(profile, in_tx, out_rx).await?
        } else {
            spawn_process(profile, cwd, &host, in_tx, out_rx)?
        };

        let id = NEXT_CONNECTION.fetch_add(1, Ordering::SeqCst);
        let conn = Arc::new(Connection {
            id,
            remote,
            out: out_tx,
            link,
            next_id: AtomicU64::new(1),
            pending: Arc::default(),
            closed: Mutex::new(None),
            permissions: Arc::default(),
            info: Mutex::new(None),
        });

        // Incoming messages → responses, notifications and requests.
        {
            let conn = Arc::downgrade(&conn);
            let host = host.clone();
            tokio::spawn(async move {
                let (mut code, mut reason) = (None, None);
                while let Some(m) = in_rx.recv().await {
                    match m {
                        Incoming::Message(line) => {
                            let Some(c) = conn.upgrade() else { break };
                            c.handle_line(&line, &host).await;
                        }
                        Incoming::Closed { code: c, reason: r } => {
                            (code, reason) = (c, r);
                            break;
                        }
                    }
                }
                // The agent is gone: fail whatever is still waiting.
                let c = conn.upgrade();
                if let Some(c) = &c {
                    if let Link::Process(child) = &c.link {
                        let child = child.lock().unwrap().take();
                        if let Some(mut ch) = child {
                            code = ch.try_wait().ok().flatten().and_then(|s| s.code());
                        }
                    }
                    let message = reason
                        .clone()
                        .unwrap_or_else(|| "the agent process exited".into());
                    let mut pending = c.pending.lock().unwrap();
                    *c.closed.lock().unwrap() = Some(message.clone());
                    for (_, tx) in pending.drain() {
                        let _ = tx.send(Err(RpcError {
                            code: CONNECTION_CLOSED,
                            message: message.clone(),
                            data: None,
                        }));
                    }
                }
                host.emit(AgentEvent::Exited {
                    connection_id: id,
                    code: if c.is_some() { code } else { None },
                    reason,
                });
            });
        }

        let result = conn
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "clientCapabilities": {
                        "fs": { "readTextFile": true, "writeTextFile": true },
                        "terminal": false
                    },
                    "clientInfo": {
                        "name": "dev-diary",
                        "title": "Dev Diary",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            )
            .await
            .map_err(|e| {
                if remote && e.code == CONNECTION_CLOSED {
                    AppError::Agent(e.message)
                } else {
                    AppError::Agent(format!(
                        "The agent didn't complete the ACP handshake: {}",
                        e.message
                    ))
                }
            })?;

        let caps = &result["agentCapabilities"];
        let info = AgentInfo {
            connection_id: conn.id,
            name: result["agentInfo"]["title"]
                .as_str()
                .or(result["agentInfo"]["name"].as_str())
                .unwrap_or(&profile.name)
                .to_string(),
            version: result["agentInfo"]["version"].as_str().map(String::from),
            protocol_version: result["protocolVersion"]
                .as_u64()
                .unwrap_or(PROTOCOL_VERSION),
            load_session: caps["loadSession"].as_bool().unwrap_or(false),
            embedded_context: caps["promptCapabilities"]["embeddedContext"]
                .as_bool()
                .unwrap_or(false),
            image: caps["promptCapabilities"]["image"]
                .as_bool()
                .unwrap_or(false),
            auth_methods: result.get("authMethods").cloned().unwrap_or(json!([])),
            remote,
        };
        *conn.info.lock().unwrap() = Some(info);
        Ok(conn)
    }

    pub fn agent_info(&self) -> Option<AgentInfo> {
        self.info.lock().unwrap().clone()
    }

    pub async fn new_session(&self, cwd: &str) -> Result<Value, RpcError> {
        self.request("session/new", json!({ "cwd": cwd, "mcpServers": [] }))
            .await
    }

    pub async fn load_session(&self, session_id: &str, cwd: &str) -> Result<Value, RpcError> {
        self.request(
            "session/load",
            json!({ "sessionId": session_id, "cwd": cwd, "mcpServers": [] }),
        )
        .await
    }

    pub async fn authenticate(&self, method_id: &str) -> Result<Value, RpcError> {
        self.request("authenticate", json!({ "methodId": method_id }))
            .await
    }

    /// Sends a prompt and waits for the turn to end. Returns the stop reason.
    pub async fn prompt(&self, session_id: &str, blocks: Vec<Value>) -> Result<String, RpcError> {
        let r = self
            .request(
                "session/prompt",
                json!({ "sessionId": session_id, "prompt": blocks }),
            )
            .await?;
        Ok(r["stopReason"].as_str().unwrap_or("end_turn").to_string())
    }

    pub async fn set_mode(&self, session_id: &str, mode_id: &str) -> Result<Value, RpcError> {
        self.request(
            "session/set_mode",
            json!({ "sessionId": session_id, "modeId": mode_id }),
        )
        .await
    }

    pub async fn cancel(&self, session_id: &str, host: &Arc<dyn Host>) {
        // Outstanding permission prompts for this session must be answered "cancelled".
        let waiting: Vec<(u64, oneshot::Sender<Value>)> = {
            let mut p = self.permissions.lock().unwrap();
            let ids: Vec<u64> = p
                .iter()
                .filter(|(_, (s, _))| s == session_id)
                .map(|(k, _)| *k)
                .collect();
            ids.into_iter()
                .filter_map(|k| p.remove(&k).map(|(_, tx)| (k, tx)))
                .collect()
        };
        for (id, tx) in waiting {
            let _ = tx.send(json!({ "outcome": "cancelled" }));
            host.emit(AgentEvent::PermissionCancelled { request_id: id });
        }
        let _ = self
            .send(&json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session_id } }))
            .await;
    }

    /// Answers a permission request with the option the user picked (`None` = dismissed).
    pub fn answer_permission(&self, request_id: u64, option_id: Option<String>) {
        if let Some((_, tx)) = self.permissions.lock().unwrap().remove(&request_id) {
            let outcome = match option_id {
                Some(id) => json!({ "outcome": "selected", "optionId": id }),
                None => json!({ "outcome": "cancelled" }),
            };
            let _ = tx.send(outcome);
        }
    }

    pub fn shutdown(&self) {
        match &self.link {
            Link::Process(child) => {
                if let Some(mut child) = child.lock().unwrap().take() {
                    let _ = child.start_kill();
                }
            }
            Link::Socket(stop) => {
                if let Some(stop) = stop.lock().unwrap().take() {
                    let _ = stop.send(());
                }
            }
        }
    }

    // -- JSON-RPC plumbing --

    async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        {
            // Checked under the `pending` lock, which the reader holds while
            // it marks the link closed, so no request waits forever.
            let mut pending = self.pending.lock().unwrap();
            if let Some(message) = self.closed.lock().unwrap().clone() {
                return Err(RpcError {
                    code: CONNECTION_CLOSED,
                    message,
                    data: None,
                });
            }
            pending.insert(id, tx);
        }
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(e) = self.send(&msg).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(RpcError {
                code: CONNECTION_CLOSED,
                message: format!("couldn't write to the agent: {e}"),
                data: None,
            });
        }
        rx.await.unwrap_or_else(|_| {
            Err(RpcError {
                code: CONNECTION_CLOSED,
                message: "the agent process exited".into(),
                data: None,
            })
        })
    }

    async fn send(&self, msg: &Value) -> std::io::Result<()> {
        let text = serde_json::to_string(msg)?;
        self.out.send(text).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the connection is closed")
        })
    }

    async fn reply(&self, id: Value, result: Result<Value, RpcError>) {
        let msg = match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err(e) => {
                let mut err = json!({ "code": e.code, "message": e.message });
                if let Some(d) = e.data {
                    err["data"] = d;
                }
                json!({ "jsonrpc": "2.0", "id": id, "error": err })
            }
        };
        let _ = self.send(&msg).await;
    }

    async fn handle_line(self: &Arc<Self>, line: &str, host: &Arc<dyn Host>) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            // Some agents print banners to stdout. Show them, don't choke on them.
            host.emit(AgentEvent::Log {
                line: line.to_string(),
            });
            return;
        };
        let method = msg.get("method").and_then(Value::as_str);
        let id = msg.get("id").cloned().filter(|v| !v.is_null());
        match (method, id) {
            // A response to one of our requests.
            (None, Some(id)) => {
                let Some(id) = id.as_u64() else { return };
                let Some(tx) = self.pending.lock().unwrap().remove(&id) else {
                    return;
                };
                let result = if let Some(err) = msg.get("error") {
                    Err(RpcError {
                        code: err["code"].as_i64().unwrap_or(-32603),
                        message: err["message"]
                            .as_str()
                            .unwrap_or("unknown error")
                            .to_string(),
                        data: err.get("data").cloned(),
                    })
                } else {
                    Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                };
                let _ = tx.send(result);
            }
            // A notification from the agent.
            (Some("session/update"), None) => {
                let p = &msg["params"];
                host.emit(AgentEvent::Update {
                    session_id: p["sessionId"].as_str().unwrap_or_default().to_string(),
                    update: p["update"].clone(),
                });
            }
            // zip-ties: the socket's token is about to expire.
            (Some("_zipties/credential"), None) => {
                host.emit(AgentEvent::Log {
                    line: format!(
                        "[dev-diary] the access token expires at {}; the connection closes then",
                        msg["params"]["expiresAt"].as_str().unwrap_or("?")
                    ),
                });
            }
            (Some(_), None) => {}
            // A request from the agent. Handle it off the reader task: a
            // permission prompt can wait on the user for minutes.
            (Some(method), Some(id)) => {
                let method = method.to_string();
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let conn = self.clone();
                let host = host.clone();
                tokio::spawn(async move {
                    let result = conn.handle_request(&method, params, &host).await;
                    conn.reply(id, result).await;
                });
            }
            // An error that answers nothing in particular (a server refusing the session).
            (None, None) => {
                if let Some(m) = msg["error"]["message"].as_str() {
                    host.emit(AgentEvent::Log {
                        line: format!("[dev-diary] the agent reported: {m}"),
                    });
                }
            }
        }
    }

    async fn handle_request(
        &self,
        method: &str,
        params: Value,
        host: &Arc<dyn Host>,
    ) -> Result<Value, RpcError> {
        let invalid = |m: String| RpcError {
            code: -32602,
            message: m,
            data: None,
        };
        match method {
            "fs/read_text_file" => {
                let path = params["path"]
                    .as_str()
                    .ok_or_else(|| invalid("path is required".into()))?;
                let result = host.read_text_file(path).map(|content| {
                    slice_lines(&content, params["line"].as_u64(), params["limit"].as_u64())
                });
                host.emit(AgentEvent::FileAccess {
                    path: path.into(),
                    write: false,
                    error: result.as_ref().err().map(|e| e.to_string()),
                });
                result
                    .map(|content| json!({ "content": content }))
                    .map_err(|e| invalid(e.to_string()))
            }
            "fs/write_text_file" => {
                let path = params["path"]
                    .as_str()
                    .ok_or_else(|| invalid("path is required".into()))?;
                let content = params["content"]
                    .as_str()
                    .ok_or_else(|| invalid("content is required".into()))?;
                let result = host.write_text_file(path, content);
                host.emit(AgentEvent::FileAccess {
                    path: path.into(),
                    write: true,
                    error: result.as_ref().err().map(|e| e.to_string()),
                });
                result
                    .map(|_| Value::Null)
                    .map_err(|e| invalid(e.to_string()))
            }
            "session/request_permission" => {
                let request_id = self.next_id.fetch_add(1, Ordering::SeqCst);
                let session_id = params["sessionId"].as_str().unwrap_or_default().to_string();
                let (tx, rx) = oneshot::channel();
                self.permissions
                    .lock()
                    .unwrap()
                    .insert(request_id, (session_id.clone(), tx));
                host.emit(AgentEvent::Permission {
                    request_id,
                    session_id,
                    tool_call: params["toolCall"].clone(),
                    options: params["options"].clone(),
                });
                let outcome = rx
                    .await
                    .unwrap_or_else(|_| json!({ "outcome": "cancelled" }));
                Ok(json!({ "outcome": outcome }))
            }
            _ => Err(RpcError {
                code: -32601,
                message: format!("Dev Diary doesn't support {method}"),
                data: None,
            }),
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Starts the agent's command. Its stdout lines and exit arrive on `incoming`;
/// `outgoing` messages are written to its stdin, one per line.
fn spawn_process(
    profile: &AgentProfile,
    cwd: &std::path::Path,
    host: &Arc<dyn Host>,
    incoming: mpsc::UnboundedSender<Incoming>,
    mut outgoing: mpsc::UnboundedReceiver<String>,
) -> AppResult<Link> {
    let program = crate::platform::resolve_program(profile.command.trim()).ok_or_else(|| {
        AppError::Agent(format!(
            "Couldn't find `{}`. Install it, or enter its full path as the command in Settings → Assistant.",
            profile.command
        ))
    })?;
    let mut cmd = Command::new(program);
    cmd.args(&profile.args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for v in &profile.env {
        if !v.name.trim().is_empty() {
            cmd.env(v.name.trim(), &v.value);
        }
    }
    crate::platform::no_console_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Agent(format!("Couldn't start `{}`: {e}", profile.command)))?;

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();

    // stderr → log lines.
    {
        let host = host.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                host.emit(AgentEvent::Log { line });
            }
        });
    }
    // stdout → messages, then the exit.
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if incoming.send(Incoming::Message(line)).is_err() {
                return;
            }
        }
        let _ = incoming.send(Incoming::Closed {
            code: None,
            reason: None,
        });
    });
    // outgoing → stdin.
    tokio::spawn(async move {
        while let Some(mut line) = outgoing.recv().await {
            line.push('\n');
            if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                break;
            }
        }
    });
    Ok(Link::Process(Mutex::new(Some(child))))
}

/// Opens the agent's WebSocket with the profile's token from the keychain.
async fn open_socket(
    profile: &AgentProfile,
    incoming: mpsc::UnboundedSender<Incoming>,
    mut outgoing: mpsc::UnboundedReceiver<String>,
) -> AppResult<Link> {
    let url = socket_url(&profile.url)?;
    let token = crate::tokens::get(&profile.id)?.ok_or_else(|| {
        AppError::Agent(
            "This agent has no access token yet. Paste one in Settings → Assistant.".into(),
        )
    })?;
    let mut req = url
        .as_str()
        .into_client_request()
        .map_err(|e| AppError::Agent(format!("That agent URL doesn't work: {e}")))?;
    // The token goes in a header, never the URL: URLs end up in logs.
    let auth =
        http::HeaderValue::from_str(&format!("Bearer {}", token.as_str())).map_err(|_| {
            AppError::Agent("The access token contains characters that aren't allowed.".into())
        })?;
    req.headers_mut().insert(http::header::AUTHORIZATION, auth);

    let (socket, _) = tokio::time::timeout(
        Duration::from_secs(20),
        tokio_tungstenite::connect_async(req),
    )
    .await
    .map_err(|_| AppError::Agent(format!("Timed out connecting to {url}.")))?
    .map_err(|e| connect_error(&url, e))?;
    let (mut sink, mut stream) = socket.split();
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

    // outgoing → text frames, until we're told to stop (or dropped).
    tokio::spawn(async move {
        loop {
            tokio::select! {
                m = outgoing.recv() => match m {
                    Some(text) => {
                        if sink.send(Message::text(text)).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                },
                _ = &mut stop_rx => break,
            }
        }
        let _ = sink.close().await;
    });
    // frames → messages, then the close.
    tokio::spawn(async move {
        let (mut code, mut reason) = (None, None);
        while let Some(frame) = stream.next().await {
            let text = match frame {
                Ok(Message::Text(t)) => t.as_str().to_string(),
                Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
                Ok(Message::Close(f)) => {
                    if let Some(f) = f {
                        code = Some(u16::from(f.code) as i32);
                        reason = Some(f.reason.as_str().to_string()).filter(|r| !r.is_empty());
                    }
                    break;
                }
                Ok(_) => continue,
                Err(e) => {
                    reason = Some(e.to_string());
                    break;
                }
            };
            if incoming.send(Incoming::Message(text)).is_err() {
                return;
            }
        }
        let _ = incoming.send(Incoming::Closed {
            code,
            reason: Some(close_message(code, reason.as_deref())),
        });
    });
    Ok(Link::Socket(Mutex::new(Some(stop_tx))))
}

/// Accepts `wss://` and `ws://`, and the `https://` / `http://` form people copy from a browser.
pub fn socket_url(url: &str) -> AppResult<String> {
    let url = url.trim();
    let url = if let Some(rest) = url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        url.to_string()
    };
    if !(url.starts_with("wss://") || url.starts_with("ws://")) || url.len() <= "wss://".len() {
        return Err(AppError::Agent(
            "Enter the agent's URL, starting with wss:// or https://, in Settings → Assistant."
                .into(),
        ));
    }
    Ok(url)
}

fn connect_error(url: &str, e: tungstenite::Error) -> AppError {
    match e {
        tungstenite::Error::Http(resp) => {
            let status = resp.status();
            AppError::Agent(match status.as_u16() {
                401 | 403 => format!(
                    "{url} refused the access token (HTTP {status}). Paste a new one in Settings → Assistant."
                ),
                404 => format!("Nothing answers at {url} (HTTP 404). Check the agent's URL."),
                _ => format!("{url} answered HTTP {status} instead of opening a WebSocket."),
            })
        }
        e => AppError::Agent(format!("Couldn't connect to {url}: {e}")),
    }
}

/// The user-facing reason for a WebSocket close. The 44xx/45xx codes are the
/// ones a zip-ties server uses.
fn close_message(code: Option<i32>, reason: Option<&str>) -> String {
    let why = reason.map(|r| format!(" ({r})")).unwrap_or_default();
    match code {
        Some(4401) => format!(
            "The access token was refused{why}: it's wrong, expired or revoked. Paste a new one in Settings → Assistant."
        ),
        Some(4403) => format!("You aren't allowed to use this agent{why}."),
        Some(4404) => format!("There's no agent at this URL{why}. Check it in Settings → Assistant."),
        Some(4409) => format!("The agent can't take a new session right now{why}."),
        Some(4503) => format!("The agent is unreachable right now{why}. Try again in a moment."),
        Some(1000) | Some(1001) | None if reason.is_none() => {
            "The agent closed the connection.".into()
        }
        Some(1000) | Some(1001) => format!("The agent closed the connection{why}."),
        Some(c) => format!("The connection to the agent closed (code {c}){why}."),
        None => format!("The connection to the agent was lost{why}."),
    }
}

/// `line` is 1-based, as in the ACP spec.
fn slice_lines(content: &str, line: Option<u64>, limit: Option<u64>) -> String {
    if line.is_none() && limit.is_none() {
        return content.to_string();
    }
    let start = line.unwrap_or(1).saturating_sub(1) as usize;
    let lines = content.split_inclusive('\n').skip(start);
    match limit {
        Some(n) => lines.take(n as usize).collect(),
        None => lines.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_lines_like_the_spec_says() {
        let c = "a\nb\nc\nd\n";
        assert_eq!(slice_lines(c, None, None), c);
        assert_eq!(slice_lines(c, Some(2), Some(2)), "b\nc\n");
        assert_eq!(slice_lines(c, Some(3), None), "c\nd\n");
        assert_eq!(slice_lines(c, None, Some(1)), "a\n");
        assert_eq!(slice_lines(c, Some(10), None), "");
    }

    /// A host that applies the real workspace rules and records events.
    struct TestHost {
        ws: crate::workspace::Workspace,
        events: Mutex<Vec<AgentEvent>>,
    }

    impl Host for TestHost {
        fn emit(&self, event: AgentEvent) {
            self.events.lock().unwrap().push(event);
        }
        fn read_text_file(&self, path: &str) -> AppResult<String> {
            Ok(std::fs::read_to_string(self.ws.check_agent_read(path)?)?)
        }
        fn write_text_file(&self, path: &str, content: &str) -> AppResult<()> {
            Ok(std::fs::write(self.ws.check_agent_write(path)?, content)?)
        }
    }

    fn mock_profile() -> Option<AgentProfile> {
        let script =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/mock-acp-agent.mjs");
        crate::platform::resolve_program("node")?;
        Some(AgentProfile {
            command: "node".into(),
            args: vec![script.to_string_lossy().into()],
            ..Default::default()
        })
    }

    /// The whole loop against the scripted agent: handshake, session, a prompt
    /// that reads a file, asks permission and writes a task, then cancellation.
    #[tokio::test(flavor = "multi_thread")]
    async fn end_to_end_with_the_mock_agent() {
        let Some(profile) = mock_profile() else {
            eprintln!("node not installed; skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let ws = crate::workspace::Workspace::open(dir.path().join("workspace")).unwrap();
        let root = ws.root.clone();
        ws.tasks.add("2026-12-11", "existing task", None).unwrap();
        let task_file = ws.tasks.file_for("2026-12-11");
        let host = Arc::new(TestHost {
            ws,
            events: Mutex::new(vec![]),
        });
        let dyn_host: Arc<dyn Host> = host.clone();

        let conn = Connection::start(&profile, &root, dyn_host.clone())
            .await
            .unwrap();
        assert_eq!(conn.agent_info().unwrap().name, "Mock agent");
        let session = conn.new_session(&root.to_string_lossy()).await.unwrap();
        let sid = session["sessionId"].as_str().unwrap().to_string();

        // Plain prompt: streamed chunks.
        let stop = conn
            .prompt(&sid, vec![json!({"type": "text", "text": "hello there"})])
            .await
            .unwrap();
        assert_eq!(stop, "end_turn");
        let said: String = host
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Update { update, .. }
                    if update["sessionUpdate"] == "agent_message_chunk" =>
                {
                    update["content"]["text"].as_str().map(String::from)
                }
                _ => None,
            })
            .collect();
        assert_eq!(said, "You said: hello there");

        // A prompt that needs permission. Answer it from "the UI".
        let ctx = format!("today's task list is `{}`", task_file.display());
        let c2 = conn.clone();
        let sid2 = sid.clone();
        let turn = tokio::spawn(async move {
            c2.prompt(
                &sid2,
                vec![
                    json!({"type": "text", "text": ctx}),
                    json!({"type": "text", "text": "add task: ship it"}),
                ],
            )
            .await
        });
        let request_id = loop {
            let found = host.events.lock().unwrap().iter().find_map(|e| match e {
                AgentEvent::Permission { request_id, .. } => Some(*request_id),
                _ => None,
            });
            if let Some(id) = found {
                break id;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        conn.answer_permission(request_id, Some("allow".into()));
        assert_eq!(turn.await.unwrap().unwrap(), "end_turn");
        let day = host.ws.tasks.day("2026-12-11").unwrap();
        let texts: Vec<_> = day.tasks.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["existing task", "ship it"]);
        assert!(host.events.lock().unwrap().iter().any(|e| matches!(
            e,
            AgentEvent::FileAccess {
                write: true,
                error: None,
                ..
            }
        )));

        // The agent may not write outside the workspace: the request fails
        // and the agent sees the error.
        let stop = conn
            .prompt(
                &sid,
                vec![json!({"type": "text", "text": "map ../../escape"})],
            )
            .await;
        assert!(
            stop.is_err()
                || host.events.lock().unwrap().iter().any(|e| matches!(
                    e,
                    AgentEvent::FileAccess {
                        write: true,
                        error: Some(_),
                        ..
                    }
                ))
        );

        // Cancelling a long turn.
        let c3 = conn.clone();
        let sid3 = sid.clone();
        let turn = tokio::spawn(async move {
            c3.prompt(&sid3, vec![json!({"type": "text", "text": "slow"})])
                .await
        });
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        conn.cancel(&sid, &dyn_host).await;
        assert_eq!(turn.await.unwrap().unwrap(), "cancelled");

        conn.shutdown();
    }

    /// A stand-in for a zip-ties server: accepts the socket, closes it with
    /// 4401 unless the bearer token is right, and otherwise relays text frames
    /// to and from the mock agent's stdin/stdout. Returns its URL.
    async fn serve_mock_over_websocket(
        node: std::path::PathBuf,
        script: std::path::PathBuf,
    ) -> String {
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
        use tokio_tungstenite::tungstenite::protocol::{frame::coding::CloseCode, CloseFrame};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let (node, script) = (node.clone(), script.clone());
                tokio::spawn(async move {
                    let mut auth = None;
                    let ws = tokio_tungstenite::accept_hdr_async(
                        tcp,
                        |req: &Request, resp: Response| {
                            auth = req
                                .headers()
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .map(String::from);
                            Ok(resp)
                        },
                    )
                    .await
                    .unwrap();
                    let (mut sink, mut stream) = ws.split();
                    if auth.as_deref() != Some("Bearer good-token") {
                        let _ = sink
                            .send(Message::Close(Some(CloseFrame {
                                code: CloseCode::from(4401),
                                reason: "unauthorized".into(),
                            })))
                            .await;
                        return;
                    }
                    let mut child = Command::new(node)
                        .arg(script)
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .kill_on_drop(true)
                        .spawn()
                        .unwrap();
                    let mut stdin = child.stdin.take().unwrap();
                    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
                    tokio::spawn(async move {
                        while let Ok(Some(line)) = lines.next_line().await {
                            if sink.send(Message::text(line)).await.is_err() {
                                break;
                            }
                        }
                    });
                    while let Some(Ok(m)) = stream.next().await {
                        match m {
                            Message::Text(t) => {
                                let _ = stdin
                                    .write_all(format!("{}\n", t.as_str()).as_bytes())
                                    .await;
                                let _ = stdin.flush().await;
                            }
                            Message::Close(_) => break,
                            _ => {}
                        }
                    }
                    drop(child);
                });
            }
        });
        format!("http://{addr}/api/v1/deployments/dep_test/acp")
    }

    /// A remote profile: the token from the keychain, refusals, and a turn
    /// that writes a task through the socket.
    #[tokio::test(flavor = "multi_thread")]
    async fn remote_agent_over_websocket() {
        let Some(mock) = mock_profile() else {
            eprintln!("node not installed; skipping");
            return;
        };
        let node = crate::platform::resolve_program("node").unwrap();
        let url = serve_mock_over_websocket(node, mock.args[0].clone().into()).await;
        let dir = tempfile::tempdir().unwrap();
        let ws = crate::workspace::Workspace::open(dir.path().join("workspace")).unwrap();
        let root = ws.root.clone();
        let task_file = ws.tasks.file_for("2026-12-11");
        let host = Arc::new(TestHost {
            ws,
            events: Mutex::new(vec![]),
        });
        let dyn_host: Arc<dyn Host> = host.clone();
        let profile = AgentProfile {
            id: "remote-test".into(),
            kind: AgentKind::Remote,
            url,
            ..Default::default()
        };
        let set_token = |t: &str| {
            let mut tokens = crate::tokens::TEST_TOKENS.lock().unwrap();
            tokens.retain(|(id, _)| id != "remote-test");
            tokens.push(("remote-test".into(), t.into()));
        };

        let err = Connection::start(&profile, &root, dyn_host.clone())
            .await
            .err()
            .unwrap();
        assert!(err.to_string().contains("no access token"), "{err}");

        set_token("wrong-token");
        let err = Connection::start(&profile, &root, dyn_host.clone())
            .await
            .err()
            .unwrap();
        assert!(
            err.to_string().contains("access token was refused"),
            "{err}"
        );

        set_token("good-token");
        let conn = Connection::start(&profile, &root, dyn_host.clone())
            .await
            .unwrap();
        let info = conn.agent_info().unwrap();
        assert!(info.remote);
        assert_eq!(info.name, "Mock agent");
        let session = conn.new_session(&root.to_string_lossy()).await.unwrap();
        let sid = session["sessionId"].as_str().unwrap().to_string();

        let c2 = conn.clone();
        let ctx = format!("today's task list is `{}`", task_file.display());
        let turn = tokio::spawn(async move {
            c2.prompt(
                &sid,
                vec![
                    json!({"type": "text", "text": ctx}),
                    json!({"type": "text", "text": "add task: over the socket"}),
                ],
            )
            .await
        });
        let request_id = loop {
            let found = host.events.lock().unwrap().iter().find_map(|e| match e {
                AgentEvent::Permission { request_id, .. } => Some(*request_id),
                _ => None,
            });
            if let Some(id) = found {
                break id;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        conn.answer_permission(request_id, Some("allow".into()));
        assert_eq!(turn.await.unwrap().unwrap(), "end_turn");
        let day = host.ws.tasks.day("2026-12-11").unwrap();
        assert!(day.tasks.iter().any(|t| t.text == "over the socket"));

        // Closing tells the UI, and later requests fail instead of hanging.
        conn.shutdown();
        let exited = async {
            loop {
                if host.events.lock().unwrap().iter().any(|e| {
                    matches!(e, AgentEvent::Exited { connection_id, .. } if *connection_id == info.connection_id)
                }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), exited)
            .await
            .unwrap();
        assert!(conn.new_session(&root.to_string_lossy()).await.is_err());
    }

    #[test]
    fn socket_urls() {
        assert_eq!(
            socket_url(" https://zt.example/api/v1/deployments/d/acp ").unwrap(),
            "wss://zt.example/api/v1/deployments/d/acp"
        );
        assert_eq!(
            socket_url("http://localhost:8080/x").unwrap(),
            "ws://localhost:8080/x"
        );
        assert_eq!(
            socket_url("wss://zt.example/a").unwrap(),
            "wss://zt.example/a"
        );
        assert!(socket_url("").is_err());
        assert!(socket_url("zt.example/acp").is_err());
    }
}
