//! On-disk copy of your library, so Undercurrent opens instantly with the last
//! known playlists and songs, then refreshes them from Spotify in the background.

use std::{collections::HashMap, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::spotify::{AlbumSummary, HomeEntry, Playlist, Track};

/// Bump when the format changes incompatibly; older caches are then ignored.
const VERSION: u32 = 1;

/// Spotify's terms allow only temporary caching of its content. The cache is
/// rewritten (fresh from Spotify) every time Undercurrent runs; one that hasn't
/// been touched for this long is thrown away instead of being kept forever.
pub const MAX_AGE_MS: u64 = 30 * 24 * 3600 * 1000;

#[derive(Serialize, Deserialize, Default)]
pub struct Library {
    #[serde(default)]
    pub version: u32,
    pub playlists: Vec<Playlist>,
    pub liked: Option<Vec<Track>>,
    /// Track lists of playlists you've opened, by playlist id.
    pub playlist_tracks: HashMap<String, Vec<Track>>,
    /// Home page entries (recently played), so Home shows instantly too.
    #[serde(default)]
    pub home: Vec<HomeEntry>,
    /// What you've played (albums, playlists, ...), newest first, as seen by
    /// Undercurrent; Spotify's own history misses most albums.
    #[serde(default)]
    pub played: Vec<HomeEntry>,
    /// Recent searches, newest first.
    #[serde(default)]
    pub searches: Vec<String>,
    /// Albums saved to your library.
    #[serde(default)]
    pub albums: Vec<AlbumSummary>,
    /// "Latest from your artists" and when it was fetched (Unix ms); it takes
    /// ~10 requests, so it's refreshed at most every 12 hours.
    #[serde(default)]
    pub latest: Vec<AlbumSummary>,
    #[serde(default)]
    pub latest_at: u64,
    /// When this cache was last written (Unix ms); 0 in caches from before
    /// this field existed (treated as fresh, and stamped on the next save).
    #[serde(default)]
    pub saved_at: u64,
    /// Spotify's own playlists in your library. The Web API won't list them,
    /// so Undercurrent keeps its own list (ones you pin, and ones Spotify
    /// confirms you saved). Your choice, so it outlives the 30-day expiry.
    #[serde(default)]
    pub pinned: Vec<Playlist>,
    /// Ids of Spotify playlists you removed in Undercurrent; Spotify won't let
    /// apps remove them, so don't put them back when it still says "saved".
    #[serde(default)]
    pub unpinned: Vec<String>,
    /// Playlists whose songs were pieced together from Soloist's queue (the
    /// songs themselves are in `playlist_tracks`), and whether heard on shuffle.
    #[serde(default)]
    pub queue_lists: HashMap<String, bool>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn path() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("undercurrent/library.json"))
}

pub fn load() -> Option<Library> {
    let path = path()?;
    let lib: Library = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
    if lib.version != VERSION {
        return None;
    }
    if lib.saved_at != 0 && now_ms().saturating_sub(lib.saved_at) > MAX_AGE_MS {
        // Too old: drop Spotify's content, keep only your own recent searches.
        log::info!("library cache is over 30 days old; starting fresh");
        let _ = std::fs::remove_file(&path);
        return Some(Library {
            version: VERSION,
            searches: lib.searches,
            pinned: lib.pinned,
            unpinned: lib.unpinned,
            ..Library::default()
        })
        .filter(|l| !l.searches.is_empty() || !l.pinned.is_empty() || !l.unpinned.is_empty());
    }
    Some(lib)
}

pub fn save(lib: &mut Library) {
    lib.version = VERSION;
    lib.saved_at = now_ms();
    let Some(path) = path() else { return };
    let result = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap())?;
        // Write to a temp file and rename, so a crash never leaves half a file.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(lib)?)?;
        std::fs::rename(&tmp, &path)
    })();
    if let Err(e) = result {
        log::warn!("couldn't save library cache: {e}");
    }
}
