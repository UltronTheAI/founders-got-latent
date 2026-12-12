# Editing and Rendering

Editing projects and immutable timeline versions are stored in SQLite. Timeline documents contain track references, layout events, transitions, captions, overlap events, silence suggestions and reviewable censorship markers. Raw media is never rewritten.

The editor supports project creation, automatic edit generation from completed transcripts, version save, undo, redo, playhead control and deterministic render instructions.

Render jobs are persistent and bounded. The implemented renderer selects the program track or first video track, scales/pads to configured 1920x1080 output, applies configured FPS, H.264 and AAC, selects `h264_nvenc` only when FFmpeg reports it, otherwise uses `libx264`, parses progress, supports cancellation/retry state, validates with ffprobe and atomically publishes exports.

Full multi-track participant composition, animated layout transitions, name/designation overlays, intro/outro assets, caption filtergraphs and approved beep/mute filtergraphs are not yet validated against a real recording fixture.
