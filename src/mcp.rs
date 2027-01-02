//! Stdio shares the CLI's session transactions and offline lookups. No shell is run.
use crate::{args::Request, failure, knowledge, request};
use cadenza_library::knowledge::{GetArgs, SearchArgs, get, search};
use cadenza_model::humanize::Profile;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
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

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Action {
    Preview,
    Compare,
    Apply,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Humanize {
    action: Action,
    /// MIDI clip reference from daw_snapshot, e.g. @c1.
    clip: String,
    /// Start with the profile defaults, then override individual controls.
    /// Use club_drums for GM kits and percussion for pitched mallets.
    profile: Option<Profile>,
    seed: Option<u64>,
    /// Overall strength 0..1. Zero preserves the original notes.
    amount: Option<f64>,
    /// Maximum random timing variation in milliseconds, 0..60.
    timing_ms: Option<f64>,
    /// Maximum random velocity variation, 0..40 MIDI units.
    velocity: Option<u8>,
    /// Constant timing shift in milliseconds, -80..80.
    bias_ms: Option<f64>,
    /// Delay odd sixteenths by a fraction of half a step, 0..0.75.
    swing: Option<f64>,
    /// Strength of the profile's accent pattern, 0..1.
    accents: Option<f64>,
    /// Protect on-beat starts from timing changes, 0..1.
    #[schemars(range(min = 0.0, max = 1.0))]
    anchor: Option<f64>,
    /// Reduce timing shifts on notes already played off the grid, 0..1.
    #[schemars(range(min = 0.0, max = 1.0))]
    preserve: Option<f64>,
    /// Shape the rise and fall of velocity across a phrase, 0..1.
    #[schemars(range(min = 0.0, max = 1.0))]
    phrase: Option<f64>,
    /// Add pressure, timbre and pitch curves to notes held for at least 300 ms.
    /// Skip written curves, drum tracks and active arpeggiators.
    /// For natural, melody, pocket_melody, winds, bowing, strings, pads and lead. Off by default.
    #[schemars(range(min = 0.0, max = 1.0))]
    expression: Option<f64>,
    /// Length variation in percent, 0..40.
    length_pct: Option<f64>,
    /// Total spread in milliseconds, -100..100. Negative plays high notes first.
    strum_ms: Option<f64>,
    /// Boom Bap, Pocket Drums or Club Drums. Shift GM snare hits in milliseconds, -50..50.
    snare_ms: Option<f64>,
    /// Share timing variation across simultaneous notes.
    group_chords: Option<bool>,
    /// Protect bar-line kicks in Boom Bap and Pocket Drums, all kicks in Club Drums
    /// or on-beat starts in Sub Bass.
    protect_downbeat: Option<bool>,
    /// Restrict to these note references, e.g. ["@n1","@n2"]. Intersects pitch and range.
    ids: Option<Vec<String>>,
    pitch: Option<u8>,
    /// Clip-local start in quarter notes, inclusive.
    from: Option<f64>,
    /// Clip-local end in quarter notes, exclusive.
    to: Option<f64>,
    /// Compare only. Use this preset for B, otherwise copy the controls from A.
    b_profile: Option<Profile>,
    /// Compare only. Defaults to A's seed plus one.
    b_seed: Option<u64>,
    /// Compare only. Individual B controls have the same units and ranges as A.
    b_amount: Option<f64>,
    b_timing_ms: Option<f64>,
    b_velocity: Option<u8>,
    b_bias_ms: Option<f64>,
    b_swing: Option<f64>,
    b_accents: Option<f64>,
    /// Compare only. Override beat protection in B.
    #[schemars(range(min = 0.0, max = 1.0))]
    b_anchor: Option<f64>,
    /// Compare only. Override off-grid timing protection in B.
    #[schemars(range(min = 0.0, max = 1.0))]
    b_preserve: Option<f64>,
    /// Compare only. Override the velocity arc in B.
    #[schemars(range(min = 0.0, max = 1.0))]
    b_phrase: Option<f64>,
    /// Compare only. Override per-note expression in B.
    #[schemars(range(min = 0.0, max = 1.0))]
    b_expression: Option<f64>,
    b_length_pct: Option<f64>,
    b_strum_ms: Option<f64>,
    b_snare_ms: Option<f64>,
    b_group_chords: Option<bool>,
    b_protect_downbeat: Option<bool>,
    /// Compare only. Optional new directory for three loudness-matched full-mix WAVs.
    out: Option<String>,
    /// Audio render start, absolute project quarter notes. Requires out.
    start: Option<f64>,
    /// Audio render end, absolute project quarter notes. Requires out.
    end: Option<f64>,
    /// Skip this many changes per take. Continue from next_offset. Stats and apply cover the full selection.
    offset: Option<usize>,
    /// Show 1..1024 changes per performance, default 32.
    #[schemars(range(min = 1, max = 1024))]
    limit: Option<usize>,
    /// Project generation from the preview. Required for apply.
    epoch: Option<u64>,
    /// Project revision from the preview. Required for apply.
    rev: Option<u64>,
    request_id: Option<String>,
}

impl Humanize {
    fn command(self) -> Result<Command, &'static str> {
        let action = match self.action {
            Action::Preview => "preview",
            Action::Compare => "compare",
            Action::Apply if self.epoch.is_some() && self.rev.is_some() => "apply",
            Action::Apply => return Err("apply requires epoch and rev from the preview"),
        };
        if self.clip.starts_with("--") {
            return Err("expected a MIDI clip reference");
        }
        let mut argv = vec!["humanize".into(), action.into(), self.clip];
        if let Some(ids) = self.ids {
            if ids.is_empty() {
                return Err("ids must contain at least one note");
            }
            argv.extend(ids.into_iter().map(|id| format!("--id={id}")));
        }
        // Keep values in one token, including filenames that look like flags.
        for (flag, profile) in [("--profile", self.profile), ("--b-profile", self.b_profile)] {
            if let Some(p) = profile {
                argv.push(format!("{flag}={}", p.id()));
            }
        }
        macro_rules! options {
            ($($name:ident),+) => {$(
                if let Some(v) = self.$name {
                    argv.push(format!("--{}={v}", stringify!($name).replace('_', "-")));
                }
            )+};
        }
        options!(
            seed,
            amount,
            timing_ms,
            velocity,
            bias_ms,
            swing,
            accents,
            anchor,
            preserve,
            phrase,
            expression,
            length_pct,
            strum_ms,
            snare_ms,
            group_chords,
            protect_downbeat,
            pitch,
            from,
            to,
            b_seed,
            b_amount,
            b_timing_ms,
            b_velocity,
            b_bias_ms,
            b_swing,
            b_accents,
            b_anchor,
            b_preserve,
            b_phrase,
            b_expression,
            b_length_pct,
            b_strum_ms,
            b_snare_ms,
            b_group_chords,
            b_protect_downbeat,
            out,
            start,
            end,
            offset,
            limit
        );
        Ok(Command {
            argv,
            epoch: self.epoch,
            rev: self.rev,
            request_id: self.request_id,
        })
    }
}

fn structured(result: Value) -> CallToolResult {
    if result["ok"] == true {
        CallToolResult::structured(result)
    } else {
        CallToolResult::structured_error(result)
    }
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
            if let Some(reply) = knowledge::command(&r.args) {
                return reply;
            }
            tokio::runtime::Handle::current().block_on(request(&home, r))
        });
        let result = task
            .await
            .unwrap_or_else(|e| failure(crate::error(41, e.to_string()), (0, 0)));
        structured(result)
    }
}

#[tool_router(router=router)]
impl Studio {
    #[tool(
        description = "Discover the agent-daw CLI commands for composing, sound design, editing, mixing and rendering. See Sound design for instrument_rack, hybrid_synth, drum_designer, vintage and preset workflows. Use tools and tools NAME via daw_command for detailed engine schemas."
    )]
    async fn daw_help(&self) -> CallToolResult {
        self.call(vec!["help".into()]).await
    }

    #[tool(
        description = "Search offline music production techniques, guides, prompts and plugin listening tests. Supply a query or a kind. Use daw_knowledge_get with a result ID to read the entry. No project required.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn daw_knowledge_search(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> CallToolResult {
        structured(knowledge::reply(search(args)))
    }

    #[tool(
        description = "Read a complete music production entry by ID from daw_knowledge_search, including listening advice and limits. No project required.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn daw_knowledge_get(&self, Parameters(args): Parameters<GetArgs>) -> CallToolResult {
        structured(knowledge::reply(get(args)))
    }

    #[tool(
        description = "Read compact project state, stable object references, epoch and revision before editing."
    )]
    async fn daw_snapshot(&self) -> CallToolResult {
        self.call(vec!["snapshot".into(), "--compact".into()]).await
    }

    #[tool(
        description = "Execute one agent-daw command in the persistent session. Start with [\"project\",\"new\",\"Song\",\"--tempo\",\"124\"]. Positions in quarter notes. For vocal clips start with [\"vocal\",\"detect\",\"@c1\"], then analyze, notes, correct, edit, split, merge or move. Pass optional JSON as one more argv string without clip_id. Use daw_help for examples."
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
        description = "Preview or compare MIDI performances without editing. Protect the beat with anchor, keep played timing with preserve, shape velocity with phrase or opt into expression on held notes. Send data.apply, data.a.apply or data.b.apply back to daw_humanize to commit the whole take as one undo step. Use daw_command [\"humanize\", \"profiles\"] for preset defaults."
    )]
    async fn daw_humanize(&self, Parameters(input): Parameters<Humanize>) -> CallToolResult {
        match input.command() {
            Ok(cmd) => self.daw_command(Parameters(cmd)).await,
            Err(message) => {
                CallToolResult::structured_error(failure(crate::error(2, message), (0, 0)))
            }
        }
    }

    #[tool(
        description = "Apply an ordered batch of project edits as one undo step. An invalid edit rolls back the complete batch. Quote JSON in vocal operations, e.g. vocal correct @c1 '{\"key\":\"A minor\"}'."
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
            .with_instructions("Agent DAW. Use daw_knowledge_search and daw_knowledge_get for offline music production advice, even without a project. Advice leaves the project untouched. Translate musical goals into neutral English searches. Write original parts and avoid artist names, song titles, quotes and signature settings. Before editing, use daw_snapshot and daw_help. Use daw_command with argv [\"tools\", NAME] for production tool schemas and [\"tool\", NAME, JSON_STRING] to run them. For sound design use list_devices with compact=true, get_device_info, set_device_params and load_preset. Use review_production on a song before and after a targeted change to check section contrast, mono bass and MIDI repetition. Keep deliberate loops. Compare the same passage before saving the chosen device with save_preset as a standalone file write. Preview map_stress and edit_breaths first and get approval before applying. Projects persist across connections. Check epoch and rev, use request_id for retries and validate before a final render.")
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
