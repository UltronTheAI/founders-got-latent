#![allow(unused_braces, unreachable_code)]

use dioxus::prelude::*;
use dioxus_router::{Link, Outlet, Routable, Router, use_navigator};
use fgl_ui::{Episode, Invitation};
use gloo_net::http::Request;

const STYLE: Asset = asset!("/assets/app.css");
const FAVICON: Asset = asset!("/assets/favicon.svg");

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
    rsx! { document::Title { "Founders Got Latent" } document::Link { rel: "icon", href: FAVICON } document::Link { rel: "stylesheet", href: STYLE } Router::<Route> {} }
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
    let logout = move |_| {
        let nav = nav;
        spawn(async move {
            let _ = Request::post("/api/logout")
                .credentials(web_sys::RequestCredentials::Include)
                .send()
                .await;
            nav.push(Route::Login {});
        });
    };
    rsx! {
        div { class: "app-shell",
            aside { class: "sidebar",
                div { class: "brand", "FGL" }
                nav { Link { to: Route::Admin {}, "Overview" } Link { to: Route::Episodes {}, "Episodes" } Link { to: Route::Invitations {}, "Invitations" } Link { to: Route::Studio { id: selected_episode() }, "Studio" } Link { to: Route::Recordings {}, "Recordings" } Link { to: Route::Settings {}, "Settings" } }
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
    rsx! { Page { title: "Overview", subtitle: "Your production system at a glance.",
        div { class: "metrics", Metric { label: "Current episode", value: current } Metric { label: "Host", value: host } Metric { label: "GPU", value: gpu.to_string() } Metric { label: "FFmpeg", value: ffmpeg.to_string() } }
        div { class: "panel-grid", Panel { title: "Episode queue", body: "Create an episode to begin managing invitations and the founder queue." } Panel { title: "System health", body: "SQLite readiness and media-tool availability are reported by the backend." } }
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
            if !items.is_empty() { section { class: "panel", h2 { "Episodes" }, div { class: "episode-list", for item in items.iter() { article { class: "episode-card", h3 { "Episode {item.number}: {item.title}" }, p { class: "muted", "{item.state}" }, p { "{item.description}" }, div { class: "actions", Link { to: Route::EpisodeDetails { id: item.id.clone() }, "Open" } Link { to: Route::Studio { id: item.id.clone() }, "Open Studio" } Link { to: Route::Invitations {}, "Manage Participants" } } } } } } }
        }
    } }
}

#[component]
fn Invitations() -> Element {
    let episodes = use_resource(|| async { fetch_episodes().await });
    let mut selected = use_signal(selected_episode);
    let invitations = use_resource(move || {
        let id = selected.read().clone();
        async move { fetch_invitations(&id).await }
    });
    let mut mode = use_signal(|| "public".to_string());
    rsx! { Page { title: "Invitations", subtitle: "Guest and founder slots for the selected episode.",
        label { "Episode " select { value: "{selected}", onchange: move |e| { selected.set(e.value()); persist_selected_episode(&e.value()); }, option { value: "", "Select an episode" } if let Some(Ok(items)) = episodes.read().as_ref() { for item in items { option { value: "{item.id}", "Episode {item.number}: {item.title}" } } } } }
        div { class: "panel form", label { "Invitation URL mode" } select { value: "{mode}", onchange: move |e| mode.set(e.value()), option { value: "public", "Public" } option { value: "lan", "LAN" } option { value: "local", "Local" } } p { class: "muted", "Local links only work on the computer hosting FGL." } }
        if invitations.read().is_none() { p { class: "muted", "Loading invitations…" } }
        if let Some(Err(message)) = invitations.read().as_ref() { p { class: "error", "{message}" } }
        if let Some(Ok(items)) = invitations.read().as_ref() { if items.is_empty() { p { class: "muted", "No invitations for this episode." } } if !items.is_empty() { section { class: "panel", h2 { "Participant slots ({items.len()})" }, for item in items.iter().cloned() { InvitationEditor { item, mode: mode() } } } } }
    } }
}

#[component]
fn InvitationEditor(item: Invitation, mode: String) -> Element {
    let mut value = use_signal(|| item.clone());
    let current = value.read().clone();
    let link = invitation_url(&current.code, &mode);
    rsx! { div { class: "invitation-row", h3 { "{current.slot_label}" }, p { class: "muted", "{current.kind} · {current.designation} · {current.company}" }, input { placeholder: "Participant name", value: "{current.slot_label}", oninput: move |e| value.write().slot_label = e.value() }, input { placeholder: "Professional designation", value: "{current.designation}", oninput: move |e| value.write().designation = e.value() }, input { placeholder: "Company", value: "{current.company}", oninput: move |e| value.write().company = e.value() }, p { class: "mono", if link.is_empty() { "Invitation secret is only returned when generated; existing hashed secrets cannot be redisplayed." } else { "{link}" } }, button { onclick: move |_| { let item = value.read().clone(); if let Some(id) = item.id.clone() { spawn(async move { let _ = Request::put(&format!("/api/invitations/{id}")).credentials(web_sys::RequestCredentials::Include).header("content-type","application/json").body(serde_json::json!({"name":item.slot_label,"designation":item.designation,"company":item.company}).to_string()).unwrap().send().await; }); } }, "Save participant" }, if !link.is_empty() { button { onclick: move |_| copy_text(link.clone()), "Copy URL" } } } }
}

#[component]
fn EpisodeDetails(id: String) -> Element {
    let episode_id = id.clone();
    let episode = use_resource(move || {
        let id = episode_id.clone();
        async move {
            fetch_episodes()
                .await
                .ok()
                .and_then(|items| items.into_iter().find(|item| item.id == id))
        }
    });
    let invitations = use_resource(move || {
        let id = id.clone();
        async move { fetch_invitations(&id).await }
    });
    rsx! { Page { title: "Episode details", subtitle: "Review participants, invitations and studio controls.",
        if episode.read().is_none() { p { class: "muted", "Loading episode…" } }
        if let Some(Some(item)) = episode.read().as_ref() { section { class: "panel", h2 { "Episode {item.number}: {item.title}" }, p { "{item.description}" }, p { class: "muted", "State: {item.state}" }, div { class: "actions", Link { to: Route::Studio { id: item.id.clone() }, "Open Studio" } Link { to: Route::Invitations {}, "Manage Participants" } } } }
        if let Some(None) = episode.read().as_ref() { p { class: "error", "Episode not found or could not be loaded." } }
        if invitations.read().is_none() { p { class: "muted", "Loading participant slots…" } }
        if let Some(Err(message)) = invitations.read().as_ref() { p { class: "error", "{message}" } }
        if let Some(Ok(items)) = invitations.read().as_ref() { section { class: "panel", h2 { "Participant slots ({items.len()})" }, for item in items { div { class: "status-row", span { "{item.slot_label}" }, span { class: "muted", "{item.kind} · {item.designation} · {item.company}" } } } } }
    } }
}

#[component]
fn Studio(id: String) -> Element {
    rsx! { Page { title: "Studio", subtitle: "Episode {id}", div { class: "studio-grid", div { class: "presentation", "Screen share region" } div { class: "participants", for role in ["Host", "Guest one", "Guest two", "Founder"] { div { class: "participant", "{role}" } } } } } }
}
#[component]
fn Recordings() -> Element {
    rsx! { Page { title: "Recordings", subtitle: "Raw and exported media will appear here." } }
}
#[component]
fn Settings() -> Element {
    let mut full_name = use_signal(String::new);
    let mut display_name = use_signal(String::new);
    let mut designation = use_signal(String::new);
    let mut company = use_signal(String::new);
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
        }
    });
    let save = move |_| {
        let body = serde_json::json!({"full_name":full_name.read().clone(),"display_name":display_name.read().clone(),"designation":designation.read().clone(),"company":company.read().clone(),"biography":"","website":""});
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
    rsx! { Page { title: "Settings", subtitle: "Host profile and invitation behavior.", section { class: "panel form", h2 { "Host profile" } input { placeholder: "Full name", value: "{full_name}", oninput: move |e| full_name.set(e.value()) } input { placeholder: "Display name", value: "{display_name}", oninput: move |e| display_name.set(e.value()) } input { placeholder: "Designation", value: "{designation}", oninput: move |e| designation.set(e.value()) } input { placeholder: "Company", value: "{company}", oninput: move |e| company.set(e.value()) } button { onclick: save, "Save host profile" } h2 { "Invitation URL mode" } select { value: "{mode}", onchange: move |e| mode.set(e.value()), option { value: "public", "Public" } option { value: "lan", "LAN" } option { value: "local", "Local" } } button { onclick: save_mode, "Save URL mode" } if let Some(message)=status(){p{class:"status","{message}"}} } } }
}
#[component]
fn Join(code: String) -> Element {
    rsx! { Page { title: "Join episode", subtitle: "Invitation {code}", p { "Confirm your display name and device permissions to continue." } Link { to: Route::Waiting { id: code }, "Continue to waiting room" } } }
}
#[component]
fn Ready(id: String) -> Element {
    rsx! { Page { title: "You're up next", subtitle: "Episode {id}", button { "Enter the show" } } }
}
#[component]
fn Waiting(id: String) -> Element {
    rsx! { Page { title: "Waiting room", subtitle: "Episode {id}", p { "Your queue position and connection status will appear here." } } }
}
#[component]
fn Room(id: String) -> Element {
    rsx! { Page { title: "Participant room", subtitle: "Episode {id}", p { "Camera and microphone readiness will appear here." } } }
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

fn invitation_url(code: &str, mode: &str) -> String {
    if code.is_empty() {
        return String::new();
    }
    let base = match mode {
        "local" => "http://localhost:7777",
        "lan" => "http://127.0.0.1:7777",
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
