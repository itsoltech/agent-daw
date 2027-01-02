# Playing a rhythm section

## Decisions

Keep articulation in the processor and phrasing in the clip. Missing performance parameters
resolve to zero. A new kit combines the existing Studio Kit recordings with Drum Designer,
using a single GM clip. The sampled layer stays replaceable. Room Keys pairs modeled strings
and a quiet electric layer. Keep the low oscillator phase fixed in the bass preset.
Mix the room on a single post-fader return with a fully wet insert.

Use four opt-in Pocket roles in Humanize. Their shared pulse follows song position and seed.
The existing piano roll owns the primary selection. Additional roles are explicit per clip
and share Amount and Seed. The original, A and B start from the same document. Commit a
single batch after the existing session revision check. Preserve the existing profiles and
leave recognition of recorded instruments to the sampled instrument library.

## Acceptance

- Render the reference with the old and extended processors and compare PCM.
- Check articulation at different velocities, intervals and pedal positions. Protect the
  timing of GM hits, hat choke, sub phase and legacy macro codes.
- Audition several parts together, change one role, cancel, apply and undo. Preserve pitches,
  note identity, expression, clips outside the selection and unrelated concurrent edits.
- Verify room sends, wet isolation, tail, mono, reset, automation, block size, callback
  allocations and headroom. Compare the same short arrangement and individual parts at
  matched loudness. Relocate a portable project and render without the source library.
- Exercise the native editors, F10 tools, public MCP, CLI and English Knowledge search.
