//! Offline lookups bypass the session store, including the request receipt log.
use crate::{args::Args, failure};
use anyhow::{Context as _, Result, bail};
use cadenza_library::knowledge::{self, GetArgs, SearchArgs};
use serde_json::{Value, json};

const USAGE: &str =
    "agent-daw knowledge search [QUERY] [--kind technique|guide|prompt|plugin] [--limit N]
agent-daw knowledge get ID";

pub fn command(argv: &[String]) -> Option<Value> {
    let (cmd, args) = argv.split_first()?;
    (cmd == "knowledge").then(|| run(args).unwrap_or_else(|e| failure(e, (0, 0))))
}

fn run(argv: &[String]) -> Result<Value> {
    let (action, args) = argv.split_first().context(USAGE)?;
    let args = Args::parse(args, &[])?;
    let outcome = match action.as_str() {
        "search" => {
            args.check(1, &["--kind", "--limit"])?;
            let kind = args
                .get("--kind")
                .map(|s| serde_json::from_value(json!(s)))
                .transpose()
                .context("invalid --kind")?;
            let limit = args
                .get("--limit")
                .map(str::parse)
                .transpose()
                .context("expected --limit 1..10")?;
            knowledge::search(SearchArgs {
                query: args.optional(0).unwrap_or_default().into(),
                kind,
                limit,
            })
        }
        "get" => {
            args.check(1, &[])?;
            knowledge::get(GetArgs {
                id: args
                    .optional(0)
                    .context("usage: agent-daw knowledge get ID")?
                    .into(),
            })
        }
        _ => bail!("{USAGE}"),
    };
    Ok(reply(outcome))
}

pub fn reply(outcome: Result<Value, String>) -> Value {
    match outcome {
        Ok(data) => json!({"ok":true,"changed":false,"data":data}),
        Err(message) => failure(anyhow::Error::msg(message), (0, 0)),
    }
}

// Keep the full body out of a second text field in JSON and MCP responses.
pub fn text(data: &Value) -> String {
    let heading = |item: &Value| {
        format!(
            "{}  {}  {}  [{}]\n  {}",
            item["id"].as_str().unwrap_or_default(),
            item["kind"].as_str().unwrap_or_default(),
            item["title"].as_str().unwrap_or_default(),
            item["area"].as_str().unwrap_or_default(),
            item["review"].as_str().unwrap_or_default(),
        )
    };
    if let Some(results) = data["results"].as_array() {
        if results.is_empty() {
            return "No matching knowledge entries.".into();
        }
        let mut lines: Vec<_> = results.iter().map(heading).collect();
        lines.push(format!(
            "Showing {} of {}. Use agent-daw knowledge get ID for details.",
            results.len(),
            data["total"]
        ));
        return lines.join("\n");
    }
    format!(
        "{}\n\n{}\n\nSource  {}",
        heading(data),
        data["body"].as_str().unwrap_or_default(),
        data["source"].as_str().unwrap_or_default()
    )
}
