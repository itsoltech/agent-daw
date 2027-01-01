//! Codex app-server v2 over private stdio. The server owns the conversation, but
//! *only* Agent DAW owns the document. Dynamic functions proxy our in-process MCP
//! server, so a tool call sees even unsaved changes in this window.
//!
//! The experimental isolatedDynamicTools contract requires a positive acknowledgement.
//! Never fall back to normal thread/start, resume, or a user-configured MCP server.

mod catalog;
#[cfg(any(target_os = "macos", all(test, unix)))]
mod macos;

pub use catalog::{ModelInfo, list_models};

use std::collections::HashSet;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

use crate::CancelToken;
use crate::listen::{self, AudioAccess};
use crate::observer::{AgentEvent, clip};
use crate::prompt::AppContext;
use crate::session::{RequestStatus, SessionTools};
use crate::types::ToolCall;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodexConfig {
	/// Empty selects the model configured in Codex.
	pub model: String,
	pub effort: Option<String>,
}

pub struct CodexSession {
	pub(crate) config: CodexConfig,
	pub(crate) audio: Option<AudioAccess>,
	server: Option<Server>,
}

type Result<T> = std::result::Result<T, RequestStatus>;

fn failed(message: impl std::fmt::Display) -> RequestStatus {
	RequestStatus::Failed(format!("Codex app-server: {message}"))
}

fn error_message(error: &Value) -> RequestStatus {
	let text = error["message"].as_str().unwrap_or("request failed");
	if error["codexErrorInfo"] == "unauthorized" || text.contains("401") {
		return failed("Sign in with `codex login` in a terminal, then try again.");
	}
	failed(clip(text, 500))
}

impl CodexSession {
	pub(crate) fn new(config: CodexConfig) -> Self {
		Self {
			config,
			audio: None,
			server: None,
		}
	}

	/// The desktop editor supplies its live consent gate. Other hosts have no
	/// audio capability unless they explicitly supply one.
	pub fn set_audio_access(&mut self, access: AudioAccess) {
		self.audio = Some(access);
	}

	pub(crate) fn clear(&mut self) {
		self.server = None;
	}

	pub(crate) async fn run(
		&mut self,
		request: &str,
		context: &AppContext,
		summary: &str,
		instructions: &str,
		tools: SessionTools<'_>,
		cancel: &CancelToken,
	) -> Result<Option<String>> {
		// A fresh thread can resolve a different default model. Discard its
		// predecessor before consulting the cached audio capabilities.
		if !tools.read_only
			&& self
				.server
				.as_ref()
				.is_some_and(|s| !s.can_reuse(&self.config))
		{
			self.clear();
		}
		// Pin the document and policy before any potentially slow handshake.
		// A replacement document must never be audible to this request.
		let audio = if !tools.read_only
			&& self.server.as_ref().is_none_or(|s| s.audio_model.is_some())
			&& let Some(access) = &self.audio
		{
			Some(
				listen::Turn::new(tools.session(), access, context, tools.bridge.policy())
					.map_err(failed)?,
			)
		} else {
			None
		};
		// The catalog is fixed at thread creation. Give Explain a separate,
		// read-only thread without overwriting the ongoing editing conversation.
		let mut server = match self.server.take_if(|_| !tools.read_only) {
			Some(server) => server,
			None => tokio::select! {
				biased;
				_ = cancel.cancelled() => return Err(RequestStatus::Cancelled),
				s = Server::start(self, &tools, instructions) => s?,
			},
		};
		let message = format!(
			"Request: {request}\n\n{}\nCurrent project (get_project):\n{}",
			context.render(),
			summary
		);
		let result = server
			.turn(&message, self, &tools, audio.as_ref(), cancel)
			.await;
		// On Stop, a broken pipe or an ambiguous response, discard the thread.
		// SessionAgent can reconnect only if no tool call has been attempted.
		if result.is_ok() && !tools.read_only {
			self.server = Some(server);
		}
		result
	}
}

struct Server {
	child: Child,
	stdin: ChildStdin,
	stdout: BufReader<ChildStdout>,
	// Use a clean working directory. Authentication stays with the user's CLI.
	_cwd: tempfile::TempDir,
	max_line: u64,
	next_id: u64,
	thread: String,
	/// Turn overrides persist in Codex. Remember the thread's original setting
	/// separately from the picker catalog's (potentially different) default.
	initial_effort: Option<String>,
	overrode_effort: bool,
	/// Resolved model and provider, only when Codex advertises audio input.
	audio_model: Option<(String, String)>,
}

const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_LINE: u64 = 8 * 1024 * 1024;

fn codex_command() -> Result<Command> {
	#[cfg(target_os = "macos")]
	{
		let path = std::env::var_os("PATH").unwrap_or_default();
		let home = cadenza_core::paths::home_dir();
		macos::command(&path, home.as_deref())
			.map(Command::from)
			.map_err(failed)
	}
	#[cfg(not(any(windows, target_os = "macos")))]
	{
		Ok(Command::new("codex"))
	}
	#[cfg(windows)]
	{
		// npm installs a .cmd shim. Search absolute PATH entries explicitly so a
		// project-local executable cannot take precedence over the installed CLI.
		let path = std::env::var_os("PATH").unwrap_or_default();
		for dir in std::env::split_paths(&path).filter(|dir| dir.is_absolute()) {
			for name in ["codex.exe", "codex.cmd"] {
				let binary = dir.join(name);
				if binary.is_file() {
					let mut command = Command::new(binary);
					command.creation_flags(0x08000000); // CREATE_NO_WINDOW
					return Ok(command);
				}
			}
		}
		Err(failed(
			"Install the Codex CLI on PATH and run `codex login`.",
		))
	}
}

impl Server {
	fn spawn(max_line: u64) -> Result<Self> {
		let cwd = tempfile::tempdir().map_err(failed)?;
		let mut child = codex_command()?
			.args(["app-server", "--listen", "stdio://"])
			.current_dir(cwd.path())
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::null())
			.kill_on_drop(true)
			.spawn()
			.map_err(|e| {
				failed(format!(
					"Cannot start Codex ({e}). Check `codex --version` in a terminal."
				))
			})?;
		Ok(Self {
			stdin: child.stdin.take().expect("piped stdin"),
			stdout: BufReader::new(child.stdout.take().expect("piped stdout")),
			child,
			_cwd: cwd,
			max_line,
			next_id: 1,
			thread: String::new(),
			initial_effort: None,
			overrode_effort: false,
			audio_model: None,
		})
	}

	async fn initialize(&mut self) -> Result<()> {
		self.rpc(
			"initialize",
			json!({
				"clientInfo":{"name":"agent_daw","title":"Agent DAW","version":env!("CARGO_PKG_VERSION")},
				"capabilities":{"experimentalApi":true}
			}),
		)
		.await?;
		self.send(json!({"method":"initialized","params":{}})).await
	}

	async fn start(
		session: &CodexSession,
		tools: &SessionTools<'_>,
		instructions: &str,
	) -> Result<Self> {
		let config = &session.config;
		let mut server = Self::spawn(MAX_LINE)?;
		server.initialize().await?;
		let mut dynamic: Vec<_> = tools
			.specs()
			.map(|spec| {
				json!({
					"type":"function", "name":spec.name, "description":spec.description,
					"inputSchema":spec.parameters, "deferLoading":false,
				})
			})
			.collect();
		let listen = !tools.read_only && session.audio.is_some();
		if listen {
			dynamic.extend(listen::definitions());
		}
		let mut params = json!({
			"ephemeral":true,
			"isolatedDynamicTools":true,
			"dynamicTools":dynamic,
			"environments":[],
			"approvalPolicy":"never",
			"sandbox":"read-only",
			"baseInstructions":instructions,
			"developerInstructions": if tools.read_only {
				"Read-only explanation. Never edit the project or write files."
			} else {
				"Use only the supplied Agent DAW functions on the open project."
			},
		});
		if !config.model.is_empty() {
			params["model"] = json!(config.model);
		}
		let result = server.rpc("thread/start", params).await?;
		if result["isolatedDynamicTools"] != true
			|| result["thread"]["ephemeral"] != true
			|| result["approvalPolicy"] != "never"
			|| result["sandbox"]["type"] != "readOnly"
			|| result["sandbox"]["networkAccess"] != false
			|| result["thread"]["environments"]
				.as_array()
				.is_some_and(|env| !env.is_empty())
		{
			return Err(failed(
				"Codex did not confirm an isolated, temporary thread. Update the Codex CLI to a version supporting isolatedDynamicTools. No request was sent.",
			));
		}
		server.thread = required_id(&result["thread"])?;
		server.initial_effort = result["reasoningEffort"]
			.as_str()
			.filter(|s| !s.trim().is_empty())
			.map(str::to_owned);
		if listen {
			server.audio_model = server.audio_model(&result).await;
		}
		Ok(server)
	}

	fn can_reuse(&self, config: &CodexConfig) -> bool {
		// Omitting effort does not clear a prior override. If the CLI never
		// reported the original, let a fresh thread resolve the user's default.
		!self.overrode_effort || config.effort.is_some() || self.initial_effort.is_some()
	}

	async fn audio_model(&mut self, thread: &Value) -> Option<(String, String)> {
		let model = thread["model"].as_str()?;
		let provider = thread["modelProvider"].as_str()?;
		let mut params = json!({"modelProvider":provider,"includeHidden":true,"limit":100});
		for _ in 0..5 {
			let page = self.rpc("model/list", params.clone()).await.ok()?;
			if let Some(info) = page["data"]
				.as_array()?
				.iter()
				.find(|m| m["model"] == model || m["id"] == model)
			{
				return info["inputModalities"]
					.as_array()?
					.iter()
					.any(|m| m == "audio")
					.then(|| (model.into(), provider.into()));
			}
			params["cursor"] = page["nextCursor"].as_str()?.into();
		}
		None
	}

	async fn send(&mut self, value: Value) -> Result<()> {
		self.write(serde_json::to_vec(&value).map_err(failed)?)
			.await
	}

	async fn write(&mut self, mut bytes: Vec<u8>) -> Result<()> {
		bytes.push(b'\n');
		timeout(RPC_TIMEOUT, self.stdin.write_all(&bytes))
			.await
			.map_err(|_| failed("Timed out writing to Codex."))?
			.map_err(failed)
	}

	async fn read(&mut self) -> Result<Value> {
		let mut line = Vec::new();
		(&mut self.stdout)
			.take(self.max_line)
			.read_until(b'\n', &mut line)
			.await
			.map_err(failed)?;
		if line.is_empty() {
			return Err(failed(
				"Codex exited. Check `codex --version` and `codex login status` in a terminal.",
			));
		}
		if line.last() != Some(&b'\n') {
			return Err(failed("Incomplete or oversized message."));
		}
		serde_json::from_slice(&line).map_err(failed)
	}

	/// One outstanding client request at a time. Server request IDs have an
	/// independent namespace and may collide with ours (including ID zero).
	async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
		let id = self.next_id;
		self.next_id += 1;
		timeout(RPC_TIMEOUT, async {
			self.send(json!({"id":id,"method":method,"params":params}))
				.await?;
			loop {
				let message = self.read().await?;
				if message.get("method").is_some() {
					if let Some(id) = message.get("id") {
						self.reject(id).await?;
					}
				} else if message["id"] == id {
					if !message["error"].is_null() {
						return Err(error_message(&message["error"]));
					}
					return message
						.get("result")
						.cloned()
						.ok_or_else(|| failed("Missing RPC result."));
				}
			}
		})
		.await
		.map_err(|_| failed(format!("Timed out waiting for {method}.")))?
	}

	async fn reject(&mut self, id: &Value) -> Result<()> {
		self.send(json!({"id":id,"error":{"code":-32601,"message":"Unavailable in Agent DAW"}}))
			.await
	}

	async fn turn(
		&mut self,
		message: &str,
		session: &CodexSession,
		tools: &SessionTools<'_>,
		audio: Option<&listen::Turn<'_>>,
		cancel: &CancelToken,
	) -> Result<Option<String>> {
		let mut params = json!({
			"threadId":self.thread, "input":[{"type":"text","text":message,"text_elements":[]}],
		});
		match &session.config.effort {
			Some(effort) => params["effort"] = json!(effort),
			None if self.overrode_effort => params["effort"] = json!(self.initial_effort),
			None => {}
		}
		let response = tokio::select! {
			biased;
			_ = cancel.cancelled() => return Err(RequestStatus::Cancelled),
			r = self.rpc("turn/start",params) => r?,
		};
		let turn = required_id(&response["turn"])?;
		self.overrode_effort = session.config.effort.is_some();
		let mut calls = HashSet::new();
		let mut last_text = None;
		let mut delta = String::new();
		loop {
			let message = tokio::select! {
				biased;
				_ = cancel.cancelled() => {
					let params = json!({"threadId":self.thread,"turnId":turn});
					let _ = timeout(Duration::from_secs(2), self.rpc("turn/interrupt",params)).await;
					return Err(RequestStatus::Cancelled);
				}
				r = timeout(IDLE_TIMEOUT,self.read()) => r.map_err(|_|failed("Timed out waiting for Codex."))??,
			};
			let method = message["method"].as_str().unwrap_or_default();
			let p = &message["params"];
			let active = p["threadId"] == self.thread && p["turnId"] == turn;
			if let Some(id) = message.get("id") {
				if method == "item/tool/call"
					&& active && p["namespace"].is_null()
					&& (id.is_string() || id.is_i64())
					&& !cancel.is_cancelled()
				{
					self.tool_call(id, p, &mut calls, tools, audio, cancel)
						.await?;
				} else if !method.is_empty() {
					self.reject(id).await?;
				}
				continue;
			}
			if method == "turn/completed" && p["threadId"] == self.thread && p["turn"]["id"] == turn
			{
				return match p["turn"]["status"].as_str() {
					Some("completed") => {
						if !delta.is_empty() {
							tools.observer.on_event(&AgentEvent::Text(&delta));
							last_text = Some(delta);
						}
						Ok(last_text)
					}
					Some("interrupted") => Err(RequestStatus::Cancelled),
					_ => Err(error_message(&p["turn"]["error"])),
				};
			}
			if !active {
				continue;
			}
			match method {
				"item/agentMessage/delta" => {
					if let Some(text) = p["delta"].as_str() {
						delta.push_str(text);
						tools.observer.on_event(&AgentEvent::TextDelta(text));
					}
				}
				"item/completed" if p["item"]["type"] == "agentMessage" => {
					if let Some(text) = p["item"]["text"].as_str() {
						tools.observer.on_event(&AgentEvent::Text(text));
						last_text = Some(text.to_owned());
						delta.clear();
					}
				}
				"error" if p["willRetry"] != true => return Err(error_message(&p["error"])),
				_ => {}
			}
		}
	}

	async fn tool_call(
		&mut self,
		id: &Value,
		p: &Value,
		calls: &mut HashSet<String>,
		tools: &SessionTools<'_>,
		audio: Option<&listen::Turn<'_>>,
		cancel: &CancelToken,
	) -> Result<()> {
		let tool = p["tool"].as_str().unwrap_or_default();
		let call_id = p["callId"].as_str().unwrap_or_default();
		let (success, text) = if tool.is_empty()
			|| call_id.is_empty()
			|| !p["arguments"].is_object()
			|| !calls.insert(call_id.to_owned())
		{
			(false, "Invalid or duplicate tool call.".to_owned())
		} else {
			let arguments = p["arguments"].to_string();
			tools.check_loop(tool, &arguments)?;
			if listen::is_listen(tool) && !tools.read_only {
				// One consent dialog and one stable render at a time.
				let Some(_guard) = tools.enter().await else {
					return Ok(());
				};
				return self
					.listen(id, tool, &p["arguments"], tools, audio, cancel)
					.await;
			}
			let call = ToolCall {
				id: call_id.to_owned(),
				name: tool.to_owned(),
				arguments,
			};
			// Finish any edit in progress before honoring Stop and closing the undo group.
			let result = tools.call(&call).await;
			(!result.is_error, result.content)
		};
		self.send(
			json!({"id":id, "result":{"success":success,"contentItems":[{"type":"inputText","text":text}]}}),
		)
		.await
	}

	async fn listen(
		&mut self,
		id: &Value,
		name: &str,
		args: &Value,
		tools: &SessionTools<'_>,
		audio: Option<&listen::Turn<'_>>,
		cancel: &CancelToken,
	) -> Result<()> {
		tools.observer.on_event(&AgentEvent::ToolCall {
			name,
			args: &args.to_string(),
		});
		let result = match (audio, &self.audio_model) {
			(Some(turn), Some((model, provider))) => {
				turn.excerpt(name, args, model, provider, cancel).await
			}
			_ => Err(
				"Audio input is unavailable for this session. Use an audio-capable model such as GPT-6.3 Astra.".into()
			),
		};
		let message = match result {
			Ok(mut clip) => {
				let mut items = vec![json!({"type":"inputText", "text":clip.metadata.to_string()})];
				for url in clip.urls.drain(..) {
					let mut item = json!({"type":"inputAudio"});
					item["audioUrl"] = Value::String(url);
					items.push(item);
				}
				let mut reply = json!({"id":id,"result":{"success":true}});
				reply["result"]["contentItems"] = Value::Array(items);
				let bytes = serde_json::to_vec(&reply).map_err(failed)?;
				// Encoding two WAVs can take time. Revalidate *after* serialization,
				// immediately before writing the single response for both excerpts.
				if audio.is_some_and(|turn| turn.valid(&clip, cancel)) {
					let sent = self.write(bytes).await;
					if sent.is_ok() {
						tools.observer.on_tool_result(
							name,
							"Audio sent to Codex",
							Some(&clip.metadata),
						);
					} else {
						tools
							.observer
							.on_tool_result(name, "Codex connection interrupted", None);
					}
					return sent;
				}
				"The request, project or permission changed. Audio not sent.".to_owned()
			}
			Err(e) => e,
		};
		tools.observer.on_tool_result(name, &message, None);
		if cancel.is_cancelled() {
			return Ok(());
		}
		self.send(
			json!({"id":id,"result":{"success":false,"contentItems":[{"type":"inputText","text":message}]}}),
		)
		.await
	}
}

fn required_id(value: &Value) -> Result<String> {
	value["id"]
		.as_str()
		.filter(|s| !s.is_empty())
		.map(str::to_owned)
		.ok_or_else(|| failed("Missing thread or turn ID."))
}
