//! A minimal Agent Client Protocol (ACP) client.
//!
//! The app starts the agent as a child process and speaks JSON-RPC 2.0 with it,
//! one message per line over stdin/stdout. This is the same contract the
//! zip-ties bridge uses (`ZB_ACP_ARGV`), so the profile's command can be a local
//! agent (`claude-agent-acp`, `gemini --experimental-acp`) or a local bridge
//! that relays to a remote agent.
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

use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::oneshot;

use crate::error::{AppError, AppResult};
use crate::settings::AgentProfile;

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
    /// The agent process ended.
    #[serde(rename_all = "camelCase")]
    Exited {
        connection_id: u64,
        code: Option<i32>,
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

static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

pub struct Connection {
    id: u64,
    stdin: tokio::sync::Mutex<ChildStdin>,
    child: Mutex<Option<Child>>,
    next_id: AtomicU64,
    pending: Pending,
    permissions: Permissions,
    pub info: Mutex<Option<AgentInfo>>,
}

impl Connection {
    /// Starts the agent process and performs the `initialize` handshake.
    pub async fn start(
        profile: &AgentProfile,
        cwd: &std::path::Path,
        host: Arc<dyn Host>,
    ) -> AppResult<Arc<Connection>> {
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

        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();

        let id = NEXT_CONNECTION.fetch_add(1, Ordering::SeqCst);
        let conn = Arc::new(Connection {
            id,
            stdin: tokio::sync::Mutex::new(stdin),
            child: Mutex::new(Some(child)),
            next_id: AtomicU64::new(1),
            pending: Arc::default(),
            permissions: Arc::default(),
            info: Mutex::new(None),
        });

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

        // stdout → responses, notifications and requests.
        {
            let conn = Arc::downgrade(&conn);
            let host = host.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Some(c) = conn.upgrade() else { break };
                    c.handle_line(&line, &host).await;
                }
                // The agent is gone: fail whatever is still waiting.
                if let Some(c) = conn.upgrade() {
                    for (_, tx) in c.pending.lock().unwrap().drain() {
                        let _ = tx.send(Err(RpcError {
                            code: -32603,
                            message: "the agent process exited".into(),
                            data: None,
                        }));
                    }
                    let code = {
                        let child = c.child.lock().unwrap().take();
                        match child {
                            Some(mut ch) => ch.try_wait().ok().flatten().and_then(|s| s.code()),
                            None => None,
                        }
                    };
                    host.emit(AgentEvent::Exited {
                        connection_id: id,
                        code,
                    });
                } else {
                    host.emit(AgentEvent::Exited {
                        connection_id: id,
                        code: None,
                    });
                }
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
                AppError::Agent(format!(
                    "The agent didn't complete the ACP handshake: {}",
                    e.message
                ))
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
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.start_kill();
        }
    }

    // -- JSON-RPC plumbing --

    async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(e) = self.send(&msg).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(RpcError {
                code: -32603,
                message: format!("couldn't write to the agent: {e}"),
                data: None,
            });
        }
        rx.await.unwrap_or_else(|_| {
            Err(RpcError {
                code: -32603,
                message: "the agent process exited".into(),
                data: None,
            })
        })
    }

    async fn send(&self, msg: &Value) -> std::io::Result<()> {
        let mut line = serde_json::to_string(msg)?;
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await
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
            (None, None) => {}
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
}
