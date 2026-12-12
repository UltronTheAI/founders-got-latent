use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
use std::cell::RefCell;

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use js_sys::{Function, Reflect};
    use serde_json::Value;
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use web_sys::{HtmlMediaElement, MessageEvent, WebSocket};

    pub fn configure_ice(value: &Value) {
        if let Some(window) = web_sys::window() {
            if let Ok(value) = serde_wasm_bindgen::to_value(&value["servers"]) {
                let _ = Reflect::set(
                    window.as_ref(),
                    &JsValue::from_str("FGL_ICE_SERVERS"),
                    &value,
                );
            }
        }
    }

    #[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
    export function mesh_create(localId, stream, send, remote, state) {
      const peers = new Map();
      const baseStream = stream;
      const ice = Array.isArray(window.FGL_ICE_SERVERS) ? window.FGL_ICE_SERVERS : [];
      function peer(id, polite) {
        if (peers.has(id)) return peers.get(id);
        const pc = new RTCPeerConnection({iceServers: ice});
        const item = { pc, polite, makingOffer: false, ignoreOffer: false, settingRemoteAnswerPending: false };
        peers.set(id, item);
        if (stream) stream.getTracks().forEach(track => pc.addTrack(track, stream));
        pc.onicecandidate = e => { if (e.candidate) send('webrtc.ice', {target:id, data:e.candidate.toJSON()}); };
        pc.ontrack = e => { if (e.streams[0]) remote(id, e.streams[0]); };
        pc.onconnectionstatechange = () => state(id, pc.connectionState, pc.iceConnectionState);
        pc.oniceconnectionstatechange = () => state(id, pc.connectionState, pc.iceConnectionState);
        pc.onnegotiationneeded = async () => {
          try {
            item.makingOffer = true;
            await pc.setLocalDescription();
            send('webrtc.offer', {target:id, data:{type:pc.localDescription.type, sdp:pc.localDescription.sdp}});
          } finally { item.makingOffer = false; }
        };
        return item;
      }
      return {
        add: (id, polite) => { if (id !== localId) peer(id, polite); },
        receive: async (id, kind, data) => {
          const item = peer(id, localId > id);
          const pc = item.pc;
          if (kind === 'offer') {
            const offerCollision = item.makingOffer || pc.signalingState !== 'stable';
            item.ignoreOffer = !item.polite && offerCollision;
            if (item.ignoreOffer) return;
            item.settingRemoteAnswerPending = true;
            await pc.setRemoteDescription(data);
            item.settingRemoteAnswerPending = false;
            await pc.setLocalDescription();
            send('webrtc.answer', {target:id, data:{type:pc.localDescription.type, sdp:pc.localDescription.sdp}});
          } else if (kind === 'answer' && (item.settingRemoteAnswerPending || pc.signalingState === 'have-local-offer')) {
            await pc.setRemoteDescription(data);
          } else if (kind === 'ice' && !item.ignoreOffer) {
            try { await pc.addIceCandidate(data); } catch (e) { if (!item.ignoreOffer) throw e; }
          }
        },
        replace: (stream) => {
          peers.forEach(({pc}) => {
            const tracks = stream ? stream.getTracks() : [];
            pc.getSenders().forEach(sender => { const replacement = tracks.find(t => t.kind === sender.track?.kind); if (replacement) sender.replaceTrack(replacement); });
          });
          const sharedVideo = stream?.getVideoTracks?.()[0];
          if (sharedVideo && stream !== baseStream) { sharedVideo.onended = () => { peers.forEach(({pc}) => pc.getSenders().forEach(sender => { const replacement = baseStream?.getTracks?.().find(t => t.kind === sender.track?.kind); if (replacement) sender.replaceTrack(replacement); })); state('screen-share', 'ended', ''); }; }
        },
        restore: () => { peers.forEach(({pc}) => pc.getSenders().forEach(sender => { const replacement = baseStream?.getTracks?.().find(t => t.kind === sender.track?.kind); if (replacement) sender.replaceTrack(replacement); })); },
        restart: async (id) => { const item = peers.get(id); if (!item) return; await item.pc.restartIce(); },
        close: () => { peers.forEach(({pc}) => pc.close()); peers.clear(); }
      };
    }
    export function mesh_call(mesh, method, args) { return mesh[method](...(Array.isArray(args) ? args : [args])); }
    export function set_remote_volume(volume) {
      document.querySelectorAll('.remote-media').forEach((element) => { element.volume = Math.max(0, Math.min(1, Number(volume))); });
    }
    export function fullscreen_element(id) {
      const element = document.getElementById(id);
      if (!element) return false;
      if (document.fullscreenElement) { document.exitFullscreen?.(); return true; }
      element.requestFullscreen?.();
      return true;
    }
    export function program_stream_from_stage() {
      const canvas = document.createElement('canvas');
      canvas.width = 1920; canvas.height = 1080;
      const context = canvas.getContext('2d');
      const draw = () => {
        if (!context) return;
        context.fillStyle = '#09090B'; context.fillRect(0, 0, canvas.width, canvas.height);
        const share = document.getElementById('fgl-screen-share');
        const local = document.getElementById('fgl-local-media');
        if (share && share.readyState >= 2 && share.videoWidth) context.drawImage(share, 0, 0, 1344, 756);
        if (local && local.readyState >= 2 && local.videoWidth) context.drawImage(local, 1360, 20, 520, 292);
        document.querySelectorAll('#fgl-remote-grid video').forEach((video, index) => {
          if (video.readyState >= 2 && video.videoWidth) context.drawImage(video, 1360, 330 + index * 210, 250, 180);
        });
        requestAnimationFrame(draw);
      };
      draw();
      const output = canvas.captureStream(30);
      const localStream = local?.srcObject;
      localStream?.getAudioTracks?.().forEach(track => output.addTrack(track));
      return output;
    }
    "#)]
    extern "C" {
        fn mesh_create(
            local_id: &str,
            stream: &JsValue,
            send: &Function,
            remote: &Function,
            state: &Function,
        ) -> JsValue;
        fn mesh_call(mesh: &JsValue, method: &str, args: &JsValue) -> JsValue;
        fn set_remote_volume(volume: f64);
        fn fullscreen_element(id: &str) -> bool;
        fn program_stream_from_stage() -> JsValue;
    }

    pub struct RealtimeClient {
        socket: WebSocket,
        mesh: Rc<RefCell<Option<JsValue>>>,
        _send: Closure<dyn FnMut(JsValue, JsValue)>,
        _remote: Closure<dyn FnMut(JsValue, JsValue)>,
        _state: Closure<dyn FnMut(JsValue, JsValue, JsValue)>,
        _message: Closure<dyn FnMut(JsValue)>,
        _onclose: Closure<dyn FnMut(JsValue)>,
    }

    impl RealtimeClient {
        pub fn connect(
            episode_id: String,
            local_stream: JsValue,
            on_state: Rc<dyn Fn(String)>,
        ) -> Result<Self, String> {
            let window =
                web_sys::window().ok_or_else(|| "browser window unavailable".to_owned())?;
            let location = window.location();
            let protocol = location
                .protocol()
                .map_err(|_| "unable to read browser protocol".to_owned())?;
            let host = location
                .host()
                .map_err(|_| "unable to read browser host".to_owned())?;
            let scheme = if protocol == "https:" { "wss" } else { "ws" };
            let socket = WebSocket::new(&format!(
                "{scheme}://{host}/socket.io/?EIO=4&transport=websocket"
            ))
            .map_err(|_| "unable to open authenticated signaling socket".to_owned())?;
            let socket_cell = Rc::new(RefCell::new(Some(socket.clone())));
            let mesh_cell = Rc::new(RefCell::new(None));
            let mesh_for_remote = mesh_cell.clone();
            let state_for_remote = on_state.clone();
            let remote = Closure::wrap(Box::new(move |id: JsValue, stream: JsValue| {
                if let Some(document) = web_sys::window().and_then(|window| window.document()) {
                    let safe_id = id
                        .as_string()
                        .unwrap_or_default()
                        .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
                    let element_id = format!("fgl-remote-{safe_id}");
                    let element = document.get_element_by_id(&element_id).or_else(|| {
                        let element = document.create_element("video").ok()?;
                        element.set_id(&element_id);
                        element.set_class_name("remote-media");
                        element.set_attribute("autoplay", "true").ok()?;
                        element.set_attribute("playsinline", "true").ok()?;
                        document
                            .get_element_by_id("fgl-remote-grid")?
                            .append_child(&element)
                            .ok()?;
                        Some(element)
                    });
                    if let Some(element) =
                        element.and_then(|element| element.dyn_into::<HtmlMediaElement>().ok())
                    {
                        if let Ok(stream) = stream.dyn_into::<web_sys::MediaStream>() {
                            element.set_src_object(Some(&stream));
                            let _ = element.play();
                            state_for_remote(format!("remote stream active: {safe_id}"));
                        }
                    }
                }
                let _ = &mesh_for_remote;
            }) as Box<dyn FnMut(JsValue, JsValue)>);
            let send_socket = socket_cell.clone();
            let send = Closure::wrap(Box::new(move |event: JsValue, payload: JsValue| {
                let socket_guard = send_socket.borrow();
                let Some(socket) = socket_guard.as_ref() else {
                    return;
                };
                let array = js_sys::Array::new();
                array.push(&event);
                array.push(&payload);
                if let Ok(data) = js_sys::JSON::stringify(&array) {
                    let _ = socket
                        .send_with_str(&format!("42{}", data.as_string().unwrap_or_default()));
                }
            }) as Box<dyn FnMut(JsValue, JsValue)>);
            let state_for_mesh = on_state.clone();
            let state = Closure::wrap(Box::new(
                move |id: JsValue, connection: JsValue, ice: JsValue| {
                    state_for_mesh(format!(
                        "peer {}: {} / {}",
                        id.as_string().unwrap_or_default(),
                        connection.as_string().unwrap_or_default(),
                        ice.as_string().unwrap_or_default()
                    ));
                },
            ) as Box<dyn FnMut(JsValue, JsValue, JsValue)>);
            let local_id = format!("local-{}", js_sys::Math::random());
            let mesh = mesh_create(
                &local_id,
                &local_stream,
                send.as_ref().unchecked_ref(),
                remote.as_ref().unchecked_ref(),
                state.as_ref().unchecked_ref(),
            );
            *mesh_cell.borrow_mut() = Some(mesh);
            let mesh_for_message = mesh_cell.clone();
            let socket_for_message = socket_cell.clone();
            let episode_for_message = episode_id.clone();
            let state_for_message = on_state.clone();
            let message = Closure::wrap(Box::new(move |event: JsValue| {
                let Ok(event) = event.dyn_into::<MessageEvent>() else {
                    return;
                };
                let Some(text) = event.data().as_string() else {
                    return;
                };
                if text.starts_with('0') {
                    if let Some(socket) = socket_for_message.borrow().as_ref() {
                        let _ = socket.send_with_str("40");
                    }
                } else if text.starts_with("40") {
                    if let Some(socket) = socket_for_message.borrow().as_ref() {
                        let _ = socket.send_with_str(&format!(
                            "42[\"signal.join\",{{\"episode_id\":\"{episode_for_message}\"}}]"
                        ));
                    }
                } else if let Some(data) = text.strip_prefix("42") {
                    if let Ok(packet) = serde_json::from_str::<Value>(data) {
                        let event_name = packet[0].as_str().unwrap_or_default();
                        let payload = &packet[1];
                        if event_name == "participant.removed" {
                            state_for_message(
                                "The host removed this participant from the studio".into(),
                            );
                        } else if event_name == "host.announcement" {
                            state_for_message(format!(
                                "Host announcement: {}",
                                payload["message"].as_str().unwrap_or("(empty)")
                            ));
                        } else if event_name == "queue.updated" {
                            state_for_message("Queue updated by the host".into());
                        } else if event_name == "presence.snapshot"
                            || event_name == "presence.joined"
                        {
                            let items = payload
                                .as_array()
                                .cloned()
                                .unwrap_or_else(|| vec![payload.clone()]);
                            for item in items {
                                if let Some(id) = item["socket_id"].as_str() {
                                    if let Some(mesh) = mesh_for_message.borrow().as_ref() {
                                        let args = js_sys::Array::new();
                                        args.push(&JsValue::from_str(id));
                                        args.push(&JsValue::TRUE);
                                        let _ = mesh_call(mesh, "add", &args.into());
                                    }
                                }
                            }
                        } else if event_name.starts_with("webrtc.") {
                            if let (Some(from), Some(data)) =
                                (payload["from"].as_str(), payload.get("data"))
                            {
                                if let Some(mesh) = mesh_for_message.borrow().as_ref() {
                                    let method =
                                        event_name.strip_prefix("webrtc.").unwrap_or_default();
                                    let args = js_sys::Array::new();
                                    args.push(&JsValue::from_str(from));
                                    args.push(&JsValue::from_str(method));
                                    args.push(
                                        &serde_wasm_bindgen::to_value(data)
                                            .unwrap_or(JsValue::NULL),
                                    );
                                    let _ = mesh_call(mesh, "receive", &args.into());
                                    let _ = method;
                                }
                            }
                        }
                    }
                }
            }) as Box<dyn FnMut(JsValue)>);
            socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
            let onclose = {
                let on_state = on_state.clone();
                Closure::wrap(Box::new(move |_event: JsValue| {
                    on_state("signaling disconnected; reconnect required".into())
                }) as Box<dyn FnMut(JsValue)>)
            };
            socket.set_onclose(Some(onclose.as_ref().unchecked_ref()));
            Ok(Self {
                socket,
                mesh: mesh_cell,
                _send: send,
                _remote: remote,
                _state: state,
                _message: message,
                _onclose: onclose,
            })
        }

        pub fn close(&self) {
            if let Some(mesh) = self.mesh.borrow().as_ref() {
                let _ = mesh_call(mesh, "close", &JsValue::UNDEFINED);
            }
            let _ = self.socket.close();
        }

        pub fn replace_stream(&self, stream: JsValue) {
            if let Some(mesh) = self.mesh.borrow().as_ref() {
                let _ = mesh_call(mesh, "replace", &stream);
            }
        }

        pub fn restore_base_stream(&self) {
            if let Some(mesh) = self.mesh.borrow().as_ref() {
                let _ = mesh_call(mesh, "restore", &JsValue::UNDEFINED);
            }
        }

        pub fn set_remote_volume(&self, volume: f64) {
            set_remote_volume(volume);
        }

        pub fn toggle_fullscreen(&self, element_id: &str) -> bool {
            fullscreen_element(element_id)
        }

        pub fn program_stream(&self) -> JsValue {
            program_stream_from_stage()
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser::RealtimeClient;
#[cfg(target_arch = "wasm32")]
pub use browser::configure_ice;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct RealtimeClient;

#[cfg(not(target_arch = "wasm32"))]
impl RealtimeClient {
    pub fn connect(
        _episode_id: String,
        _local_stream: wasm_bindgen::JsValue,
        _on_state: Rc<dyn Fn(String)>,
    ) -> Result<Self, String> {
        Err("browser WebRTC is only available in WASM".into())
    }
    pub fn close(&self) {}
    pub fn replace_stream(&self, _stream: wasm_bindgen::JsValue) {}
    pub fn restore_base_stream(&self) {}
    pub fn set_remote_volume(&self, _volume: f64) {}
    pub fn toggle_fullscreen(&self, _element_id: &str) -> bool {
        false
    }
    pub fn program_stream(&self) -> wasm_bindgen::JsValue {
        wasm_bindgen::JsValue::NULL
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn configure_ice(_value: &serde_json::Value) {}
