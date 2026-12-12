# Local AI Processing

AI processing is local-only and runs through persistent bounded jobs. The default scheduler permits one GPU-class job and four CPU jobs, with cancellation, retry state and progress persisted in SQLite.

Whisper.cpp integration requires a real local executable and configured model. It supports timestamped output and writes original transcript JSON plus SRT/VTT and separate Roman-script Hinglish derivatives. Missing binaries or models produce explicit job failures.

Configured RNNoise/DeepFilterNet-compatible tools can process copied audio tracks. Original audio remains untouched. VAD and segmentation availability are reported from local model paths; central inference is not claimed when the runtime or model is absent.

The audited host detected the RTX 5050 but did not have the Whisper model, audio enhancement tool/model, Silero VAD model or segmentation model installed. Install and benchmark these artifacts on the target host before enabling AI production workflows.
