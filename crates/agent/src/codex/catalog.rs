//! Short-lived model discovery for settings. No thread, project or tools are
//! attached to this connection, even if a conversation is already running.

use super::{Duration, HashSet, RequestStatus, Server, Value, failed, json, timeout};

const CATALOG_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_LINE: u64 = 1024 * 1024;
const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
	/// Model slug accepted by thread/start.
	pub id: String,
	pub name: String,
	/// The catalog's isDefault flag, independent of user config overrides.
	pub is_default: bool,
	/// Wire values advertised by Codex, in provider order.
	pub efforts: Vec<String>,
	pub default_effort: Option<String>,
}

/// Ask the locally configured Codex provider for its visible models. A missing
/// default stays unspecified. An empty catalog is a successful empty result.
pub async fn list_models() -> Result<Vec<ModelInfo>, String> {
	discover().await.map_err(|error| match error {
		RequestStatus::Failed(message) => message,
		_ => "Codex model discovery stopped.".into(),
	})
}

async fn discover() -> super::Result<Vec<ModelInfo>> {
	let mut server = Server::spawn(MAX_LINE)?;
	let result = timeout(CATALOG_TIMEOUT, async {
		server.initialize().await?;
		fetch_pages(&mut server).await
	})
	.await;

	// This may be the last operation on a short-lived Tokio runtime. Give
	// app-server EOF, then explicitly reap it even after a failed handshake.
	drop(server.stdin);
	let grace = Duration::from_millis(500);
	if !matches!(timeout(grace, server.child.wait()).await, Ok(Ok(_))) {
		let _ = timeout(grace, server.child.kill()).await;
	}
	result.map_err(|_| failed("Timed out loading the model list."))?
}

async fn fetch_pages(server: &mut Server) -> super::Result<Vec<ModelInfo>> {
	let mut params = json!({"includeHidden":false,"limit":PAGE_SIZE});
	let mut models = Vec::new();
	let mut seen = HashSet::new();
	let mut cursors = HashSet::new();
	for _ in 0..MAX_PAGES {
		let page = server.rpc("model/list", params.clone()).await?;
		let rows = page["data"]
			.as_array()
			.filter(|rows| rows.len() <= PAGE_SIZE)
			.ok_or_else(|| failed("Invalid or oversized model list."))?;
		for row in rows {
			if row["hidden"] == true {
				continue;
			}
			let Some(model) = model_info(row) else {
				return Err(failed("Missing model identifier."));
			};
			if seen.insert(model.id.clone()) {
				models.push(model);
			}
		}
		match &page["nextCursor"] {
			Value::Null => return Ok(models),
			Value::String(cursor) if !cursor.is_empty() && cursors.insert(cursor.clone()) => {
				params["cursor"] = json!(cursor);
			}
			_ => return Err(failed("Invalid model list cursor.")),
		}
	}
	Err(failed("Too many model list pages."))
}

fn text(value: &Value) -> Option<&str> {
	value
		.as_str()
		.map(str::trim)
		.filter(|s| !s.is_empty() && !s.contains(char::is_control))
}

fn model_info(row: &Value) -> Option<ModelInfo> {
	let id = text(&row["model"]).or_else(|| text(&row["id"]))?;
	let mut efforts = Vec::new();
	let mut seen = HashSet::new();
	if let Some(options) = row["supportedReasoningEfforts"].as_array() {
		for option in options {
			if let Some(value) = text(&option["reasoningEffort"]).or_else(|| text(option))
				&& seen.insert(value)
			{
				efforts.push(value.to_owned());
			}
		}
	}
	Some(ModelInfo {
		id: id.to_owned(),
		name: text(&row["displayName"]).unwrap_or(id).to_owned(),
		is_default: row["isDefault"] == true,
		efforts,
		default_effort: text(&row["defaultReasoningEffort"]).map(str::to_owned),
	})
}
