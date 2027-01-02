# Production tools

This guide covers production review and the 16 operations from the [capability audit](design/production-gaps.md). The [English catalog](knowledge.md) supplies listening exercises. The operations here work on your own material.

The [live agent test report](production-e2e.md) covers all 16 operations with measured results, access limits and instructions for repeating the tests.

Open the producer chat with **F10** and try this request.

> Compare the two drum layers over the first eight beats. Estimate the offset in samples and the polarity. Locate the two largest peaks in the mix. Tell me which tracks contribute at each peak. Leave the project unchanged.

For terminal use, `agent-daw tools NAME` shows the argument schema and `agent-daw --json tool NAME 'JSON'` runs the tool. Examples use the short IDs from `snapshot` or `inspect`. The CLI also accepts full project IDs. The embedded tools use full IDs. A public MCP client calls `daw_command` with an argument such as `{"argv":["tool","locate_peaks","{\"max_events\":2}"]}`. Pass the current `epoch` and `rev` for edits and reuse the same `request_id` for a retry.

## Review an arrangement and its mix

Try a whole-song review, then examine one transition with a lead-in. Both calls leave the document, transport and files untouched.

```sh
agent-daw --json tool review_production '{}'
agent-daw --json tool review_production '{"start_beat":16,"end_beat":48,"bars_per_section":2}'
```

In F10 ask “Where does the melody repeat exactly? Check how much low end survives in mono when the hook returns. Leave the project unchanged.”

1. Use `sections` to locate the entrance. `delta_lu` compares whole sections. `entry_delta_lu` compares the first second after the boundary to the last second before it. A rest or a register change can provide enough contrast even at similar average levels.
2. Check `translation` and audition the ranges in `checks`. Look for low-frequency cancellation in mono. A large `phone_loss_db` estimates how much energy falls outside a 250 Hz–6 kHz mono playback approximation. Check whether the rhythm or tune is still recognizable. A bass-heavy arrangement can lose energy while retaining its musical idea.
3. Treat `arrangement.findings` as prompts for listening. Check the notes, linked copies and automation. Keep an effective repeat. If a response feels predictable, try changing the last note or leaving space for the next entrance.
4. After an edit, measure the same passage again. Keep one playback level across transitions. Compare changes of tone with matched loudness. See the [meter and MIDI rules](contracts/cadenza-analysis.md#production-review) for limits and missing readings.

For blind comparisons, the source distribution includes `tools/listening_test/build.py`. Supply two aligned WAVs from the same passage and a new output directory. With Python and FFmpeg installed, run `python3 tools/listening_test/build.py first.wav second.wav --out trial`. Share only `trial/test.html` with listeners. Keep `trial/key.json` separate until voting is complete. Use `--cross-daw` only for an Agent DAW render paired with a genuine external production. Listener preference and correct identification measure different things.

## Five insert effects

Each device has six factory presets, a dry/wet blend and host bypass. Inspect the controls and start by matching the playback level to bypass.

| Audit | Device ID | Listening exercise |
|---|---|---|
| N01 | `transient_shaper` | On a recorded hit, keep `attack` at 0 dB. Set `hold` to 14 ms and lower `sustain`. Adjust `release` for the transition into the tail. |
| N07 | `rate_reducer` | Set `rate` to 12000 Hz, then compare `filter` at 1 and 0. The sample hold changes the effective rate of this insert. Project rate and bit depth stay fixed. |
| N08 | `amp_cab` | Compare `amp_on` and `cab_on` separately. The amplifier has soft clipping, sag and tone. The cabinet uses a modeled filter response. |
| N10 | `multiband_saturator` | Set all three drives and output trim to zero for neutral reconstruction. Raise `high_drive` alone and check the bass against bypass. |
| N11 | `resonant_saturator` | Choose `frequency` in Hz. Raise `feedback` slowly from zero. The internal loop is capped at 96%. Setting feedback to zero clears the loop. Leave headroom for dry peaks. |

```sh
agent-daw tool get_device_info '{"device":"transient_shaper"}'
agent-daw fx add @t1 builtin:transient_shaper
agent-daw fx set @f1 sustain -6dB
```

## Measure the project

These three tools render offline and leave the document untouched. Specify the same `sample_rate`, `start_beat` and `end_beat` to compare passes. Positions count quarter notes from zero, with an exclusive end. The default rate is 48 kHz. Leave a little lead-in for effects and the playback fade at a seek.

```sh
agent-daw tool analyze_alignment '{"reference_track_id":"@t1","track_id":"@t2","end_beat":8}'
agent-daw tool locate_peaks '{"max_events":2,"min_separation_ms":20}'
agent-daw tool analyze_distortion '{"track_id":"@t4","baseline_track_id":"@t3","tones_hz":[997,1531]}'
```

- **N02** A positive `lag_samples` means the target is late. `inverted` describes relative polarity. Silence, unrelated noise and repetitive waveforms can produce an abstention. Leave those layers unchanged.
- **N13** Each event has an absolute project frame and time, sample level, a separate 4× intersample estimate and up to eight simultaneous post-fader track or bus readings. Check `feeds_master` before adding levels. Nested routes and nonlinear master effects make these readings unsuitable for assigning exact shares of the final peak.
- **N12** Use one or two known steady test tones and an optional clean copy at the same level. Look at measured and predicted frequencies, the level difference from the baseline, alias flags and unresolved lines. Several distortion products can coincide at the same frequency. A spectral match alone cannot identify its cause.

## Vocals, stress and harmony

```sh
agent-daw tool locate_words '{"clip_ids":["@c1","@c2"],"word":"morning","occurrence":2}'
agent-daw tool edit_breaths '{"clip_ids":["@c1","@c2"],"overlap_only":true,"reduction_db":6}'
agent-daw tool map_stress '{"clip_id":"@c3","language":"en","text":"re-mem-ber to-night"}'
agent-daw tool analyze_harmony '{"clip_ids":["@c3","@c4"],"key":"C major"}'
```

**N03** returns clip-relative seconds, song positions and uncertainty for the requested occurrence in each take. For local recognition, set `CADENZA_WHISPER_CLI` to an absolute path to a trusted whisper.cpp `whisper-cli` executable and `CADENZA_WHISPER_MODEL` to a compatible local model before launching the host. The host writes a temporary 16 kHz mono file. The executable must support full JSON output and word timestamps. Each recognition job has a 120-second timeout. Singing, heavy effects, overlapping words and uncertain earlier occurrences can make the boundaries unreliable. Review the audio before editing.

Alternatively, supply timed words for each clip in the request. Include earlier occurrences. Omitted confidence leaves a word uncertain.

```json
{
  "clip_ids": ["@c1"],
  "word": "morning",
  "occurrence": 2,
  "transcripts": [{
    "clip_id": "@c1",
    "words": [
      {"word":"morning","start_seconds":0.9,"end_seconds":1.4,"confidence":0.96},
      {"word":"morning","start_seconds":3.0,"end_seconds":3.6,"confidence":0.90}
    ]
  }]
}
```

**N04 and N05** default to preview. Inspect the proposed changes, adjust the arguments and preview again. After approval, repeat the same request with `"apply":true` and the returned `"preview_id"`. A changed selection or stale input requires another preview. One undo restores the edited material.

- **N04** pairs syllables to a monophonic MIDI phrase and changes velocity only. Use `en` or `pl`. The pronunciation rules and exception lists are heuristic. Mark syllable breaks with hyphens, choose `note_ids` to skip extra notes, or correct stress with `"overrides":[{"word":1,"stress":2}]`. Numbers start at one. Use zero stress to leave a word unaccented. Review linked copies before applying.
- **N05** finds probable inhalations in isolated vocals. A score reflects acoustic evidence. Verify it by ear, particularly around quiet consonants. With several takes the default is to reduce overlapping regions only. Use `regions` to limit the edit to selected one-based region numbers. Gain ramps stay inside the source intervals. Original files, clip boundaries and surrounding samples remain intact. Inspect the stored regions with `inspect @c1`. Reversing, time stretching or pitch shifting renders those gains into the new file so they follow the sound. Undo restores the original file reference and editable regions.

**N06** analyzes sounding MIDI notes or stored pitch transcriptions. Run `vocal detect @c4` first for an audio clip that needs note detection. Provide a major or minor key, or omit it for an estimate. Use `window_beats` to group arpeggios. In C major an E7 resolving to Am can be labeled `V7/vi` resolving to `vi`. Read the alternatives when several chords explain the same notes.

## Capture and delivery

```sh
agent-daw tool print_mix '{"start_bar":1,"end_bar":4,"output_dir":"Audio"}'
agent-daw tool analyze_album '{"paths":["one.wav","two.flac"],"target_lufs":-14,"true_peak_db":-1}'
agent-daw tool preview_codec '{"path":"one.wav","bitrate_kbps":128}'
```

**N09** captures the processed master offline, including inserts and automation. Bar numbers start at one and both endpoints are included. A later selection processes the lead-in from the beginning to preserve effect state. The tool writes a unique stereo float WAV, then adds a muted track aligned to the requested range. Undo removes the track and keeps the file available for redo. Supply an output folder for an unsaved CLI project. The editor confines output to the session folder.

**N14 and N15** accept local mono or stereo lossless masters without an open project. Omit `output_dir` for measurements only. To keep the files, choose a **new** directory under an existing parent on a filesystem that supports hard links. Use standalone calls for all three file writers. The CLI rejects them inside atomic edit batches.

- **N14** takes masters from different projects in playback order. A continuous 48 kHz meter measures the album. Native-rate measurements constrain every track's gain. Both shared and independent plans are reported. The default `output_mode` is `shared`, which preserves level differences. Use `independent` for separate adjustments. Written WAV files retain each source rate and are measured again.
- **N15** runs local FFmpeg with AAC and libvorbis support. The host checks `/usr/bin/ffmpeg`, `/usr/local/bin/ffmpeg`, `/opt/homebrew/bin/ffmpeg` or `C:\Program Files\ffmpeg\bin\ffmpeg.exe`. The tool compares each decoded file with the lossless reference, including codec padding, loudness, true peak and clipping. Inputs outside 44.1 or 48 kHz are converted once to 48 kHz for both previews. The optional output contains both encoded files and both decoded WAVs.

## Live plugin modulation

**N16** uses `set_modulators` on a scanned plugin in a plugin-enabled session. In the desktop inspector, select the target and set its base value. The isolated Codex editor keeps its built-in-only policy. Use the plugin's stable parameter ID or exact name. The host requires a writable, continuous, automatable control and rejects switches, bypass and invalid ranges. A restored opaque plugin state needs an explicit base value first.

Rescan plugins after upgrading from an earlier catalog version. The host discards old parameter descriptions to check which controls support modulation. Previously blocked files stay blocked.

```sh
agent-daw inspect @f1 --params
agent-daw tool set_modulators '{"track_id":"@t1","device_id":"@f1","modulators":[{"type":"envelope","source":"own_input","attack_ms":12,"release_ms":160,"targets":[{"param":"0","depth":-0.1}]}]}'
```

Replace `0` with the actual parameter ID. Depth is a fraction of its range. The envelope responds to the live input. A synchronized LFO can use `"type":"lfo","shape":"sine","sync_beats":2`. Each call replaces the entire modulator list. Include assignments you want to keep. Compare the same passage at two input levels before saving a preset.
