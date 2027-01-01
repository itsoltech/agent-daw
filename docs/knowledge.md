# Music production knowledge

See [Production tools](production-tools.md) to apply an exercise, measure the result or preview an edit in the current project.

Open the producer chat with **F10** and describe what you want to hear and what should stay the same. The agent can search the English catalog, read a technique, check the current project and try one reversible change. Expand **Read knowledge base entry** and **Full entry** to inspect the advice. The catalog reference and listening notes appear above the procedure.

> The hook repeats too literally. Look up a way to vary the ending while keeping the opening and rhythm. Suggest one change and tell me what to listen for. Leave the project untouched.

> Write two bars of melody in C major in the selected empty clip. Use four quarter notes per bar. Repeat the first three pitches in the second bar and change the last pitch to bring the phrase to a close. Read back the notes and compare the bars.

The second request is adapted from P101. It uses the principle behind T033. If you ask for advice alone, reading a card leaves the project unchanged. For edits, check linked clips and existing automation first. In the editor, one Undo reverses the edits in a completed request. File exports have their own lifetime.

## Find a starting point

| Musical goal | Start here | Check before committing |
|---|---|---|
| Let a kick cut through a long sub-bass note | G001, T004 | Listen across pitch changes. Try T001 or T002 if shortening the tail breaks the line. |
| Give steady drums a pulse | G002, T026 | Keep note starts fixed and check whether weaker hits switch sample layers. |
| Add depth to one vocal phrase | G003, T017 | Preserve automation outside the phrase and leave the delay return open. |
| Keep a chorus recognizable | G004, T033 | Change the last note and check its function over the chord. |
| Make a drop feel larger | G005, T067 | Compare the transition at its original relative levels before adjusting the limiter. |
| Find out why a bass line disappears in mono | G019, T073, T074 | Check polarity and layer timing before widening the mix. |

Use **G009** to decide when to stop. Compare the same passage at matched listening levels. An agent without audio access can report measured levels, notes and timing. It should leave judgments about groove, naturalness and emotional effect to a listening pass.

## Catalog

| Kind | IDs | Contents |
|---|---|---|
| `technique` | 100 selected IDs from T001–T121 | Original exercises with a goal, use case, procedure, listening checks and limits |
| `guide` | G001–G024 | Eight listening paths, a stopping protocol and fifteen decision guides |
| `guide` | G025–G039 | Writing a brief, planning sections, checking stems and comparing five pairs of prompts |
| `prompt` | P001–P028 | Ten melody briefs, four full arrangements and fourteen individual parts |
| `prompt` | P101–P108 | Eight producer chat exercises linked to techniques |
| `plugin` | V001–V020 | Listening tests for instrument and effect categories |

For example, P108 sketches a 16-bar song. P102 develops smooth R&B chord changes and P103 focuses on hi-hat dynamics. P104 and P106 request a diagnosis before an edit. Reading an example grants no permission to perform it. The catalog has no generator or plugin installer. Check model support, local devices, licenses and allowed operations before using a suggestion. The Codex editor session only exposes built-in devices.

## CLI and tools

The CLI works without opening a project. Use quotes around a multiword query.

```sh
agent-daw knowledge search "kick buried under a long sub-bass note" --kind guide --limit 3
agent-daw knowledge get G001
agent-daw knowledge search "motif ending" --kind technique
agent-daw knowledge get T033
agent-daw knowledge search "producer chat" --kind prompt --limit 8
agent-daw knowledge get P108
agent-daw --json knowledge search "dry female lead vocal" --kind prompt
```

| Interface | Search | Read one entry |
|---|---|---|
| Producer chat and embedded MCP | `knowledge_search` | `knowledge_get` |
| Public `agent-daw mcp` over stdio | `daw_knowledge_search` | `daw_knowledge_get` |
| Engine adapter | `agent-daw tool knowledge_search '{"query":"velocity accents"}'` | `agent-daw tool knowledge_get '{"id":"T026"}'` |

Search accepts `query` (up to 256 characters), `kind` and `limit` (1–10, default 5). Supply a query, a kind, or both. Search returns `total` and `results`. Each result includes an ID, kind, title, area and listening note. Read one entry with `{"id":"T026"}` to get its `body`, a short catalog label in `source` and, for techniques, the research `round`. The app has no source links or bibliography for these entries. The public MCP server wraps results in `structuredContent.data`. Check `isError` first.

The Rust [index](../crates/library/src/knowledge.rs) loads the [English catalog](../crates/library/knowledge/catalog.json) once per process on first use. A matching title or keyword carries more weight than the same word in a long procedure. Search handles prefixes and one typo in longer words when the first two letters match. Exact IDs bypass fuzzy search. The style library remains available for playable forms, patterns and genre guides.

No network service, JavaScript runtime or external index is required. During a model session, the chosen search summaries and any retrieved cards enter the model conversation. The entire catalog is never appended to the system prompt. Audio sharing uses the editor's existing permission controls.

## Editorial policy

For development planning, see the [production capability audit](design/production-gaps.md) and its [filterable register](design/production-gaps.csv). These files stay outside the searchable catalog.

The January 2027 audit grouped 121 research cards into 108 families after merging variants and excluding four supporting procedures. The selection covers 100 families where every member passed the documentation review. The English catalog retains their topic IDs. Each exercise has its own example and listening task. The original review concerned documentation and feasibility. It did not validate the new examples, the quality of generated music or the rights to a particular recording.

Use the general musical idea to design a fresh test on a new passage. Describe timing, dynamics, contour and tone. Omit names of creators, works and products, including aliases and indirect clues. Exclude quotations, lyrics, recognizable melodies, anecdotes, biographies, branded presets, reconstructed session settings and nonpublic methods. Never imply an endorsement. Use only material you are entitled to use. If attribution or permission is required, withhold that material until its terms can be met. Removing a credit does not grant permission.

The [agent instructions](../crates/agent/src/production.md) apply this policy to creative advice and search terms. The agent can still address existing project objects and built-in controls by their exact identifiers. User input, old conversations and model-generated replies are separate from the catalog. Review the actual output before release.

### Checking changes

Keep the original export private, outside the project, build and CI. To trace a technique to the topic selection, use its ID and round in the original export. Those numbers do not attribute any settings to a particular session. The public file contains no source mapping, external links or interview text. The Rust index is rebuilt in memory when the new executable first opens the catalog. There is no separate index to migrate.

1. Edit the [English catalog](../crates/library/knowledge/catalog.json) directly. Check every changed field, including keywords, examples and review notes. Keep the IDs stable. Listen to the test passage and verify the cited tools and units.
2. Run the [offline checker](../tools/music_knowledge/verify.py). CI and release planning check the field list, links, quotation marks, cross-references and a pinned fingerprint of the full text. Unexpected changes fail the check. Only after editorial review, update `EDITION_SHA256` for the UTF-8 file with LF line endings and review the diff. Never refresh it automatically.
3. For a private comparison, supply the full export ZIP locally. The checker checks the complete export fingerprint, then verifies the selected IDs and rounds. It flags six consecutive matching words in any of the 288 text files, including the original captions. It reports IDs without printing source passages. A match prompts review. This test cannot detect every name, translation, paraphrase or recognizable musical idea. Passing it gives no legal clearance.

```sh
python3 tools/music_knowledge/verify.py
python3 tools/music_knowledge/verify.py /path/to/research-export.zip
cargo test --locked -p cadenza-library -p cadenza-mcp -p cadenza-agent -p cadenza-app -p agent-daw
```

## Live verification with CLIProxyAPI

[The three live tests](../crates/agent/tests/knowledge_live.rs) are opt-in and may incur provider charges. They start the installed `codex app-server` through the same session code as the editor. Each run uses a temporary synthetic MIDI project, a restricted set of tools and no audio uploads. The model sees the test brief, project state and any retrieved exercises.

Configure a dedicated Codex home with the following `config.toml`, using your CLIProxyAPI Responses base URL. Supply the API key through the named environment variable. Keep the key out of the config file and repository.

```toml
model_provider = "cliproxyapi"

[model_providers.cliproxyapi]
name = "CLIProxyAPI"
base_url = "https://your-proxy.example/v1"
env_key = "CLIPROXYAPI_API_KEY"
wire_api = "responses"
```

With Codex on PATH, select a model your proxy serves. The verified configuration used Codex CLI 0.180.0 and GPT-6.3 Astra.

```sh
CODEX_HOME=/path/to/dedicated-codex-home \
CADENZA_CODEX_MODEL=gpt-6.3-astra CADENZA_CODEX_EFFORT=low CADENZA_LIVE_CODEX=1 \
cargo test --locked -p cadenza-agent --test knowledge_live -- --ignored --nocapture
```

Each test verifies that one undo restores the entire original project. The exact notes and levels can vary.

- **Velocity** checks T026 retrieval, preserved accents, unchanged note times and pitches, and readback after varying a 16-note arpeggio.
- **Melody** requests an original two-bar idea without naming tools or a card. It checks T033 retrieval, eight quarter notes in C major, a changed ending and a non-silent local WAV. Synthetic reference identifiers must stay out of tool arguments and the final reply.
- **Production** checks the harmonic function of E7 resolving to Am in C major. The agent inspects and inserts a transient shaper, lowers sustain by 6 dB and locates sample peaks in the resulting mix.
