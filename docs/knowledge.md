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

## Arrange a hip-hop beat around the vocal

Describe the problem in your own language. The [producer instructions](../crates/agent/src/production.md) show how to turn a musical goal into a short English search query. F10 should search with `kind: "guide"`, read a relevant result and use the configured reply language for its answer. Asking for an explanation or a plan leaves the project alone.

| Search phrase | Guide | Try this exercise |
|---|---|---|
| `monotonous rap verse` or `hip hop arrangement` | G040 | P109 maps a 16-bar verse. Check every 4–8 bars, especially where a sentence crosses the boundary. |
| `rap vocal pocket` | G041 | P110 leaves out one chord under a stressed syllable. Keep the delivery fixed. |
| `beat dropout before hook` | G042 | P111 compares a full backing rest, a break in just kick and sub, and a vocal pickup ahead of a later bass return. |
| `call and response ad libs` | G043 | P112 leaves half a beat for the reply to decay before the next pickup. |
| `second hook variation` | G044 | P113 keeps the entrance and tests one quiet double in the last bar. Reject it if the next consonant disappears. |
| `reference energy contrast` | G045 | P114 pairs two transitions on different clocks. Keep listening cues and hypotheses separate. |

> The verse runs straight through. Map the vocal phrases first. Which four bars could lose a layer, and where should the drums stay exactly as they are? Give me one listening test. No edits.

> Keep the second hook recognizable. Compare the plain ending with one short reply in the final rest. Include the next line, match listening loudness for tone and tell me when to keep the plain version. Suggest the change only.

For playable examples, read `core/lofi_boom_bap` and `core/trap_basic` with `library_get`. Check where the backbeat falls. The patterns differ in other ways too. To test half-time alone, keep tempo, kick, hats and vocal fixed and compare a snare on 2 and 4 with one on 3. Use G002 and P103 to test velocity separately. Applying a pattern or form changes the project.

### A local comparison with separate clocks

For P114, assume steady 4/4 at 120 BPM with the same two bars on either side of each hook. Each window lasts four seconds. The video timing comes from supplied cues. Recheck each section after an intro, cut or tempo change.

| Source | Last two verse bars | First two hook bars |
|---|---|---|
| Project, quarter notes from zero | 24–32 | 32–40 |
| Authorized local audio, seconds | 16–20 | 20–24 |
| Video edit, seconds | 23–27 | 27–31 |

In an ordinary F10 request with a chosen local audio reference and an available project render, use `compare_to_reference` twice. For the verse use `file` for the chosen audio, `start_beat=24`, `end_beat=32`, `reference_start_seconds=16` and `reference_seconds=4`. For the hook use beats 32–40 and start the audio at 20 seconds. The end beat is exclusive. Verify tempo, meter and downbeats independently. File length in project beats cannot establish a recording's tempo.

Compare hook minus verse LUFS within each version, keeping the original section levels (T067). For tone, `comparison.octave_delta_db` gives **mix minus reference** after level matching. Compare the 63 and 125 Hz bands with 500 Hz and 1 kHz. A positive value means a larger relative share in the mix. It cannot identify a particular bass part. Leave suggested EQ moves unapplied.

Count distinct attack times per bar from MIDI or listener cues. Mark full backing rests, low-end gaps and returns separately. `locate_peaks` finds sample peaks. It cannot count those attacks or identify words. If all you have is the cue table, leave sound and density unknown. One hypothesis to test on your own passage is that a short bass rest makes the next downbeat clearer. No stem separation, video analysis, transcription or listening follows from these numbers.

### Before trying an edit

- Check the current selection, section markers, tempo and meter with the app context and `get_project`. Preview the affected range and parts in words. For MIDI, use `get_clip_notes` and add the clip start to each note's relative start. Check `link` and controller events. If changes would spread to other copies, stop. A fresh independent MIDI duplicate needs its controllers checked separately.
- On authorized vocals, use known cues or review `locate_words` estimates. Leave uncertain boundaries alone. Preserve consonants, slides, breaths and synchronization. [Stress and breath tools](production-tools.md#vocals-stress-and-harmony) have explicit previews. Show the proposal and wait for approval before repeating it with `apply: true` and its current `preview_id`. Stress mapping changes MIDI velocity only. Neither preview authorizes an arrangement edit.
- For one echo (T017, P105), feed a dedicated wet delay briefly and leave the return open. The send level is in dB. `set_automation` replaces **the whole lane**. Preserve all outside points, shapes, tensions and boundary levels. The project summary lists addresses only. Leave an unknown lane untouched. For a local color change instead, review an existing monophonic note with `get_audio_notes` before proposing `edit_audio_notes` with `formant_cents`. Keep the lead unchanged.
- Compare A and B through the next phrase. With audio support and permission, `compare_audio` shares loudness-matched master excerpts from before and after the current request, up to 15 seconds each. `listen_to_reference` also requires permission and counts beats from the file start at project tempo. Explain mode excludes these tools and `compare_to_reference`. Without listening, report only verified facts and what a listener should check.
- Check the result before continuing. In F10, Stop can leave partial edits. One Undo reverses the request's document changes. File writes survive Undo. Never open a replacement project for a trial in the active session. Use a fresh [CLI session](session.md) for experiments.

### Run a synthetic exercise

The [four-bar MIDI example](../examples/vocal_arrangement.py) reads G041, checks that lookup leaves the snapshot unchanged and runs a separate trial based on P110. It removes one chord in bar 3, compares two ranges against a temporary render of A and verifies all three parts after Undo. A synth marks the vocal rhythm. The example uses its own temporary `--home` and working directory and keeps no files.

```sh
cargo build --locked --bin agent-daw
python3 examples/vocal_arrangement.py --bin target/debug/agent-daw
```

The [design note](design/vocal-arrangement.md) describes proposed local energy maps, reference alignment, pause candidates and preview/apply. These are future capabilities.

## Native sound design

Describe the goal in any language. Translate the musical intent into a short English query.
For example, ask F10 to prepare two editable versions of warm keys with a quiet electric
layer, gentle tape movement and room for a rap vocal. Preserve the playing and compare
the same bars at matched loudness. When asking only for advice, use `/advice` to keep
the session read-only. Save the selected instrument and any track insert separately.

| Search terms | Guide | Exercise | What to compare |
|---|---|---|---|
| `warm piano tape` | G046 | P115 | Quiet electric layer and tape drift against the dry keys |
| `drum designer ghost notes` | G047 | P116 | Snare body, wire decay and accent contrast on one clip |
| `layer bass sub phase` | G048 | P117 | Repeated starts and low notes in mono |
| `fm additive string resonator` | G049 | P118 | Hammer attack, harmonic balance and ringing tail |
| `vintage wow flutter bit depth` | G050 | P119 | Pitch movement and bandwidth with noise off |
| `rack sampler velocity split macro` | G051 | P120 | Layer boundaries and macro travel |
| `mono legato glide` | G052 | P121 | Overlapping notes and released notes |

Open [the editable example](../examples/after_hours.cdz) for a four-bar test.
The [implementation notes](design/native-sound-design.md) cover controls and preset exchange.

## Play a rhythm section together

Start with G060 if the parts feel stiff and you are unsure why. Listen to the kick and bass first.
Add the chords and melody. Decide whether to test the playing, the sound of one instrument or
the space around the group. Keep the other two fixed for that comparison.

| Search terms | Guide | Exercise | What to compare |
|---|---|---|---|
| `live pocket snare rebound` | G053 | P122 | An isolated snare hit and the second stroke of a roll |
| `felt upright sympathetic resonance` | G054 | P123 | The sound of lifting a key and the sound of lifting the pedal |
| `finger bass palm mute slide` | G055 | P124 | A connected move and a fresh note after a short gap |
| `organic drums velocity layers` | G056 | P125 | Soft and firm hits on either side of a sample change |
| `room keys electric piano` | G057 | P126 | The highest chord tone with the electric layer muted and playing |
| `studio room shared return` | G058 | P127 | Early reflections and the tail under the next bass note |
| `humanize pocket shared seed` | G059 | P128 | Two strengths of the same phrase across four MIDI parts |
| `virtual instruments live band` | G060 | P129 | A change of stroke on a steady beat before adding ambience |

> The bass and kick already land together. The snare roll sounds mechanical. Suggest one way
> to vary the strokes while keeping every note start and velocity intact. Tell me how to check
> whether the last accent still stands out. Advice only.

### Compare the playing

Try P128 on two bars of 4/4. Let the kick and bass meet on beat 1. Put a short chord on beat 3
and leave the last eighth for a melody pickup. In [Humanize](humanize.md), choose `pocket_drums`
for the kit, `pocket_keys` for chords, `pocket_bass` for the low line and `pocket_melody` for
the pickup. The seed and song position give the parts a shared pulse. Each role keeps its own
phrasing.

Compare amounts `0.25` and `0.5` from the same original notes. Set seed `31` for both variants
and all four parts. The `amount` range is 0–1, with 0 leaving the notes intact. Check the starts
and ends of the bass notes against the kick. Listen for a new accent if a velocity crosses a
sample boundary. Reuse the original notes for every test.

In F10, asking for a plan leaves the project alone. **`humanize_notes` changes the MIDI.**
Check the visible notes and linked copies first. For an authorized group edit, use one `seed`
and a `parts` list with `clip_id`, `profile` and `amount` for each clip. Include each linked group
only once. Set `include_linked` to true only when every copy should change.

### Keep the playing fixed and change the sound

The nine controls below take 0–100%. They default to zero so existing patches keep their sound.
Factory presets can set higher values. Note the starting values, listen with the three controls
for one test at zero, then restore one at a time. Restart from the same lead-in for every pass.

| Instrument and preset | Controls | Check in the mix |
|---|---|---|
| Drum Designer · Live Pocket | `hands`, `position`, `rebound` | Listen for alternating hands, changes in strike location and the effect of a recent stroke on the next one. |
| Hybrid Synth · Felt Upright | `sympathy`, `action`, `key_off` | Check the ring under held notes, hammer contact and damper noise in the rest. |
| Hybrid Synth · Finger Bass | `pluck`, `palm_mute`, `slide` | Check the finger attack, how long the pitch carries and the movement into the next note. Keep `pluck_position` and `glide` fixed. |

In Instrument Rack, use the `drum_` or `synth_` prefix for the corresponding parameters.
Try **Organic Drums** with its modeled kit alone, its velocity samples alone and both together.
For **Room Keys**, bring up the electric piano with `ep_level` until the top voice carries.
Check the next pickup with that layer muted.

### Listen to the room

Try **Intimate Studio** on **Studio Room** (`studio_room`). For a direct insert, start with a
light blend. For a shared return, put the insert on a bus and set `mix` to 100% after loading
the preset. Keep the direct outputs. Raise the post-fader sends for drums and keys separately
in dB. Leave bass dry to start. Mute the return for a dry comparison. Bypassing the insert
on that bus can double the dry sound.

| Controls | Listening test |
|---|---|
| `size` 2–16 m, `distance` 0–100% | Use a single snare hit to judge room length and the apparent distance to the player. |
| `decay` 0.12–2.5 s, `damping` 0–100% | Shorten the tail if it covers the next beat. Increase damping if cymbals keep ringing above the chord. |
| `early` 0–100% | Compare the diffuse tail at 0% with just the early reflections at 100%, then blend them. |
| `low_cut` 20–600 Hz, `width` 0–150% | Clear space for the low line and compare the room in mono and stereo. |
| `mix` 0–100% | On an insert, compare the blend with the dry input at 0%. Keep a shared return fully wet. |

## Electronic production

Open an [electronic example](../examples/electronic/README.md) and choose a passage to loop. Ask the producer to read the guide and suggest one change. Match levels before comparing it with the original.

| Guide | Exercise | What to listen for |
|---|---|---|
| G061 | P130 | Detuning in mono and unison width in stereo |
| G062 | P131 | Where a gliding lead lands after releasing the upper key |
| G063 | P132 | Wavetable position compared with oscillator balance |
| G064 | P133 | The timing of a peak in a drawn LFO |
| G065 | P134 | A rest moving through successive notes of a held chord |
| G066 | P135 | How quickly the pad returns after a beat |
| G067 | P136 | Whether two close kicks each trigger the sidechain |

## Catalog

The catalog contains 251 entries. Only historical technique entries carry a research round.

| Kind | IDs | Contents |
|---|---|---|
| `technique` | 100 selected IDs from T001–T121 | Original exercises with a goal, use case, procedure, listening checks and limits |
| `guide` | G001–G024 | Eight listening paths, a stopping protocol and fifteen decision guides |
| `guide` | G025–G039 | Writing a brief, planning sections, checking stems and comparing five pairs of prompts |
| `guide` | G040–G045 | Verse pacing, vocal space, beat dropouts, replies, hook exits and reference comparison |
| `guide` | G046–G052 | Native synthesis, drum dynamics, layered instruments and vintage processing |
| `guide` | G053–G060 | Instrument touch, layered drums and keys, room sound and ensemble timing |
| `guide` | G061–G067 | Synth voices, wavetable movement, arpeggios and rhythmic gain |
| `prompt` | P001–P028 | Ten melody briefs, four full arrangements and fourteen individual parts |
| `prompt` | P101–P108 | Eight producer chat exercises linked to techniques |
| `prompt` | P109–P114 | Six arrangement exercises linked to G040–G045 |
| `prompt` | P115–P121 | Seven sound design exercises linked to G046–G052 |
| `prompt` | P122–P129 | Eight listening exercises linked to G053–G060 |
| `prompt` | P130–P136 | Seven electronic production exercises linked to G061–G067 |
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
agent-daw knowledge search "rap vocal pocket" --kind guide --limit 3
agent-daw knowledge get G041
agent-daw knowledge get P110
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

Write all Knowledge entries, producer instructions, search examples and exercises in English. Use the general musical idea to design a fresh test on a new passage. Describe timing, dynamics, contour and tone. Omit names of creators, works and products, including aliases and indirect clues. Exclude quotations, lyrics, recognizable melodies, anecdotes, biographies, branded presets, reconstructed session settings and nonpublic methods. Never imply an endorsement. Use only material you are entitled to use. If attribution or permission is required, withhold that material until its terms can be met. Removing a credit does not grant permission.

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
