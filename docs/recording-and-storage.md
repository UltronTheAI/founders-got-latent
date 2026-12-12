# Recording and Storage

Browser MediaRecorder emits bounded WebM chunks rather than retaining a complete recording in memory. Chunks carry track ID, sequence, timestamp, duration, size and SHA-256 checksum metadata. Uploads are idempotent and finalized atomically.

Recording manifests persist sessions, tracks and chunks. SQLite constraints prevent duplicate active sessions and duplicate track sequences. Interrupted sessions are marked recoverable during startup.

The design preserves independent host, guest, founder, screen-share and optional program tracks where the browser capture path provides them. Original tracks remain separate from enhanced audio, transcripts, editing projects and exports.

The data root contains `database`, `episodes`, `recordings`, `presentations`, `backgrounds`, `thumbnails`, `transcripts`, `exports`, `clips`, `models`, `temporary` and `logs` directories. Large media never belongs in SQLite.

Finalization must validate assembled tracks before marking a session finalized. Disk pressure and actual recovery behavior still require deployment-host soak testing.
