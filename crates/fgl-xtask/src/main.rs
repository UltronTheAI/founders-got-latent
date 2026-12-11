use anyhow::{Context, Result, bail};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn main() -> Result<()> {
    let command = env::args().nth(1).unwrap_or_else(|| "help".into());
    match command.as_str() {
        "frontend" => build_frontend(),
        "validate-frontend" => validate_frontend(&frontend_dir()),
        "help" => {
            println!("cargo xtask frontend          Build and validate Dioxus Web assets");
            println!("cargo xtask validate-frontend  Validate the selected frontend bundle");
            Ok(())
        }
        other => bail!("unknown xtask command `{other}`; use `cargo xtask help`"),
    }
}

fn frontend_dir() -> PathBuf {
    env::var_os("FGL_FRONTEND_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/dx/fgl-ui/debug/web/public"))
}

fn build_frontend() -> Result<()> {
    let status = Command::new("dx")
        .args(["build", "--web", "-p", "fgl-ui"])
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .context("Dioxus CLI `dx` was not found; install it separately and rerun")?;
    if !status.success() {
        bail!("Dioxus frontend build failed with {status}; no frontend bundle was accepted")
    }
    validate_frontend(&frontend_dir())
}

fn validate_frontend(root: &Path) -> Result<()> {
    let index = root.join("index.html");
    if !index.is_file() {
        bail!("frontend bundle is missing {}", index.display());
    }
    let index_text = fs::read_to_string(&index)
        .with_context(|| format!("unable to read {}", index.display()))?;
    if (!index_text.contains("wasm/") && !index_text.contains("assets/"))
        || !index_text.contains("<div id=\"main\">")
    {
        bail!(
            "frontend index.html is not a Dioxus Web bundle: {}",
            index.display()
        );
    }
    let assets = root.join("assets");
    if !assets.is_dir() {
        bail!(
            "frontend bundle is missing its assets directory: {}",
            assets.display()
        );
    }
    let hashed_asset = fs::read_dir(&assets)?.filter_map(Result::ok).any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        name.contains("-dx") && entry.path().is_file()
    });
    if !hashed_asset {
        bail!(
            "frontend assets are not content-hashed under {}",
            assets.display()
        );
    }
    let bound_wasm = root.join("wasm").join("fgl-ui_bg.wasm").is_file();
    let hashed_wasm = fs::read_dir(&assets)?.filter_map(Result::ok).any(|entry| {
        entry
            .path()
            .extension()
            .is_some_and(|extension| extension == "wasm")
    });
    if !bound_wasm && !hashed_wasm {
        bail!(
            "frontend bundle is missing a generated WASM binary under {}",
            root.display()
        );
    }
    println!("validated frontend bundle: {}", root.display());
    Ok(())
}
