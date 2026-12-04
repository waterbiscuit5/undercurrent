//! Spotify Web API: sign-in and reading your library.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use librespot_oauth::OAuthClientBuilder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

const REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";
const SCOPES: &[&str] = &[
    "user-read-private",
    "user-library-read",
    "playlist-read-private",
    "playlist-read-collaborative",
];
const API: &str = "https://api.spotify.com/v1";

#[derive(Deserialize)]
pub struct Config {
    pub client_id: String,
    pub soloist_ws: Option<String>,
}

pub fn load_config() -> Result<Config> {
    let path = dirs::config_dir()
        .context("no config dir")?
        .join("rustify/config.toml");
    let text = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "couldn't read {}; create it with: client_id = \"<your Spotify app's Client ID>\"",
            path.display()
        )
    })?;
    Ok(toml::from_str(&text)?)
}

#[derive(Serialize, Deserialize)]
struct SavedToken {
    refresh_token: String,
}

fn token_path() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .context("no cache dir")?
        .join("rustify/token.json"))
}

#[derive(Debug, Clone)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub uri: String,
}

#[derive(Debug, Clone)]
pub struct Track {
    pub uri: String,
    pub name: String,
    pub artists: String,
    pub duration_ms: u64,
}

struct Token {
    access: String,
    expires: Instant,
}

/// A signed-in Web API client. Cheap to clone; refreshes its token by itself.
#[derive(Clone)]
pub struct Api {
    client_id: Arc<String>,
    token: Arc<Mutex<Token>>,
    http: reqwest::Client,
}

impl std::fmt::Debug for Api {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Api")
    }
}

impl Api {
    /// Sign in: reuse the saved refresh token, or open the browser if there isn't one.
    pub async fn sign_in(client_id: String) -> Result<Self> {
        let token = fetch_token(&client_id).await?;
        Ok(Self {
            client_id: Arc::new(client_id),
            token: Arc::new(Mutex::new(token)),
            http: reqwest::Client::new(),
        })
    }

    async fn access_token(&self) -> Result<String> {
        let mut tok = self.token.lock().await;
        if Instant::now() >= tok.expires {
            *tok = fetch_token(&self.client_id).await?;
        }
        Ok(tok.access.clone())
    }

    async fn get(&self, url: &str) -> Result<Value> {
        let token = self.access_token().await?;
        Ok(self
            .http
            .get(url)
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }

    /// Follow Spotify's `next` links and collect every page's items.
    async fn get_all(&self, first_url: String) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        let mut url = Some(first_url);
        while let Some(u) = url {
            let page = self.get(&u).await?;
            if let Some(arr) = page["items"].as_array() {
                items.extend(arr.iter().cloned());
            }
            url = page["next"].as_str().map(str::to_string);
        }
        Ok(items)
    }

    pub async fn playlists(&self) -> Result<Vec<Playlist>> {
        let items = self.get_all(format!("{API}/me/playlists?limit=50")).await?;
        Ok(items
            .iter()
            .filter_map(|p| {
                Some(Playlist {
                    id: p["id"].as_str()?.to_string(),
                    name: p["name"].as_str().unwrap_or("Untitled").to_string(),
                    uri: p["uri"].as_str()?.to_string(),
                })
            })
            .collect())
    }

    pub async fn liked_tracks(&self) -> Result<Vec<Track>> {
        let items = self.get_all(format!("{API}/me/tracks?limit=50")).await?;
        Ok(items.iter().filter_map(|i| parse_track(&i["track"])).collect())
    }

    /// Spotify only allows `/playlists/{id}/items` now (the old `/tracks` is 403),
    /// and each entry's track sits under `item`.
    pub async fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<Track>> {
        let items = self
            .get_all(format!("{API}/playlists/{playlist_id}/items?limit=50"))
            .await?;
        Ok(items.iter().filter_map(|i| parse_track(&i["item"])).collect())
    }
}

fn parse_track(t: &Value) -> Option<Track> {
    // Skip local files and podcast episodes; Soloist plays Spotify tracks.
    if t["type"].as_str() != Some("track") {
        return None;
    }
    Some(Track {
        uri: t["uri"].as_str()?.to_string(),
        name: t["name"].as_str().unwrap_or("?").to_string(),
        artists: t["artists"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x["name"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default(),
        duration_ms: t["duration_ms"].as_u64().unwrap_or(0),
    })
}

async fn fetch_token(client_id: &str) -> Result<Token> {
    let client = OAuthClientBuilder::new(client_id, REDIRECT_URI, SCOPES.to_vec())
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
        None => client.get_access_token_async().await?,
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

    Ok(Token {
        access: token.access_token,
        // Refresh a minute early so a request never races the expiry.
        expires: token.expires_at - Duration::from_secs(60),
    })
}
