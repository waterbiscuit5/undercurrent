//! Spotify Web API: sign-in and reading your library.

use std::{
    collections::HashMap,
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
    // Starting a playlist/album from a chosen track on the Soloist device.
    "user-read-playback-state",
    "user-modify-playback-state",
    // Home page: "Jump back in" and recents.
    "user-read-recently-played",
    // Home page: On repeat, your top artists (and seeds for Last.fm).
    "user-top-read",
    // The ♥ button (save/remove songs) and adding songs to your playlists.
    "user-library-modify",
    "playlist-modify-public",
    "playlist-modify-private",
];
const API: &str = "https://api.spotify.com/v1";

/// Start of the error when Spotify can't be reached at all (e.g. just woke
/// from sleep and Wi-Fi isn't back yet): retry later, don't sign in again.
pub const OFFLINE: &str = "offline";

/// "15 h 8 min", "4 min", "30 s".
fn fmt_wait(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// Can we reach Spotify's login server at all?
async fn online() -> bool {
    reqwest::Client::new()
        .get("https://accounts.spotify.com/")
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .is_ok()
}

/// Forget the saved Spotify login (next sign-in opens the browser).
pub fn sign_out() -> Result<()> {
    match std::fs::remove_file(token_path()?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[derive(Deserialize)]
pub struct Config {
    pub client_id: String,
    pub soloist_ws: Option<String>,
    /// Soloist's Spotify Connect name (default "Undercurrent").
    pub device_name: Option<String>,
    /// Last.fm API key, for "Because you listen to…" rows (optional).
    pub lastfm_api_key: Option<String>,
    /// "harbor" always uses the built-in Harbor theme; otherwise Undercurrent
    /// follows the desktop's colours (Noctalia) when it can.
    pub theme: Option<String>,
}

pub fn load_config() -> Result<Config> {
    let path = dirs::config_dir()
        .context("no config dir")?
        .join("undercurrent/config.toml");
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
    /// Scopes this login was granted; if we now need more, sign in again.
    #[serde(default)]
    scopes: Vec<String>,
}

fn token_path() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .context("no cache dir")?
        .join("undercurrent/token.json"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub uri: String,
    #[serde(default)]
    pub owner: String,
    /// Owner's user id, to tell which playlists you can add songs to.
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub collaborative: bool,
    #[serde(default)]
    pub image_url: Option<String>,
}

/// A link to an album or artist (id + display name).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ref {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub uri: String,
    pub name: String,
    /// Artist names joined with ", " (for display).
    pub artists: String,
    #[serde(default)]
    pub artist_refs: Vec<Ref>,
    #[serde(default)]
    pub album: Option<Ref>,
    /// Album cover (~300 px), when the API includes it.
    #[serde(default)]
    pub image_url: Option<String>,
    pub duration_ms: u64,
}

/// An artist in search results.
#[derive(Debug, Clone)]
pub struct ArtistSummary {
    pub id: String,
    pub name: String,
    pub image_url: Option<String>,
}

/// An album as shown in lists (search results, an artist's discography).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlbumSummary {
    pub id: String,
    pub name: String,
    pub uri: String,
    pub artists: String,
    /// "album", "single" or "compilation".
    pub kind: String,
    pub year: String,
    #[serde(default)]
    pub image_url: Option<String>,
    /// Full release date ("2024", "2024-05" or "2024-05-17"), for sorting.
    #[serde(default)]
    pub released: String,
}

/// Something on the home page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum HomeEntry {
    Dj,
    Liked,
    Item(HomeItem),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HomeItem {
    pub kind: HomeKind,
    pub id: String,
    pub name: String,
    /// "Playlist · owner", "Album · artists", "Artist".
    pub subtitle: String,
    pub uri: String,
    pub image_url: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum HomeKind {
    Playlist,
    Album,
    Artist,
}

#[derive(Debug, Clone)]
pub struct Album {
    pub summary: AlbumSummary,
    pub artist_refs: Vec<Ref>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub uri: String,
    /// Profile photo (square); a ~320 px size when Spotify offers one.
    pub image_url: Option<String>,
    /// Stand-in for "top tracks" (that endpoint is 403): Spotify's search
    /// ranking for `artist:"Name"`, deduplicated, up to 10.
    pub popular: Vec<Track>,
    /// Albums, then singles/EPs, newest first within each.
    pub albums: Vec<AlbumSummary>,
    /// Why albums are missing, if loading them failed (e.g. rate limit).
    pub albums_error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchResults {
    pub tracks: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub artists: Vec<ArtistSummary>,
    pub playlists: Vec<Playlist>,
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
    /// Endpoints Spotify rate-limited (429), and until when. We don't ask
    /// again before then: retrying early can extend the block.
    blocked: Arc<std::sync::Mutex<HashMap<String, Instant>>>,
}

/// "artists/0WwSk…/albums?limit=10" -> "artists/{id}/albums": rate limits
/// apply per kind of request, not per artist.
fn endpoint_key(url: &str) -> String {
    let path = url.strip_prefix(API).unwrap_or(url);
    let path = path.split('?').next().unwrap_or_default();
    path.split('/')
        .map(|seg| if seg.len() >= 16 && seg.chars().all(|c| c.is_ascii_alphanumeric()) { "{id}" } else { seg })
        .collect::<Vec<_>>()
        .join("/")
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
            blocked: Arc::default(),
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
        let key = endpoint_key(url);
        self.not_blocked(&key)?;
        let token = self.access_token().await?;
        let resp = self.http.get(url).bearer_auth(token).send().await?;
        Ok(self.check(resp, key).await?.json().await?)
    }

    /// Refuse early if this endpoint is still rate-limited.
    fn not_blocked(&self, key: &str) -> Result<()> {
        if let Some(until) = self.blocked.lock().unwrap().get(key)
            && let Some(left) = until.checked_duration_since(Instant::now())
        {
            anyhow::bail!("Spotify is rate-limiting this ({key}) for another {}", fmt_wait(left));
        }
        Ok(())
    }

    /// Note a 429's Retry-After, and turn error statuses into errors that
    /// include Spotify's own message.
    async fn check(&self, resp: reqwest::Response, key: String) -> Result<reqwest::Response> {
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let secs = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(30);
            let wait = Duration::from_secs(secs);
            self.blocked.lock().unwrap().insert(key.clone(), Instant::now() + wait);
            log::warn!("rate limited on {key} for {}", fmt_wait(wait));
            anyhow::bail!("Spotify is rate-limiting this ({key}) for another {}", fmt_wait(wait));
        }
        let status = resp.status();
        if !status.is_success() {
            // Usually JSON ({"error":{"message":…}}), but some refusals (an
            // account that isn't on the developer app's list) are plain text.
            let text = resp.text().await.unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|b| b["error"]["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| text.trim().chars().take(200).collect());
            let msg = if msg.is_empty() { "no details".to_string() } else { msg };
            anyhow::bail!("{status} on {key}: {msg}");
        }
        Ok(resp)
    }

    /// Follow Spotify's `next` links and collect every page's items.
    async fn get_all(&self, first_url: String) -> Result<Vec<Value>> {
        self.get_pages(first_url, usize::MAX).await
    }

    /// Like `get_all`, but at most `max_pages` requests.
    async fn get_pages(&self, first_url: String, max_pages: usize) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        let mut url = Some(first_url);
        let mut pages = 0;
        while let Some(u) = url {
            pages += 1;
            if pages > max_pages {
                break;
            }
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
                parse_playlist(p)
            })
            .collect())
    }

    /// An album and all its tracks.
    pub async fn album(&self, id: &str) -> Result<Album> {
        let a = self.get(&format!("{API}/albums/{id}")).await?;
        let summary = parse_album(&a).context("unexpected album data")?;
        let album_ref = Ref { id: summary.id.clone(), name: summary.name.clone() };
        // The album's first page of tracks is inline; fetch the rest if there are more.
        let mut items: Vec<Value> = a["tracks"]["items"].as_array().cloned().unwrap_or_default();
        if let Some(next) = a["tracks"]["next"].as_str() {
            items.extend(self.get_all(next.to_string()).await?);
        }
        let tracks = items
            .iter()
            .filter_map(parse_track)
            .map(|mut t| {
                t.album = Some(album_ref.clone());
                t
            })
            .collect();
        Ok(Album { artist_refs: parse_refs(&a["artists"]), summary, tracks })
    }

    /// An artist's albums and singles. (Spotify no longer lets apps read an
    /// artist's top tracks or related artists: both return 403.)
    pub async fn artist(&self, id: &str) -> Result<Artist> {
        let a = self.get(&format!("{API}/artists/{id}")).await?;
        // This endpoint allows at most 10 per page; 5 pages (50 releases) is
        // plenty and keeps us clear of rate limits. The page still loads if
        // this fails.
        let (items, albums_error) = match self
            .get_pages(format!("{API}/artists/{id}/albums?include_groups=album,single&limit=10"), 5)
            .await
        {
            Ok(items) => (items, None),
            Err(e) => {
                log::warn!("albums for artist {id}: {e:#}");
                (Vec::new(), Some(format!("{e:#}")))
            }
        };
        let mut albums: Vec<AlbumSummary> = items.iter().filter_map(parse_album).collect();
        albums.sort_by(|x, y| (x.kind != "album").cmp(&(y.kind != "album")).then(y.year.cmp(&x.year)));
        let name = a["name"].as_str().unwrap_or("Artist").to_string();
        // Popular songs are nice-to-have: don't fail the whole page over them.
        let popular = self.artist_popular(id, &name).await.unwrap_or_else(|e| {
            log::warn!("popular songs for {name}: {e:#}");
            Vec::new()
        });
        // Images come largest first (640, 320, 160); 320 is plenty for a round photo.
        let image_url = pick_image(&a["images"], 160);
        Ok(Artist {
            id: id.to_string(),
            uri: a["uri"].as_str().unwrap_or_default().to_string(),
            image_url,
            name,
            popular,
            albums,
            albums_error,
        })
    }

    /// Approximate an artist's top songs by searching `artist:"Name"`, which
    /// Spotify ranks roughly by popularity. Two pages (search allows 10 per
    /// page), keep only songs by this artist, merge remaster/edit duplicates.
    async fn artist_popular(&self, id: &str, name: &str) -> Result<Vec<Track>> {
        let mut found: Vec<Track> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for offset in ["0", "10"] {
            let url = reqwest::Url::parse_with_params(
                &format!("{API}/search"),
                &[
                    ("q", format!("artist:\"{name}\"").as_str()),
                    ("type", "track"),
                    ("limit", "10"),
                    ("offset", offset),
                ],
            )?;
            let r = self.get(url.as_str()).await?;
            for t in r["tracks"]["items"].as_array().into_iter().flatten().filter_map(parse_track) {
                if t.artist_refs.iter().any(|a| a.id == id) && seen.insert(base_title(&t.name)) {
                    found.push(t);
                }
            }
            if found.len() >= 10 {
                break;
            }
        }
        found.truncate(10);
        Ok(found)
    }

    /// Recently played playlists/albums/artists, newest first, without repeats.
    /// Songs played from Liked Songs come back as `Liked`, DJ as `Dj`.
    pub async fn recent_contexts(&self) -> Result<Vec<HomeEntry>> {
        let r = self.get(&format!("{API}/me/player/recently-played?limit=50")).await?;
        let mut uris: Vec<String> = Vec::new();
        for item in r["items"].as_array().into_iter().flatten() {
            let ctx = &item["context"];
            let uri = match ctx["type"].as_str() {
                Some("collection") => "liked".to_string(),
                Some("playlist" | "album" | "artist") => match ctx["uri"].as_str() {
                    Some(u) => u.to_string(),
                    None => continue,
                },
                _ => continue, // played without a context (e.g. a queued song)
            };
            if !uris.contains(&uri) {
                uris.push(uri);
            }
        }
        // Look each one up in parallel; Spotify blocks the batch endpoints (403).
        let lookups = uris.iter().take(16).map(|uri| self.home_entry(uri));
        Ok(futures_util::future::join_all(lookups).await.into_iter().flatten().collect())
    }

    async fn home_entry(&self, uri: &str) -> Option<HomeEntry> {
        if uri == "liked" {
            return Some(HomeEntry::Liked);
        }
        if uri == DJ_URI {
            return Some(HomeEntry::Dj);
        }
        let mut parts = uri.splitn(3, ':').skip(1);
        let (kind, id) = (parts.next()?, parts.next()?);
        let item = match kind {
            "playlist" => {
                let Ok(p) = self.get(&format!("{API}/playlists/{id}?fields=name,uri,owner(display_name),images")).await
                else {
                    // Spotify's own playlists ("This Is …", mixes) are hidden from
                    // apps like this one; the public link preview still names them.
                    return self.playlist_preview(id).await.ok().map(|p| HomeEntry::Item(playlist_home_item(&p)));
                };
                let owner = p["owner"]["display_name"].as_str().unwrap_or_default();
                HomeItem {
                    kind: HomeKind::Playlist,
                    id: id.to_string(),
                    name: p["name"].as_str()?.to_string(),
                    subtitle: if owner.is_empty() { "Playlist".into() } else { format!("Playlist · {owner}") },
                    uri: uri.to_string(),
                    image_url: pick_image(&p["images"], 150),
                }
            }
            "album" => {
                let a = self.get(&format!("{API}/albums/{id}")).await.ok()?;
                HomeItem {
                    kind: HomeKind::Album,
                    id: id.to_string(),
                    name: a["name"].as_str()?.to_string(),
                    subtitle: format!("Album · {}", join_names(&parse_refs(&a["artists"]))),
                    uri: uri.to_string(),
                    image_url: pick_image(&a["images"], 150),
                }
            }
            "artist" => {
                let a = self.get(&format!("{API}/artists/{id}")).await.ok()?;
                HomeItem {
                    kind: HomeKind::Artist,
                    id: id.to_string(),
                    name: a["name"].as_str()?.to_string(),
                    subtitle: "Artist".into(),
                    uri: uri.to_string(),
                    image_url: pick_image(&a["images"], 150),
                }
            }
            _ => return None,
        };
        Some(HomeEntry::Item(item))
    }

    /// Search songs, albums, artists and playlists (Spotify allows 10 of each).
    pub async fn search(&self, query: &str) -> Result<SearchResults> {
        let url = reqwest::Url::parse_with_params(
            &format!("{API}/search"),
            &[("q", query), ("type", "track,album,artist,playlist"), ("limit", "10")],
        )?;
        let r = self.get(url.as_str()).await?;
        let items = |k: &str| r[k]["items"].as_array().cloned().unwrap_or_default();
        Ok(SearchResults {
            tracks: items("tracks").iter().filter_map(parse_track).collect(),
            albums: items("albums").iter().filter_map(parse_album).collect(),
            artists: items("artists").iter().filter_map(parse_artist_summary).collect(),
            // Spotify returns null entries here sometimes; parse_playlist skips them.
            playlists: items("playlists").iter().filter_map(parse_playlist).collect(),
        })
    }

    /// Albums you've saved to your library, newest saved first.
    pub async fn saved_albums(&self) -> Result<Vec<AlbumSummary>> {
        let items = self.get_all(format!("{API}/me/albums?limit=50")).await?;
        Ok(items.iter().filter_map(|i| parse_album(&i["album"])).collect())
    }

    /// Your most played songs; `range` is short_term (~4 weeks),
    /// medium_term (~6 months) or long_term.
    pub async fn top_tracks(&self, range: &str, limit: u32) -> Result<Vec<Track>> {
        let r = self.get(&format!("{API}/me/top/tracks?time_range={range}&limit={limit}")).await?;
        Ok(r["items"].as_array().into_iter().flatten().filter_map(parse_track).collect())
    }

    pub async fn top_artists(&self, range: &str, limit: u32) -> Result<Vec<ArtistSummary>> {
        let r = self.get(&format!("{API}/me/top/artists?time_range={range}&limit={limit}")).await?;
        Ok(r["items"].as_array().into_iter().flatten().filter_map(parse_artist_summary).collect())
    }

    /// An artist's newest album or single.
    pub async fn latest_release(&self, artist_id: &str) -> Result<Option<AlbumSummary>> {
        let r = self
            .get(&format!("{API}/artists/{artist_id}/albums?include_groups=album,single&limit=10"))
            .await?;
        Ok(r["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(parse_album)
            .max_by(|a, b| a.released.cmp(&b.released)))
    }

    /// Find an artist by name (for Last.fm suggestions): exact name match
    /// among the first few results, else the first result.
    pub async fn find_artist(&self, name: &str) -> Result<Option<ArtistSummary>> {
        let url = reqwest::Url::parse_with_params(
            &format!("{API}/search"),
            &[("q", name), ("type", "artist"), ("limit", "5")],
        )?;
        let r = self.get(url.as_str()).await?;
        let found: Vec<ArtistSummary> =
            r["artists"]["items"].as_array().into_iter().flatten().filter_map(parse_artist_summary).collect();
        let exact = found.iter().position(|a| a.name.eq_ignore_ascii_case(name));
        Ok(exact.or((!found.is_empty()).then_some(0)).map(|i| found[i].clone()))
    }

    /// Find a song by title and artist (for Last.fm suggestions).
    pub async fn find_track(&self, title: &str, artist: &str) -> Result<Option<Track>> {
        let q = format!("track:\"{title}\" artist:\"{artist}\"");
        let url = reqwest::Url::parse_with_params(
            &format!("{API}/search"),
            &[("q", q.as_str()), ("type", "track"), ("limit", "1")],
        )?;
        let r = self.get(url.as_str()).await?;
        Ok(r["tracks"]["items"].as_array().and_then(|a| a.first()).and_then(parse_track))
    }

    /// Name and cover of a playlist the Web API won't show us (Spotify's own:
    /// "This Is …", "Made for you" mixes, editorial ones), from the public link
    /// preview (oEmbed) that Spotify offers for embedding. No song list.
    pub async fn playlist_preview(&self, id: &str) -> Result<Playlist> {
        anyhow::ensure!(id.chars().all(|c| c.is_ascii_alphanumeric()), "not a playlist id: {id}");
        let url = format!("https://open.spotify.com/oembed?url=https%3A%2F%2Fopen.spotify.com%2Fplaylist%2F{id}");
        let v: Value = self
            .http
            .get(&url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(Playlist {
            id: id.to_string(),
            name: v["title"].as_str().context("no title in the link preview")?.to_string(),
            uri: format!("spotify:playlist:{id}"),
            owner: "Spotify".into(),
            owner_id: "spotify".into(),
            collaborative: false,
            image_url: v["thumbnail_url"].as_str().map(str::to_string),
        })
    }

    /// A playlist's name, owner and cover, for one whose songs Spotify won't
    /// show (someone else's): the details still come through. Spotify's own
    /// playlists are hidden completely, so fall back to the link preview.
    pub async fn playlist_info(&self, id: &str) -> Result<Playlist> {
        match self
            .get(&format!("{API}/playlists/{id}?fields=id,name,uri,owner(id,display_name),collaborative,images"))
            .await
        {
            Ok(v) => parse_playlist(&v).context("unexpected playlist data"),
            Err(_) => self.playlist_preview(id).await,
        }
    }

    /// Which of these (song/album/playlist URIs) are in your library. This
    /// works even for Spotify's own playlists, which apps can't otherwise see.
    pub async fn in_library(&self, uris: &[String]) -> Result<Vec<bool>> {
        let mut out = Vec::new();
        for chunk in uris.chunks(40) {
            let joined = chunk.join(",").replace(':', "%3A").replace(',', "%2C");
            let v = self.get(&format!("{API}/me/library/contains?uris={joined}")).await?;
            let flags: Vec<bool> = serde_json::from_value(v).context("unexpected library check answer")?;
            out.extend(flags);
        }
        Ok(out)
    }

    /// Your Spotify user id (to know which playlists are yours) and display name.
    pub async fn user_id(&self) -> Result<(String, String)> {
        let me = self.get(&format!("{API}/me")).await?;
        let id = me["id"].as_str().context("no id in /me")?.to_string();
        let name = me["display_name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&id).to_string();
        Ok((id, name))
    }

    /// Save something to your library or remove it: a song (Liked Songs), an
    /// album or someone else's playlist. Since February 2026 this is one
    /// `/me/library` endpoint taking URIs (the old `/me/tracks` PUT/DELETE is gone).
    pub async fn set_saved(&self, uri: &str, liked: bool) -> Result<()> {
        let url = format!("{API}/me/library?uris={}", uri.replace(':', "%3A"));
        let key = endpoint_key(&url);
        self.not_blocked(&key)?;
        let token = self.access_token().await?;
        let req = if liked { self.http.put(&url) } else { self.http.delete(&url) };
        // No body, but Spotify answers 411 Length Required without the header.
        let resp = req.bearer_auth(token).header(reqwest::header::CONTENT_LENGTH, 0).send().await?;
        self.check(resp, key).await?;
        Ok(())
    }

    /// Remove every copy of a song from a playlist (DELETE `/items`).
    pub async fn remove_from_playlist(&self, playlist_id: &str, uri: &str) -> Result<()> {
        let url = format!("{API}/playlists/{playlist_id}/items");
        let key = endpoint_key(&url);
        self.not_blocked(&key)?;
        let token = self.access_token().await?;
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(token)
            .json(&serde_json::json!({ "items": [{ "uri": uri }] }))
            .send()
            .await?;
        self.check(resp, key).await?;
        Ok(())
    }

    /// Add a song to the end of a playlist (`/items`, not the removed `/tracks`).
    pub async fn add_to_playlist(&self, playlist_id: &str, uri: &str) -> Result<()> {
        let url = format!("{API}/playlists/{playlist_id}/items");
        let key = endpoint_key(&url);
        self.not_blocked(&key)?;
        let token = self.access_token().await?;
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .json(&serde_json::json!({ "uris": [uri] }))
            .send()
            .await?;
        self.check(resp, key).await?;
        Ok(())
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

/// What to start playing through the Web API.
#[derive(Debug, Clone)]
pub enum PlayRequest {
    /// A playlist or album, starting at the given track.
    Context { context_uri: String, start_uri: String },
    /// A plain list of tracks (used for Liked Songs, which has no context URI).
    Tracks(Vec<String>),
}

impl Api {
    /// Find the Soloist device by its Connect name.
    async fn device_id(&self, name: &str) -> Result<String> {
        let devices = self.get(&format!("{API}/me/player/devices")).await?;
        devices["devices"]
            .as_array()
            .and_then(|d| d.iter().find(|d| d["name"].as_str() == Some(name)))
            .and_then(|d| d["id"].as_str())
            .map(str::to_string)
            .with_context(|| format!("Spotify doesn't list a device called \"{name}\"; is Soloist logged in?"))
    }

    /// Start playback on the named device.
    pub async fn play_on(&self, device: &str, req: PlayRequest) -> Result<()> {
        let id = self.device_id(device).await?;
        let body = match req {
            PlayRequest::Context { context_uri, start_uri } => serde_json::json!({
                "context_uri": context_uri,
                "offset": { "uri": start_uri },
            }),
            PlayRequest::Tracks(uris) => serde_json::json!({ "uris": uris }),
        };
        let token = self.access_token().await?;
        self.http
            .put(format!("{API}/me/player/play?device_id={id}"))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

fn parse_track(t: &Value) -> Option<Track> {
    // Skip local files and podcast episodes; Soloist plays Spotify tracks.
    if t["type"].as_str() != Some("track") {
        return None;
    }
    let artist_refs = parse_refs(&t["artists"]);
    Some(Track {
        uri: t["uri"].as_str()?.to_string(),
        name: t["name"].as_str().unwrap_or("?").to_string(),
        artists: join_names(&artist_refs),
        artist_refs,
        album: t["album"]["id"].as_str().map(|id| Ref {
            id: id.to_string(),
            name: t["album"]["name"].as_str().unwrap_or_default().to_string(),
        }),
        image_url: pick_image(&t["album"]["images"], 150),
        duration_ms: t["duration_ms"].as_u64().unwrap_or(0),
    })
}

fn parse_refs(v: &Value) -> Vec<Ref> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some(Ref {
                        id: x["id"].as_str()?.to_string(),
                        name: x["name"].as_str().unwrap_or("?").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// DJ's playlist URI (the Web API can't look it up, but Soloist plays it).
pub const DJ_URI: &str = "spotify:playlist:37i9dQZF1EYkqdzj48dyYq";

/// The smallest image at least `min` px wide; Spotify lists largest first and
/// sometimes gives one image with no size (playlist mosaics).
fn pick_image(images: &Value, min: u64) -> Option<String> {
    let list = images.as_array()?;
    list.iter()
        .filter(|i| i["width"].as_u64().is_some_and(|w| w >= min))
        .min_by_key(|i| i["width"].as_u64())
        .or(list.first())
        .and_then(|i| i["url"].as_str())
        .map(str::to_string)
}

/// "Money For Nothing (Single Edit) - 2022 Remaster" -> "money for nothing",
/// so versions of the same song count once.
fn base_title(name: &str) -> String {
    let cut = name.find(" - ").into_iter().chain(name.find(" (")).min().unwrap_or(name.len());
    name[..cut].trim().to_lowercase()
}

pub fn join_names(refs: &[Ref]) -> String {
    refs.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ")
}

fn parse_album(a: &Value) -> Option<AlbumSummary> {
    Some(AlbumSummary {
        id: a["id"].as_str()?.to_string(),
        name: a["name"].as_str().unwrap_or("Untitled").to_string(),
        uri: a["uri"].as_str()?.to_string(),
        artists: join_names(&parse_refs(&a["artists"])),
        kind: a["album_type"].as_str().unwrap_or("album").to_string(),
        year: a["release_date"].as_str().unwrap_or_default().chars().take(4).collect(),
        image_url: pick_image(&a["images"], 150),
        released: a["release_date"].as_str().unwrap_or_default().to_string(),
    })
}

fn parse_artist_summary(a: &Value) -> Option<ArtistSummary> {
    Some(ArtistSummary {
        id: a["id"].as_str()?.to_string(),
        name: a["name"].as_str()?.to_string(),
        image_url: pick_image(&a["images"], 150),
    })
}

/// A playlist as a Home/Recents entry.
pub fn playlist_home_item(p: &Playlist) -> HomeItem {
    HomeItem {
        kind: HomeKind::Playlist,
        id: p.id.clone(),
        name: p.name.clone(),
        subtitle: if p.owner.is_empty() { "Playlist".into() } else { format!("Playlist · {}", p.owner) },
        uri: p.uri.clone(),
        image_url: p.image_url.clone(),
    }
}

fn parse_playlist(p: &Value) -> Option<Playlist> {
    Some(Playlist {
        id: p["id"].as_str()?.to_string(),
        name: p["name"].as_str().unwrap_or("Untitled").to_string(),
        uri: p["uri"].as_str()?.to_string(),
        owner: p["owner"]["display_name"].as_str().unwrap_or_default().to_string(),
        owner_id: p["owner"]["id"].as_str().unwrap_or_default().to_string(),
        collaborative: p["collaborative"].as_bool().unwrap_or(false),
        image_url: pick_image(&p["images"], 150),
    })
}

/// Start of the error when a browser sign-in was called off (a newer one
/// started, or setup went Back): not a failure worth showing.
pub const SIGN_IN_CANCELLED: &str = "sign-in cancelled";

/// Counts browser sign-ins; one that finishes after a newer one started (or
/// after `cancel_browser_sign_in`) is stale and thrown away.
static SIGN_IN_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Whether a browser sign-in is waiting for Spotify's redirect right now.
static SIGN_IN_WAITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sign in through the browser. librespot-oauth waits for Spotify's redirect
/// with a blocking accept() on the redirect port that nothing can cancel, so:
/// it runs on a blocking thread (never an async worker), and any earlier wait
/// still holding the port is woken first, or this one couldn't listen and the
/// browser's answer would go to the old wait, whose PKCE secret doesn't match.
async fn browser_sign_in(client: librespot_oauth::OAuthClient) -> Result<librespot_oauth::OAuthToken> {
    use std::sync::atomic::Ordering::SeqCst;
    wake_waiting_sign_in().await;
    let generation = SIGN_IN_GEN.fetch_add(1, SeqCst) + 1;
    SIGN_IN_WAITING.store(true, SeqCst);
    let handle = tokio::runtime::Handle::current();
    let result = tokio::task::spawn_blocking(move || handle.block_on(client.get_access_token_async())).await;
    if SIGN_IN_GEN.load(SeqCst) == generation {
        SIGN_IN_WAITING.store(false, SeqCst);
    } else {
        anyhow::bail!("{SIGN_IN_CANCELLED}");
    }
    Ok(result.context("sign-in thread failed")??)
}

/// Call off a browser sign-in that's still waiting (setup's Back button).
pub async fn cancel_browser_sign_in() {
    wake_waiting_sign_in().await;
}

/// Mark any waiting sign-in stale and knock on the redirect port so its
/// accept() returns and frees the port. Then wait (briefly) for the port.
async fn wake_waiting_sign_in() {
    use std::sync::atomic::Ordering::SeqCst;
    if !SIGN_IN_WAITING.swap(false, SeqCst) {
        return;
    }
    SIGN_IN_GEN.fetch_add(1, SeqCst);
    let addr = REDIRECT_URI.trim_start_matches("http://").split('/').next().unwrap_or("127.0.0.1:8888").to_string();
    if let Ok(mut stream) = tokio::net::TcpStream::connect(&addr).await {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let _ = stream.write_all(b"GET /callback?error=cancelled HTTP/1.1\r\n\r\n").await;
        let mut sink = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut sink)).await;
    }
    // The old listener closes once it has answered; give the OS a moment.
    for _ in 0..20 {
        if std::net::TcpListener::bind(&addr).is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    log::warn!("the redirect port {addr} is still busy");
}

async fn fetch_token(client_id: &str) -> Result<Token> {
    let client = OAuthClientBuilder::new(client_id, REDIRECT_URI, SCOPES.to_vec())
        .open_in_browser()
        .with_custom_message("<h1>Undercurrent is signed in. You can close this tab.</h1>")
        .build()?;

    let path = token_path()?;
    let saved: Option<SavedToken> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());

    // A login from an older Undercurrent may lack scopes we need now.
    let saved = saved.filter(|s| SCOPES.iter().all(|w| s.scopes.iter().any(|h| h == w)));

    // Without internet the browser sign-in can't work either, and a failed
    // refresh doesn't mean the saved login is bad: report "offline" instead.
    let token = match saved {
        Some(s) => match client.refresh_token_async(&s.refresh_token).await {
            Ok(t) => t,
            Err(e) if !online().await => anyhow::bail!("{OFFLINE}: can't reach Spotify ({e})"),
            Err(e) => {
                log::warn!("saved login didn't work ({e}), signing in again");
                browser_sign_in(client).await?
            }
        },
        None if !online().await => anyhow::bail!("{OFFLINE}: can't reach Spotify"),
        None => browser_sign_in(client).await?,
    };

    // Spotify doesn't always hand back a new refresh token; keep the old one then.
    if !token.refresh_token.is_empty() {
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(
            &path,
            serde_json::to_string(&SavedToken {
                refresh_token: token.refresh_token.clone(),
                scopes: SCOPES.iter().map(|s| s.to_string()).collect(),
            })?,
        )?;
        // Only you can read the login (Windows already keeps it private to your user folder).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
    }

    Ok(Token {
        access: token.access_token,
        // Refresh a minute early so a request never races the expiry.
        expires: token.expires_at - Duration::from_secs(60),
    })
}

#[cfg(test)]
mod sign_in_tests {
    use super::*;

    fn client() -> librespot_oauth::OAuthClient {
        // No browser: the real library still binds the redirect port and waits.
        OAuthClientBuilder::new("test-client", REDIRECT_URI, vec!["user-read-private"]).build().unwrap()
    }

    /// Back in setup, or a second sign-in, must free a wait that nothing else
    /// would ever end (the browser tab was closed).
    #[tokio::test(flavor = "multi_thread")]
    async fn waiting_sign_in_can_be_called_off() {
        let first = tokio::spawn(browser_sign_in(client()));
        tokio::time::sleep(Duration::from_millis(300)).await;
        // A second sign-in replaces the first: the first ends as cancelled...
        let second = tokio::spawn(browser_sign_in(client()));
        let first = tokio::time::timeout(Duration::from_secs(5), first).await.expect("first wait never ended");
        assert!(first.unwrap().unwrap_err().to_string().starts_with(SIGN_IN_CANCELLED));
        // ...and the second got the port and is waiting; Back calls it off too.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(std::net::TcpListener::bind("127.0.0.1:8888").is_err(), "second sign-in isn't listening");
        cancel_browser_sign_in().await;
        let second = tokio::time::timeout(Duration::from_secs(5), second).await.expect("second wait never ended");
        assert!(second.unwrap().unwrap_err().to_string().starts_with(SIGN_IN_CANCELLED));
        assert!(std::net::TcpListener::bind("127.0.0.1:8888").is_ok(), "port still held");
    }
}
