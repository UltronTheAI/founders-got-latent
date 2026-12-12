use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceOption {
    pub id: String,
    pub label: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaState {
    pub camera_enabled: bool,
    pub microphone_enabled: bool,
    pub width: u32,
    pub height: u32,
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            camera_enabled: true,
            microphone_enabled: true,
            width: 1920,
            height: 1080,
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaError {
    Unsupported,
    PermissionDenied,
    DeviceUnavailable(String),
    Browser(String),
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => write!(f, "This browser does not expose MediaDevices"),
            Self::PermissionDenied => write!(f, "Camera or microphone permission was denied"),
            Self::DeviceUnavailable(message) | Self::Browser(message) => f.write_str(message),
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{DeviceOption, MediaError, MediaState};
    use js_sys::{Array, Function, Reflect};
    use std::{cell::RefCell, rc::Rc};
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        AnalyserNode, AudioContext, HtmlMediaElement, MediaDeviceInfo, MediaStream,
        MediaStreamConstraints, MediaStreamTrack,
    };

    #[derive(Default)]
    struct Inner {
        stream: Option<MediaStream>,
        analyser: Option<AnalyserNode>,
        audio_context: Option<AudioContext>,
        state: MediaState,
    }

    #[derive(Clone, Default)]
    pub struct MediaController {
        inner: Rc<RefCell<Inner>>,
    }

    impl MediaController {
        pub async fn enumerate_devices() -> Result<Vec<DeviceOption>, MediaError> {
            let window = web_sys::window().ok_or(MediaError::Unsupported)?;
            let devices = window
                .navigator()
                .media_devices()
                .map_err(|_| MediaError::Unsupported)?;
            let value = JsFuture::from(
                devices
                    .enumerate_devices()
                    .map_err(|error| MediaError::Browser(js_error(error)))?,
            )
            .await
            .map_err(|error| MediaError::Browser(js_error(error)))?;
            let items = Array::from(&value);
            Ok(items
                .iter()
                .filter_map(|value| value.dyn_into::<MediaDeviceInfo>().ok())
                .map(|device| DeviceOption {
                    id: device.device_id(),
                    label: if device.label().is_empty() {
                        "Permission required".into()
                    } else {
                        device.label()
                    },
                    kind: js_sys::JSON::stringify(&device.to_json())
                        .ok()
                        .and_then(|value| value.as_string())
                        .and_then(|value| {
                            serde_json::from_str::<serde_json::Value>(&value)
                                .ok()
                                .and_then(|object| object["kind"].as_str().map(str::to_owned))
                        })
                        .unwrap_or_default(),
                })
                .collect())
        }

        pub async fn start(
            &self,
            video_device: Option<&str>,
            audio_device: Option<&str>,
            width: u32,
            height: u32,
        ) -> Result<MediaState, MediaError> {
            self.stop();
            let window = web_sys::window().ok_or(MediaError::Unsupported)?;
            let devices = window
                .navigator()
                .media_devices()
                .map_err(|_| MediaError::Unsupported)?;
            let video = track_constraints(video_device, width, height, true);
            let audio = track_constraints(audio_device, 0, 0, false);
            let constraints = MediaStreamConstraints::new();
            constraints.set_video_media_track_constraints(&video);
            constraints.set_audio_media_track_constraints(&audio);
            let stream = JsFuture::from(
                devices
                    .get_user_media_with_constraints(&constraints)
                    .map_err(|error| map_media_error(error))?,
            )
            .await
            .map_err(map_media_error)?
            .dyn_into::<MediaStream>()
            .map_err(|_| MediaError::Browser("Browser returned an invalid media stream".into()))?;

            let context =
                AudioContext::new().map_err(|error| MediaError::Browser(js_error(error)))?;
            let source = context
                .create_media_stream_source(&stream)
                .map_err(|error| MediaError::Browser(js_error(error)))?;
            let analyser = context
                .create_analyser()
                .map_err(|error| MediaError::Browser(js_error(error)))?;
            analyser.set_fft_size(256);
            source
                .connect_with_audio_node(&analyser)
                .map_err(|error| MediaError::Browser(js_error(error)))?;
            let state = MediaState {
                camera_enabled: true,
                microphone_enabled: true,
                width,
                height,
            };
            let mut inner = self.inner.borrow_mut();
            inner.stream = Some(stream);
            inner.analyser = Some(analyser);
            inner.audio_context = Some(context);
            inner.state = state.clone();
            Ok(state)
        }

        pub fn attach_preview(&self, element_id: &str) -> Result<(), MediaError> {
            let document = web_sys::window()
                .and_then(|window| window.document())
                .ok_or(MediaError::Unsupported)?;
            let element = document
                .get_element_by_id(element_id)
                .ok_or_else(|| MediaError::Browser("Preview element is not mounted".into()))?
                .dyn_into::<HtmlMediaElement>()
                .map_err(|_| {
                    MediaError::Browser("Preview element is not a video element".into())
                })?;
            element.set_autoplay(true);
            element.set_muted(true);
            element.set_src_object(self.inner.borrow().stream.as_ref());
            Ok(())
        }

        pub fn attach_external_preview(
            &self,
            element_id: &str,
            stream: &JsValue,
        ) -> Result<(), MediaError> {
            let document = web_sys::window()
                .and_then(|window| window.document())
                .ok_or(MediaError::Unsupported)?;
            let element = document
                .get_element_by_id(element_id)
                .ok_or_else(|| MediaError::Browser("Preview element is not mounted".into()))?
                .dyn_into::<HtmlMediaElement>()
                .map_err(|_| {
                    MediaError::Browser("Preview element is not a video element".into())
                })?;
            element.set_autoplay(true);
            element.set_muted(true);
            element.set_src_object(Some(
                &stream
                    .clone()
                    .dyn_into::<MediaStream>()
                    .map_err(|_| MediaError::Browser("Invalid external media stream".into()))?,
            ));
            Ok(())
        }

        pub fn stop_external_stream(&self, stream: &JsValue) {
            if let Ok(stream) = stream.clone().dyn_into::<MediaStream>() {
                for value in stream.get_tracks().iter() {
                    if let Ok(track) = value.dyn_into::<MediaStreamTrack>() {
                        track.stop();
                    }
                }
            }
        }

        pub fn stream_value(&self) -> Option<JsValue> {
            self.inner.borrow().stream.clone().map(Into::into)
        }

        pub fn set_camera_enabled(&self, enabled: bool) -> bool {
            let mut inner = self.inner.borrow_mut();
            set_tracks_enabled(inner.stream.as_ref(), true, enabled);
            inner.state.camera_enabled = enabled;
            enabled
        }

        pub fn set_microphone_enabled(&self, enabled: bool) -> bool {
            let mut inner = self.inner.borrow_mut();
            set_tracks_enabled(inner.stream.as_ref(), false, enabled);
            inner.state.microphone_enabled = enabled;
            enabled
        }

        pub fn microphone_level(&self) -> f32 {
            let inner = self.inner.borrow();
            let Some(analyser) = &inner.analyser else {
                return 0.0;
            };
            let mut data = vec![0; analyser.frequency_bin_count() as usize];
            analyser.get_byte_time_domain_data(&mut data);
            let sum = data
                .into_iter()
                .map(|value| ((value as f32 - 128.0) / 128.0).abs())
                .map(|value| value * value)
                .sum::<f32>();
            (sum / analyser.frequency_bin_count().max(1) as f32)
                .sqrt()
                .min(1.0)
        }

        pub async fn speaker_test(&self) -> Result<(), MediaError> {
            let context = self.inner.borrow().audio_context.clone().ok_or_else(|| {
                MediaError::Browser("Start the microphone before testing speakers".into())
            })?;
            let oscillator = context
                .create_oscillator()
                .map_err(|error| MediaError::Browser(js_error(error)))?;
            oscillator
                .connect_with_audio_node(&context.destination())
                .map_err(|error| MediaError::Browser(js_error(error)))?;
            oscillator
                .start()
                .map_err(|error| MediaError::Browser(js_error(error)))?;
            gloo_timers::future::TimeoutFuture::new(250).await;
            oscillator
                .stop()
                .map_err(|error| MediaError::Browser(js_error(error)))
        }

        pub async fn set_speaker(&self, device_id: &str) -> Result<(), MediaError> {
            let context = self.inner.borrow().audio_context.clone().ok_or_else(|| {
                MediaError::Browser("Start capture before selecting a speaker".into())
            })?;
            let method = Reflect::get(context.as_ref(), &JsValue::from_str("setSinkId"))
                .map_err(|error| MediaError::Browser(js_error(error)))?
                .dyn_into::<Function>()
                .map_err(|_| {
                    MediaError::Browser("This browser does not support speaker selection".into())
                })?;
            let promise = method
                .call1(context.as_ref(), &JsValue::from_str(device_id))
                .map_err(|error| MediaError::Browser(js_error(error)))?
                .dyn_into::<js_sys::Promise>()
                .map_err(|_| {
                    MediaError::Browser("This browser does not support speaker selection".into())
                })?;
            JsFuture::from(promise)
                .await
                .map_err(|error| MediaError::Browser(js_error(error)))?;
            Ok(())
        }

        pub async fn screen_share(&self) -> Result<JsValue, MediaError> {
            let window = web_sys::window().ok_or(MediaError::Unsupported)?;
            let devices = window
                .navigator()
                .media_devices()
                .map_err(|_| MediaError::Unsupported)?;
            let stream = JsFuture::from(devices.get_display_media().map_err(map_media_error)?)
                .await
                .map_err(map_media_error)?
                .dyn_into::<MediaStream>()
                .map_err(|_| {
                    MediaError::Browser("Browser returned an invalid screen-share stream".into())
                })?;
            Ok(stream.into())
        }

        pub fn stop(&self) {
            let mut inner = self.inner.borrow_mut();
            if let Some(stream) = inner.stream.take() {
                for value in stream.get_tracks().iter() {
                    if let Ok(track) = value.dyn_into::<MediaStreamTrack>() {
                        track.stop();
                    }
                }
            }
            if let Some(context) = inner.audio_context.take() {
                let _ = context.close();
            }
            inner.analyser = None;
            inner.state = MediaState::default();
        }
    }

    fn track_constraints(
        device_id: Option<&str>,
        width: u32,
        height: u32,
        video: bool,
    ) -> web_sys::MediaTrackConstraints {
        let constraints = web_sys::MediaTrackConstraints::new();
        if let Some(device_id) = device_id.filter(|id| !id.is_empty()) {
            constraints.set_device_id_str(device_id);
        }
        if video {
            constraints.set_width(&JsValue::from_f64(width as f64));
            constraints.set_height(&JsValue::from_f64(height as f64));
        }
        constraints
    }

    fn set_tracks_enabled(stream: Option<&MediaStream>, video: bool, enabled: bool) {
        let Some(stream) = stream else { return };
        let tracks = if video {
            stream.get_video_tracks()
        } else {
            stream.get_audio_tracks()
        };
        for value in tracks.iter() {
            if let Ok(track) = value.dyn_into::<MediaStreamTrack>() {
                track.set_enabled(enabled);
            }
        }
    }

    fn js_error(error: JsValue) -> String {
        error
            .as_string()
            .unwrap_or_else(|| "Browser media operation failed".into())
    }

    fn map_media_error(error: JsValue) -> MediaError {
        let name = Reflect::get(&error, &JsValue::from_str("name"))
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_default();
        if name == "NotAllowedError" || name == "SecurityError" {
            MediaError::PermissionDenied
        } else if name == "NotFoundError" || name == "OverconstrainedError" {
            MediaError::DeviceUnavailable("The selected camera or microphone is unavailable".into())
        } else {
            MediaError::Browser(js_error(error))
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::MediaController;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Default)]
pub struct MediaController;

#[cfg(not(target_arch = "wasm32"))]
impl MediaController {
    pub async fn enumerate_devices() -> Result<Vec<DeviceOption>, MediaError> {
        Err(MediaError::Unsupported)
    }

    pub async fn start(
        &self,
        _video_device: Option<&str>,
        _audio_device: Option<&str>,
        _width: u32,
        _height: u32,
    ) -> Result<MediaState, MediaError> {
        Err(MediaError::Unsupported)
    }

    pub fn attach_preview(&self, _element_id: &str) -> Result<(), MediaError> {
        Err(MediaError::Unsupported)
    }
    pub fn attach_external_preview(
        &self,
        _element_id: &str,
        _stream: &wasm_bindgen::JsValue,
    ) -> Result<(), MediaError> {
        Err(MediaError::Unsupported)
    }
    pub fn stop_external_stream(&self, _stream: &wasm_bindgen::JsValue) {}
    pub fn stream_value(&self) -> Option<wasm_bindgen::JsValue> {
        None
    }

    pub fn set_camera_enabled(&self, enabled: bool) -> bool {
        enabled
    }
    pub fn set_microphone_enabled(&self, enabled: bool) -> bool {
        enabled
    }
    pub fn microphone_level(&self) -> f32 {
        0.0
    }
    pub async fn speaker_test(&self) -> Result<(), MediaError> {
        Err(MediaError::Unsupported)
    }
    pub async fn set_speaker(&self, _device_id: &str) -> Result<(), MediaError> {
        Err(MediaError::Unsupported)
    }
    pub async fn screen_share(&self) -> Result<wasm_bindgen::JsValue, MediaError> {
        Err(MediaError::Unsupported)
    }
    pub fn stop(&self) {}
}
