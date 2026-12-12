#![allow(unused_braces, unreachable_code)]

use dioxus::prelude::*;
use dioxus_router::{Link, Outlet, Routable, Router, use_navigator};
use fgl_ui::{Episode, Invitation, QueueEntry};
use gloo_net::http::Request;
use media::{DeviceOption, MediaController};
use realtime::{RealtimeClient, configure_ice};
use recording::LocalRecorder;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

mod media;
mod realtime;
mod recording;

const STYLE: Asset = asset!("/assets/app.css");
const FAVICON: Asset = asset!("/assets/favicon.svg");
const MEDIA_CSS: &str = ".device-check{max-width:900px;display:grid;gap:14px}.device-preview{display:block;width:100%;max-height:480px;aspect-ratio:16/9;object-fit:cover;border:1px solid #3f3f46;border-radius:6px;background:#09090B;transform:scaleX(-1)}.device-grid{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px}.device-grid label{display:grid;gap:6px;color:#d4d4d8}.device-grid select{background:#09090B;border:1px solid #303038;border-radius:5px;color:#fff;padding:10px;width:100%}.meter-row{display:grid;grid-template-columns:auto 1fr auto;align-items:center;gap:10px}.meter{height:10px;background:#27272a;border-radius:999px;overflow:hidden}.meter-fill{height:100%;min-width:2px;background:#22C55E;transition:width .15s ease}.actions{display:flex;flex-wrap:wrap;gap:8px}.button{display:inline-block;background:#F97316;border-radius:5px;color:#111827;font-weight:700;padding:10px 14px;text-decoration:none;text-align:center}@media(max-width:800px){.device-grid{grid-template-columns:1fr}}";

#[derive(Clone, Routable, Debug, PartialEq)]
enum Route {
    #[route("/")]
    Home {},
    #[route("/login")]
    Login {},
    #[layout(AdminLayout)]
    #[route("/admin")]
    Admin {},
    #[route("/admin/episodes")]
    Episodes {},
    #[route("/admin/episodes/:id")]
    EpisodeDetails { id: String },
    #[route("/admin/invitations")]
    Invitations {},
    #[route("/admin/studio/:id")]
    Studio { id: String },
    #[route("/admin/recordings")]
    Recordings {},
    #[route("/admin/settings")]
    Settings {},
    #[end_layout]
    #[route("/join")]
    JoinEntry {},
    #[route("/join/:code")]
    Join { code: String },
    #[route("/ready/:id")]
    Ready { id: String },
    #[route("/waiting/:id")]
    Waiting { id: String },
    #[route("/room/:id")]
    Room { id: String },
    #[route("/:..route")]
    NotFound { route: Vec<String> },
}

fn main() {
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    rsx! {
        document::Title { "Founders Got Latent" }
        document::Link { rel: "icon", href: FAVICON }
        document::Link { rel: "stylesheet", href: STYLE }
        document::Style { "{MEDIA_CSS}" }
        Router::<Route> {}
    }
}

#[component]
fn Home() -> Element {
    rsx! { Login {} }
}

#[component]
fn Login() -> Element {
    let nav = use_navigator();
    let mut token = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let submit = move |_| {
        let nav = nav;
        let value = token.read().clone();
        spawn(async move {
            busy.set(true);
            let result = Request::post("/api/login")
                .header("content-type", "application/json")
                .credentials(web_sys::RequestCredentials::Include)
                .body(serde_json::json!({"token": value}).to_string())
                .unwrap()
                .send()
                .await;
            busy.set(false);
            match result {
                Ok(response) if response.ok() => {
                    nav.push(Route::Admin {});
                }
                Ok(response) => {
                    error.set(Some(format!(
                        "Authentication failed ({})",
                        response.status()
                    )));
                }
                Err(_) => {
                    error.set(Some("Unable to reach the server".into()));
                }
            }
        });
    };
    rsx! {
        main { class: "auth-shell",
            section { class: "auth-card",
                p { class: "eyebrow", "FGL / ADMIN" }
                h1 { "Founders Got Latent" }
                p { class: "muted", "Sign in to the production console." }
                input { r#type: "password", placeholder: "Admin token", value: "{token}", oninput: move |event| token.set(event.value()) }
                button { disabled: busy(), onclick: submit, if busy() { "Signing in…" } else { "Sign in" } }
                if let Some(message) = error() { p { class: "error", "{message}" } }
            }
        }
    }
}

#[component]
fn AdminLayout() -> Element {
    let nav = use_navigator();
    use_effect({
        move || {
            spawn(async move {
                let authenticated = Request::get("/api/session")
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await
                    .is_ok_and(|response| response.ok());
                if !authenticated {
                    nav.replace(Route::Login {});
                }
            });
        }
    });
    let logout = {
        let logout_nav = nav;
        move |_| {
            spawn(async move {
                let _ = Request::post("/api/logout")
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;
                logout_nav.push(Route::Login {});
            });
        }
    };
    let open_studio = {
        let studio_nav = nav;
        move |_| {
            let selected = selected_episode();
            if selected.is_empty() {
                studio_nav.push(Route::Episodes {});
            } else {
                studio_nav.push(Route::Studio { id: selected });
            }
        }
    };
    rsx! {
        div { class: "app-shell",
            aside { class: "sidebar",
                div { class: "brand", "FGL" }
                nav { Link { to: Route::Admin {}, "Overview" } Link { to: Route::Episodes {}, "Episodes" } Link { to: Route::Invitations {}, "Invitations" } button { class: "sidebar-link", onclick: open_studio, "Studio" } Link { to: Route::Recordings {}, "Recordings" } Link { to: Route::Settings {}, "Settings" } }
                button { class: "sidebar-logout", onclick: logout, "Log out" }
            }
            section { class: "page", Outlet::<Route> {} }
        }
    }
}

#[component]
fn Admin() -> Element {
    let episodes = use_resource(|| async {
        Request::get("/api/episodes")
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await
            .ok()?
            .json::<Vec<Episode>>()
            .await
            .ok()
    });
    let current = episodes
        .read()
        .as_ref()
        .and_then(|result| result.as_ref())
        .and_then(|list| list.first())
        .map(|episode| episode.title.clone())
        .unwrap_or_else(|| "No episode selected".into());
    let profile = use_resource(|| async {
        Request::get("/api/profile")
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await
            .ok()?
            .json::<serde_json::Value>()
            .await
            .ok()
    });
    let diagnostics = use_resource(|| async {
        Request::get("/api/diagnostics")
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await
            .ok()?
            .json::<serde_json::Value>()
            .await
            .ok()
    });
    let dashboard = use_resource(|| async {
        let response = Request::get("/api/dashboard")
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await
            .ok()?;
        response.json::<serde_json::Value>().await.ok()
    });
    let host = profile
        .read()
        .as_ref()
        .and_then(|result| result.as_ref())
        .and_then(|value| value["display_name"].as_str())
        .filter(|value| !value.is_empty())
        .unwrap_or("Not configured")
        .to_string();
    let gpu = diagnostics
        .read()
        .as_ref()
        .and_then(|result| result.as_ref())
        .and_then(|value| value["nvidia"].as_bool())
        .map(|available| {
            if available {
                "Available"
            } else {
                "Unavailable"
            }
        })
        .unwrap_or("Checking");
    let ffmpeg = diagnostics
        .read()
        .as_ref()
        .and_then(|result| result.as_ref())
        .and_then(|value| value["ffmpeg"].as_bool())
        .map(|available| {
            if available {
                "Available"
            } else {
                "Unavailable"
            }
        })
        .unwrap_or("Checking");
    let total_episodes = dashboard
        .read()
        .as_ref()
        .and_then(|result| result.as_ref())
        .and_then(|value| value["total_episodes"].as_i64())
        .map(|value| value.to_string())
        .unwrap_or_else(|| "Unavailable".into());
    let waiting = dashboard
        .read()
        .as_ref()
        .and_then(|result| result.as_ref())
        .and_then(|value| {
            Some(format!(
                "{}/{}",
                value["waiting_founders"].as_i64()?,
                value["max_waiting_founders"].as_i64()?
            ))
        })
        .unwrap_or_else(|| "Unavailable".into());
    let connected = dashboard
        .read()
        .as_ref()
        .and_then(|result| result.as_ref())
        .and_then(|value| value["connected_participants"].as_u64())
        .map(|value| value.to_string())
        .unwrap_or_else(|| "Unavailable".into());
    let recording = dashboard
        .read()
        .as_ref()
        .and_then(|result| result.as_ref())
        .and_then(|value| value["recording_episodes"].as_i64())
        .map(|value| if value > 0 { "Recording" } else { "Idle" })
        .unwrap_or("Unavailable");
    rsx! { Page { title: "Overview", subtitle: "Your production system at a glance.",
        div { class: "metrics", Metric { label: "Current episode", value: current } Metric { label: "Total episodes", value: total_episodes } Metric { label: "Waiting founders", value: waiting } Metric { label: "Connected participants", value: connected } Metric { label: "Recording", value: recording.to_string() } Metric { label: "Host", value: host } Metric { label: "GPU", value: gpu.to_string() } Metric { label: "FFmpeg", value: ffmpeg.to_string() } }
        div { class: "panel-grid", Panel { title: "Episode queue", body: "Queue statistics are loaded from SQLite." } Panel { title: "System health", body: "SQLite readiness and media-tool availability are reported by the backend." } }
    } }
}

#[component]
fn Episodes() -> Element {
    let nav = use_navigator();
    let mut title = use_signal(String::new);
    let mut description = use_signal(String::new);
    let mut number = use_signal(|| "1".to_string());
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut refresh = use_signal(|| 0u64);
    let episodes = use_resource(move || {
        let _ = refresh();
        async move { fetch_episodes().await }
    });
    let submit = move |_| {
        let title_value = title.read().trim().to_string();
        let description_value = description.read().clone();
        let number_value = number.read().parse::<i64>().unwrap_or(1);
        if title_value.is_empty() {
            error.set(Some("Episode title is required".into()));
            return;
        }
        busy.set(true);
        error.set(None);
        let nav = nav;
        spawn(async move {
            let result = Request::post("/api/episodes")
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/json")
                .body(serde_json::json!({"number":number_value,"title":title_value,"description":description_value}).to_string()).unwrap()
                .send().await;
            busy.set(false);
            match result {
                Ok(response) if response.ok() => match response.json::<serde_json::Value>().await {
                    Ok(value) => {
                        if let Some(id) = value["episode"]["id"].as_str() {
                            persist_selected_episode(id);
                            refresh += 1;
                            nav.push(Route::EpisodeDetails { id: id.to_string() });
                        } else {
                            error.set(Some(
                                "The server did not return the created episode ID".into(),
                            ));
                        }
                    }
                    Err(_) => error.set(Some("Episode creation returned invalid data".into())),
                },
                Ok(response) => error.set(Some(format!(
                    "Unable to create episode ({})",
                    response.status()
                ))),
                Err(_) => error.set(Some("Unable to reach the server".into())),
            }
        });
    };
    rsx! { Page { title: "Episodes", subtitle: "Create and manage your interview episodes.",
        div { class: "panel form",
            h2 { "Create episode" }
            input { placeholder: "Episode number", value: "{number}", oninput: move |e| number.set(e.value()) }
            input { placeholder: "Episode title", value: "{title}", oninput: move |e| title.set(e.value()) }
            textarea { placeholder: "Description", value: "{description}", oninput: move |e| description.set(e.value()) }
            button { disabled: busy(), onclick: submit, if busy() { "Creating…" } else { "Create episode" } }
            if let Some(message)=error(){ p { class: "error", "{message}" } }
        }
        if episodes.read().is_none() { p { class: "muted", "Loading episodes…" } }
        if let Some(Err(message)) = episodes.read().as_ref() { p { class: "error", "{message}" } }
        if let Some(Ok(items)) = episodes.read().as_ref() {
            if items.is_empty() { section { class: "panel empty-state", h2 { "No episodes yet" }, p { class: "muted", "Create your first episode above." } } }
            if !items.is_empty() { section { class: "panel", h2 { "Episodes" }, div { class: "episode-list", for item in items.iter().cloned() { EpisodeCard { item, on_changed: move |_| refresh += 1 } } } } }
        }
    } }
}

#[component]
fn EpisodeCard(item: Episode, on_changed: EventHandler<()>) -> Element {
    let id = item.id.clone();
    let edit_id = id.clone();
    let edit_click = id.clone();
    let studio_id = id.clone();
    let studio_click = id.clone();
    let participants_click = id.clone();
    let invitations_click = id.clone();
    let recordings_click = id.clone();
    let archive_id = id.clone();
    let delete_id = id.clone();
    let archive_changed = on_changed;
    let delete_changed = on_changed;
    let archive = move |_| {
        let id = archive_id.clone();
        if web_sys::window().is_some_and(|window| {
            window
                .confirm_with_message("Archive this episode?")
                .unwrap_or(false)
        }) {
            let on_changed = archive_changed;
            spawn(async move {
                if Request::post(&format!("/api/episodes/{id}/archive"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await
                    .is_ok_and(|response| response.ok())
                {
                    on_changed.call(());
                }
            });
        }
    };
    let remove = move |_| {
        let id = delete_id.clone();
        if web_sys::window().is_some_and(|window| {
            window
                .confirm_with_message("Delete this episode permanently? This cannot be undone.")
                .unwrap_or(false)
        }) {
            let on_changed = delete_changed;
            spawn(async move {
                if Request::delete(&format!("/api/episodes/{id}"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await
                    .is_ok_and(|response| response.ok())
                {
                    on_changed.call(());
                }
            });
        }
    };
    rsx! { article { class: "episode-card", h3 { "Episode {item.number}: {item.title}" }, p { class: "muted", "{item.state}" }, p { "{item.description}" }, div { class: "actions", Link { to: Route::EpisodeDetails { id: edit_id }, onclick: move |_| persist_selected_episode(&edit_click), "Edit episode" } Link { to: Route::Studio { id: studio_id }, onclick: move |_| persist_selected_episode(&studio_click), "Open studio" } Link { to: Route::Invitations {}, onclick: move |_| persist_selected_episode(&participants_click), "Manage participants" } Link { to: Route::Invitations {}, onclick: move |_| persist_selected_episode(&invitations_click), "Manage invitations" } Link { to: Route::Recordings {}, onclick: move |_| persist_selected_episode(&recordings_click), "View recordings" } button { onclick: archive, "Archive" } button { onclick: remove, "Delete" } } } }
}

#[component]
fn Invitations() -> Element {
    let episodes = use_resource(|| async { fetch_episodes().await });
    let mut selected = use_signal(selected_episode);
    let invitations = use_resource(move || {
        let id = selected.read().clone();
        async move { fetch_invitations(&id).await }
    });
    let settings = use_resource(|| async {
        Request::get("/api/settings")
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await
            .ok()?
            .json::<serde_json::Value>()
            .await
            .ok()
    });
    let mut mode = use_signal(|| "public".to_string());
    use_effect(move || {
        if let Some(value) = settings
            .read()
            .as_ref()
            .and_then(|value| value.as_ref())
            .and_then(|value| value["values"]["invitation_url_mode"].as_str())
        {
            mode.set(value.to_string());
        }
    });
    let lan_url = settings
        .read()
        .as_ref()
        .and_then(|value| value.as_ref())
        .and_then(|value| value["lan_url"].as_str())
        .unwrap_or("http://localhost:7777")
        .to_string();
    rsx! { Page { title: "Invitations", subtitle: "Guest and founder slots for the selected episode.",
        label { "Episode " select { value: "{selected}", onchange: move |e| { selected.set(e.value()); persist_selected_episode(&e.value()); }, option { value: "", "Select an episode" } if let Some(Ok(items)) = episodes.read().as_ref() { for item in items { option { value: "{item.id}", "Episode {item.number}: {item.title}" } } } } }
        div { class: "panel form", label { "Invitation URL mode" } select { value: "{mode}", onchange: move |e| { let next = e.value(); mode.set(next.clone()); spawn(async move { let _ = Request::put("/api/settings").credentials(web_sys::RequestCredentials::Include).header("content-type", "application/json").body(serde_json::json!({"invitation_url_mode":next}).to_string()).unwrap().send().await; }); }, option { value: "public", "Public" } option { value: "lan", "LAN" } option { value: "local", "Local" } } p { class: "muted", "Local links only work on the computer hosting FGL. Remote participants need a reachable LAN or public address." } }
        if invitations.read().is_none() { p { class: "muted", "Loading invitations…" } }
        if let Some(Err(message)) = invitations.read().as_ref() { p { class: "error", "{message}" } }
        if let Some(Ok(items)) = invitations.read().as_ref() { if items.is_empty() { p { class: "muted", "No invitations for this episode." } } if !items.is_empty() { section { class: "panel", h2 { "Participant slots ({items.len()})" }, for item in items.iter().cloned() { InvitationEditor { item, mode: mode(), lan_url: lan_url.clone() } } } } }
    } }
}

#[component]
fn InvitationEditor(item: Invitation, mode: String, lan_url: String) -> Element {
    let mut value = use_signal(|| item.clone());
    let current = value.read().clone();
    let link = invitation_url(&current.code, &mode, &lan_url);
    let invitation_id = current.id.clone().unwrap_or_default();
    let code = current.code.clone();
    let picture_action = format!("/api/invitations/{invitation_id}/picture");
    let save_id = invitation_id.clone();
    let regenerate_id = invitation_id.clone();
    let revoke_id = invitation_id.clone();
    return rsx! { div { class: "invitation-row", h3 { "{current.slot_label}" }, p { class: "muted", "{current.kind} · {current.designation} · {current.company} · uses {current.uses}" }, input { placeholder: "Participant name", value: "{current.slot_label}", oninput: move |e| value.write().slot_label = e.value() }, input { placeholder: "Professional designation", value: "{current.designation}", oninput: move |e| value.write().designation = e.value() }, input { placeholder: "Company or startup", value: "{current.company}", oninput: move |e| value.write().company = e.value() }, input { placeholder: "Project name", value: "{current.project_name}", oninput: move |e| value.write().project_name = e.value() }, textarea { placeholder: "Biography", value: "{current.biography}", oninput: move |e| value.write().biography = e.value() }, p { class: "mono", "{link}" }, div { class: "actions", button { onclick: move |_| copy_text(code.clone()), "Copy code" }, button { onclick: move |_| copy_text(link.clone()), "Copy URL" }, button { onclick: move |_| { let item = value.read().clone(); let id = save_id.clone(); spawn(async move { let _ = Request::put(&format!("/api/invitations/{id}")).credentials(web_sys::RequestCredentials::Include).header("content-type","application/json").body(serde_json::json!({"name":item.slot_label,"designation":item.designation,"company":item.company,"project_name":item.project_name,"biography":item.biography}).to_string()).unwrap().send().await; }); }, "Save participant" }, form { method: "post", action: picture_action, enctype: "multipart/form-data", input { r#type: "file", name: "file", accept: "image/jpeg,image/png,image/webp" }, button { r#type: "submit", "Upload picture" } }, button { onclick: move |_| { let id = regenerate_id.clone(); spawn(async move { let _ = Request::post(&format!("/api/invitations/{id}/regenerate")).credentials(web_sys::RequestCredentials::Include).send().await; }); }, "Regenerate" }, button { onclick: move |_| { let id = revoke_id.clone(); spawn(async move { let _ = Request::post(&format!("/api/invitations/{id}/revoke")).credentials(web_sys::RequestCredentials::Include).send().await; }); }, "Revoke" } } } };
}

#[component]
fn EpisodeDetails(id: String) -> Element {
    let episode_id = id.clone();
    let episode = use_resource(move || {
        let id = episode_id.clone();
        async move { fetch_episode(&id).await }
    });
    let invitations = use_resource(move || {
        let id = id.clone();
        async move { fetch_invitations(&id).await }
    });
    rsx! { Page { title: "Episode details", subtitle: "Review participants, invitations and studio controls.",
        if episode.read().is_none() { p { class: "muted", "Loading episode…" } }
        if let Some(Err(message)) = episode.read().as_ref() { p { class: "error", "{message}" } }
        if let Some(Ok(item)) = episode.read().as_ref() { EpisodeEditor { item: item.clone() } }
        if invitations.read().is_none() { p { class: "muted", "Loading participant slots…" } }
        if let Some(Err(message)) = invitations.read().as_ref() { p { class: "error", "{message}" } }
        if let Some(Ok(items)) = invitations.read().as_ref() { section { class: "panel", h2 { "Participant slots ({items.len()})" }, for item in items { div { class: "status-row", span { "{item.slot_label}" }, span { class: "muted", "{item.kind} · {item.designation} · {item.company}" } } } } }
    } }
}

#[component]
fn EpisodeEditor(item: Episode) -> Element {
    let nav = use_navigator();
    let mut title = use_signal(|| item.title.clone());
    let mut number = use_signal(|| item.number.to_string());
    let mut description = use_signal(|| item.description.clone());
    let mut scheduled_at = use_signal(|| item.scheduled_at.clone().unwrap_or_default());
    let mut status = use_signal(|| None::<String>);
    let save_id = item.id.to_string();
    let state_id = item.id.to_string();
    let archive_id = item.id.to_string();
    let delete_id = item.id.to_string();
    let save = move |_| {
        let id = save_id.clone();
        let body = serde_json::json!({"number":number.read().parse::<i64>().unwrap_or(0),"title":title.read().clone(),"description":description.read().clone(),"scheduled_at":if scheduled_at.read().is_empty(){serde_json::Value::Null}else{serde_json::Value::String(scheduled_at.read().clone())}}).to_string();
        spawn(async move {
            let response = Request::put(&format!("/api/episodes/{id}"))
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/json")
                .body(body)
                .unwrap()
                .send()
                .await;
            status.set(Some(if response.is_ok_and(|r| r.ok()) {
                "Episode saved".into()
            } else {
                "Unable to save episode".into()
            }));
        });
    };
    let change_state = move |event: Event<FormData>| {
        let id = state_id.clone();
        let next = event.value();
        spawn(async move {
            let _ = Request::post(&format!("/api/episodes/{id}/state"))
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/json")
                .body(serde_json::json!({"state":next}).to_string())
                .unwrap()
                .send()
                .await;
        });
    };
    let archive = move |_| {
        let id = archive_id.clone();
        if web_sys::window().is_some_and(|window| {
            window
                .confirm_with_message("Archive this episode?")
                .unwrap_or(false)
        }) {
            spawn(async move {
                let _ = Request::post(&format!("/api/episodes/{id}/archive"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;
            });
        }
    };
    let remove = move |_| {
        let id = delete_id.clone();
        let nav = nav;
        if web_sys::window().is_some_and(|window| {
            window
                .confirm_with_message("Delete this episode permanently?")
                .unwrap_or(false)
        }) {
            spawn(async move {
                if Request::delete(&format!("/api/episodes/{id}"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await
                    .is_ok_and(|r| r.ok())
                {
                    nav.push(Route::Episodes {});
                }
            });
        }
    };
    rsx! { section { class: "panel form", h2 { "Episode {item.number}: {item.title}" }, input { placeholder: "Episode number", value: "{number}", oninput: move |e| number.set(e.value()) }, input { placeholder: "Episode title", value: "{title}", oninput: move |e| title.set(e.value()) }, textarea { placeholder: "Description", value: "{description}", oninput: move |e| description.set(e.value()) }, input { r#type: "datetime-local", value: "{scheduled_at}", oninput: move |e| scheduled_at.set(e.value()) }, button { onclick: save, "Save episode" }, if let Some(message)=status(){ p { class: "status", "{message}" } } }
        section { class: "panel", p { class: "muted", "Current state: {item.state}" }, label { "Episode status " select { value: "{item.state}", onchange: change_state, option { value: "DRAFT", "Draft" } option { value: "SCHEDULED", "Scheduled" } option { value: "READY", "Ready" } option { value: "LIVE", "Live" } option { value: "RECORDING", "Recording" } option { value: "PROCESSING", "Processing" } option { value: "COMPLETED", "Completed" } option { value: "ARCHIVED", "Archived" } } } div { class: "actions", Link { to: Route::Studio { id: item.id.clone() }, "Open studio" } Link { to: Route::Invitations {}, "Manage participants" } Link { to: Route::Invitations {}, "Manage invitations" } Link { to: Route::Recordings {}, "View recordings" } button { onclick: archive, "Archive" } button { onclick: remove, "Delete" } } }
    }
}

#[component]
fn Studio(id: String) -> Element {
    let mut layout = use_signal(|| "discussion".to_owned());
    let episode = use_resource({
        let id = id.clone();
        move || {
            let id = id.clone();
            async move { fetch_episode(&id).await }
        }
    });
    let invitations = use_resource({
        let id = id.clone();
        move || {
            let id = id.clone();
            async move { fetch_invitations(&id).await }
        }
    });
    let profile = use_resource(|| async {
        let response = Request::get("/api/profile")
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await
            .map_err(|_| "Unable to load host profile".to_owned())?;
        if !response.ok() {
            return Err(format!(
                "Host profile request failed ({})",
                response.status()
            ));
        }
        response
            .json::<serde_json::Value>()
            .await
            .map_err(|_| "Invalid host profile response".to_owned())
    });
    let host_name = profile
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .and_then(|value| {
            value["display_name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .or_else(|| value["full_name"].as_str())
        })
        .unwrap_or("Host")
        .to_owned();
    let participant_names = invitations
        .read()
        .as_ref()
        .and_then(|value| value.as_ref().ok())
        .map(|items| {
            items
                .iter()
                .filter(|item| item.uses > 0)
                .map(|item| {
                    let designation = if item.designation.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", item.designation)
                    };
                    format!("{}{}", item.slot_label, designation)
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let id_for_exit = id.clone();
    rsx! {
        Page { title: "Production studio", subtitle: "Private host control room · Episode {id}",
            if episode.read().is_none() { p { class: "muted", "Loading episode configuration…" } }
            if let Some(Err(error)) = episode.read().as_ref() { p { class: "error", "{error}" } }
            section { class: "studio-toolbar panel",
                div { class: "studio-toolbar-copy", p { class: "eyebrow", "FGL / LIVE CONTROL" }, h2 { "{host_name} is on air" }, p { class: "muted", if let Some(Ok(item)) = episode.read().as_ref() { "Episode {item.number}: {item.title}" } else { "Episode configuration unavailable" } } }
                div { class: "actions", label { class: "compact-field", "Layout" select { value: "{layout}", onchange: move |event| layout.set(event.value()), option { value: "discussion", "Discussion" } option { value: "screen-share", "Screen share" } option { value: "focused-speaker", "Focused speaker" } } } Link { to: Route::EpisodeDetails { id: id_for_exit }, class: "button secondary", "Exit studio" } }
            }
            RealtimePanel { episode_id: id.clone(), layout: layout(), host_name: host_name.clone(), participant_names: participant_names.clone() }
            RecordingControls { episode_id: id.clone() }
            div { class: "studio-bottom-grid",
                QueuePanel { episode_id: id.clone() }
                section { class: "panel studio-roster", h2 { "Participant roster" }, p { class: "muted", "Only admitted participants receive private studio media." }, div { class: "roster-list", div { class: "roster-item host-accent", strong { "{host_name}" }, span { "Host · authenticated" } } if participant_names.is_empty() { p { class: "muted", "No guest or founder has redeemed an invitation yet." } } for name in participant_names { div { class: "roster-item", strong { "{name}" }, span { "Invitation redeemed · connection is reported in the live panel" } } } } }
            }
        }
    }
}

#[component]
fn RecordingControls(episode_id: String) -> Element {
    let mut refresh = use_signal(|| 0_u64);
    let mut message = use_signal(|| None::<String>);
    let status = use_resource({
        let episode_id = episode_id.clone();
        move || {
            let episode_id = episode_id.clone();
            let _ = refresh();
            async move { fetch_active_recording(&episode_id).await }
        }
    });
    let action = |path: &'static str| {
        let episode_id = episode_id.clone();
        move |_| {
            let episode_id = episode_id.clone();
            spawn(async move {
                let result =
                    Request::post(&format!("/api/episodes/{episode_id}/recordings/{path}"))
                        .credentials(web_sys::RequestCredentials::Include)
                        .send()
                        .await;
                if result.is_ok_and(|response| response.ok()) {
                    message.set(Some(format!("Recording {path} requested")));
                    refresh.set(refresh() + 1);
                } else {
                    message.set(Some(format!("Unable to {path} recording")));
                }
            });
        }
    };
    let session_action = |path: &'static str| {
        let episode_id = episode_id.clone();
        move |_| {
            let episode_id = episode_id.clone();
            let status_value = status
                .read()
                .as_ref()
                .and_then(|value| value.as_ref().ok())
                .and_then(|value| value.as_ref())
                .and_then(|value| value["id"].as_str())
                .map(str::to_owned);
            spawn(async move {
                let Some(session_id) = status_value else {
                    return;
                };
                let result = Request::post(&format!("/api/recordings/{session_id}/{path}"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;
                message.set(Some(if result.is_ok_and(|response| response.ok()) {
                    format!("Recording {path} requested")
                } else {
                    format!("Unable to {path} recording")
                }));
                refresh.set(refresh() + 1);
                let _ = episode_id;
            });
        }
    };
    rsx! { section { class: "panel recording-controls", h2 { "Recording" }, if status.read().is_none() { p { class: "muted", "Checking recording session…" } } if let Some(Err(error)) = status.read().as_ref() { p { class: "error", "{error}" } } if let Some(Ok(None)) = status.read().as_ref() { p { class: "muted", "No recording is active. Starting creates a durable session before browser chunks are accepted." } button { onclick: action("start"), "Start recording" } } if let Some(Ok(Some(value))) = status.read().as_ref() { p { class: "status", "State: {value[\"state\"]} · Duration: {value[\"duration_ms\"]} ms · Uploaded: {value[\"uploaded_bytes\"]} bytes · Missing chunks: {value[\"missing_chunks\"]}" } div { class: "actions", button { disabled: value["state"] != "RECORDING", onclick: session_action("pause"), "Pause" } button { disabled: value["state"] != "PAUSED", onclick: session_action("resume"), "Resume" } button { disabled: value["state"] != "RECORDING" && value["state"] != "PAUSED", onclick: session_action("stop"), "Stop and validate" } } p { class: "muted", "Chunks are uploaded independently and retained on the server with sequence and checksum metadata. Finalization requires FFmpeg and ffprobe." } } if let Some(value)=message(){p{class:"status","{value}"}} } }
}

#[component]
fn QueuePanel(episode_id: String) -> Element {
    let mut refresh = use_signal(|| 0_u64);
    let queue = use_resource({
        let episode_id = episode_id.clone();
        move || {
            let episode_id = episode_id.clone();
            let _ = refresh();
            async move { fetch_queue(&episode_id).await }
        }
    });
    let mut announcement = use_signal(String::new);
    let next = {
        let episode_id = episode_id.clone();
        move |_| {
            let episode_id = episode_id.clone();
            spawn(async move {
                if let Ok(items) = fetch_queue(&episode_id).await
                    && let Some(entry) = items.into_iter().find(|entry| entry.state == "READY")
                {
                    let _ = transition_queue_request(&episode_id, &entry.id, "ON_STAGE").await;
                    refresh.set(refresh() + 1);
                }
            });
        }
    };
    let randomize = {
        let episode_id = episode_id.clone();
        move |_| {
            let episode_id = episode_id.clone();
            spawn(async move {
                let _ = Request::post(&format!("/api/episodes/{episode_id}/queue/randomize"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;
                refresh.set(refresh() + 1);
            });
        }
    };
    let announce = {
        let episode_id = episode_id.clone();
        move |_| {
            let episode_id = episode_id.clone();
            let message = announcement.read().clone();
            spawn(async move {
                let _ = Request::post(&format!("/api/episodes/{episode_id}/queue/announce"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .header("content-type", "application/json")
                    .body(serde_json::json!({"message":message}).to_string())
                    .unwrap()
                    .send()
                    .await;
            });
        }
    };
    rsx! { section { class: "panel queue-panel", h2 { "Founder queue" }, div { class: "actions", button { onclick: next, "Admit next ready founder" }, button { onclick: randomize, "Randomize waiting queue" } } div { class: "actions", input { placeholder: "Announcement to waiting founders", value: "{announcement}", oninput: move |event| announcement.set(event.value()) }, button { onclick: announce, "Send announcement" } } if queue.read().is_none() { p { class: "muted", "Loading queue…" } } if let Some(Err(error)) = queue.read().as_ref() { p { class: "error", "{error}" } } if let Some(Ok(items)) = queue.read().as_ref() { if items.is_empty() { p { class: "muted", "No founders are waiting." } } for (index, entry) in items.iter().enumerate() { QueueRow { entry: entry.clone(), index: index as i64, items: items.clone(), episode_id: episode_id.clone(), on_change: refresh } } } } }
}

#[component]
fn QueueRow(
    entry: QueueEntry,
    index: i64,
    items: Vec<QueueEntry>,
    episode_id: String,
    on_change: Signal<u64>,
) -> Element {
    let state = entry.state.clone();
    let move_up = {
        let episode_id = episode_id.clone();
        let items = items.clone();
        move |_| {
            let mut ids = items.iter().map(|item| item.id.clone()).collect::<Vec<_>>();
            if index > 0 {
                ids.swap(index as usize, index as usize - 1);
            }
            let episode_id = episode_id.clone();
            spawn(async move {
                let _ = reorder_queue_request(&episode_id, ids).await;
                on_change.set(on_change() + 1);
            });
        }
    };
    let move_down = {
        let episode_id = episode_id.clone();
        let items = items.clone();
        move |_| {
            let mut ids = items.iter().map(|item| item.id.clone()).collect::<Vec<_>>();
            if (index as usize) + 1 < ids.len() {
                ids.swap(index as usize, index as usize + 1);
            }
            let episode_id = episode_id.clone();
            spawn(async move {
                let _ = reorder_queue_request(&episode_id, ids).await;
                on_change.set(on_change() + 1);
            });
        }
    };
    let transition = |target: &'static str| {
        let episode_id = episode_id.clone();
        let entry_id = entry.id.clone();
        move |_| {
            let episode_id = episode_id.clone();
            let entry_id = entry_id.clone();
            let mut on_change = on_change;
            spawn(async move {
                let _ = transition_queue_request(&episode_id, &entry_id, target).await;
                on_change.set(on_change() + 1);
            });
        }
    };
    rsx! { article { class: "queue-row", div { h3 { "{entry.name}" } p { class: "muted", "{entry.startup} · {entry.project} · position {entry.position + 1} · {entry.state}" } }, div { class: "actions", if state == "WAITING" { button { onclick: transition("INVITED"), "Admit" } } if state == "READY" { button { onclick: transition("ON_STAGE"), "Put on stage" } } if state == "ON_STAGE" || state == "PRESENTING" { button { onclick: transition("COMPLETED"), "Mark completed" } button { onclick: transition("WAITING"), "Return to waiting" } } if state == "COMPLETED" { button { onclick: transition("RECALL_REQUESTED"), "Recall" } } if state != "COMPLETED" && state != "PRESENTING" { button { onclick: transition("DECLINED"), "Remove" } } button { onclick: move_up, "↑" } button { onclick: move_down, "↓" } } } }
}
#[component]
fn Recordings() -> Element {
    let episode_id = selected_episode();
    let mut selected_recording = use_signal(String::new);
    let recordings = use_resource({
        let episode_id = episode_id.clone();
        move || {
            let episode_id = episode_id.clone();
            async move { fetch_recording_sessions(&episode_id).await }
        }
    });
    let jobs = use_resource({
        let episode_id = episode_id.clone();
        move || {
            let episode_id = episode_id.clone();
            async move { fetch_processing_jobs(&episode_id).await }
        }
    });
    let models = use_resource(|| async {
        let id = selected_episode();
        fetch_processing_models(&id).await
    });
    rsx! { Page { title: "Recordings & processing", subtitle: "Original recordings remain unchanged. Local AI jobs report real availability and progress.",
        if episode_id.is_empty() { section { class: "panel empty-state", h2 { "Select an episode first" }, p { class: "muted", "Choose an episode from the Episodes page before inspecting processing jobs." } } }
        else {
            section { class: "panel", h2 { "Recorded sessions" },
                if recordings.read().is_none() { p { class: "muted", "Loading recording sessions…" } }
                if let Some(Err(error)) = recordings.read().as_ref() { p { class: "error", "{error}" } }
                if let Some(Ok(items)) = recordings.read().as_ref() {
                    if items.as_array().is_none_or(Vec::is_empty) { p { class: "muted", "No durable recording sessions exist for this episode." } }
                    for item in items.as_array().cloned().unwrap_or_default() { article { class: "queue-row", div { h3 { "Session {item[\"id\"]}" }, p { class: "muted", "{item[\"state\"]} · {item[\"duration_ms\"]} ms · {item[\"uploaded_bytes\"]} bytes · {item[\"recovery_status\"]}" } }, button { onclick: { let id = item["id"].as_str().unwrap_or_default().to_owned(); move |_| selected_recording.set(id.clone()) }, "Open editor" } } }
                }
            }
            if !selected_recording.read().is_empty() { EditingPanel { recording_id: selected_recording.read().clone() } }
            section { class: "panel", h2 { "Local model availability" },
                if models.read().is_none() { p { class: "muted", "Checking installed models and runtimes…" } }
                if let Some(Err(error)) = models.read().as_ref() { p { class: "error", "{error}" } }
                if let Some(Ok(value)) = models.read().as_ref() { p { class: "muted", "Whisper model: {value[\"whisper_model\"]} · executable: {value[\"whisper_executable\"]} · audio model: {value[\"audio_model\"]} · VAD: {value[\"vad_model\"]}" } p { class: "muted", "{value[\"note\"]}" } }
            }
            section { class: "panel", h2 { "Processing jobs" },
                if jobs.read().is_none() { p { class: "muted", "Loading processing jobs…" } }
                if let Some(Err(error)) = jobs.read().as_ref() { p { class: "error", "{error}" } }
                if let Some(Ok(items)) = jobs.read().as_ref() {
                    if items.as_array().is_none_or(Vec::is_empty) { p { class: "muted", "No local processing jobs have been queued." } }
                    for item in items.as_array().cloned().unwrap_or_default() { ProcessingJobRow { item } }
                }
            }
        }
    } }
}

#[component]
fn ProcessingJobRow(item: serde_json::Value) -> Element {
    let id = item["id"].as_str().unwrap_or_default().to_owned();
    let state = item["state"].as_str().unwrap_or("UNKNOWN").to_owned();
    let cancel_id = id.clone();
    let cancel = move |_| {
        let cancel_id = cancel_id.clone();
        spawn(async move {
            let _ = cancel_processing_job(&cancel_id).await;
        });
    };
    rsx! { article { class: "queue-row", div { h3 { "{item[\"kind\"]}" }, p { class: "muted", "{state} · resource {item[\"resource\"]} · attempt {item[\"attempts\"]}" }, progress { max: "1", value: "{item[\"progress\"]}" } if let Some(error) = item["error"].as_str() { p { class: "error", "{error}" } } }, div { class: "actions", if state == "PENDING" || state == "RUNNING" { button { class: "secondary", onclick: cancel, "Cancel job" } } } } }
}

/*
/*
#[component]
fn EditingPanel(recording_id: String) -> Element {
    let mut project = use_signal(|| None::<Result<serde_json::Value, String>>);
    let mut timeline = use_signal(|| serde_json::json!({}));
    let mut transition_ms = use_signal(|| 300_i64);
    let mut playhead = use_signal(|| 0_i64);
    let mut status = use_signal(|| None::<String>);
    let load = {
        let recording_id = recording_id.clone();
        move || {
            let recording_id = recording_id.clone();
            spawn(async move {
                project.set(Some(fetch_editing_project(&recording_id).await));
                if let Some(Ok(value)) = project.read().as_ref() {
                    timeline.set(value["timeline"].clone());
                    transition_ms.set(value["timeline"]["transition_ms"].as_i64().unwrap_or(300));
                }
            });
        }
    };
    use_effect({ let load = load.clone(); move || load() });
    let save = {
        let project = project;
        let timeline = timeline.clone();
        let transition_ms = transition_ms.clone();
        let mut status = status;
        move |_| {
            let Some(Ok(value)) = project.read().as_ref() else { return; };
            let project_id = value["id"].as_str().unwrap_or_default().to_owned();
            let mut document = timeline.read().clone();
            document["transition_ms"] = serde_json::json!(transition_ms());
            timeline.set(document.clone());
            spawn(async move {
                match save_editing_project_request(&project_id, document).await {
                    Ok(_) => status.set(Some("Editing project saved as a new version".into())),
                    Err(error) => status.set(Some(error)),
                }
            });
        }
    };
    let action = |name: &'static str| {
        let project = project.clone(); let recording_id = recording_id.clone(); let mut status = status;
        move |_| { let project = project.clone(); let recording_id = recording_id.clone(); spawn(async move { let result = match name { "auto" => generate_auto_edit_request(&recording_id).await, "undo" | "redo" => { let id = project.read().as_ref().and_then(|v| v.as_ref().ok()).and_then(|v| v["id"].as_str()).unwrap_or_default().to_owned(); move_edit_request(&id, name).await }, _ => Ok(()) }; status.set(Some(result.map(|_| format!("{name} applied")).unwrap_or_else(|error| error))); project.set(Some(fetch_editing_project(&recording_id).await)); }); }
    };
    let toggle_track = |index: usize| {
        let mut document = timeline.read().clone();
        if let Some(track) = document["tracks"].as_array_mut().and_then(|tracks| tracks.get_mut(index)) { let visible = track["visible"].as_bool().unwrap_or(true); track["visible"] = serde_json::json!(!visible); }
        timeline.set(document);
    };
    rsx! { section { class: "panel editor-panel", h2 { "Non-destructive editor" }, p { class: "muted", "Recording {recording_id}. Raw tracks are read-only; edits are stored as versioned timeline instructions." },
        if project.read().is_none() { p { class: "muted", "Loading editing project…" } }
        if let Some(Err(_)) = project.read().as_ref() { button { onclick: move |_| { let recording_id = recording_id.clone(); spawn(async move { let _ = create_editing_project_request(&recording_id).await; }); }, "Create editing project" } }
        if let Some(Ok(value)) = project.read().as_ref() { div { class: "editor-toolbar", button { onclick: action("auto"), "Generate automatic edit" } button { onclick: action("undo"), "Undo" } button { onclick: action("redo"), "Redo" } button { onclick: save, "Save version" } label { "Transition " input { r#type: "range", min: "250", max: "350", value: "{transition_ms}", oninput: move |event| transition_ms.set(event.value().parse().unwrap_or(300)) } span { class: "mono", "{transition_ms} ms" } } } div { class: "editor-preview", div { class: "preview-placeholder", h3 { "Preview at {playhead} ms" }, p { class: "muted", "Preview follows the deterministic layout and caption events below." } } input { r#type: "range", min: "0", max: "3600000", value: "{playhead}", oninput: move |event| playhead.set(event.value().parse().unwrap_or(0)) } } div { class: "editor-tracks", h3 { "Tracks" }, for (index, track) in timeline.read()["tracks"].as_array().cloned().unwrap_or_default().iter().enumerate() { div { class: "queue-row", span { class: "mono", "{track[\"track_id\"]}" }, span { "visible: {track[\"visible\"]} · volume: {track[\"volume\"]}" }, button { onclick: move |_| toggle_track(index), "Toggle visibility" } } } } p { class: "muted", "Events: {value[\"timeline\"][\"events\"].as_array().map_or(0, Vec::len)} · captions: {value[\"timeline\"][\"captions\"].as_array().map_or(0, Vec::len)} · review markers: {value[\"timeline\"][\"censorship\"].as_array().map_or(0, Vec::len)}" } }
        }
        if let Some(message) = status() { p { class: "status", "{message}" } }
    } }
}
}
*/

#[component]
fn EditingPanel(recording_id: String) -> Element {
    let mut status = use_signal(|| None::<String>);
    let mut transition = use_signal(|| 300_i64);
    let mut playhead = use_signal(|| 0_i64);
    let project = use_resource({
        let recording_id = recording_id.clone();
        move || { let recording_id = recording_id.clone(); async move { fetch_editing_project(&recording_id).await } }
    });
    let mut transition_ms = use_signal(|| 300_i64);
    let mut playhead = use_signal(|| 0_i64);
    let project = use_resource({
        let recording_id = recording_id.clone();
        move || {
            let recording_id = recording_id.clone();
            async move { fetch_editing_project(&recording_id).await }
        }
    });
    let create = {
        let recording_id = recording_id.clone();
        move |_| { let recording_id = recording_id.clone(); spawn(async move { status.set(Some(create_editing_project_request(&recording_id).await.unwrap_or_else(|error| error))); }); }
    };
    let save = {
        let project = project;
        let mut status = status;
        move |_| {
            let Some(Ok(value)) = project.read().as_ref() else { return; };
            let id = value["id"].as_str().unwrap_or_default().to_owned();
            let mut timeline = value["timeline"].clone();
            timeline["transition_ms"] = serde_json::json!(transition_ms());
            spawn(async move { status.set(Some(save_editing_project_request(&id, timeline).await.unwrap_or_else(|error| error))); });
        }
    };
    let action = |kind: &'static str| {
        let project = project.clone(); let recording_id = recording_id.clone(); let mut status = status;
        move |_| { let id = project.read().as_ref().and_then(|value| value.as_ref().ok()).and_then(|value| value["id"].as_str()).unwrap_or_default().to_owned(); let recording_id = recording_id.clone(); spawn(async move { let result = if kind == "auto" { generate_auto_edit_request(&recording_id).await } else { move_edit_request(&id, kind).await }; status.set(Some(result.unwrap_or_else(|error| error))); }); }
    };
    rsx! { section { class: "panel editor-panel", h2 { "Non-destructive editor" }, p { class: "muted", "Recording {recording_id}. Raw tracks remain unchanged." },
        if project.read().is_none() { p { class: "muted", "Loading editing project…" } }
        if let Some(Err(_)) = project.read().as_ref() { button { onclick: create, "Create editing project" } }
        if let Some(Ok(value)) = project.read().as_ref() { div { class: "editor-toolbar", button { onclick: action("auto"), "Generate automatic edit" }, button { onclick: action("undo"), "Undo" }, button { onclick: action("redo"), "Redo" }, button { onclick: save, "Save version" }, label { "Transition " input { r#type: "range", min: "250", max: "350", value: "{transition_ms}", oninput: move |event| transition_ms.set(event.value().parse().unwrap_or(300)) } span { class: "mono", "{transition_ms} ms" } } }, div { class: "editor-preview", h3 { "Preview at {playhead} ms" }, input { r#type: "range", min: "0", max: "3600000", value: "{playhead}", oninput: move |event| playhead.set(event.value().parse().unwrap_or(0)) } }, p { class: "muted", "Events: {value[\"timeline\"][\"events\"].as_array().map_or(0, Vec::len)} · captions: {value[\"timeline\"][\"captions\"].as_array().map_or(0, Vec::len)} · review markers: {value[\"timeline\"][\"censorship\"].as_array().map_or(0, Vec::len)}" } } }
        if let Some(message) = status() { p { class: "status", "{message}" } }
    } }
}

}
*/

#[component]
fn EditingPanel(recording_id: String) -> Element {
    let mut status = use_signal(|| None::<String>);
    let mut transition = use_signal(|| 300_i64);
    let mut playhead = use_signal(|| 0_i64);
    let project = use_resource({
        let recording_id = recording_id.clone();
        move || {
            let recording_id = recording_id.clone();
            async move { fetch_editing_project(&recording_id).await }
        }
    });
    let create = {
        let recording_id = recording_id.clone();
        move |_| {
            let recording_id = recording_id.clone();
            spawn(async move {
                status.set(Some(
                    create_editing_project_request(&recording_id)
                        .await
                        .map(|_| "Editing project created".to_owned())
                        .unwrap_or_else(|error| error),
                ));
            });
        }
    };
    let edit_action = |kind: &'static str| {
        let recording_id = recording_id.clone();
        let mut status = status;
        move |_| {
            let recording_id = recording_id.clone();
            spawn(async move {
                let result = if kind == "auto" {
                    generate_auto_edit_request(&recording_id).await
                } else {
                    let id = project
                        .read()
                        .as_ref()
                        .and_then(|value| value.as_ref().ok())
                        .and_then(|value| value["id"].as_str())
                        .unwrap_or_default()
                        .to_owned();
                    move_edit_request(&id, kind).await
                };
                status.set(Some(
                    result
                        .map(|_| format!("{kind} applied"))
                        .unwrap_or_else(|error| error),
                ));
            });
        }
    };
    let save = {
        let mut status = status;
        move |_| {
            let Some(value) = project
                .read()
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .cloned()
            else {
                return;
            };
            let id = value["id"].as_str().unwrap_or_default().to_owned();
            let mut timeline = value["timeline"].clone();
            timeline["transition_ms"] = serde_json::json!(transition());
            spawn(async move {
                status.set(Some(
                    save_editing_project_request(&id, timeline)
                        .await
                        .map(|_| "Timeline version saved".into())
                        .unwrap_or_else(|error| error),
                ));
            });
        }
    };
    let render = {
        let mut status = status;
        move |_| {
            let id = project
                .read()
                .as_ref()
                .and_then(|value| value.as_ref().ok())
                .and_then(|value| value["id"].as_str())
                .unwrap_or_default()
                .to_owned();
            spawn(async move {
                status.set(Some(
                    start_render_request(&id)
                        .await
                        .map(|job| format!("Render queued: {job}"))
                        .unwrap_or_else(|error| error),
                ));
            });
        }
    };
    rsx! { section { class: "panel editor-panel", h2 { "Non-destructive editor" }, p { class: "muted", "Recording {recording_id}. Raw tracks are preserved and timeline edits are versioned." },
        if project.read().is_none() { p { class: "muted", "Loading editing project…" } }
        if let Some(Err(_)) = project.read().as_ref() { button { onclick: create, "Create editing project" } }
        if let Some(Ok(value)) = project.read().as_ref() { div { class: "editor-toolbar", button { onclick: edit_action("auto"), "Generate automatic edit" }, button { onclick: edit_action("undo"), "Undo" }, button { onclick: edit_action("redo"), "Redo" }, button { onclick: save, "Save version" }, label { "Transition " input { r#type: "range", min: "250", max: "350", value: "{transition}", oninput: move |event| transition.set(event.value().parse().unwrap_or(300)) } }, p { class: "muted", "Version {value[\"version\"]} · events {value[\"timeline\"][\"events\"].as_array().map_or(0, Vec::len)} · captions {value[\"timeline\"][\"captions\"].as_array().map_or(0, Vec::len)} · censorship markers {value[\"timeline\"][\"censorship\"].as_array().map_or(0, Vec::len)}" } } }
        div { class: "editor-actions", button { onclick: render, "Render final video" } }
        div { class: "editor-preview", h3 { "Preview playhead: {playhead} ms" }, input { r#type: "range", min: "0", max: "3600000", value: "{playhead}", oninput: move |event| playhead.set(event.value().parse().unwrap_or(0)) }, p { class: "muted", "Scrubbing changes the preview playhead; source media is never rewritten." } }
        if let Some(message) = status() { p { class: "status", "{message}" } }
    } }
}

#[component]
fn Settings() -> Element {
    let mut full_name = use_signal(String::new);
    let mut display_name = use_signal(String::new);
    let mut designation = use_signal(String::new);
    let mut company = use_signal(String::new);
    let mut biography = use_signal(String::new);
    let mut mode = use_signal(|| "public".to_string());
    let mut status = use_signal(|| None::<String>);
    let load = use_resource(move || async move {
        if let Ok(response) = Request::get("/api/profile")
            .credentials(web_sys::RequestCredentials::Include)
            .send()
            .await
            && let Ok(profile) = response.json::<serde_json::Value>().await
        {
            full_name.set(profile["full_name"].as_str().unwrap_or_default().into());
            display_name.set(profile["display_name"].as_str().unwrap_or_default().into());
            designation.set(profile["designation"].as_str().unwrap_or_default().into());
            company.set(profile["company"].as_str().unwrap_or_default().into());
            biography.set(profile["biography"].as_str().unwrap_or_default().into());
        }
    });
    let save = move |_| {
        let body = serde_json::json!({"full_name":full_name.read().clone(),"display_name":display_name.read().clone(),"designation":designation.read().clone(),"company":company.read().clone(),"biography":biography.read().clone(),"website":""});
        spawn(async move {
            let response = Request::put("/api/profile")
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/json")
                .body(body.to_string())
                .unwrap()
                .send()
                .await;
            status.set(Some(if response.as_ref().is_ok_and(|r| r.ok()) {
                "Profile saved".into()
            } else {
                "Unable to save profile".into()
            }));
        });
    };
    let save_mode = move |_| {
        let body = serde_json::json!({"invitation_url_mode":mode.read().clone()});
        spawn(async move {
            let response = Request::put("/api/settings")
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/json")
                .body(body.to_string())
                .unwrap()
                .send()
                .await;
            status.set(Some(if response.as_ref().is_ok_and(|r| r.ok()) {
                "Settings saved".into()
            } else {
                "Unable to save settings".into()
            }));
        });
    };
    let _ = &load;
    rsx! { Page { title: "Settings", subtitle: "Host profile and invitation behavior.", section { class: "panel form", h2 { "Host profile" } input { placeholder: "Full name", value: "{full_name}", oninput: move |e| full_name.set(e.value()) } input { placeholder: "Display name", value: "{display_name}", oninput: move |e| display_name.set(e.value()) } input { placeholder: "Designation", value: "{designation}", oninput: move |e| designation.set(e.value()) } input { placeholder: "Company", value: "{company}", oninput: move |e| company.set(e.value()) } textarea { placeholder: "Biography", value: "{biography}", oninput: move |e| biography.set(e.value()) } button { onclick: save, "Save host profile" } h2 { "Profile picture" } form { method: "post", action: "/api/profile/picture", enctype: "multipart/form-data", input { r#type: "file", name: "file", accept: "image/jpeg,image/png,image/webp" } button { r#type: "submit", "Upload profile picture" } } p { class: "muted", "JPEG, PNG or WebP; maximum 5 MB." } h2 { "Invitation URL mode" } select { value: "{mode}", onchange: move |e| mode.set(e.value()), option { value: "public", "Public" } option { value: "lan", "LAN" } option { value: "local", "Local" } } button { onclick: save_mode, "Save URL mode" } if let Some(message)=status(){p{class:"status","{message}"}} } } }
}
#[component]
fn JoinEntry() -> Element {
    let nav = use_navigator();
    let mut code = use_signal(String::new);
    rsx! { Page { title: "Join Founders Got Latent", subtitle: "Enter the invitation code supplied by the host.", section { class: "panel form", label { "Invitation code" } input { class: "mono", placeholder: "Paste code", value: "{code}", oninput: move |event| code.set(event.value()) } button { disabled: code.read().trim().is_empty(), onclick: move |_| { let _ = nav.push(Route::Join { code: code.read().trim().to_owned() }); }, "Continue" } } } }
}
#[component]
fn Join(code: String) -> Element {
    let nav = use_navigator();
    let preview = use_resource({
        let code = code.clone();
        move || {
            let code = code.clone();
            async move { fetch_invitation_preview(&code).await }
        }
    });
    let mut name = use_signal(String::new);
    let mut startup = use_signal(String::new);
    let mut project = use_signal(String::new);
    let mut designation = use_signal(String::new);
    let mut company = use_signal(String::new);
    let mut consent = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let submit_code = code.clone();
    let submit = move |_| {
        let code = submit_code.clone();
        let body = serde_json::json!({"name":name.read().trim(),"startup":startup.read().trim(),"project":project.read().trim(),"designation":designation.read().trim(),"company":company.read().trim(),"consent":consent()}).to_string();
        busy.set(true);
        error.set(None);
        spawn(async move {
            let result = Request::post(&format!("/api/invitations/{code}/redeem"))
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/json")
                .body(body)
                .unwrap()
                .send()
                .await;
            busy.set(false);
            match result {
                Ok(response) if response.ok() => match response.json::<serde_json::Value>().await {
                    Ok(value) if value["kind"] == "founder" => {
                        let _ = nav.push(Route::Ready {
                            id: value["episode_id"].as_str().unwrap_or_default().to_owned(),
                        });
                    }
                    Ok(value) => {
                        let _ = nav.push(Route::Ready {
                            id: value["episode_id"].as_str().unwrap_or_default().to_owned(),
                        });
                    }
                    Err(_) => error.set(Some(
                        "The server returned an invalid participant session".into(),
                    )),
                },
                Ok(response) => error.set(Some(
                    response
                        .text()
                        .await
                        .unwrap_or_else(|_| "Invitation redemption failed".into()),
                )),
                Err(_) => error.set(Some("Unable to reach the server".into())),
            }
        });
    };
    rsx! { Page { title: "Join episode", subtitle: "Invitation {code}",
        if preview.read().is_none() { p { class: "muted", "Validating invitation…" } }
        if let Some(Err(message)) = preview.read().as_ref() { p { class: "error", "{message}" } }
        if let Some(Ok(value)) = preview.read().as_ref() { section { class: "panel form", h2 { "Episode {value[\"episode_number\"]}: {value[\"episode_title\"]}" }, p { class: "muted", "Assigned role: {value[\"kind\"]}" }, input { placeholder: "Full name", value: "{name}", oninput: move |event| name.set(event.value()) }, input { placeholder: "Startup or company", value: "{startup}", oninput: move |event| startup.set(event.value()) }, input { placeholder: "Project name", value: "{project}", oninput: move |event| project.set(event.value()) }, input { placeholder: "Designation", value: "{designation}", oninput: move |event| designation.set(event.value()) }, input { placeholder: "Company", value: "{company}", oninput: move |event| company.set(event.value()) }, label { input { r#type: "checkbox", checked: "{consent}", onchange: move |event| consent.set(event.checked()) } " I consent to recording and understand the host controls admission." }, button { disabled: busy() || !consent(), onclick: submit, if busy() { "Joining…" } else { "Enter device check" } } if let Some(message)=error(){p{class:"error","{message}"}} } } }
    }
}
#[component]
fn Ready(id: String) -> Element {
    let session = use_resource(|| async { fetch_participant_session().await });
    rsx! {
        Page { title: "Device check", subtitle: "Episode {id}",
            if session.read().is_none() { p { class: "muted", "Loading participant session…" } }
            if let Some(Err(message)) = session.read().as_ref() { p { class: "error", "{message}" } }
            if let Some(Ok(value)) = session.read().as_ref() {
                DeviceCheck { role: value["role"].as_str().unwrap_or("participant").to_owned(), episode_id: id.clone() }
            }
        }
    }
}

#[component]
fn DeviceCheck(role: String, episode_id: String) -> Element {
    let controller = use_hook(MediaController::default);
    let mut devices = use_signal(Vec::<DeviceOption>::new);
    let mut cameras = use_signal(Vec::<DeviceOption>::new);
    let mut microphones = use_signal(Vec::<DeviceOption>::new);
    let mut speakers = use_signal(Vec::<DeviceOption>::new);
    let mut selected_camera = use_signal(|| media_pref("fgl_camera_device").unwrap_or_default());
    let mut selected_microphone =
        use_signal(|| media_pref("fgl_microphone_device").unwrap_or_default());
    let mut selected_speaker = use_signal(|| media_pref("fgl_speaker_device").unwrap_or_default());
    let mut resolution =
        use_signal(|| media_pref("fgl_camera_resolution").unwrap_or_else(|| "1920x1080".into()));
    let mut camera_enabled = use_signal(|| true);
    let mut microphone_enabled = use_signal(|| true);
    let level = use_signal(|| 0.0_f32);
    let mut busy = use_signal(|| false);
    let mut speaker_busy = use_signal(|| false);
    let mut started = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let alive = use_hook(|| Rc::new(Cell::new(true)));

    use_drop({
        let controller = controller.clone();
        let alive = alive.clone();
        move || {
            alive.set(false);
            controller.stop();
        }
    });
    use_effect({
        let controller = controller.clone();
        let alive = alive.clone();
        move || {
            let loop_alive = alive.clone();
            let loop_controller = controller.clone();
            let mut loop_level = level;
            spawn(async move {
                while loop_alive.get() {
                    loop_level.set(loop_controller.microphone_level());
                    gloo_timers::future::TimeoutFuture::new(150).await;
                }
            });
        }
    });

    let refresh_devices = {
        move || {
            spawn(async move {
                if let Ok(list) = MediaController::enumerate_devices().await {
                    cameras.set(
                        list.iter()
                            .filter(|item| item.kind == "videoinput")
                            .cloned()
                            .collect(),
                    );
                    microphones.set(
                        list.iter()
                            .filter(|item| item.kind == "audioinput")
                            .cloned()
                            .collect(),
                    );
                    speakers.set(
                        list.iter()
                            .filter(|item| item.kind == "audiooutput")
                            .cloned()
                            .collect(),
                    );
                    devices.set(list);
                }
            });
        }
    };
    use_effect(refresh_devices);

    let start_media = {
        let controller = controller.clone();
        move |_| {
            let controller = controller.clone();
            let camera = selected_camera.read().clone();
            let microphone = selected_microphone.read().clone();
            let selected_resolution = resolution.read().clone();
            let (width, height) = selected_resolution
                .split_once('x')
                .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                .unwrap_or((1280, 720));
            busy.set(true);
            error.set(None);
            spawn(async move {
                let camera_device = (!camera.is_empty()).then_some(camera.as_str());
                let microphone_device = (!microphone.is_empty()).then_some(microphone.as_str());
                match controller
                    .start(camera_device, microphone_device, width, height)
                    .await
                {
                    Ok(_) => {
                        let _ = controller.attach_preview("fgl-device-preview");
                        started.set(true);
                        if let Ok(list) = MediaController::enumerate_devices().await {
                            cameras.set(
                                list.iter()
                                    .filter(|item| item.kind == "videoinput")
                                    .cloned()
                                    .collect(),
                            );
                            microphones.set(
                                list.iter()
                                    .filter(|item| item.kind == "audioinput")
                                    .cloned()
                                    .collect(),
                            );
                            speakers.set(
                                list.iter()
                                    .filter(|item| item.kind == "audiooutput")
                                    .cloned()
                                    .collect(),
                            );
                            devices.set(list);
                        }
                    }
                    Err(message) => error.set(Some(message.to_string())),
                }
                busy.set(false);
            });
        }
    };
    let toggle_camera = {
        let controller = controller.clone();
        move |_| camera_enabled.set(controller.set_camera_enabled(!camera_enabled()))
    };
    let toggle_microphone = {
        let controller = controller.clone();
        move |_| microphone_enabled.set(controller.set_microphone_enabled(!microphone_enabled()))
    };
    let test_speaker = {
        let speaker_controller = controller.clone();
        move |_| {
            let controller = speaker_controller.clone();
            speaker_busy.set(true);
            spawn(async move {
                if let Err(message) = controller.speaker_test().await {
                    error.set(Some(message.to_string()));
                }
                speaker_busy.set(false);
            });
        }
    };
    let select_camera = move |event: Event<FormData>| {
        let value = event.value();
        selected_camera.set(value.clone());
        persist_media_pref("fgl_camera_device", &value);
    };
    let select_microphone = move |event: Event<FormData>| {
        let value = event.value();
        selected_microphone.set(value.clone());
        persist_media_pref("fgl_microphone_device", &value);
    };
    let select_resolution = move |event: Event<FormData>| {
        let value = event.value();
        resolution.set(value.clone());
        persist_media_pref("fgl_camera_resolution", &value);
    };
    let speaker_controller = controller.clone();
    let select_speaker = move |event: Event<FormData>| {
        let value = event.value();
        selected_speaker.set(value.clone());
        persist_media_pref("fgl_speaker_device", &value);
        let controller = speaker_controller.clone();
        spawn(async move {
            if !value.is_empty()
                && let Err(message) = controller.set_speaker(&value).await
            {
                error.set(Some(message.to_string()));
            }
        });
    };
    let level_percent = (level() * 100.0).round();
    rsx! {
        section { class: "panel device-check",
            p { class: "eyebrow", "{role} / PRE-JOIN" }
            p { class: "muted", "Allow camera and microphone access only when you are ready. This screen releases all tracks when you leave." }
            video { id: "fgl-device-preview", class: "device-preview", autoplay: true, muted: true, playsinline: true }
            if !started() { p { class: "muted", "Camera and microphone are not active yet." } }
            div { class: "device-grid",
                label { "Camera" select { value: "{selected_camera}", onchange: select_camera, option { value: "", "Default camera" } for device in cameras.read().iter() { option { value: "{device.id}", "{device.label}" } } } }
                label { "Microphone" select { value: "{selected_microphone}", onchange: select_microphone, option { value: "", "Default microphone" } for device in microphones.read().iter() { option { value: "{device.id}", "{device.label}" } } } }
                label { "Resolution" select { value: "{resolution}", onchange: select_resolution, option { value: "1920x1080", "1080p" } option { value: "1280x720", "720p fallback" } option { value: "640x360", "360p fallback" } } }
                label { "Speaker" select { value: "{selected_speaker}", onchange: select_speaker, option { value: "", "System default" } for device in speakers.read().iter() { option { value: "{device.id}", "{device.label}" } } } }
            }
            div { class: "meter-row", span { "Microphone level" }, div { class: "meter", div { class: "meter-fill", style: "width: {level_percent}%" } }, span { class: "mono", "{level_percent}%" } }
            div { class: "actions",
                button { disabled: busy(), onclick: start_media, if busy() { "Requesting devices…" } else if started() { "Restart capture" } else { "Enable camera and microphone" } }
                button { disabled: !started(), onclick: toggle_camera, if camera_enabled() { "Turn camera off" } else { "Turn camera on" } }
                button { disabled: !started(), onclick: toggle_microphone, if microphone_enabled() { "Mute microphone" } else { "Unmute microphone" } }
                button { disabled: !started() || speaker_busy(), onclick: test_speaker, if speaker_busy() { "Playing test…" } else { "Test speaker" } }
                button { disabled: !started(), onclick: move |_| { let _ = controller.attach_preview("fgl-device-preview"); }, "Reconnect preview" }
            }
            p { class: "muted", "Detected devices: {devices.read().len()}. On an insecure LAN origin, browsers may block camera and microphone access; use localhost or HTTPS." }
            if let Some(message) = error() { p { class: "error", "{message}" } }
            if started() { p { class: "status", "Recording consent confirmed. Your selected devices are ready for admission." } }
            if started() {
                Link { to: if role == "founder" { Route::Waiting { id: episode_id.clone() } } else { Route::Room { id: episode_id.clone() } }, class: "button", "Continue" }
            } else {
                button { disabled: true, "Enable devices to continue" }
            }
        }
    }
}
#[component]
fn Waiting(id: String) -> Element {
    let session = use_resource(|| async { fetch_participant_session().await });
    let queue = use_resource({
        let id = id.clone();
        move || {
            let id = id.clone();
            async move { fetch_queue(&id).await }
        }
    });
    rsx! { Page { title: "Waiting room", subtitle: "Episode {id}", if session.read().is_none() { p { class: "muted", "Loading participant session…" } } if let Some(Err(message))=session.read().as_ref(){p{class:"error","{message}"}} if let Some(Ok(value))=session.read().as_ref(){ if let Some(Ok(items)) = queue.read().as_ref() { FounderWaitingPanel { episode_id: id.clone(), participant_id: value["participant_id"].as_str().unwrap_or_default().to_owned(), items: items.clone() } } RealtimePanel { episode_id: id.clone(), layout: "discussion".to_owned(), host_name: "Host".to_owned(), participant_names: Vec::new() }} } }
}

#[component]
fn FounderWaitingPanel(
    episode_id: String,
    participant_id: String,
    items: Vec<QueueEntry>,
) -> Element {
    let entry = items
        .iter()
        .find(|entry| entry.id == participant_id)
        .cloned();
    let mut status = use_signal(|| None::<String>);
    let ready = {
        let episode_id = episode_id.clone();
        let participant_id = participant_id.clone();
        move |_| {
            let episode_id = episode_id.clone();
            let participant_id = participant_id.clone();
            spawn(async move {
                let response = Request::post(&format!("/api/participant/{episode_id}/ready"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;
                if response.is_ok_and(|response| response.ok()) {
                    status.set(Some("Ready status sent to the host".into()));
                } else {
                    status.set(Some("Unable to send ready status".into()));
                }
                let _ = participant_id;
            });
        }
    };
    let leave = {
        let episode_id = episode_id.clone();
        move |_| {
            let episode_id = episode_id.clone();
            spawn(async move {
                let response = Request::post(&format!("/api/participant/{episode_id}/leave"))
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await;
                status.set(Some(if response.is_ok_and(|response| response.ok()) {
                    "You left the queue".into()
                } else {
                    "Unable to leave the queue".into()
                }));
            });
        }
    };
    rsx! { section { class: "panel waiting-founder", h2 { "You are in the founder queue" }, if let Some(entry) = entry { p { "Queue position: {entry.position + 1} of {items.len()}" } p { "Waiting since: {entry.created_at}" } p { "Project: {entry.project}" } p { class: "muted", "State: {entry.state}" } button { disabled: entry.state != "INVITED" && entry.state != "RECALL_REQUESTED", onclick: ready, "I'm ready" } } else { p { class: "error", "Your queue entry is no longer active." } } button { onclick: leave, "Leave queue" } if let Some(message)=status(){p{class:"status","{message}"}} } }
}
#[component]
fn Room(id: String) -> Element {
    rsx! { Page { title: "Guest room", subtitle: "Episode {id}", section { class: "panel", h2 { "Guest participant" }, p { "Your invitation is accepted. The authorized mesh room is active." } } RealtimePanel { episode_id: id, layout: "discussion".to_owned(), host_name: "Host".to_owned(), participant_names: Vec::new() } } }
}

#[component]
fn RealtimePanel(
    episode_id: String,
    layout: String,
    host_name: String,
    participant_names: Vec<String>,
) -> Element {
    let controller = use_hook(MediaController::default);
    let client = use_hook(|| Rc::new(RefCell::new(None::<RealtimeClient>)));
    let mut status = use_signal(|| "Starting local media…".to_owned());
    let mut sharing = use_signal(|| false);
    let mut camera_enabled = use_signal(|| true);
    let mut microphone_enabled = use_signal(|| true);
    let mut volume = use_signal(|| 1.0_f64);
    let mut screen_stream = use_signal(|| None::<wasm_bindgen::JsValue>);
    let mut devices = use_signal(Vec::<DeviceOption>::new);
    let mut selected_camera = use_signal(|| media_pref("fgl_camera_device").unwrap_or_default());
    let mut selected_microphone =
        use_signal(|| media_pref("fgl_microphone_device").unwrap_or_default());
    let mut busy = use_signal(|| true);
    let recorders = use_hook(|| Rc::new(RefCell::new(Vec::<LocalRecorder>::new())));
    let recorder_alive = use_hook(|| Rc::new(Cell::new(true)));
    let recorder_stopping = use_hook(|| Rc::new(Cell::new(false)));
    use_drop({
        let controller = controller.clone();
        let client = client.clone();
        let recorders = recorders.clone();
        let recorder_alive = recorder_alive.clone();
        let recorder_stopping = recorder_stopping.clone();
        move || {
            recorder_alive.set(false);
            for recorder in recorders.borrow().iter() {
                recorder.stop();
            }
            recorders.borrow_mut().clear();
            recorder_stopping.set(false);
            if let Some(client) = client.borrow().as_ref() {
                client.close();
            }
            controller.stop();
        }
    });
    use_effect({
        let controller = controller.clone();
        let client = client.clone();
        let recorders = recorders.clone();
        let recorder_alive = recorder_alive.clone();
        let episode_id = episode_id.clone();
        let mut status = status;
        move || {
            let controller = controller.clone();
            let client = client.clone();
            let recorders = recorders.clone();
            let recorder_alive = recorder_alive.clone();
            let recorder_stopping = recorder_stopping.clone();
            let episode_id = episode_id.clone();
            spawn(async move {
                while recorder_alive.get() {
                    match fetch_active_recording(&episode_id).await {
                        Ok(Some(value)) => {
                            let state = value["state"].as_str().unwrap_or_default();
                            if recorders.borrow().is_empty() && state == "RECORDING" {
                                if let Some(stream) = controller.stream_value() {
                                    let is_admin = Request::get("/api/session")
                                        .credentials(web_sys::RequestCredentials::Include)
                                        .send()
                                        .await
                                        .is_ok_and(|response| response.ok());
                                    if let Some(session_id) = value["id"].as_str() {
                                        if let Ok(track_id) = create_recording_track_request(
                                            session_id,
                                            if is_admin { "host" } else { "participant" },
                                        )
                                        .await
                                        {
                                            let callback_status = Rc::new({
                                                let status = Rc::new(RefCell::new(status));
                                                move |message: String| {
                                                    status
                                                        .borrow_mut()
                                                        .set(format!("Recording: {message}"));
                                                }
                                            });
                                            match LocalRecorder::start(
                                                stream.clone(),
                                                session_id.to_owned(),
                                                track_id,
                                                callback_status,
                                            ) {
                                                Ok(recorder) => {
                                                    recorders.borrow_mut().push(recorder)
                                                }
                                                Err(error) => status
                                                    .set(format!("Recording unavailable: {error}")),
                                            }
                                        }
                                        let program_stream = if is_admin {
                                            client
                                                .borrow()
                                                .as_ref()
                                                .map(RealtimeClient::program_stream)
                                        } else {
                                            None
                                        };
                                        if let Some(program_stream) = program_stream
                                            && !program_stream.is_null()
                                            && !program_stream.is_undefined()
                                            && let Ok(track_id) = create_recording_track_request(
                                                session_id, "program",
                                            )
                                            .await
                                        {
                                            let callback_status = Rc::new({
                                                let status = Rc::new(RefCell::new(status));
                                                move |message: String| {
                                                    status.borrow_mut().set(format!(
                                                        "Program recording: {message}"
                                                    ));
                                                }
                                            });
                                            if let Ok(recorder) = LocalRecorder::start(
                                                program_stream,
                                                session_id.to_owned(),
                                                track_id,
                                                callback_status,
                                            ) {
                                                recorders.borrow_mut().push(recorder);
                                            }
                                        }
                                    }
                                }
                            } else if state == "PAUSED" {
                                for recorder in recorders.borrow().iter() {
                                    recorder.pause();
                                }
                            } else if state == "RECORDING" {
                                for recorder in recorders.borrow().iter() {
                                    recorder.resume();
                                }
                            } else if matches!(
                                state,
                                "FINALIZING" | "FINALIZED" | "FAILED" | "INTERRUPTED"
                            ) {
                                if !recorder_stopping.replace(true) {
                                    for recorder in recorders.borrow().iter() {
                                        recorder.stop();
                                    }
                                    let recorders = recorders.clone();
                                    let recorder_stopping = recorder_stopping.clone();
                                    spawn(async move {
                                        gloo_timers::future::TimeoutFuture::new(2000).await;
                                        recorders.borrow_mut().clear();
                                        recorder_stopping.set(false);
                                    });
                                }
                                status.set(format!("Recording session {state}"));
                            }
                        }
                        Ok(None) => {
                            if !recorders.borrow().is_empty() && !recorder_stopping.replace(true) {
                                for recorder in recorders.borrow().iter() {
                                    recorder.stop();
                                }
                                let recorders = recorders.clone();
                                let recorder_stopping = recorder_stopping.clone();
                                spawn(async move {
                                    gloo_timers::future::TimeoutFuture::new(2000).await;
                                    recorders.borrow_mut().clear();
                                    recorder_stopping.set(false);
                                });
                            }
                        }
                        Err(error) => status.set(format!("Recording status unavailable: {error}")),
                    }
                    gloo_timers::future::TimeoutFuture::new(1000).await;
                }
            });
        }
    });
    use_effect({
        let controller = controller.clone();
        let client = client.clone();
        let episode_id = episode_id.clone();
        move || {
            let loop_controller = controller.clone();
            let loop_client = client.clone();
            let loop_episode_id = episode_id.clone();
            spawn(async move {
                if let Ok(response) = Request::get("/api/participant/ice")
                    .credentials(web_sys::RequestCredentials::Include)
                    .send()
                    .await
                    && let Ok(value) = response.json::<serde_json::Value>().await
                {
                    configure_ice(&value);
                }
                let camera = selected_camera.read().clone();
                let microphone = selected_microphone.read().clone();
                match loop_controller
                    .start(
                        (!camera.is_empty()).then_some(camera.as_str()),
                        (!microphone.is_empty()).then_some(microphone.as_str()),
                        1920,
                        1080,
                    )
                    .await
                {
                    Ok(_) => {
                        let _ = loop_controller.attach_preview("fgl-local-media");
                        if let Ok(list) = MediaController::enumerate_devices().await {
                            devices.set(list);
                        }
                        if let Some(stream) = loop_controller.stream_value() {
                            let status_cell = Rc::new(RefCell::new(status));
                            let state = {
                                let status_cell = status_cell.clone();
                                Rc::new(move |message: String| {
                                    status_cell.borrow_mut().set(message)
                                })
                            };
                            match RealtimeClient::connect(loop_episode_id, stream, state) {
                                Ok(connection) => {
                                    *loop_client.borrow_mut() = Some(connection);
                                    status.set("Authenticated signaling connected".into());
                                }
                                Err(message) => status.set(message),
                            }
                        }
                    }
                    Err(message) => status.set(format!("Media unavailable: {message}")),
                }
                busy.set(false);
            });
        }
    });
    use_drop({
        let controller = controller.clone();
        move || {
            if let Some(stream) = screen_stream.read().as_ref() {
                controller.stop_external_stream(stream);
            }
        }
    });
    let toggle_camera = {
        let controller = controller.clone();
        move |_| camera_enabled.set(controller.set_camera_enabled(!camera_enabled()))
    };
    let toggle_microphone = {
        let controller = controller.clone();
        move |_| microphone_enabled.set(controller.set_microphone_enabled(!microphone_enabled()))
    };
    let select_camera = {
        let controller = controller.clone();
        let client = client.clone();
        move |event: Event<FormData>| {
            let value = event.value();
            selected_camera.set(value.clone());
            persist_media_pref("fgl_camera_device", &value);
            let microphone = selected_microphone.read().clone();
            let controller = controller.clone();
            let client = client.clone();
            spawn(async move {
                if controller
                    .start(
                        (!value.is_empty()).then_some(value.as_str()),
                        (!microphone.is_empty()).then_some(microphone.as_str()),
                        1920,
                        1080,
                    )
                    .await
                    .is_ok()
                {
                    let _ = controller.attach_preview("fgl-local-media");
                    if let Some(stream) = controller.stream_value()
                        && let Some(client) = client.borrow().as_ref()
                    {
                        client.replace_stream(stream);
                    }
                }
            });
        }
    };
    let select_microphone = {
        let controller = controller.clone();
        let client = client.clone();
        move |event: Event<FormData>| {
            let value = event.value();
            selected_microphone.set(value.clone());
            persist_media_pref("fgl_microphone_device", &value);
            let camera = selected_camera.read().clone();
            let controller = controller.clone();
            let client = client.clone();
            spawn(async move {
                if controller
                    .start(
                        (!camera.is_empty()).then_some(camera.as_str()),
                        (!value.is_empty()).then_some(value.as_str()),
                        1920,
                        1080,
                    )
                    .await
                    .is_ok()
                {
                    let _ = controller.attach_preview("fgl-local-media");
                    if let Some(stream) = controller.stream_value()
                        && let Some(client) = client.borrow().as_ref()
                    {
                        client.replace_stream(stream);
                    }
                }
            });
        }
    };
    let start_screen_share = {
        let controller = controller.clone();
        let client = client.clone();
        move |_| {
            let controller = controller.clone();
            let client = client.clone();
            let mut sharing = sharing;
            let mut status = status;
            let mut screen_stream = screen_stream;
            spawn(async move {
                match controller.screen_share().await {
                    Ok(stream) => {
                        let _ = controller.attach_external_preview("fgl-screen-share", &stream);
                        if let Some(client) = client.borrow().as_ref() {
                            client.replace_stream(stream.clone());
                            sharing.set(true);
                            screen_stream.set(Some(stream));
                            status.set(
                                "Screen share active; browser stop controls are monitored".into(),
                            );
                        }
                    }
                    Err(message) => status.set(format!("Screen share unavailable: {message}")),
                }
            });
        }
    };
    let stop_screen_share = {
        let controller = controller.clone();
        let client = client.clone();
        move |_| {
            if let Some(stream) = screen_stream.read().as_ref() {
                controller.stop_external_stream(stream);
            }
            if let Some(client) = client.borrow().as_ref() {
                client.restore_base_stream();
            }
            sharing.set(false);
            screen_stream.set(None);
            status.set("Screen sharing stopped".into());
        }
    };
    let set_volume = {
        let client = client.clone();
        move |event: Event<FormData>| {
            let next = event.value().parse::<f64>().unwrap_or(1.0).clamp(0.0, 1.0);
            volume.set(next);
            if let Some(client) = client.borrow().as_ref() {
                client.set_remote_volume(next);
            }
        }
    };
    let fullscreen = {
        let client = client.clone();
        move |_| {
            if let Some(client) = client.borrow().as_ref() {
                let _ = client.toggle_fullscreen("fgl-broadcast-stage");
            }
        }
    };
    let cameras = devices
        .read()
        .iter()
        .filter(|device| device.kind == "videoinput")
        .cloned()
        .collect::<Vec<_>>();
    let microphones = devices
        .read()
        .iter()
        .filter(|device| device.kind == "audioinput")
        .cloned()
        .collect::<Vec<_>>();
    let microphone_label = if microphone_enabled() {
        "Mic on"
    } else {
        "Muted"
    };
    rsx! {
        section { class: "studio-stage panel", id: "fgl-broadcast-stage",
            div { class: "studio-stage-header", div { p { class: "eyebrow", "PRIVATE PROGRAM OUTPUT" }, h2 { "Live production" }, p { class: "muted", "{layout} layout · {status}" } }, button { class: "secondary", onclick: fullscreen, "Fullscreen preview" } }
            div { class: "broadcast-composition {layout}",
                div { class: "screen-share-panel", video { id: "fgl-screen-share", autoplay: true, muted: true, playsinline: true }, if !sharing() { div { class: "screen-share-empty", span { "PRESENTATION" }, strong { "No screen share active" }, small { "Start screen sharing to place a presentation here." } } } }
                div { class: "camera-grid", div { class: "camera-tile host-tile", video { id: "fgl-local-media", autoplay: true, muted: true, playsinline: true }, div { class: "tile-label", strong { "{host_name}" }, span { "Host · {microphone_label}" } } } div { id: "fgl-remote-grid", class: "camera-tile-grid", for name in participant_names.iter().take(3) { div { class: "camera-tile remote-placeholder", span { "{name}" }, small { "Waiting for media track" } } } } }
            }
            div { class: "studio-controls", div { class: "actions", button { onclick: toggle_microphone, if microphone_enabled() { "Mute microphone" } else { "Unmute microphone" } } button { onclick: toggle_camera, if camera_enabled() { "Turn camera off" } else { "Turn camera on" } } button { disabled: busy(), onclick: start_screen_share, if sharing() { "Screen share active" } else { "Start screen share" } } button { disabled: !sharing(), class: "secondary", onclick: stop_screen_share, "Stop screen share" } } div { class: "device-grid studio-device-grid", label { "Camera" select { value: "{selected_camera}", onchange: select_camera, option { value: "", "Default camera" } for device in cameras { option { value: "{device.id}", "{device.label}" } } } } label { "Microphone" select { value: "{selected_microphone}", onchange: select_microphone, option { value: "", "Default microphone" } for device in microphones { option { value: "{device.id}", "{device.label}" } } } } label { "Remote participant volume" input { r#type: "range", min: "0", max: "1", step: "0.05", value: "{volume}", oninput: set_volume } } label { "Background effects" select { disabled: true, option { "Unavailable until a segmentation model is configured" } } } } p { class: "muted", "Browser MediaRecorder uploads bounded WebM chunks to the server when recording is started. Finalization remains pending until FFmpeg and ffprobe validate every track." } }
        }
    }
}
#[component]
fn NotFound(route: Vec<String>) -> Element {
    rsx! { Page { title: "Not found", subtitle: "/{route:?}" } }
}

#[component]
fn Page(title: String, subtitle: String, children: Element) -> Element {
    rsx! { main { class: "content", header { h1 { "{title}" } p { class: "muted", "{subtitle}" } } {children} } }
}
#[component]
fn Metric(label: String, value: String) -> Element {
    rsx! { div { class: "metric panel", span { class: "muted", "{label}" } strong { "{value}" } } }
}
#[component]
fn Panel(title: String, body: String) -> Element {
    rsx! { section { class: "panel", h2 { "{title}" } p { class: "muted", "{body}" } } }
}

async fn fetch_episodes() -> Result<Vec<Episode>, String> {
    let response = Request::get("/api/episodes")
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the server".to_string())?;
    if !response.ok() {
        return Err(format!("Episode request failed ({})", response.status()));
    }
    response
        .json::<Vec<Episode>>()
        .await
        .map_err(|_| "The server returned invalid episode data".to_string())
}

async fn fetch_episode(id: &str) -> Result<Episode, String> {
    let response = Request::get(&format!("/api/episodes/{id}"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the server".to_string())?;
    if !response.ok() {
        return Err(format!("Episode request failed ({})", response.status()));
    }
    response
        .json::<Episode>()
        .await
        .map_err(|_| "The server returned invalid episode data".to_string())
}

async fn fetch_queue(id: &str) -> Result<Vec<QueueEntry>, String> {
    let response = Request::get(&format!("/api/episodes/{id}/queue"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the queue service".to_owned())?;
    if !response.ok() {
        return Err(format!("Queue request failed ({})", response.status()));
    }
    let value = response
        .json::<serde_json::Value>()
        .await
        .map_err(|_| "Invalid queue response".to_owned())?;
    serde_json::from_value(value["items"].clone()).map_err(|_| "Invalid queue items".to_owned())
}

async fn fetch_active_recording(id: &str) -> Result<Option<serde_json::Value>, String> {
    let response = Request::get(&format!("/api/episodes/{id}/recordings/active"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the recording service".to_owned())?;
    if response.status() == 204 {
        return Ok(None);
    }
    if !response.ok() {
        return Err(format!("Recording request failed ({})", response.status()));
    }
    response
        .json::<serde_json::Value>()
        .await
        .map(Some)
        .map_err(|_| "Invalid recording status".to_owned())
}

async fn create_recording_track_request(session_id: &str, kind: &str) -> Result<String, String> {
    let response = Request::post(&format!("/api/recordings/{session_id}/tracks"))
        .credentials(web_sys::RequestCredentials::Include)
        .header("content-type", "application/json")
        .body(serde_json::json!({"kind":kind,"mime":"video/webm"}).to_string())
        .map_err(|_| "Unable to construct recording track request".to_owned())?
        .send()
        .await
        .map_err(|_| "Unable to reach recording service".to_owned())?;
    if !response.ok() {
        return Err(format!(
            "Recording track request failed ({})",
            response.status()
        ));
    }
    let value = response
        .json::<serde_json::Value>()
        .await
        .map_err(|_| "Invalid recording track response".to_owned())?;
    value["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "Recording track ID was missing".to_owned())
}

async fn transition_queue_request(
    episode_id: &str,
    entry_id: &str,
    state: &str,
) -> Result<(), String> {
    let response = Request::post(&format!(
        "/api/episodes/{episode_id}/queue/{entry_id}/transition"
    ))
    .credentials(web_sys::RequestCredentials::Include)
    .header("content-type", "application/json")
    .body(serde_json::json!({"state":state}).to_string())
    .map_err(|_| "Unable to create queue request".to_owned())?
    .send()
    .await
    .map_err(|_| "Unable to reach the queue service".to_owned())?;
    if response.ok() {
        Ok(())
    } else {
        Err(format!("Queue transition failed ({})", response.status()))
    }
}

async fn reorder_queue_request(episode_id: &str, ids: Vec<String>) -> Result<(), String> {
    let response = Request::post(&format!("/api/episodes/{episode_id}/queue/reorder"))
        .credentials(web_sys::RequestCredentials::Include)
        .header("content-type", "application/json")
        .body(serde_json::json!({"ids":ids}).to_string())
        .map_err(|_| "Unable to create queue request".to_owned())?
        .send()
        .await
        .map_err(|_| "Unable to reach the queue service".to_owned())?;
    if response.ok() {
        Ok(())
    } else {
        Err(format!("Queue reorder failed ({})", response.status()))
    }
}

async fn fetch_invitations(id: &str) -> Result<Vec<Invitation>, String> {
    if id.is_empty() {
        return Ok(Vec::new());
    }
    let response = Request::get(&format!("/api/episodes/{id}/invitations"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the server".to_string())?;
    if !response.ok() {
        return Err(format!("Invitation request failed ({})", response.status()));
    }
    let value = response
        .json::<serde_json::Value>()
        .await
        .map_err(|_| "The server returned invalid invitation data".to_string())?;
    serde_json::from_value(value["items"].clone())
        .map_err(|_| "The server returned invalid invitation data".to_string())
}

async fn fetch_invitation_preview(code: &str) -> Result<serde_json::Value, String> {
    let response = Request::get(&format!("/api/invitations/{code}/preview"))
        .send()
        .await
        .map_err(|_| "Unable to reach the server".to_string())?;
    if !response.ok() {
        return Err(format!(
            "Invitation validation failed ({})",
            response.status()
        ));
    }
    response
        .json()
        .await
        .map_err(|_| "The server returned invalid invitation data".to_string())
}

async fn fetch_participant_session() -> Result<serde_json::Value, String> {
    let response = Request::get("/api/participant/session")
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the server".to_string())?;
    if !response.ok() {
        return Err("Participant session is missing or expired".into());
    }
    response
        .json()
        .await
        .map_err(|_| "The server returned invalid participant session data".to_string())
}

async fn fetch_processing_jobs(id: &str) -> Result<serde_json::Value, String> {
    if id.is_empty() {
        return Ok(serde_json::Value::Array(Vec::new()));
    }
    let response = Request::get(&format!("/api/episodes/{id}/processing/jobs"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the processing service".to_owned())?;
    if !response.ok() {
        return Err(format!(
            "Processing jobs request failed ({})",
            response.status()
        ));
    }
    response
        .json()
        .await
        .map_err(|_| "Invalid processing job response".to_owned())
}

async fn fetch_processing_models(id: &str) -> Result<serde_json::Value, String> {
    if id.is_empty() {
        return Ok(serde_json::json!({}));
    }
    let response = Request::get(&format!("/api/episodes/{id}/processing/models"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the model detection service".to_owned())?;
    if !response.ok() {
        return Err(format!("Model detection failed ({})", response.status()));
    }
    response
        .json()
        .await
        .map_err(|_| "Invalid model availability response".to_owned())
}

async fn cancel_processing_job(id: &str) -> Result<(), String> {
    let response = Request::post(&format!("/api/processing/jobs/{id}/cancel"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the processing service".to_owned())?;
    if response.ok() {
        Ok(())
    } else {
        Err(format!("Job cancellation failed ({})", response.status()))
    }
}

async fn fetch_recording_sessions(id: &str) -> Result<serde_json::Value, String> {
    let response = Request::get(&format!("/api/episodes/{id}/recordings"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach recordings".to_owned())?;
    if response.ok() {
        response
            .json()
            .await
            .map_err(|_| "Invalid recording session response".to_owned())
    } else {
        Err(format!("Recording request failed ({})", response.status()))
    }
}

async fn fetch_editing_project(recording_id: &str) -> Result<serde_json::Value, String> {
    let response = Request::get(&format!("/api/recordings/{recording_id}/editing/project"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach editor".to_owned())?;
    if response.ok() {
        response
            .json()
            .await
            .map_err(|_| "Invalid editing project response".to_owned())
    } else {
        Err(format!(
            "Editing project request failed ({})",
            response.status()
        ))
    }
}

async fn create_editing_project_request(recording_id: &str) -> Result<(), String> {
    let response = Request::post(&format!("/api/recordings/{recording_id}/editing/project"))
        .credentials(web_sys::RequestCredentials::Include)
        .header("content-type", "application/json")
        .body("{}".to_owned())
        .map_err(|_| "Unable to create editor request".to_owned())?
        .send()
        .await
        .map_err(|_| "Unable to reach editor".to_owned())?;
    if response.ok() {
        Ok(())
    } else {
        Err(format!(
            "Unable to create editing project ({})",
            response.status()
        ))
    }
}

async fn save_editing_project_request(id: &str, timeline: serde_json::Value) -> Result<(), String> {
    let response = Request::put(&format!("/api/editing/projects/{id}"))
        .credentials(web_sys::RequestCredentials::Include)
        .header("content-type", "application/json")
        .body(serde_json::json!({"timeline":timeline}).to_string())
        .map_err(|_| "Unable to construct editor save".to_owned())?
        .send()
        .await
        .map_err(|_| "Unable to reach editor".to_owned())?;
    if response.ok() {
        Ok(())
    } else {
        Err(format!(
            "Unable to save editing project ({})",
            response.status()
        ))
    }
}

async fn move_edit_request(id: &str, direction: &str) -> Result<(), String> {
    let response = Request::post(&format!("/api/editing/projects/{id}/{direction}"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach editor".to_owned())?;
    if response.ok() {
        Ok(())
    } else {
        Err(format!(
            "Unable to apply {direction} ({})",
            response.status()
        ))
    }
}

async fn generate_auto_edit_request(recording_id: &str) -> Result<(), String> {
    let response = Request::post(&format!("/api/recordings/{recording_id}/editing/auto"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach automatic editor".to_owned())?;
    if response.ok() {
        Ok(())
    } else {
        Err(format!(
            "Automatic edit unavailable ({})",
            response.status()
        ))
    }
}

async fn start_render_request(project_id: &str) -> Result<String, String> {
    let response = Request::post(&format!("/api/editing/projects/{project_id}/render"))
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| "Unable to reach the rendering service".to_owned())?;
    if !response.ok() {
        return Err(format!("Render request failed ({})", response.status()));
    }
    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|_| "Invalid render job response".to_owned())?;
    value["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "Render job ID was missing".to_owned())
}

fn selected_episode() -> String {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item("fgl_selected_episode").ok().flatten())
        .unwrap_or_default()
}

fn persist_selected_episode(id: &str) {
    if let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        let _ = storage.set_item("fgl_selected_episode", id);
    }
}

fn media_pref(key: &str) -> Option<String> {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(key).ok().flatten())
}

fn persist_media_pref(key: &str, value: &str) {
    if let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        let _ = storage.set_item(key, value);
    }
}

fn invitation_url(code: &str, mode: &str, lan_url: &str) -> String {
    if code.is_empty() {
        return String::new();
    }
    let base = match mode {
        "local" => "http://localhost:7777",
        "lan" => lan_url,
        _ => "https://record.bluelizard.sbs",
    };
    format!("{base}/join/{code}")
}

fn copy_text(value: String) {
    spawn(async move {
        if let Some(clipboard) = web_sys::window().map(|window| window.navigator().clipboard()) {
            let _ = wasm_bindgen_futures::JsFuture::from(clipboard.write_text(&value)).await;
        }
    });
}
