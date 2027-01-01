# Production tools in live agent sessions

On 2027-01-01, the editor agent used **15 of the 16 [production operations](production-tools.md)**. The sixteenth, modulation of an external plugin, worked through the public MCP server. The isolated editor restricts the agent to built-in devices.

All **15 scenarios** passed across the final runs. Fourteen exercised the editor session, including an inconclusive measurement and an expected refusal. One exercised a real test plugin through public MCP. Several scenarios combine operations. These results cover specific examples and do not estimate success rates on other projects.

## What the agent did

One brief described a kick ringing over the bass entrance and asked for a knowledge lookup and one reversible insert. The agent chose [exercise T006](../crates/library/knowledge/catalog.json#L37), inspected the transient shaper, measured the peaks, added the effect and measured again. The test rendered the kick with and without the insert. The first 10 ms changed by **0.00 dB** and the ring during the bass entrance fell by **3.00 dB**. The bass, clips and faders remained identical.

| Audit | Observed result | Test source |
|---|---|---|
| N01 | A separate exact-settings request preserved the first 10 ms and lowered sustain by 12 dB. | [Effects](../crates/agent/tests/production_live/effects.rs) |
| N02 | Room was 37 samples late with inverted polarity. On unrelated noise the agent tried two search ranges, reported weak correlation and advised leaving both controls alone. | [Diagnostics](../crates/agent/tests/production_live/diagnostics.rs) |
| N03 | Local recognition placed the second “morning” at 3.00–4.00 s and 2.99–3.61 s. The first take carried an uncertainty flag because its earlier occurrence was unclear. | [Vocals](../crates/agent/tests/production_live/vocals.rs) |
| N04 | The agent previewed re-MEM-ber MU-sic. After approval it used the same preview ID and changed only the five proposed MIDI velocities. | [Music](../crates/agent/tests/production_live/music.rs) |
| N05 | After approval, both backing parts lost 9 dB inside the overlapping inhalations with short ramps. Every rendered sample outside the interval matched the original, including the adjacent consonants. | [Vocals](../crates/agent/tests/production_live/vocals.rs) |
| N06 | The agent identified E7 resolving to Am in C major and explained the applied dominant, V7/vi. | [Music](../crates/agent/tests/production_live/music.rs) |
| N07 | At an effective 8 kHz the insert held each sample for six frames. Enabling pre-filtering attenuated the folded 11 kHz test tone. | [Effects](../crates/agent/tests/production_live/effects.rs) |
| N08 | The amplifier and cabinet each changed the signal at matched RMS. Bypassing both reproduced the dry signal. | [Effects](../crates/agent/tests/production_live/effects.rs) |
| N09 | Bars 2–5 produced 384,000 stereo frames at 48 kHz on a muted track. Both channels matched the processed reference, including an echo from the preceding bar. | [Delivery](../crates/agent/tests/production_live/delivery.rs) |
| N10 | Driving only the high band by 18 dB added a third harmonic while the 70 Hz component stayed within 2% of bypass. | [Effects](../crates/agent/tests/production_live/effects.rs) |
| N11 | A 400 Hz feedback loop returned its first echo after 120 frames at 48 kHz. The impulse response stayed bounded and decayed. | [Effects](../crates/agent/tests/production_live/effects.rs) |
| N12 | The two-tone test found third-order products at 793 and 1405 Hz, both near −43.57 dBFS against a clean baseline. | [Diagnostics](../crates/agent/tests/production_live/diagnostics.rs) |
| N13 | The two strongest master peaks came from Kick at frame 12,063 and Clap at 27,474. The agent reported both frames and sources. | [Diagnostics](../crates/agent/tests/production_live/diagnostics.rs) |
| N14 | The −2 dBTP ceiling constrained the shared gain to −0.70 dB for a −12 LUFS request. The 44.1 and 48 kHz tracks retained their 12.04 LU difference. No files were requested or left behind. | [Delivery](../crates/agent/tests/production_live/delivery.rs) |
| N15 | At 128 kbps the original fixture decoded to 29 clipped samples in AAC and zero in Vorbis. A second request saved two leveled WAVs with −1.78 dB common gain and used the second output for both encodes. Both saved decodes had zero clipped samples. The originals were unchanged. | [Delivery](../crates/agent/tests/production_live/delivery.rs) |
| N16 | The editor explained its restriction and made no edit. Via public MCP, an input envelope on CLAP Gain reduced the level contrast from 39.998 to 28.025 dB. One undo restored the project and bit-identical PCM. | [Editor policy](../crates/agent/tests/production_live.rs) · [MCP client](../tests/lab/plugin_agent_live.py) · [Audio checks](../tests/lab/plugin_agent.py) |

## How to interpret the results

The [editor harness](../crates/agent/tests/production_live.rs) starts the same `SessionAgent` and Codex app-server path used by the desktop application. It observes the normal isolated tool set. The English briefs identify tracks and desired outcomes without internal tool names or IDs. Some specify exact settings. The tests inspect successful tool results, project state and, where applicable, the agent's wording, rendered samples and files. Each document edit must undo in one step. Previews and read-only requests must leave no undo entry. Saved files have a separate lifetime.

The public MCP client starts `agent-daw mcp` over stdio, supplies the server's tool schemas to a separate Codex session and forwards the model's arguments through the Python MCP SDK. The client permits inspection and the requested modulation edit at the original epoch and revision. The test checks the actual plugin, envelope settings, revision and audio independently.

Two initial diagnostic assertions compared a mono source amplitude with one channel of a centered stereo render. Independent CLI measurements confirmed the equal-power pan factor of 1/√2. After correcting the test expectations, both live scenarios passed at the original tolerances. The separate public client also needed a Codex startup configuration fix before its live run.

These were Linux sessions with synthetic audio and MIDI. The tests do not cover GUI clicks, hardware, a live VST3 agent session or subjective mix quality. Speech timing and breath classification require listening review. The live stress example uses English. [Separate MCP tests](../crates/mcp/tests/musical.rs) cover two languages and overrides. Codec readings depend on the input and encoder version.

## Repeat the checks

Live tests are opt-in and can incur provider charges. Use a dedicated [Codex configuration](knowledge.md#live-verification-with-cliproxyapi) and temporary test data. The provider receives prompts, synthetic project metadata and tool results. The test sessions keep audio processing local. Keep credentials outside the repository. The verified setup used Codex CLI 0.180.0, CLIProxyAPI, GPT-6.3 Astra, FFmpeg 6.1.1 and the Python MCP SDK 1.30.0.

Install FFmpeg with Flite, AAC and libvorbis support. Use a trusted local whisper.cpp v1.8.2 build and its English tiny model. These commands recreate the two speech fixtures used in this run. Set the two Whisper paths to your installation.

```sh
mkdir -p target/asr
for voice in kal slt
do
  ffmpeg -n -v error -f lavfi \
    -i "flite=text='Here comes the morning light, listen to the morning rain.':voice=$voice" \
    -af "adelay=300,apad=pad_dur=0.4" -ar 16000 -ac 1 "target/asr/$voice.wav"
done
export CADENZA_TEST_ASR_TAKES="$PWD/target/asr/kal.wav:$PWD/target/asr/slt.wav"
export CADENZA_WHISPER_CLI=/absolute/path/to/whisper-cli
export CADENZA_WHISPER_MODEL=/absolute/path/to/ggml-tiny.en.bin
export CODEX_HOME=/absolute/path/to/dedicated-codex-home
export CADENZA_CODEX_MODEL=gpt-6.3-astra CADENZA_CODEX_EFFORT=low
export CADENZA_LIVE_CODEX=1
scripts/cargo-linux test --locked -p cadenza-agent --test production_live -- \
  --ignored --nocapture --test-threads=1
```

For just the knowledge-to-audio example, add `effects::knowledge_to_audio_from_a_musical_brief` after the test options. The live tests are skipped in ordinary Cargo runs.

For the public plugin scenario, keep the same Codex configuration and use Python 3.11 or later with `mcp==1.30.0`. The Linux test uses `libcadenza_test_plugins.so` beside the CLI and scans only a temporary copy of that library.

```sh
scripts/cargo-linux build --locked -p agent-daw --bins --features desktop,stretch,mp3
scripts/cargo-linux build --locked -p cadenza-test-plugins
export AGENT_DAW_BIN="${CARGO_TARGET_DIR:-$PWD/target}/debug/agent-daw"
python3 -B tests/lab/plugin_agent_live.py
```

For local checks without model calls, run `scripts/cargo-linux test --locked -p cadenza-agent --test codex_session` and `python3 -B tests/lab/sdk_session.py` with the same CLI binary.
