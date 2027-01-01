# Arranging a hip-hop beat around a voice

## Scope for 0.6.0

Add six listening guides and six paired exercises to [Knowledge](../knowledge.md). Route everyday requests through English search and a full guide read in producer chat. Advice ends with one test and a reason to keep the original. This work adds no research rounds, audio processors or editing tools.

## Gaps in the existing workflow

| Question | Existing starting point | Missing decision |
|---|---|---|
| Does the verse need movement? | G002 and P103 cover accents. The style pack has both backbeats and a 16-bar verse in `core/form_trap`. | G040 maps changes to phrases, including a deliberate repeat. A form's energy label describes a plan. |
| Which part covers the line? | G006 and G013 address the vocal stack. G005 and P106 test a lead-in. | G041–G043 put subtraction first, distinguish three entrances and reserve space for a reply. |
| How can the second hook change? | G004 and T033 vary an ending. G038 changes an entrance. | G044 holds the entrance fixed and tests one exit against the next line. |
| What can a reference teach us? | T067 compares transitions. G009 and G024 define a reversible trial. | G045 pairs sections across different clocks and separates measurements from possible causes. |

Today, `get_project` gives the project grid and markers. `get_clip_notes` gives MIDI events. `compare_to_reference` compares one project interval with one local audio interval. None identifies a safe pause in a performance. A sample peak need not be a new attack. A quiet syllable can look like a rest. The editor exposes automation addresses without the full point lists. A local change to an unknown lane is unsafe.

## Proposed follow-up and acceptance tests

Keep analysis local and read-only. Use generated signals, MIDI and artificial time annotations. Check project equality, revision, undo history and source bytes before and after each analysis or preview. Never replace the active project, start playback or transmit audio.

1. **Energy by bar or section.** Return beat and second bounds, level, low and mid band energy with stated bands and units, onset counts per beat and pause durations. Document the onset rule and distinguish MIDI events from audio estimates. On a fixture with a tempo change and a 4/4 to 3/4 change, windows must meet exactly on the project grid. Doubling a bass tone should raise its band by about 6 dB without adding attacks. Silent or too-short windows must flag unavailable estimates.
2. **Reference comparison.** Pair user-confirmed sections on independent local timelines. Accept a separate cue sheet for a video edit. Show within-version changes and level-matched spectral differences separately. On a fixture with an added intro and a later splice, the matching hooks must line up by their own cues. Flag missing sections and ambiguous pulse or meter. Do not infer sources from a mix.
3. **Candidate pauses.** Return bounds, evidence, confidence and an explicit abstention when the evidence conflicts. Allow the listener to protect intervals. Test a known rest, sustained tail, pickup, breath, soft consonant and slide. A protected or uncertain region must never become an automatic cut. Noise or insufficient evidence can yield no candidates.
4. **Preview and apply.** Show affected tracks, clips, links, tails, boundaries and complete automation changes before any write. Require approval and a preview bound to the project revision, targets and range. Reject stale or incomplete previews and changes to other linked copies. Test cancellation, concurrent edits and a retry. One approved apply must produce one undo step. Verify outside points, shapes, tensions and boundary playback, then restore the entire document with one Undo.
