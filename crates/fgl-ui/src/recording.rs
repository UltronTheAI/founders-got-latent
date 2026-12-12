use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use gloo_net::http::Request;
    use gloo_timers::future::TimeoutFuture;
    use js_sys::Uint8Array;
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
    };
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};

    #[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
    export function fgl_recorder_start(stream, onchunk) {
      const preferred = 'video/webm;codecs=vp9,opus';
      const mimeType = MediaRecorder.isTypeSupported(preferred) ? preferred : 'video/webm';
      const recorder = new MediaRecorder(stream, {mimeType});
      recorder.ondataavailable = async event => {
        if (!event.data || event.data.size === 0) return;
        const bytes = new Uint8Array(await event.data.arrayBuffer());
        onchunk(bytes, Math.round(event.timecode || Date.now()), 1000);
      };
      recorder.onerror = event => console.error('FGL MediaRecorder error', event.error || event);
      recorder.start(1000);
      return { recorder, mimeType };
    }
    export function fgl_recorder_pause(handle) { if (handle.recorder.state === 'recording') handle.recorder.pause(); }
    export function fgl_recorder_resume(handle) { if (handle.recorder.state === 'paused') handle.recorder.resume(); }
    export function fgl_recorder_stop(handle) { if (handle.recorder.state !== 'inactive') handle.recorder.stop(); }
    export function fgl_recorder_mime(handle) { return handle.mimeType; }
    "#)]
    extern "C" {
        fn fgl_recorder_start(stream: &JsValue, onchunk: &JsValue) -> JsValue;
        fn fgl_recorder_pause(handle: &JsValue);
        fn fgl_recorder_resume(handle: &JsValue);
        fn fgl_recorder_stop(handle: &JsValue);
        fn fgl_recorder_mime(handle: &JsValue) -> JsValue;
    }

    struct Chunk {
        bytes: Vec<u8>,
        sequence: u64,
        timestamp_ms: i64,
        duration_ms: i64,
    }

    struct QueueState {
        pending: VecDeque<Chunk>,
        overflow: Option<Chunk>,
        pumping: bool,
    }

    #[derive(Clone)]
    struct UploadQueue {
        state: Rc<RefCell<QueueState>>,
        session_id: String,
        track_id: String,
        on_status: Rc<dyn Fn(String)>,
        on_backpressure: Rc<dyn Fn(bool)>,
    }

    impl UploadQueue {
        fn enqueue(&self, chunk: Chunk) {
            let start_pump = {
                let mut state = self.state.borrow_mut();
                if state.pending.len() >= 8 {
                    if state.overflow.is_none() {
                        state.overflow = Some(chunk);
                        (self.on_backpressure)(true);
                        (self.on_status)("Recording upload queue is full; MediaRecorder is paused until upload catches up".into());
                    } else {
                        (self.on_status)(
                            "Recording upload backpressure exceeded; recording requires recovery"
                                .into(),
                        );
                    }
                    return;
                }
                state.pending.push_back(chunk);
                if state.pumping {
                    false
                } else {
                    state.pumping = true;
                    true
                }
            };
            if !start_pump {
                return;
            }
            let queue = self.clone();
            wasm_bindgen_futures::spawn_local(async move {
                loop {
                    let chunk = {
                        let mut state = queue.state.borrow_mut();
                        if state.pending.len() < 8 {
                            if let Some(overflow) = state.overflow.take() {
                                state.pending.push_back(overflow);
                            }
                        }
                        let chunk = state.pending.pop_front();
                        if state.pending.len() < 8 && state.overflow.is_none() {
                            (queue.on_backpressure)(false);
                        }
                        chunk
                    };
                    let Some(chunk) = chunk else {
                        queue.state.borrow_mut().pumping = false;
                        break;
                    };
                    if let Err(error) =
                        upload_chunk(&queue.session_id, &queue.track_id, &chunk).await
                    {
                        queue.state.borrow_mut().pending.push_front(chunk);
                        queue.state.borrow_mut().pumping = false;
                        (queue.on_status)(format!(
                            "Recording upload paused; retained chunk for retry: {error}"
                        ));
                        break;
                    }
                    (queue.on_status)(format!("Uploaded recording chunk {}", chunk.sequence));
                }
            });
        }
    }

    async fn upload_chunk(session_id: &str, track_id: &str, chunk: &Chunk) -> Result<(), String> {
        let url = format!(
            "/api/recordings/{session_id}/tracks/{track_id}/chunks/{}",
            chunk.sequence
        );
        let body = Uint8Array::from(chunk.bytes.as_slice());
        for attempt in 0..3_u32 {
            let result = Request::post(&url)
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/octet-stream")
                .header("x-fgl-timestamp-ms", &chunk.timestamp_ms.to_string())
                .header("x-fgl-duration-ms", &chunk.duration_ms.to_string())
                .body(body.clone())
                .map_err(|_| "unable to construct chunk upload".to_owned())?
                .send()
                .await;
            match result {
                Ok(response) if response.ok() => return Ok(()),
                Ok(response) => {
                    if attempt == 2 {
                        return Err(format!("server rejected chunk ({})", response.status()));
                    }
                }
                Err(_) if attempt == 2 => return Err("network unavailable".into()),
                Err(_) => {}
            }
            TimeoutFuture::new(250 * 2_u32.pow(attempt)).await;
        }
        Err("upload retry limit reached".into())
    }

    pub struct LocalRecorder {
        handle: JsValue,
        _callback: Closure<dyn FnMut(JsValue, JsValue, JsValue)>,
    }

    impl LocalRecorder {
        pub fn start(
            stream: JsValue,
            session_id: String,
            track_id: String,
            on_status: Rc<dyn Fn(String)>,
        ) -> Result<Self, String> {
            let sequence = Rc::new(Cell::new(0));
            let queue = UploadQueue {
                state: Rc::new(RefCell::new(QueueState {
                    pending: VecDeque::new(),
                    overflow: None,
                    pumping: false,
                })),
                session_id,
                track_id,
                on_status: on_status.clone(),
                on_backpressure: Rc::new(|_| {}),
            };
            let recorder_handle = Rc::new(RefCell::new(None::<JsValue>));
            let queue = UploadQueue {
                on_backpressure: {
                    let recorder_handle = recorder_handle.clone();
                    Rc::new(move |blocked| {
                        if let Some(handle) = recorder_handle.borrow().as_ref() {
                            if blocked {
                                fgl_recorder_pause(handle);
                            } else {
                                fgl_recorder_resume(handle);
                            }
                        }
                    })
                },
                ..queue
            };
            let callback_queue = queue.clone();
            let callback_sequence = sequence.clone();
            let callback = Closure::wrap(Box::new(
                move |bytes: JsValue, timestamp: JsValue, duration: JsValue| {
                    let bytes = Uint8Array::new(&bytes).to_vec();
                    let item = Chunk {
                        bytes,
                        sequence: callback_sequence.get(),
                        timestamp_ms: timestamp.as_f64().unwrap_or(0.0) as i64,
                        duration_ms: duration.as_f64().unwrap_or(1000.0) as i64,
                    };
                    callback_sequence.set(item.sequence + 1);
                    callback_queue.enqueue(item);
                },
            )
                as Box<dyn FnMut(JsValue, JsValue, JsValue)>);
            let handle = fgl_recorder_start(&stream, callback.as_ref().unchecked_ref());
            if handle.is_undefined() || handle.is_null() {
                return Err("MediaRecorder could not be created".into());
            }
            *recorder_handle.borrow_mut() = Some(handle.clone());
            let mime = fgl_recorder_mime(&handle)
                .as_string()
                .unwrap_or_else(|| "video/webm".into());
            (on_status)(format!("MediaRecorder active ({mime})"));
            Ok(Self {
                handle,
                _callback: callback,
            })
        }

        pub fn pause(&self) {
            fgl_recorder_pause(&self.handle);
        }
        pub fn resume(&self) {
            fgl_recorder_resume(&self.handle);
        }
        pub fn stop(&self) {
            fgl_recorder_stop(&self.handle);
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::LocalRecorder;

#[cfg(not(target_arch = "wasm32"))]
pub struct LocalRecorder;

#[cfg(not(target_arch = "wasm32"))]
impl LocalRecorder {
    pub fn start(
        _stream: wasm_bindgen::JsValue,
        _session_id: String,
        _track_id: String,
        _on_status: Rc<dyn Fn(String)>,
    ) -> Result<Self, String> {
        Err("browser MediaRecorder is only available in WASM".into())
    }
    pub fn pause(&self) {}
    pub fn resume(&self) {}
    pub fn stop(&self) {}
}
