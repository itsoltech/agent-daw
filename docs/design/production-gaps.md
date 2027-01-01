# Music production capability audit

> **Historical baseline.** The following counts describe the build under review. The [production tools guide](../production-tools.md) maps N01–N16 to the current implementation, dependencies and limits. The CSV preserves the original acceptance criteria.

**16 native music operations are missing in the reviewed build.** The [planning register](production-gaps.csv) has 75 rows, including limited modes, access gaps and infrastructure work. The original research did not count software defects. This is a separate engineering assessment dated 2027-01-01.

The assessment compares the original music research on `4cb7bc0` with the working tree based on `386e12a`, including the English knowledge tools. The Linux build used `desktop,stretch,mp3`. Recheck a row against the target release before scheduling it.

| Category | Rows | How to interpret the number |
|---|---:|---|
| N01–N16 | 16 | No dedicated native operation was identified. A plugin, an external analysis or a manual approximation may achieve the musical goal. |
| P01–P24 | 24 | An existing workflow lacks a particular mode, precision, safeguard or diagnostic. |
| I01–I22 | 22 | Some or all of the implementation exists. A command or the editor agent cannot use it directly or inspect it completely. |
| H01–H13 | 13 | Separate engineering work on hosting, sessions, API behavior and reliability, including the offline plugin mode in H01. |

The music rounds motivate 60 rows across N, P and I. The separate production study prompted two more checks, P24 and I21. The architecture comparison accounts for the H rows, including H02 which also came up in the music rounds. Count an ID once even when several cards mention it. A feature may resolve multiple rows. For example, detecting a timing offset (N02) and applying an exact one-frame shift (P15) are independently testable. Combining them into one delivery is sensible.

## Suggested first milestone

Start with edits that can silently affect other material. The order below is a recommendation based on reversibility and the number of dependent workflows. It is not a research score.

| Order | Work | A release check |
|---|---|---|
| 1 | I01 and I15. Read full automation and modulation data and support scoped updates. | Add a single vocal echo and a new modulator. Preserve unrelated points, curve shapes, depths and IDs. Reject stale edits. |
| 2 | I04 and I03. Detach linked MIDI before editing individual events in the editor agent. | Change one chorus note, keep its expression and verify the verse is untouched. Undo once. |
| 3 | P24, I21 and P15. Preserve frame counts and support sample placement. | Import a 48,020-frame file and offset it by one frame. Confirm both endpoints in the output. |
| 4 | P14, I19 and H11. Check routing and measure the actual file before reporting export success. | A nested bus mix reconstructs once. Missing audio prevents a strict export from being delivered. |

The next diagnostic tools to build are pairwise alignment (N02) and precise peak localization (N13). They can share the frame coordinates above. The CSV also flags I05, H12 and H13 for early work. Priorities order the work broadly. Dependencies can pull an item forward.

## The 16 native operations

The code link in each row points to the closest current implementation or inventory. Each CSV row explains the remaining gap and gives a proposed acceptance test.

| ID | Operation | Research lead | Code |
|---|---|---|---|
| N01 | Separate attack and sustain on recorded drums | R03 T006 | [`REGISTRY`](../../crates/dsp/src/registry.rs) |
| N02 | Estimate delay and polarity between two layers | R03 T007, R10 T073 T074 | [`Stereo`](../../crates/analysis/src/spectrum.rs) |
| N03 | Locate words in a vocal recording | R04 T015 T017, R13 T103 | [`VocalReport`](../../crates/mcp/src/tools/tuning.rs) |
| N04 | Map syllable stress to musical accents | R12 T100 | [`fn cuts`](../../crates/notes/src/refine.rs) |
| N05 | Distinguish inhalations from consonants | R13 T105 | [`sibilants`](../../crates/notes/src/segment.rs) |
| N06 | Infer chord functions from an existing passage | R06 T035 T036 T040 T041 | [`parse_roman`](../../crates/theory/src/roman.rs) |
| N07 | Reduce sample rate as an insert effect | R07 T051 | [`REGISTRY`](../../crates/dsp/src/registry.rs) |
| N08 | Model an amplifier and cabinet | R07 T052 | [`REGISTRY`](../../crates/dsp/src/registry.rs) |
| N09 | Record the processed mix directly into a clip | R08 T061 | [`fn record`](../../crates/engine/src/player.rs) |
| N10 | Saturate separate frequency bands independently | R11 section 3, T083 T089 | [`Saturator`](../../crates/dsp/src/effects/saturator.rs) |
| N11 | Tune feedback inside a saturation processor | R11 T092 | [`PARAMS`](../../crates/dsp/src/effects/saturator.rs) |
| N12 | Inspect distortion products in a rendered signal | R07 section 7, R11 T085 T088 | [`THIRD_OCTAVE_HZ`](../../crates/analysis/src/spectrum.rs) |
| N13 | Find exact peak events and their sources | R09 T063 | [`LevelStats`](../../crates/analysis/src/lib.rs) |
| N14 | Compare and level an ordered album across projects | R09 T072 | [`fn compare`](../../src/analysis.rs) |
| N15 | Preview lossy delivery codecs and measure decoded files | R09 section 7.3 | [`ExportFormat`](../../crates/audio-io/src/export.rs) |
| N16 | Drive plugin parameters with live modulators | R14 section 3 | [`set_modulators`](../../crates/mcp/src/tools/modulation.rs) |

## What the original scores establish

The original 121 cards include 119 positive feasibility reviews. The two negative reviews identify procedural errors. T003 overlooked bass release after note-off. T106 applied a whole-syllable ratio to a shorter vowel. With 140 ms protected, the vowel must change from 500 to 460 ms, a ratio of 0.92. Neither review establishes that the program cannot edit notes or stretch audio.

Across all three review criteria, 111 cards passed. Of ten revisions, five concerned completeness, three credibility and two feasibility. Consolidation and exclusion of supporting procedures left 108 families, of which 100 passed. Eight families needing revision is a documentation result. A feasible card can depend on an external tool, annotations, a specific build or a human listener.

The historical plugin study obtained a signal through MCP in 25 of 28 configurations. One needed state prepared elsewhere and two were silent. Those results are installation-specific. They do not establish three host defects. Only the two fixtures in the combined CLI scenario were exercised again here.

## Checks on the current build

Evidence in the CSV is attached to the current behavior. The proposed acceptance test describes future behavior and does not imply a passing test today.

- **7 local reproductions** cover the limitations below.
- **14 source and command checks** compare code with an inspected device inventory, command schema or successful alternative command. This is narrower than exercising every branch.
- **54 source reviews** are implementation findings or proposed extensions without a dedicated runtime reproduction in this pass.

| ID | Fixture and observation |
|---|---|
| I01 | A volume lane held three points at beats 0, 5 and 7. Writing points at 1 and 3 left two points total. The CLI snapshot reported the count and the embedded project summary reported the address. Undo restored the prior lane. |
| I21 | At 48 kHz, files with 48,000, 48,001 and 48,020 frames all reported 1.000 second with no exact frame count in the command response. |
| P24 | A 48,020-frame mono tone imported at 120 BPM occupied two beats. The no-tail render contained 48,000 frames. A 48,025-frame input occupied 2.00208333 beats, equivalent to 48,050 frames. |
| P15 | Moving an audio clip forward by 1/24,000 of a beat at 120 BPM and 48 kHz left it at beat zero. One 960 PPQ tick spans 25 frames at these settings. |
| P14 | A source fed an inner bus which fed an outer bus, all at unity. Both bus WAVs matched the mix sample for sample. Summing both doubles amplitude, about +6.02 dB. The mixdown itself was correct. |
| P13 | With master volume automation, the automatic mastering dry run refused to override the lane. This protects the existing mix. A compatible workflow would need a separate gain stage. |
| H03 | A linked audio duplicate was rejected. The same linked operation worked on a MIDI clip. |

Other checks confirmed that clean audio stretched by 0.92 before note detection. The same command after detection required removal of note edits. The CLI changed one MIDI note while preserving its ID and returned a seeded profile preview. The CLI rejected AAC and Ogg render paths. The current device list contains five instruments and nine effects. The main command adapter lists 79 tools. The F10 agent uses a separate router and policy.

The combined ten-operation test under `tests/scenarios/` passed in one session with two plugin formats. It exercised project creation, audio import, an external instrument, MIDI writing, linked duplication and quantization, effect setup, automation, routing, cached analysis and correction, validation, saving and exports. The additional mastering step measured −14.01 LUFS and −1.18 dBTP and completed undo. This covers those ten workflows only. All 44 tests in the eight targeted engine suites also passed.

```sh
cargo build --locked -p agent-daw --bins --features desktop,stretch,mp3
cargo test --locked -p cadenza-engine --test pdc --test modulation --test probe --test samplers --test routing_devices --test audio_clip --test midi_input --test export
```

The combined Linux scenario additionally uses the repository's pinned plugin fixtures. Running [the setup script](../../tests/plugins/setup.sh) downloads and verifies them. The scenario loads the two plugins and works on synthetic audio in a temporary project.

## What stays out of the count

- Dynamic EQ with an external key, alternating stereo delay, latency compensation, sampler note-off modes, side-only filtering and envelope-controlled drive already exist. Round 14 corrected the earlier uncertainty about drive modulation.
- Exact artistic intent, perceived groove, emotional impact and generalization of tuning choices need listening or further experiments. Lowering the side signal cannot restore a canceled mono center.
- Direct text-to-audio generation, extracting source stems from an existing stereo mix and a general blind listening panel are separate product options. The external studies did not establish them as defects. Exporting tracks that already exist is supported.
- Isolated editing has deliberate file and plugin restrictions. A missing entry point calls for a permission-aware design. It does not justify removing those restrictions.
- Small design limits such as the synth's four-way unison ceiling are not separate projects here. This register counts selected, testable user outcomes. It is neither an exhaustive product inventory nor a measure of how often real sessions fail.

## Using the register

Filter the CSV by priority and category. Use the ID as a stable reference. The proposed tests are a starting point for issues. Attach a reproduction, identify the affected surfaces and verify readback and undo where applicable. When closing an access gap, check the desktop, the [embedded tool router](../../crates/mcp/src/server.rs), the [session policy](../../crates/agent/src/tools.rs) and the [main command bridge](../../src/mcp.rs) separately.

R numbers refer to the private music rounds and their reviews unless a study is named. T numbers refer to original research cards, including excluded and supporting ones. G032 belongs to the [public English catalog](../knowledge.md). An ID identifies a topic and does not endorse the original procedure. The original export and bibliography remain outside the application. This planning register is separate from the cards served to the model.
