use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct McpUiCommand {
    pub tool: String,
    pub args: Value,
    pub agent: Option<String>,
    pub respond: mpsc::SyncSender<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChangeEvent {
    pub rev: u64,
    pub by: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub changed: Vec<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub agent: Option<String>,
}

struct SharedInner {
    revision: u64,
    last: Option<ChangeEvent>,
}

pub struct McpShared {
    inner: Mutex<SharedInner>,
    cv: Condvar,
}

impl McpShared {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(SharedInner {
                revision: 0,
                last: None,
            }),
            cv: Condvar::new(),
        }
    }

    pub fn revision(&self) -> u64 {
        self.inner.lock().map(|s| s.revision).unwrap_or(0)
    }

    pub fn update(&self, event: ChangeEvent) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.revision = event.rev;
            inner.last = Some(event);
            self.cv.notify_all();
        }
    }

    pub fn wait_change(&self, since: u64, timeout_ms: u64) -> Value {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.min(25_000));
        let Ok(mut inner) = self.inner.lock() else {
            return json!({"ok": false, "err": "shared_unavailable"});
        };
        while inner.revision <= since {
            let now = Instant::now();
            if now >= deadline {
                return json!({"ok": true, "rev": inner.revision, "timeout": true});
            }
            let wait = deadline.saturating_duration_since(now);
            let Ok((guard, _)) = self.cv.wait_timeout(inner, wait) else {
                return json!({"ok": true, "rev": since, "timeout": true});
            };
            inner = guard;
        }
        let last = inner.last.clone();
        json!({
            "ok": true,
            "rev": inner.revision,
            "timeout": false,
            "change": last,
        })
    }
}

pub struct McpServer {
    pub port: u16,
    auth_tokens: Arc<RwLock<HashMap<String, String>>>,
    shared: Arc<McpShared>,
    shutdown: Arc<AtomicBool>,
    subscribers: Arc<Mutex<Vec<mpsc::Sender<ChangeEvent>>>>,
    accept_thread: Option<JoinHandle<()>>,
}

impl McpServer {
    pub fn start(
        cmd_tx: async_channel::Sender<McpUiCommand>,
        shared: Arc<McpShared>,
        auth_tokens: Arc<RwLock<HashMap<String, String>>>,
        preferred_port: Option<u16>,
    ) -> Option<Self> {
        let listener = preferred_port
            .and_then(|p| TcpListener::bind(("127.0.0.1", p)).ok())
            .or_else(|| TcpListener::bind("127.0.0.1:0").ok())?;
        let port = listener.local_addr().ok()?.port();
        listener.set_nonblocking(true).ok()?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let subscribers: Arc<Mutex<Vec<mpsc::Sender<ChangeEvent>>>> =
            Arc::new(Mutex::new(Vec::new()));

        let accept_shutdown = shutdown.clone();
        let accept_auth = auth_tokens.clone();
        let accept_subs = subscribers.clone();
        let accept_shared = shared.clone();
        let accept_thread = thread::spawn(move || {
            while !accept_shutdown.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _addr)) => {
                        let auth = accept_auth.clone();
                        let tx = cmd_tx.clone();
                        let subs = accept_subs.clone();
                        let shared = accept_shared.clone();
                        let shutdown = accept_shutdown.clone();
                        thread::spawn(move || {
                            let _ = handle_connection(stream, auth, tx, subs, shared, shutdown);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });

        Some(Self {
            port,
            auth_tokens,
            shared,
            shutdown,
            subscribers,
            accept_thread: Some(accept_thread),
        })
    }

    pub fn set_tokens(&self, tokens: HashMap<String, String>) {
        if let Ok(mut guard) = self.auth_tokens.write() {
            *guard = tokens;
        }
    }

    pub fn publish_change(&self, event: ChangeEvent) {
        self.shared.update(event.clone());
        if let Ok(mut subs) = self.subscribers.lock() {
            subs.retain(|tx| tx.send(event.clone()).is_ok());
        }
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        if let Ok(mut subs) = self.subscribers.lock() {
            subs.clear();
        }
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn generate_token() -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut token = String::new();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for salt in 0..4u64 {
        let mut h = DefaultHasher::new();
        now.hash(&mut h);
        std::process::id().hash(&mut h);
        salt.hash(&mut h);
        (&token as *const _ as usize).hash(&mut h);
        token.push_str(&format!("{:016x}", h.finish()));
    }
    token
}

fn handle_connection(
    mut stream: TcpStream,
    auth_tokens: Arc<RwLock<HashMap<String, String>>>,
    cmd_tx: async_channel::Sender<McpUiCommand>,
    subscribers: Arc<Mutex<Vec<mpsc::Sender<ChangeEvent>>>>,
    shared: Arc<McpShared>,
    shutdown: Arc<AtomicBool>,
) -> std::io::Result<()> {
    // Accepted sockets may inherit non-blocking mode from the listener on
    // some platforms; force blocking I/O for request parsing.
    let _ = stream.set_nonblocking(false);
    let Some(req) = read_http_request(&mut stream) else {
        return Ok(());
    };
    if req.method == "OPTIONS" {
        write_http(
            &mut stream,
            204,
            "No Content",
            &[
                ("Access-Control-Allow-Origin", "*"),
                ("Access-Control-Allow-Headers", "*"),
                ("Access-Control-Allow-Methods", "POST, GET, DELETE, OPTIONS"),
            ],
            b"",
        )?;
        return Ok(());
    }
    let path = req.path.split('?').next().unwrap_or("");
    if path != "/mcp" && path != "/status" {
        write_http(
            &mut stream,
            404,
            "Not Found",
            &[("Content-Type", "application/json")],
            br#"{"error":"not_found"}"#,
        )?;
        return Ok(());
    }
    if let Some(origin) = req.header("origin") {
        let ok = origin.starts_with("http://127.0.0.1")
            || origin.starts_with("http://localhost")
            || origin == "null";
        if !ok {
            write_http(
                &mut stream,
                403,
                "Forbidden",
                &[("Content-Type", "application/json")],
                br#"{"error":"origin_not_allowed"}"#,
            )?;
            return Ok(());
        }
    }
    let bearer = req
        .header("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|v| v.trim().to_string());
    let agent_name = bearer.and_then(|tok| {
        auth_tokens
            .read()
            .ok()
            .and_then(|map| map.get(&tok).cloned())
    });
    let Some(agent_name) = agent_name else {
        write_http(
            &mut stream,
            401,
            "Unauthorized",
            &[
                ("Content-Type", "application/json"),
                ("WWW-Authenticate", "Bearer"),
            ],
            br#"{"error":"unauthorized"}"#,
        )?;
        return Ok(());
    };
    if path == "/status" {
        let body = json!({
            "ok": true,
            "server": "svg-studio",
            "revision": shared.revision(),
        })
        .to_string();
        write_http(
            &mut stream,
            200,
            "OK",
            &[("Content-Type", "application/json")],
            body.as_bytes(),
        )?;
        return Ok(());
    }
    match req.method.as_str() {
        "POST" => {
            let session_id = format!("svgs-{:x}", shared.revision());
            let parsed: Result<Value, _> = serde_json::from_slice(&req.body);
            let value = match parsed {
                Ok(v) => v,
                Err(e) => {
                    let err = json!({
                        "jsonrpc": "2.0",
                        "id": null,
                        "error": {"code": -32700, "message": format!("parse error: {e}")}
                    });
                    let body = err.to_string();
                    write_http(
                        &mut stream,
                        400,
                        "Bad Request",
                        &[
                            ("Content-Type", "application/json"),
                            ("Mcp-Session-Id", &session_id),
                        ],
                        body.as_bytes(),
                    )?;
                    return Ok(());
                }
            };
            let response = if let Some(arr) = value.as_array() {
                let mut out = Vec::new();
                for item in arr {
                    if let Some(resp) =
                        handle_rpc(item.clone(), &cmd_tx, &shared, &agent_name)
                    {
                        out.push(resp);
                    }
                }
                if out.is_empty() {
                    None
                } else {
                    Some(Value::Array(out))
                }
            } else {
                handle_rpc(value, &cmd_tx, &shared, &agent_name)
            };
            match response {
                Some(resp) => {
                    let body = resp.to_string();
                    write_http(
                        &mut stream,
                        200,
                        "OK",
                        &[
                            ("Content-Type", "application/json"),
                            ("Mcp-Session-Id", &session_id),
                        ],
                        body.as_bytes(),
                    )?;
                }
                None => {
                    write_http(
                        &mut stream,
                        202,
                        "Accepted",
                        &[("Mcp-Session-Id", &session_id)],
                        b"",
                    )?;
                }
            }
        }
        "GET" => {
            let accepts_sse = req
                .header("accept")
                .map(|a| a.contains("text/event-stream"))
                .unwrap_or(false);
            if !accepts_sse {
                write_http(
                    &mut stream,
                    405,
                    "Method Not Allowed",
                    &[("Allow", "POST, DELETE, OPTIONS")],
                    b"",
                )?;
                return Ok(());
            }
            let (tx, rx) = mpsc::channel::<ChangeEvent>();
            if let Ok(mut subs) = subscribers.lock() {
                subs.push(tx);
            }
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n";
            stream.write_all(headers.as_bytes())?;
            stream.flush()?;
            let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
            let mut last_ping = Instant::now();
            while !shutdown.load(Ordering::Relaxed) {
                match rx.recv_timeout(Duration::from_millis(400)) {
                    Ok(event) => {
                        let msg = json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/editor/changed",
                            "params": event,
                        });
                        let chunk = format!("event: message\ndata: {}\n\n", msg);
                        if stream.write_all(chunk.as_bytes()).is_err() {
                            break;
                        }
                        let _ = stream.flush();
                        last_ping = Instant::now();
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if last_ping.elapsed() >= Duration::from_secs(15) {
                            if stream.write_all(b": ping\n\n").is_err() {
                                break;
                            }
                            let _ = stream.flush();
                            last_ping = Instant::now();
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        "DELETE" => {
            write_http(&mut stream, 200, "OK", &[("Content-Type", "application/json")], br#"{"ok":true}"#)?;
        }
        _ => {
            write_http(
                &mut stream,
                405,
                "Method Not Allowed",
                &[("Allow", "POST, GET, DELETE, OPTIONS")],
                b"",
            )?;
        }
    }
    Ok(())
}

fn handle_rpc(
    msg: Value,
    cmd_tx: &async_channel::Sender<McpUiCommand>,
    shared: &Arc<McpShared>,
    agent: &str,
) -> Option<Value> {
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = msg.get("id").cloned();
    let is_notification = id.is_none();
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    if is_notification {
        return None;
    }
    let id = id.unwrap();
    let ok = |result: Value| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        })
    };
    let err = |code: i64, message: &str| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": code, "message": message},
        })
    };
    match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26");
            Some(ok(json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": {},
                    "resources": {},
                },
                "serverInfo": {
                    "name": "svg-studio",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": "SVG Studio editor MCP. Use `editor_state` for a compact snapshot, `editor_query` for search/pagination, `editor_edit` with `steps` for mutations, `svg_query` for file objects, `editor_wait_change` for long-poll updates. Every response includes `rev`; pass `since_rev` to skip unchanged state. Prefer semantic actions over raw SVG; request `raw_svg` or `screenshot` only when needed."
            })))
        }
        "ping" => Some(ok(json!({}))),
        "tools/list" => Some(ok(json!({"tools": tool_definitions()}))),
        "resources/list" => Some(ok(json!({"resources": []}))),
        "prompts/list" => Some(ok(json!({"prompts": []}))),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if name == "editor_wait_change" {
                let since = args.get("since_rev").and_then(|v| v.as_u64()).unwrap_or(0);
                let timeout = args
                    .get("timeout_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(20_000);
                let payload = shared.wait_change(since, timeout);
                return Some(ok(wrap_tool_payload(payload)));
            }
            if !tool_definitions()
                .iter()
                .any(|t| t.get("name").and_then(|v| v.as_str()) == Some(name.as_str()))
            {
                return Some(ok(wrap_tool_payload(json!({
                    "ok": false,
                    "err": "unknown_tool",
                    "hint": "Call tools/list to see available tools"
                }))));
            }
            let (respond_tx, respond_rx) = mpsc::sync_channel::<Value>(1);
            let cmd = McpUiCommand {
                tool: name.clone(),
                args,
                agent: Some(agent.to_string()),
                respond: respond_tx,
            };
            if cmd_tx.send_blocking(cmd).is_err() {
                return Some(err(-32002, "app unavailable"));
            }
            let payload = respond_rx
                .recv_timeout(Duration::from_secs(30))
                .unwrap_or_else(|_| {
                    json!({
                        "ok": false,
                        "err": "timeout",
                        "tool": name,
                        "hint": "The app did not finish the action in time"
                    })
                });
            Some(ok(wrap_tool_payload(payload)))
        }
        _ => Some(err(-32601, "method not found")),
    }
}

fn wrap_tool_payload(payload: Value) -> Value {
    let is_error = payload.get("ok").and_then(|v| v.as_bool()) == Some(false);
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| payload.to_string());
    json!({
        "content": [{"type": "text", "text": text}],
        "isError": is_error,
    })
}

struct HttpRequest {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn read_http_request(stream: &mut TcpStream) -> Option<HttpRequest> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_bytes(&buf, b"\r\n\r\n") {
            header_end = pos;
            break;
        }
        if buf.len() > 128 * 1024 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let content_length = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0)
        .min(16 * 1024 * 1024);
    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);
    Some(HttpRequest {
        method,
        path,
        headers,
        body,
    })
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn write_http(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "app_state",
            "description": "Compact app state: active view, open files, editor_open, revision.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        }),
        json!({
            "name": "app_open",
            "description": "Open folder, SVG file, editor screen or settings tab.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {"type": "string", "enum": ["folder", "file", "editor", "settings"]},
                    "path": {"type": "string"},
                    "tab": {"type": "string"}
                },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "assets_list",
            "description": "List asset files (svg/png/jpg/webp/bmp/gif) in the current folder. Optional search filter and limit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "search": {"type": "string"},
                    "limit": {"type": "integer"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "asset_place",
            "description": "Place an SVG or raster image asset from disk directly onto the editor canvas as a layer. For SVG keeps vector quality; for raster embeds as data URI. x/y/w/h in canvas units; defaults to asset natural size (raster 100x100).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "x": {"type": "number"},
                    "y": {"type": "number"},
                    "w": {"type": "number"},
                    "h": {"type": "number"},
                    "name": {"type": "string"}
                },
                "required": ["path"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "svg_query",
            "description": "Query objects in the current SVG file preview (filtered, paginated).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "search": {"type": "string"},
                    "tag": {"type": "string"},
                    "parent": {"type": "integer"},
                    "depth_max": {"type": "integer"},
                    "limit": {"type": "integer"},
                    "offset": {"type": "integer"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "svg_select",
            "description": "Select objects in file preview: ids + replace/add/toggle, or mode all/clear.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": {"type": "array", "items": {"type": "integer"}},
                    "mode": {"type": "string", "enum": ["replace", "add", "toggle", "all", "clear"]}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "svg_action",
            "description": "File preview actions: copy, soft_delete, hide, show, restore.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["copy", "soft_delete", "hide", "show", "restore"]},
                    "ids": {"type": "array", "items": {"type": "integer"}}
                },
                "required": ["action"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "editor_state",
            "description": "Compact Editor snapshot or delta. Supports since_rev, depth, fields, limit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "since_rev": {"type": "integer"},
                    "depth": {"type": "integer"},
                    "fields": {"type": "array", "items": {"type": "string"}},
                    "include_background": {"type": "boolean"},
                    "limit": {"type": "integer"},
                    "offset": {"type": "integer"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "editor_query",
            "description": "Search/query editor layers; optional raw_svg for one layer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {"type": "integer"},
                    "parent_id": {"type": "integer"},
                    "search": {"type": "string"},
                    "limit": {"type": "integer"},
                    "offset": {"type": "integer"},
                    "raw_svg": {"type": "boolean"},
                    "max_bytes": {"type": "integer"}
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "editor_edit",
            "description": "Batch mutate editor layers/background/canvas. Steps run sequentially. Ops: select, select_all, clear_selection, open_editor, copy, cut, paste, duplicate, move, resize, rename, delete, insert_into_group, move_before, bring_forward, send_backward, ungroup, group, fit_selected, fit_canvas, set_canvas, set_background, set_bg_rect, undo, redo, new, align, distribute, bring_to_front, send_to_back, set_opacity, add_text, add_rect, add_ellipse, add_line, add_polygon, add_star, add_path, add_raw_svg, add_image. Creative adds (add_text/rect/ellipse/line/polygon/star/path/raw_svg/image) create a new layer; params: x,y,w,h, fill, stroke, stroke_width, opacity, name; add_text: text, font_size, font_family, font_weight, letter_spacing, align; add_path: d; add_raw_svg: svg, view_box; add_star: cx, cy, points, outer, inner; add_polygon: points=[[x,y],...]. group takes name; align: mode=left|center_x|right|top|center_y|bottom; distribute: axis=horizontal|vertical; select/resize/etc accept ids or selection.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "steps": {"type": "array", "items": {"type": "object"}},
                    "animate": {"type": "boolean"},
                    "wait": {"type": "boolean"},
                    "stop_on_error": {"type": "boolean"}
                },
                "required": ["steps"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "editor_export",
            "description": "Export editor to SVG or PNG. Returns saved path, not file data.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "format": {"type": "string", "enum": ["svg", "png"]},
                    "path": {"type": "string"},
                    "name": {"type": "string"}
                },
                "required": ["format"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "editor_wait_change",
            "description": "Long-poll until state revision changes or timeout (compact delta).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "since_rev": {"type": "integer"},
                    "timeout_ms": {"type": "integer"}
                },
                "required": ["since_rev"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_cursor",
            "description": "Optional virtual cursor demo: move/click/highlight/toast (x,y in window pixels; ids for canvas layers).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["move", "click", "highlight", "toast", "wait"]},
                    "x": {"type": "number"},
                    "y": {"type": "number"},
                    "ids": {"type": "array", "items": {"type": "integer"}},
                    "text": {"type": "string"},
                    "ms": {"type": "integer"}
                },
                "required": ["action"],
                "additionalProperties": false
            }
        }),
    ]
}

fn parse_args() -> (Option<u16>, Option<String>) {
    let args: Vec<String> = std::env::args().collect();
    let mut port = None;
    let mut token = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--port" | "--mcp-port" if i + 1 < args.len() => {
                port = args[i + 1].parse::<u16>().ok();
                i += 2;
            }
            "--token" if i + 1 < args.len() => {
                token = Some(args[i + 1].clone());
                i += 2;
            }
            _ => i += 1,
        }
    }
    (port, token)
}

pub fn maybe_run_bridge() -> bool {
    if !std::env::args().any(|a| a == "--mcp-bridge") {
        return false;
    }
    let (port, token) = parse_args();
    let Some(port) = port else {
        eprintln!("svg-studio --mcp-bridge requires --port <port> --token <token>");
        std::process::exit(2);
    };
    let Some(token) = token else {
        eprintln!("svg-studio --mcp-bridge requires --token <token>");
        std::process::exit(2);
    };
    let _ = run_bridge(port, &token);
    true
}

fn run_bridge(port: u16, token: &str) -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            eprintln!("invalid JSON-RPC line");
            continue;
        };
        let is_notification = value.get("id").is_none();
        let response = post_local(port, token, &value)?;
        if !is_notification && !response.is_empty() {
            let mut out = stdout.lock();
            writeln!(out, "{}", response)?;
            out.flush()?;
        }
    }
    Ok(())
}

fn post_local(port: u16, token: &str, payload: &Value) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    let body = payload.to_string();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(req.as_bytes())?;
    stream.flush()?;
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf)?;
    let Some(pos) = find_bytes(&buf, b"\r\n\r\n") else {
        return Ok(String::new());
    };
    let body = &buf[pos + 4..];
    Ok(String::from_utf8_lossy(body).to_string())
}

pub fn config_http(port: u16, token: &str) -> String {
    serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "svg-studio": {
                "type": "http",
                "url": format!("http://127.0.0.1:{port}/mcp"),
                "headers": {
                    "Authorization": format!("Bearer {token}")
                }
            }
        }
    }))
    .unwrap_or_default()
}

pub fn config_stdio(port: u16, token: &str) -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| String::from("svg-studio.exe"));
    serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "svg-studio": {
                "command": exe,
                "args": ["--mcp-bridge", "--port", port.to_string(), "--token", token]
            }
        }
    }))
    .unwrap_or_default()
}
