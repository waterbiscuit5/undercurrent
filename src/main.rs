//! Rustify, step 1: sign in and play one song.
//!
//! Audio comes from Spotify Soloist (official headless player, running as a
//! systemd user service with its WebSocket API on 127.0.0.1:24879).
//! Rustify reads your library through the Web API and tells Soloist what to play.
//!
//! Usage: `cargo run --release [spotify:track:ID]`
//! With no argument it plays your most recently liked song.

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use librespot_oauth::OAuthClientBuilder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_tungstenite::{connect_async, tungstenite::Message};

const REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";
const SCOPES: &[&str] = &[
    "user-read-private",
    "user-library-read",
    "playlist-read-private",
    "playlist-read-collaborative",
];
const DEFAULT_SOLOIST_WS: &str = "ws://127.0.0.1:24879";

#[derive(Deserialize)]
struct Config {
    client_id: String,
    soloist_ws: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SavedToken {
    refresh_token: String,
}

fn config_path() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("no config dir")?
        .join("rustify/config.toml"))
}

fn token_path() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .context("no cache dir")?
        .join("rustify/token.json"))
}

fn load_config() -> Result<Config> {
    let path = config_path()?;
    let text = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "couldn't read {}; create it with: client_id = \"<your Spotify app's Client ID>\"",
            path.display()
        )
    })?;
    Ok(toml::from_str(&text)?)
}

/// Get a fresh Web API access token: reuse the saved refresh token if we have
/// one, otherwise do the browser sign-in.
async fn access_token(cfg: &Config) -> Result<String> {
    let client = OAuthClientBuilder::new(&cfg.client_id, REDIRECT_URI, SCOPES.to_vec())
        .open_in_browser()
        .with_custom_message("<h1>Rustify is signed in. You can close this tab.</h1>")
        .build()?;

    let path = token_path()?;
    let saved: Option<SavedToken> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());

    let token = match saved {
        Some(s) => match client.refresh_token_async(&s.refresh_token).await {
            Ok(t) => t,
            Err(e) => {
                log::warn!("saved login didn't work ({e}), signing in again");
                client.get_access_token_async().await?
            }
        },
        None => {
            println!("Opening your browser to sign in to Spotify...");
            client.get_access_token_async().await?
        }
    };

    // Spotify doesn't always hand back a new refresh token; keep the old one then.
    if !token.refresh_token.is_empty() {
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(
            &path,
            serde_json::to_string(&SavedToken {
                refresh_token: token.refresh_token.clone(),
            })?,
        )?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }

    Ok(token.access_token)
}

/// Ask the Web API for the most recently liked song.
async fn latest_liked_track(token: &str) -> Result<(String, String)> {
    let resp: Value = reqwest::Client::new()
        .get("https://api.spotify.com/v1/me/tracks?limit=1")
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let track = &resp["items"][0]["track"];
    let uri = track["uri"]
        .as_str()
        .ok_or_else(|| anyhow!("you have no liked songs; pass a spotify:track:... URI instead"))?;
    let name = format!(
        "{} – {}",
        track["name"].as_str().unwrap_or("?"),
        track["artists"][0]["name"].as_str().unwrap_or("?")
    );
    Ok((uri.to_string(), name))
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("rustify=info"))
        .init();

    let cfg = load_config()?;
    let token = access_token(&cfg).await?;
    println!("Signed in.");

    let (uri, label) = match std::env::args().nth(1) {
        Some(uri) => (uri.clone(), uri),
        None => {
            let (uri, name) = latest_liked_track(&token).await?;
            println!("Web API works: your latest liked song is {name}");
            (uri, name)
        }
    };

    let ws_url = cfg.soloist_ws.as_deref().unwrap_or(DEFAULT_SOLOIST_WS);
    let (mut ws, _) = connect_async(ws_url).await.with_context(|| {
        format!("can't reach Soloist at {ws_url}; is it running? (systemctl --user status soloist)")
    })?;
    println!("Connected to Soloist.");

    ws.send(Message::text(
        json!({ "type": "command", "command": "play", "uri": uri }).to_string(),
    ))
    .await?;

    // Watch Soloist's events until it reports our track playing (or 15 s pass).
    // Soloist sends the track and the play status in separate events, so
    // remember once we've seen our track, then wait for "playing".
    let deadline = tokio::time::sleep(Duration::from_secs(15));
    tokio::pin!(deadline);
    let mut saw_track = false;
    loop {
        tokio::select! {
            msg = ws.next() => {
                let Some(msg) = msg else { bail!("Soloist closed the connection") };
                let Message::Text(text) = msg? else { continue };
                let ev: Value = serde_json::from_str(&text)?;
                log::debug!("soloist: {ev}");
                saw_track |= text.contains(uri.as_str());
                match ev["type"].as_str() {
                    Some("auth_state") if ev["logged_in"] == false => {
                        bail!("Soloist isn't logged in; pick \"Rustify\" once from the Spotify app to pair it")
                    }
                    Some("error") => bail!("Soloist error: {}", ev["message"]),
                    Some("playback_state" | "playback_changed")
                        if ev["status"] == "playing" && saw_track =>
                    {
                        println!("▶ Playing {label}");
                        return Ok(());
                    }
                    _ => {}
                }
            }
            _ = &mut deadline => bail!("sent the play command but Soloist never reported it playing"),
        }
    }
}
