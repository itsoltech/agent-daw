//! Stdio exposes the exact same transaction entry point as the CLI. No shell is run.
use crate::{args::Request, failure, request};
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;

struct Studio {
    home: PathBuf,
    router: ToolRouter<Self>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Command {
    /// Argument vector without executable. Each string is one token, including spaces in filenames.
    argv: Vec<String>,
    /// Reject changes if the active project has a different revision.
    rev: Option<u64>,
    /// Require this project generation. Use together with rev.
    epoch: Option<u64>,
    /// Reuse this key with identical arguments when retrying a lost response.
    request_id: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Batch {
    /// Ordered CLI edits e.g. ["gain @t1 -6dB","pan @t1 -0.2"]. Quote spaces in names.
    operations: Vec<String>,
    rev: u64,
    epoch: u64,
    request_id: Option<String>,
}

impl Studio {
    async fn call(&self, argv: Vec<String>) -> CallToolResult {
        let home = self.home.clone();
        let task = tokio::task::spawn_blocking(move || {
            let r = match Request::parse(argv) {
                Ok(r) if r.home.is_none() => r,
                Ok(_) => {
                    return failure(crate::error(2, "--home is fixed at server startup"), (0, 0));
                }
                Err(e) => return failure(e, (0, 0)),
            };
            tokio::runtime::Handle::current().block_on(request(&home, r))
        });
        let result = task
            .await
            .unwrap_or_else(|e| failure(crate::error(41, e.to_string()), (0, 0)));
        if result["ok"] == true {
            CallToolResult::structured(result)
        } else {
            CallToolResult::structured_error(result)
        }
    }
}

#[tool_router(router=router)]
impl Studio {
    #[tool(
        description = "Discover the agent-daw CLI commands for composing, editing, mixing and rendering. Use tools and tools NAME via daw_command for detailed engine schemas."
    )]
    async fn daw_help(&self) -> CallToolResult {
        self.call(vec!["help".into()]).await
    }

    #[tool(
        description = "Read compact project state, stable object references, epoch and revision before editing."
    )]
    async fn daw_snapshot(&self) -> CallToolResult {
        self.call(vec!["snapshot".into(), "--compact".into()]).await
    }

    #[tool(
        description = "Execute one agent-daw command. Start with [\"project\",\"new\",\"Song\",\"--tempo\",\"124\"]. Use existing session across calls. Positions in quarter notes. Use daw_help for commands."
    )]
    async fn daw_command(&self, Parameters(cmd): Parameters<Command>) -> CallToolResult {
        let mut argv = Vec::new();
        if let Some(rev) = cmd.rev {
            argv.push(format!("--rev={rev}"))
        }
        if let Some(epoch) = cmd.epoch {
            argv.push(format!("--epoch={epoch}"))
        }
        if let Some(id) = cmd.request_id {
            argv.push(format!("--request-id={id}"))
        }
        argv.extend(cmd.argv);
        self.call(argv).await
    }

    #[tool(
        description = "Apply an ordered batch of project edits as one undo step. An invalid edit rolls back the complete batch."
    )]
    async fn daw_apply(&self, Parameters(batch): Parameters<Batch>) -> CallToolResult {
        let mut argv = vec!["apply".into(), "--atomic".into()];
        for op in batch.operations {
            argv.extend(["--op".into(), op])
        }
        self.daw_command(Parameters(Command {
            argv,
            rev: Some(batch.rev),
            epoch: Some(batch.epoch),
            request_id: batch.request_id,
        }))
        .await
    }
}
#[tool_handler(router=self.router)]
impl ServerHandler for Studio {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
                    .with_title("Agent DAW"),
            )
            .with_instructions("Agent DAW. Use daw_snapshot and daw_help first. Projects persist across connections. Check epoch and rev, use request_id for retries and validate before a final render.")
    }
}

pub async fn serve(home: PathBuf) -> anyhow::Result<()> {
    let server = Studio {
        home,
        router: Studio::router(),
    }
    .serve(rmcp::transport::stdio())
    .await?;
    server.waiting().await?;
    Ok(())
}
