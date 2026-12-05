//! On-disk copy of your library, so Rustify opens instantly with the last
//! known playlists and songs, then refreshes them from Spotify in the background.

use std::{collections::HashMap, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::spotify::{AlbumSummary, HomeEntry, Playlist, Track};

/// Bump when the format changes incompatibly; older caches are then ignored.
const VERSION: u32 = 1;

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
    /// Rustify; Spotify's own history misses most albums.
    #[serde(default)]
    pub played: Vec<HomeEntry>,
    /// Recent searches, newest first.
    #[serde(default)]
    pub searches: Vec<String>,
    /// Albums saved to your library.
    #[serde(default)]
    pub albums: Vec<AlbumSummary>,
}

fn path() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("rustify/library.json"))
}

pub fn load() -> Option<Library> {
    let lib: Library = serde_json::from_str(&std::fs::read_to_string(path()?).ok()?).ok()?;
    (lib.version == VERSION).then_some(lib)
}

pub fn save(lib: &mut Library) {
    lib.version = VERSION;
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
