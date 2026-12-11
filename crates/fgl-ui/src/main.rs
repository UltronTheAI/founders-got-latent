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
                nav { Link { to: Route::Admin {}, "Overview" } Link { to: Route::Episodes {}, "Episodes" } Link { to: Route::Invitations {}, "Invitations" } Link { to: Route::Recordings {}, "Recordings" } Link { to: Route::Settings {}, "Settings" } }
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
    let mut title = use_signal(String::new);
    let mut number = use_signal(|| "1".to_string());
    let mut result = use_signal(|| None::<String>);
    let submit = move |_| {
        let title = title.read().clone();
        let number = number.read().parse::<i64>().unwrap_or(1);
        spawn(async move {
            let response = Request::post("/api/episodes")
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/json")
                .body(serde_json::json!({"number":number,"title":title}).to_string())
                .unwrap()
                .send()
                .await;
            result.set(Some(if response.as_ref().is_ok_and(|r| r.ok()) {
                "Episode created".into()
            } else {
                "Unable to create episode".into()
            }));
        });
    };
    rsx! { Page { title: "Episodes", subtitle: "Create and manage your interview episodes.", form { class: "panel form", onsubmit: move |event| { event.prevent_default(); submit(()); }, input { placeholder: "Episode number", value: "{number}", oninput: move |e| number.set(e.value()) } input { placeholder: "Episode title", value: "{title}", oninput: move |e| title.set(e.value()) } button { "Create episode" } if let Some(message)=result(){ p { class: "status", "{message}" } } } } }
}

#[component]
fn Invitations() -> Element {
    let mut local = use_signal(|| false);
    let mut episode = use_signal(String::new);
    let mut invitation = use_signal(|| None::<Invitation>);
    let mut error = use_signal(|| None::<String>);
    let create = move |_| {
        let id = episode.read().clone();
        let local_mode = local();
        spawn(async move {
            let response = Request::post(&format!("/api/episodes/{id}/invitations"))
                .credentials(web_sys::RequestCredentials::Include)
                .header("content-type", "application/json")
                .body(r#"{"kind":"founder"}"#)
                .unwrap()
                .send()
                .await;
            match response {
                Ok(response) if response.ok() => {
                    let value = response.json::<Invitation>().await.unwrap();
                    invitation.set(Some(if local_mode {
                        Invitation {
                            url: value
                                .url
                                .replace("https://record.bluelizard.sbs", "http://localhost:7777"),
                            ..value
                        }
                    } else {
                        value
                    }));
                }
                _ => error.set(Some("Create an episode and sign in first".into())),
            }
        });
    };
    rsx! { Page { title: "Invitations", subtitle: "Generate authenticated guest and founder invitations.", label { input { r#type: "checkbox", checked: local(), onchange: move |e| local.set(e.checked()) } " Local Mode — localhost links only work on this computer" } div { class: "panel form", input { placeholder: "Episode ID", value: "{episode}", oninput: move |e| episode.set(e.value()) } button { onclick: create, "Generate founder invitation" } if let Some(item)=invitation(){ p { class: "mono", "{item.kind}: {item.url}" } button { onclick: move |_| { let url=item.url.clone(); spawn(async move { if let Some(clipboard)=web_sys::window().map(|window|window.navigator().clipboard()) { let _=wasm_bindgen_futures::JsFuture::from(clipboard.write_text(&url)).await; } }); }, "Copy URL" } } if let Some(message)=error(){p{class:"error","{message}"}} } } }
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
