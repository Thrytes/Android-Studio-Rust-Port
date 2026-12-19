//! MCP client model: `mcp.json` server configuration, JSON-RPC 2.0 framing,
//! the initialize handshake and the tools subset of the Model Context Protocol.
//!
//! Android Studio's Gemini plugin hosts MCP servers and keeps the user's
//! servers in `mcp.json` (see `docs/re/android-studio-mcp-agents.md`). This
//! module models the messages that host exchanges with a server; it performs
//! no I/O and depends only on the standard library.
//!
//! ## Server configuration
//!
//! `mcp.json` is a JSON object with one `mcpServers` member, keyed by server
//! name:
//!
//! ```json
//! {"mcpServers": {
//!   "local":  {"command": "npx", "args": ["-y", "server-fs"], "env": {"TOKEN": "..."}},
//!   "remote": {"url": "https://example.com/mcp"},
//!   "legacy": {"url": "http://localhost:8080/sse"}}}
//! ```
//!
//! A `command` means a stdio server launched as a child process; otherwise a
//! `url` means an HTTP server. [`ServerConfig`] has no transport field, so
//! [`Transport::of`] treats an URL whose path ends in `/sse` as
//! [`Transport::HttpSse`] and every other URL as [`Transport::StreamableHttp`].
//! Unknown members (`type`, `headers`, `cwd`, `disabled`, ...) are ignored.
//!
//! ## JSON-RPC 2.0
//!
//! Every message is one JSON object tagged `"jsonrpc":"2.0"`:
//!
//! - request: `{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{...}}`
//! - notification: the same without `id`
//! - result: `{"jsonrpc":"2.0","id":1,"result":{...}}`
//! - error: `{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"..."}}`
//!
//! [`Request::params`] holds params as raw JSON text, so any JSON value the
//! server understands can be passed; it is embedded verbatim by
//! [`encode_request`]. Responses are single objects: batch arrays are rejected.
//!
//! ## Handshake
//!
//! 1. [`initialize_request`] (`initialize`) carries [`PROTOCOL_VERSION`],
//!    capabilities and the client name/version.
//! 2. [`initialized_notification`] (`notifications/initialized`) completes it.
//! 3. [`tools_list_request`] (`tools/list`, optional cursor) discovers tools.
//! 4. [`call_tool_request`] (`tools/call`) invokes one with JSON arguments.
//!
//! ## Tools
//!
//! A `tools/list` result is `{"tools":[{"name":"...","description":"...",
//! "inputSchema":{...}}],"nextCursor":"..."}`; [`parse_tools`] keeps the
//! schema as compact JSON text. A `tools/call` result is
//! `{"content":[{"type":"text","text":"..."},
//! {"type":"image","data":"<base64>","mimeType":"image/png"},
//! {"type":"resource","resource":{"uri":"file:///..."}}],"isError":false}`;
//! [`parse_tool_result`] records only the byte length of image payloads and
//! maps content types it does not model to [`Content::Unknown`].

/// Maximum nesting depth accepted by the JSON reader; deeper input is an
/// error instead of a stack overflow.
const MAX_DEPTH: usize = 128;

/// MCP protocol revision this client implements.
pub const PROTOCOL_VERSION: &str = "2025-03-26";

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

/// Minimal JSON tree, enough to read MCP configs and messages.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    /// Raw number text, kept so `id` and error `code` can be extracted exactly.
    Number(String),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// Look up an object member; the first match wins like most JSON readers.
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(value) => Some(value),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Number(raw) => raw.parse().ok(),
            _ => None,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Number(raw) => raw.parse().ok(),
            _ => None,
        }
    }

    /// Compact JSON text for this value (object order and duplicates kept).
    fn render(&self) -> String {
        match self {
            Json::Null => "null".to_string(),
            Json::Bool(true) => "true".to_string(),
            Json::Bool(false) => "false".to_string(),
            Json::Number(raw) => raw.clone(),
            Json::Str(value) => quote(value),
            Json::Array(items) => {
                let inner: Vec<String> = items.iter().map(Json::render).collect();
                format!("[{}]", inner.join(","))
            }
            Json::Object(entries) => {
                let inner: Vec<String> = entries
                    .iter()
                    .map(|(key, value)| format!("{}:{}", quote(key), value.render()))
                    .collect();
                format!("{{{}}}", inner.join(","))
            }
        }
    }
}

/// Parse a JSON document into a [`Json`] tree.
fn parse_json(input: &str) -> Result<Json, String> {
    JsonParser::new(input).parse_document()
}

/// Recursive-descent JSON reader over the document's characters.
///
/// The documents here are small, so collecting the characters up front keeps
/// the cursor logic simple and avoids byte/UTF-8 boundary mistakes inside
/// strings.
struct JsonParser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

impl JsonParser {
    fn new(input: &str) -> Self {
        Self {
            chars: input.chars().collect(),
            pos: 0,
            depth: 0,
        }
    }

    fn parse_document(&mut self) -> Result<Json, String> {
        let value = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.chars.len() {
            return Err(format!("trailing characters at {}", self.pos));
        }
        Ok(value)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        match self.peek() {
            Some('{') => self.with_depth(Self::parse_object),
            Some('[') => self.with_depth(Self::parse_array),
            Some('"') => self.parse_string().map(Json::Str),
            Some('t') => {
                self.expect_literal("true")?;
                Ok(Json::Bool(true))
            }
            Some('f') => {
                self.expect_literal("false")?;
                Ok(Json::Bool(false))
            }
            Some('n') => {
                self.expect_literal("null")?;
                Ok(Json::Null)
            }
            Some(c) if c == '-' || c.is_ascii_digit() => self.parse_number(),
            Some(c) => Err(format!("unexpected character '{c}' at {}", self.pos)),
            None => Err("unexpected end of input".to_string()),
        }
    }

    /// Run a container parser with the nesting guard applied.
    fn with_depth(
        &mut self,
        parse: fn(&mut Self) -> Result<Json, String>,
    ) -> Result<Json, String> {
        if self.depth >= MAX_DEPTH {
            return Err(format!("nesting deeper than {MAX_DEPTH} at {}", self.pos));
        }
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), String> {
        for expected in literal.chars() {
            if self.bump() != Some(expected) {
                return Err(format!("expected '{literal}' at {}", self.pos));
            }
        }
        Ok(())
    }

    fn parse_object(&mut self) -> Result<Json, String> {
        self.bump(); // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some('}') {
            self.bump();
            return Ok(Json::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bump() != Some(':') {
                return Err(format!("expected ':' at {}", self.pos));
            }
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_ws();
            match self.bump() {
                Some(',') => continue,
                Some('}') => return Ok(Json::Object(entries)),
                _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<Json, String> {
        self.bump(); // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(']') {
            self.bump();
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.bump() {
                Some(',') => continue,
                Some(']') => return Ok(Json::Array(items)),
                _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.bump() != Some('"') {
            return Err(format!("expected string at {}", self.pos));
        }
        let mut out = String::new();
        loop {
            match self.bump() {
                Some('"') => return Ok(out),
                Some('\\') => out.push(self.parse_escape()?),
                Some(c) => out.push(c),
                None => return Err("unterminated string".to_string()),
            }
        }
    }

    fn parse_escape(&mut self) -> Result<char, String> {
        match self.bump() {
            Some('"') => Ok('"'),
            Some('\\') => Ok('\\'),
            Some('/') => Ok('/'),
            Some('b') => Ok('\u{08}'),
            Some('f') => Ok('\u{0c}'),
            Some('n') => Ok('\n'),
            Some('r') => Ok('\r'),
            Some('t') => Ok('\t'),
            Some('u') => {
                let first = self.parse_hex4()?;
                // A high surrogate only means something with its low pair.
                if (0xD800..0xDC00).contains(&first) {
                    if self.bump() != Some('\\') || self.bump() != Some('u') {
                        return Err("unpaired surrogate".to_string());
                    }
                    let second = self.parse_hex4()?;
                    if !(0xDC00..0xE000).contains(&second) {
                        return Err("invalid surrogate pair".to_string());
                    }
                    let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                    return char::from_u32(code)
                        .ok_or_else(|| "invalid unicode escape".to_string());
                }
                char::from_u32(first).ok_or_else(|| "invalid unicode escape".to_string())
            }
            Some(c) => Err(format!("invalid escape '\\{c}'")),
            None => Err("unterminated escape".to_string()),
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for _ in 0..4 {
            let digit = self
                .bump()
                .and_then(|c| c.to_digit(16))
                .ok_or_else(|| "invalid \\u escape".to_string())?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.peek() == Some('-') {
            self.pos += 1;
        }
        match self.peek() {
            Some('0') => self.pos += 1,
            Some(c) if c.is_ascii_digit() => {
                while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid number at {start}")),
        }
        if self.peek() == Some('.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                return Err(format!("invalid number at {start}"));
            }
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                return Err(format!("invalid number at {start}"));
            }
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        Ok(Json::Number(self.chars[start..self.pos].iter().collect()))
    }
}

/// Quote `value` as a JSON string. Control characters are escaped; all other
/// characters (including non-ASCII) are emitted as UTF-8.
fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if c < '\u{20}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// Server configuration
// ---------------------------------------------------------------------------

/// One entry of `mcp.json`'s `mcpServers` object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerConfig {
    /// Server name, the key in `mcpServers`.
    pub name: String,
    /// Executable for a stdio server.
    pub command: Option<String>,
    /// Arguments passed to `command`.
    pub args: Vec<String>,
    /// Environment variables for the child process, in document order.
    pub env: Vec<(String, String)>,
    /// Endpoint for an HTTP server.
    pub url: Option<String>,
}

/// How the host talks to a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// Child process speaking JSON-RPC over stdin/stdout.
    Stdio,
    /// HTTP server using server-sent events.
    HttpSse,
    /// HTTP server using the streamable-HTTP transport.
    StreamableHttp,
}

impl Transport {
    /// Pick a transport from what a config provides.
    ///
    /// A `command` wins (stdio). Otherwise an URL whose path ends in `/sse`
    /// (after dropping any query or fragment) is [`Transport::HttpSse`] and
    /// any other URL is [`Transport::StreamableHttp`]. A config with neither
    /// falls back to [`Transport::Stdio`].
    pub fn of(config: &ServerConfig) -> Transport {
        if config.command.is_some() {
            return Transport::Stdio;
        }
        match config.url.as_deref() {
            Some(url) if is_sse_url(url) => Transport::HttpSse,
            Some(_) => Transport::StreamableHttp,
            None => Transport::Stdio,
        }
    }
}

fn is_sse_url(url: &str) -> bool {
    let path = url.split(|c| c == '?' || c == '#').next().unwrap_or(url);
    path.trim_end_matches('/').ends_with("/sse")
}

/// Parse the `{"mcpServers": {name: {...}}}` document.
///
/// Entries are returned in document order. A malformed document or entry is
/// an error naming the offending server; nothing here panics.
pub fn parse_config(json: &str) -> Result<Vec<ServerConfig>, String> {
    let root = parse_json(json)?;
    let servers = root
        .get("mcpServers")
        .ok_or_else(|| "missing \"mcpServers\" object".to_string())?;
    let Json::Object(entries) = servers else {
        return Err("\"mcpServers\" must be an object".to_string());
    };
    let mut configs: Vec<ServerConfig> = Vec::new();
    for (name, value) in entries {
        if configs.iter().any(|config| config.name == name.as_str()) {
            return Err(format!("duplicate server \"{name}\""));
        }
        configs.push(parse_server(name, value)?);
    }
    Ok(configs)
}

fn parse_server(name: &str, value: &Json) -> Result<ServerConfig, String> {
    if !matches!(value, Json::Object(_)) {
        return Err(format!("server \"{name}\": expected an object"));
    }
    let command = optional_string(value, "command", name)?;
    let url = optional_string(value, "url", name)?;

    let args = match value.get("args") {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Array(items)) => {
            let mut args = Vec::new();
            for (index, item) in items.iter().enumerate() {
                match item {
                    Json::Str(text) => args.push(text.clone()),
                    _ => {
                        return Err(format!(
                            "server \"{name}\": args[{index}] must be a string"
                        ))
                    }
                }
            }
            args
        }
        Some(_) => return Err(format!("server \"{name}\": \"args\" must be an array")),
    };

    let env = match value.get("env") {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Object(entries)) => {
            let mut env = Vec::new();
            for (key, item) in entries {
                match item {
                    Json::Str(text) => env.push((key.clone(), text.clone())),
                    _ => {
                        return Err(format!(
                            "server \"{name}\": env \"{key}\" must be a string"
                        ))
                    }
                }
            }
            env
        }
        Some(_) => return Err(format!("server \"{name}\": \"env\" must be an object")),
    };

    if command.is_none() && url.is_none() {
        return Err(format!(
            "server \"{name}\": needs \"command\" (stdio) or \"url\" (HTTP)"
        ));
    }

    Ok(ServerConfig {
        name: name.to_string(),
        command,
        args,
        env,
        url,
    })
}

fn optional_string(value: &Json, key: &str, server: &str) -> Result<Option<String>, String> {
    match value.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Str(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("server \"{server}\": \"{key}\" must be a string")),
    }
}

// ---------------------------------------------------------------------------
// JSON-RPC 2.0
// ---------------------------------------------------------------------------

/// A JSON-RPC request: always has an `id`, unlike a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub method: String,
    /// Params as raw JSON text, embedded verbatim; `None` omits the member.
    pub params: Option<String>,
}

/// A JSON-RPC response, either a result or an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// The request id; `None` for `id: null`, e.g. a parse error.
    pub id: Option<u64>,
    /// The `result` member as compact JSON text.
    pub result: Option<String>,
    pub error: Option<RpcError>,
}

/// The `error` object of a failed response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

/// Encode a request as one JSON-RPC 2.0 object.
pub fn encode_request(request: &Request) -> String {
    let mut out = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":{}",
        request.id,
        quote(&request.method)
    );
    if let Some(params) = &request.params {
        out.push_str(",\"params\":");
        out.push_str(params);
    }
    out.push('}');
    out
}

/// Encode a notification (a request without `id`).
pub fn encode_notification(method: &str, params: Option<&str>) -> String {
    let mut out = format!("{{\"jsonrpc\":\"2.0\",\"method\":{}", quote(method));
    if let Some(params) = params {
        out.push_str(",\"params\":");
        out.push_str(params);
    }
    out.push('}');
    out
}

/// Parse one JSON-RPC response object.
///
/// Batch arrays are rejected. A missing `jsonrpc` member is tolerated, but a
/// wrong one is an error. `id` must be null or a non-negative integer.
pub fn parse_response(input: &str) -> Result<Response, String> {
    let value = parse_json(input)?;
    if matches!(value, Json::Array(_)) {
        return Err("batch responses are not supported".to_string());
    }
    if !matches!(value, Json::Object(_)) {
        return Err("response must be a JSON object".to_string());
    }

    if let Some(version) = value.get("jsonrpc") {
        match version {
            Json::Str(text) if text == "2.0" => {}
            Json::Str(text) => return Err(format!("unsupported jsonrpc version \"{text}\"")),
            _ => return Err("\"jsonrpc\" must be a string".to_string()),
        }
    }

    let id = match value.get("id") {
        None | Some(Json::Null) => None,
        Some(id) => Some(
            id.as_u64()
                .ok_or_else(|| "\"id\" must be a non-negative integer".to_string())?,
        ),
    };

    let error = match value.get("error") {
        None | Some(Json::Null) => None,
        Some(error) => Some(parse_rpc_error(error)?),
    };

    let result = if error.is_some() {
        None
    } else {
        value.get("result").map(Json::render)
    };

    if result.is_none() && error.is_none() {
        return Err("response has neither \"result\" nor \"error\"".to_string());
    }

    Ok(Response { id, result, error })
}

fn parse_rpc_error(value: &Json) -> Result<RpcError, String> {
    if !matches!(value, Json::Object(_)) {
        return Err("\"error\" must be an object".to_string());
    }
    let code = value
        .get("code")
        .and_then(Json::as_i64)
        .ok_or_else(|| "\"error.code\" must be an integer".to_string())?;
    let message = value
        .get("message")
        .and_then(Json::as_str)
        .ok_or_else(|| "\"error.message\" must be a string".to_string())?;
    Ok(RpcError {
        code,
        message: message.to_string(),
    })
}

// ---------------------------------------------------------------------------
// Handshake
// ---------------------------------------------------------------------------

/// Build the `initialize` request that opens a session.
pub fn initialize_request(id: u64, client_name: &str, client_version: &str) -> Request {
    let params = format!(
        "{{\"protocolVersion\":{},\"capabilities\":{{}},\"clientInfo\":{{\"name\":{},\"version\":{}}}}}",
        quote(PROTOCOL_VERSION),
        quote(client_name),
        quote(client_version)
    );
    Request {
        id,
        method: "initialize".to_string(),
        params: Some(params),
    }
}

/// The `notifications/initialized` message that acknowledges the handshake.
pub fn initialized_notification() -> String {
    encode_notification("notifications/initialized", None)
}

/// Build a `tools/list` request, optionally continuing from a cursor.
pub fn tools_list_request(id: u64, cursor: Option<&str>) -> Request {
    Request {
        id,
        method: "tools/list".to_string(),
        params: cursor.map(|cursor| format!("{{\"cursor\":{}}}", quote(cursor))),
    }
}

/// Build a `tools/call` request; `arguments_json` is embedded as the
/// `arguments` value and must be valid JSON.
pub fn call_tool_request(id: u64, name: &str, arguments_json: &str) -> Request {
    Request {
        id,
        method: "tools/call".to_string(),
        params: Some(format!(
            "{{\"name\":{},\"arguments\":{}}}",
            quote(name),
            arguments_json
        )),
    }
}

// ---------------------------------------------------------------------------
// Tool model
// ---------------------------------------------------------------------------

/// One tool advertised by a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    pub description: Option<String>,
    /// `inputSchema` as compact JSON text.
    pub input_schema: Option<String>,
}

/// Parse the result of `tools/list`.
pub fn parse_tools(result_json: &str) -> Result<Vec<Tool>, String> {
    let value = parse_json(result_json)?;
    if !matches!(value, Json::Object(_)) {
        return Err("tools result must be an object".to_string());
    }
    let items = value
        .get("tools")
        .and_then(Json::as_array)
        .ok_or_else(|| "\"tools\" must be an array".to_string())?;

    let mut tools = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let Json::Object(fields) = item else {
            return Err(format!("tools[{index}] must be an object"));
        };
        let fields = Json::Object(fields.clone());
        let name = fields
            .get("name")
            .and_then(Json::as_str)
            .ok_or_else(|| format!("tools[{index}]: \"name\" must be a string"))?;
        let description = match fields.get("description") {
            None | Some(Json::Null) => None,
            Some(Json::Str(text)) => Some(text.clone()),
            Some(_) => {
                return Err(format!(
                    "tools[{index}]: \"description\" must be a string"
                ))
            }
        };
        let input_schema = match fields.get("inputSchema") {
            None | Some(Json::Null) => None,
            Some(schema @ Json::Object(_)) => Some(schema.render()),
            Some(_) => {
                return Err(format!("tools[{index}]: \"inputSchema\" must be an object"))
            }
        };
        tools.push(Tool {
            name: name.to_string(),
            description,
            input_schema,
        });
    }
    Ok(tools)
}

/// One content block of a tool call result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    /// Image payload kept as its MIME type and the byte length of the base64
    /// `data` string (not the decoded image size).
    Image { mime_type: String, data_len: usize },
    /// An embedded resource, labelled by its URI (or its rendered JSON when
    /// the resource has no `uri`).
    Resource(String),
    /// A content type this model does not know.
    Unknown,
}

/// The result of `tools/call`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    pub content: Vec<Content>,
    pub is_error: bool,
}

/// Parse the result object of `tools/call`.
pub fn parse_tool_result(json: &str) -> Result<ToolResult, String> {
    let value = parse_json(json)?;
    if !matches!(value, Json::Object(_)) {
        return Err("tool result must be an object".to_string());
    }
    let items = value
        .get("content")
        .and_then(Json::as_array)
        .ok_or_else(|| "\"content\" must be an array".to_string())?;

    let mut content = Vec::new();
    for (index, item) in items.iter().enumerate() {
        content.push(parse_content(item).map_err(|error| format!("content[{index}]: {error}"))?);
    }

    let is_error = match value.get("isError") {
        None | Some(Json::Null) => false,
        Some(Json::Bool(flag)) => *flag,
        Some(_) => return Err("\"isError\" must be a boolean".to_string()),
    };

    Ok(ToolResult { content, is_error })
}

fn parse_content(value: &Json) -> Result<Content, String> {
    if !matches!(value, Json::Object(_)) {
        return Err("must be an object".to_string());
    }
    let kind = value
        .get("type")
        .and_then(Json::as_str)
        .ok_or_else(|| "\"type\" must be a string".to_string())?;
    match kind {
        "text" => {
            let text = value
                .get("text")
                .and_then(Json::as_str)
                .ok_or_else(|| "\"text\" must be a string".to_string())?;
            Ok(Content::Text(text.to_string()))
        }
        "image" => {
            let mime_type = value
                .get("mimeType")
                .and_then(Json::as_str)
                .ok_or_else(|| "\"mimeType\" must be a string".to_string())?;
            let data = value
                .get("data")
                .and_then(Json::as_str)
                .ok_or_else(|| "\"data\" must be a string".to_string())?;
            Ok(Content::Image {
                mime_type: mime_type.to_string(),
                data_len: data.len(),
            })
        }
        "resource" => {
            let resource = value
                .get("resource")
                .ok_or_else(|| "missing \"resource\"".to_string())?;
            let label = match resource.get("uri") {
                Some(Json::Str(uri)) => uri.clone(),
                _ => resource.render(),
            };
            Ok(Content::Resource(label))
        }
        _ => Ok(Content::Unknown),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const REALISTIC_CONFIG: &str = r#"{
      "mcpServers": {
        "filesystem": {
          "command": "npx",
          "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:\\Users\\dev\\projects"],
          "env": {"NODE_ENV": "production", "API_KEY": "secret"}
        },
        "github": {
          "url": "https://api.githubcopilot.com/mcp/"
        },
        "legacy-sse": {
          "url": "http://localhost:8080/sse"
        },
        "notes": {
          "command": "node",
          "args": ["notes.js"],
          "env": {},
          "cwd": "/tmp",
          "disabled": true
        }
      }
    }"#;

    const TOOLS_RESULT: &str = r#"{"tools":[
      {"name":"read_file","description":"Read a file","inputSchema":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}},
      {"name":"ping"}
    ]}"#;

    const TOOL_RESULT: &str = r#"{"content":[
      {"type":"text","text":"Found 2 matches in café 😀"},
      {"type":"image","data":"iVBORw0KGgo=","mimeType":"image/png"},
      {"type":"resource","resource":{"uri":"file:///tmp/a.txt","text":"hi"}},
      {"type":"audio","data":"AAAA","mimeType":"audio/wav"}
    ],"isError":true}"#;

    // -- configuration ------------------------------------------------------

    #[test]
    fn parse_realistic_mcp_json() {
        let servers = parse_config(REALISTIC_CONFIG).unwrap();
        assert_eq!(servers.len(), 4);

        let filesystem = &servers[0];
        assert_eq!(filesystem.name, "filesystem");
        assert_eq!(filesystem.command.as_deref(), Some("npx"));
        assert_eq!(
            filesystem.args,
            vec![
                "-y".to_string(),
                "@modelcontextprotocol/server-filesystem".to_string(),
                "C:\\Users\\dev\\projects".to_string()
            ]
        );
        assert_eq!(
            filesystem.env,
            vec![
                ("NODE_ENV".to_string(), "production".to_string()),
                ("API_KEY".to_string(), "secret".to_string())
            ]
        );
        assert_eq!(filesystem.url, None);
        assert_eq!(Transport::of(filesystem), Transport::Stdio);

        let github = &servers[1];
        assert_eq!(github.name, "github");
        assert_eq!(github.command, None);
        assert_eq!(github.url.as_deref(), Some("https://api.githubcopilot.com/mcp/"));
        assert_eq!(Transport::of(github), Transport::StreamableHttp);

        let legacy = &servers[2];
        assert_eq!(Transport::of(legacy), Transport::HttpSse);

        // Unknown members (cwd, disabled) are ignored.
        let notes = &servers[3];
        assert_eq!(notes.command.as_deref(), Some("node"));
        assert!(notes.env.is_empty());
        assert_eq!(Transport::of(notes), Transport::Stdio);
    }

    #[test]
    fn parse_empty_server_map() {
        assert!(parse_config(r#"{"mcpServers":{}}"#).unwrap().is_empty());
    }

    #[test]
    fn parse_unicode_config() {
        let json = r#"{"mcpServers":{"日本語サーバー":{"command":"node","args":["--flag=é😀"],"env":{"MOT_CLE":"valeur-é"}}}}"#;
        let servers = parse_config(json).unwrap();
        assert_eq!(servers[0].name, "日本語サーバー");
        assert_eq!(servers[0].args, vec!["--flag=é😀".to_string()]);
        assert_eq!(servers[0].env, vec![("MOT_CLE".to_string(), "valeur-é".to_string())]);

        // \u escapes decode to the same text.
        let escaped = parse_config(r#"{"mcpServers":{"caf\u00e9":{"command":"x"}}}"#).unwrap();
        assert_eq!(escaped[0].name, "café");
    }

    #[test]
    fn parse_rejects_missing_or_bad_root() {
        assert!(parse_config("").is_err());
        assert!(parse_config("[]").is_err());
        assert!(parse_config(r#"{"servers":{}}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":[]}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":"none"}"#).is_err());
    }

    #[test]
    fn parse_rejects_bad_server_entries() {
        assert!(parse_config(r#"{"mcpServers":{"a":"npx"}}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":{"a":{"command":7}}}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":{"a":{"url":5}}}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":{"a":{"command":"npx","args":"-y"}}}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":{"a":{"command":"npx","args":[1]}}}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":{"a":{"command":"npx","env":[]}}}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":{"a":{"command":"npx","env":{"K":1}}}}"#).is_err());
    }

    #[test]
    fn parse_rejects_server_without_command_or_url() {
        let error = parse_config(r#"{"mcpServers":{"a":{"args":[]}}}"#).unwrap_err();
        assert!(error.contains("\"a\""), "error should name the server: {error}");
    }

    #[test]
    fn parse_rejects_duplicate_server_names() {
        let error =
            parse_config(r#"{"mcpServers":{"a":{"command":"x"},"a":{"command":"y"}}}"#)
                .unwrap_err();
        assert!(error.contains("duplicate"), "unexpected error: {error}");
    }

    #[test]
    fn parse_rejects_invalid_json() {
        assert!(parse_config("not json").is_err());
        assert!(parse_config(r#"{"mcpServers":{"a":{"command":"x"}"#).is_err());
        assert!(parse_config(r#"{"mcpServers":{"a":{"command":"x",}}}}"#).is_err());
    }

    #[test]
    fn transport_of_heuristics() {
        let mut config = ServerConfig {
            name: "s".to_string(),
            ..ServerConfig::default()
        };
        assert_eq!(Transport::of(&config), Transport::Stdio);

        config.url = Some("https://example.com/mcp".to_string());
        assert_eq!(Transport::of(&config), Transport::StreamableHttp);

        config.url = Some("http://localhost:8080/sse".to_string());
        assert_eq!(Transport::of(&config), Transport::HttpSse);

        config.url = Some("http://localhost:8080/sse/".to_string());
        assert_eq!(Transport::of(&config), Transport::HttpSse);

        config.url = Some("http://localhost:8080/sse?token=1".to_string());
        assert_eq!(Transport::of(&config), Transport::HttpSse);

        // A command wins over an URL.
        config.command = Some("node".to_string());
        assert_eq!(Transport::of(&config), Transport::Stdio);
    }

    // -- JSON-RPC -----------------------------------------------------------

    #[test]
    fn encode_request_without_params() {
        let request = Request {
            id: 1,
            method: "ping".to_string(),
            params: None,
        };
        assert_eq!(
            encode_request(&request),
            r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#
        );
    }

    #[test]
    fn encode_request_with_params() {
        let request = Request {
            id: 9,
            method: "tools/list".to_string(),
            params: Some(r#"{"cursor":"abc"}"#.to_string()),
        };
        assert_eq!(
            encode_request(&request),
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/list","params":{"cursor":"abc"}}"#
        );
    }

    #[test]
    fn request_round_trips_through_json() {
        let request = call_tool_request(7, "read_file", r#"{"path":"C:/tmp/a.txt"}"#);
        let encoded = encode_request(&request);
        let value = parse_json(&encoded).unwrap();
        assert_eq!(value.get("jsonrpc").and_then(Json::as_str), Some("2.0"));
        assert_eq!(value.get("id").and_then(Json::as_u64), Some(7));
        assert_eq!(value.get("method").and_then(Json::as_str), Some("tools/call"));
        let params = value.get("params").unwrap();
        assert_eq!(params.get("name").and_then(Json::as_str), Some("read_file"));
        assert_eq!(
            params.get("arguments").map(Json::render).as_deref(),
            Some(r#"{"path":"C:/tmp/a.txt"}"#)
        );
    }

    #[test]
    fn quote_round_trips_messy_strings() {
        let messy = "a\"b\\c\n\r\t\u{08}\u{0c}\u{1}é😀";
        let quoted = quote(messy);
        assert_eq!(parse_json(&quoted).unwrap().as_str(), Some(messy));
    }

    #[test]
    fn encode_notifications() {
        assert_eq!(
            encode_notification("notifications/initialized", None),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        );
        assert_eq!(
            encode_notification("notifications/progress", Some(r#"{"progress":1}"#)),
            r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{"progress":1}}"#
        );
        assert_eq!(
            initialized_notification(),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        );
    }

    #[test]
    fn parse_response_success() {
        let response =
            parse_response(r#"{"jsonrpc":"2.0","id":42,"result":{"tools":[],"note":"héllo"}}"#)
                .unwrap();
        assert_eq!(response.id, Some(42));
        assert_eq!(
            response.result.as_deref(),
            Some(r#"{"tools":[],"note":"héllo"}"#)
        );
        assert!(response.error.is_none());
    }

    #[test]
    fn parse_response_error() {
        let response = parse_response(
            r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32601,"message":"Method not found"}}"#,
        )
        .unwrap();
        assert_eq!(response.id, Some(3));
        assert_eq!(response.result, None);
        let error = response.error.unwrap();
        assert_eq!(error.code, -32601);
        assert_eq!(error.message, "Method not found");
    }

    #[test]
    fn parse_response_null_id_and_null_result() {
        let error = parse_response(
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}"#,
        )
        .unwrap();
        assert_eq!(error.id, None);

        let null = parse_response(r#"{"jsonrpc":"2.0","id":1,"result":null}"#).unwrap();
        assert_eq!(null.result.as_deref(), Some("null"));
    }

    #[test]
    fn parse_response_unicode_escapes() {
        let response =
            parse_response(r#"{"jsonrpc":"2.0","id":1,"result":"caf\u00e9 \ud83d\ude00"}"#)
                .unwrap();
        let result = parse_json(response.result.as_deref().unwrap()).unwrap();
        assert_eq!(result.as_str(), Some("café 😀"));
    }

    #[test]
    fn parse_response_rejects_batch() {
        let error = parse_response(r#"[{"jsonrpc":"2.0","id":1,"result":null}]"#).unwrap_err();
        assert!(error.contains("batch"), "unexpected error: {error}");
    }

    #[test]
    fn parse_response_rejects_missing_result_and_error() {
        assert!(parse_response(r#"{"jsonrpc":"2.0","id":1}"#).is_err());
        assert!(parse_response(r#"{"jsonrpc":"2.0","id":1,"result":{},"error":null}"#).is_ok());
    }

    #[test]
    fn parse_response_rejects_bad_fields() {
        assert!(parse_response(r#"{"id":"abc","result":1}"#).is_err());
        assert!(parse_response(r#"{"jsonrpc":"1.0","id":1,"result":1}"#).is_err());
        assert!(parse_response(r#"{"jsonrpc":2,"id":1,"result":1}"#).is_err());
        assert!(parse_response(r#"{"id":1,"error":"boom"}"#).is_err());
        assert!(parse_response(r#"{"id":1,"error":{"code":"x","message":"y"}}"#).is_err());
        assert!(parse_response(r#"{"id":1,"error":{"code":1}}"#).is_err());
        assert!(parse_response("42").is_err());
    }

    #[test]
    fn parse_response_rejects_invalid_json() {
        assert!(parse_response("").is_err());
        assert!(parse_response(r#"{"id":1,"result":{"#).is_err());
    }

    // -- handshake ----------------------------------------------------------

    #[test]
    fn initialize_request_shape() {
        let request = initialize_request(1, "rust-studio", "0.1.0");
        assert_eq!(request.id, 1);
        assert_eq!(request.method, "initialize");
        let params = parse_json(request.params.as_deref().unwrap()).unwrap();
        assert_eq!(
            params.get("protocolVersion").and_then(Json::as_str),
            Some(PROTOCOL_VERSION)
        );
        assert_eq!(params.get("capabilities").map(Json::render).as_deref(), Some("{}"));
        let info = params.get("clientInfo").unwrap();
        assert_eq!(info.get("name").and_then(Json::as_str), Some("rust-studio"));
        assert_eq!(info.get("version").and_then(Json::as_str), Some("0.1.0"));
    }

    #[test]
    fn initialize_round_trip_response() {
        // A realistic initialize result, parsed like any other response.
        let response = parse_response(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"demo","version":"1.0"}}}"#,
        )
        .unwrap();
        assert_eq!(response.id, Some(1));
        let result = parse_json(response.result.as_deref().unwrap()).unwrap();
        assert_eq!(
            result.get("protocolVersion").and_then(Json::as_str),
            Some(PROTOCOL_VERSION)
        );
    }

    #[test]
    fn tools_list_request_cursor() {
        assert_eq!(tools_list_request(3, None).params, None);
        let request = tools_list_request(4, Some("page-2"));
        assert_eq!(request.method, "tools/list");
        assert_eq!(
            request.params.as_deref(),
            Some(r#"{"cursor":"page-2"}"#)
        );
    }

    #[test]
    fn call_tool_request_shape() {
        let request = call_tool_request(5, "read_file", r#"{"path":"a.txt"}"#);
        assert_eq!(request.id, 5);
        assert_eq!(request.method, "tools/call");
        assert_eq!(
            request.params.as_deref(),
            Some(r#"{"name":"read_file","arguments":{"path":"a.txt"}}"#)
        );
    }

    // -- tools --------------------------------------------------------------

    #[test]
    fn parse_tools_list() {
        let tools = parse_tools(TOOLS_RESULT).unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "read_file");
        assert_eq!(tools[0].description.as_deref(), Some("Read a file"));
        assert_eq!(
            tools[0].input_schema.as_deref(),
            Some(r#"{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}"#)
        );
        assert_eq!(tools[1].name, "ping");
        assert_eq!(tools[1].description, None);
        assert_eq!(tools[1].input_schema, None);
    }

    #[test]
    fn parse_tools_empty_and_unicode() {
        assert!(parse_tools(r#"{"tools":[]}"#).unwrap().is_empty());
        let tools =
            parse_tools(r#"{"tools":[{"name":"café","description":"outil é😀"}]}"#).unwrap();
        assert_eq!(tools[0].name, "café");
        assert_eq!(tools[0].description.as_deref(), Some("outil é😀"));
    }

    #[test]
    fn parse_tools_rejects_malformed() {
        assert!(parse_tools("[]").is_err());
        assert!(parse_tools(r#"{"nextCursor":"x"}"#).is_err());
        assert!(parse_tools(r#"{"tools":{}}"#).is_err());
        assert!(parse_tools(r#"{"tools":["ping"]}"#).is_err());
        assert!(parse_tools(r#"{"tools":[{"description":"no name"}]}"#).is_err());
        assert!(parse_tools(r#"{"tools":[{"name":7}]}"#).is_err());
        assert!(parse_tools(r#"{"tools":[{"name":"x","description":1}]}"#).is_err());
        assert!(parse_tools(r#"{"tools":[{"name":"x","inputSchema":"object"}]}"#).is_err());
    }

    #[test]
    fn parse_tool_result_mixed_content() {
        let result = parse_tool_result(TOOL_RESULT).unwrap();
        assert!(result.is_error);
        assert_eq!(result.content.len(), 4);
        assert_eq!(
            result.content[0],
            Content::Text("Found 2 matches in café 😀".to_string())
        );
        assert_eq!(
            result.content[1],
            Content::Image {
                mime_type: "image/png".to_string(),
                data_len: 12
            }
        );
        assert_eq!(result.content[2], Content::Resource("file:///tmp/a.txt".to_string()));
        assert_eq!(result.content[3], Content::Unknown);
    }

    #[test]
    fn parse_tool_result_defaults_and_resource_fallback() {
        let result = parse_tool_result(r#"{"content":[{"type":"text","text":"ok"}]}"#).unwrap();
        assert!(!result.is_error);
        assert_eq!(result.content, vec![Content::Text("ok".to_string())]);

        // A resource without a uri keeps its rendered JSON instead of losing data.
        let result =
            parse_tool_result(r#"{"content":[{"type":"resource","resource":{"blob":"AA=="}}]}"#)
                .unwrap();
        assert_eq!(
            result.content[0],
            Content::Resource(r#"{"blob":"AA=="}"#.to_string())
        );
    }

    #[test]
    fn parse_tool_result_rejects_malformed() {
        assert!(parse_tool_result("[]").is_err());
        assert!(parse_tool_result(r#"{"isError":false}"#).is_err());
        assert!(parse_tool_result(r#"{"content":{}}"#).is_err());
        assert!(parse_tool_result(r#"{"content":["text"]}"#).is_err());
        assert!(parse_tool_result(r#"{"content":[{}]}"#).is_err());
        assert!(parse_tool_result(r#"{"content":[{"type":"text"}]}"#).is_err());
        assert!(parse_tool_result(r#"{"content":[{"type":"image","data":"AA"}]}"#).is_err());
        assert!(parse_tool_result(r#"{"content":[{"type":"image","mimeType":"x"}]}"#).is_err());
        assert!(parse_tool_result(r#"{"content":[{"type":"resource"}]}"#).is_err());
        assert!(parse_tool_result(r#"{"content":[],"isError":"yes"}"#).is_err());
    }

    // -- robustness ---------------------------------------------------------

    #[test]
    fn truncated_json_never_panics() {
        let documents = [REALISTIC_CONFIG, TOOLS_RESULT, TOOL_RESULT];
        for document in documents {
            for end in 0..document.len() {
                if !document.is_char_boundary(end) {
                    continue;
                }
                let prefix = &document[..end];
                let _ = parse_config(prefix);
                let _ = parse_response(prefix);
                let _ = parse_tools(prefix);
                let _ = parse_tool_result(prefix);
            }
            // The complete document still parses.
            assert!(parse_config(document).is_ok()
                || parse_tools(document).is_ok()
                || parse_tool_result(document).is_ok());
        }

        // Escaped unicode cut in half is an error, not a panic.
        let response = r#"{"jsonrpc":"2.0","id":1,"result":"\ud83d\ude00"}"#;
        for end in 0..response.len() {
            if response.is_char_boundary(end) {
                let _ = parse_response(&response[..end]);
            }
        }
        assert!(parse_response(response).is_ok());
    }

    #[test]
    fn deep_nesting_is_rejected() {
        let depth = 10_000;
        let deep = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
        assert!(parse_json(&deep).is_err());
        assert!(parse_config(&deep).is_err());
    }
}
