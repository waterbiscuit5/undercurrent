//! Last.fm: "similar artists" and "similar songs", from millions of
//! listeners' scrobbles. Spotify no longer gives apps like Undercurrent its
//! recommendations, so this is where "Because you listen to…" comes from.
//! Results are names only; Undercurrent looks them up on Spotify to show and play.
//!
//! Needs a free API key (https://www.last.fm/api/account/create) in
//! ~/.config/undercurrent/config.toml as `lastfm_api_key = "..."`.

use anyhow::Result;
use serde_json::Value;

const API: &str = "https://ws.audioscrobbler.com/2.0/";

async fn call(key: &str, params: &[(&str, &str)]) -> Result<Value> {
    let mut all = vec![("api_key", key), ("format", "json"), ("autocorrect", "1")];
    all.extend_from_slice(params);
    let url = reqwest::Url::parse_with_params(API, &all)?;
    let v: Value = reqwest::get(url).await?.error_for_status()?.json().await?;
    if let Some(msg) = v["message"].as_str() {
        anyhow::bail!("Last.fm: {msg}");
    }
    Ok(v)
}

/// Names of artists similar to `artist`, most similar first.
pub async fn similar_artists(key: &str, artist: &str, limit: u32) -> Result<Vec<String>> {
    let limit = limit.to_string();
    let v = call(key, &[("method", "artist.getsimilar"), ("artist", artist), ("limit", &limit)]).await?;
    Ok(v["similarartists"]["artist"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["name"].as_str().map(str::to_string))
        .collect())
}

/// (title, artist) of songs similar to the given one, most similar first.
pub async fn similar_tracks(key: &str, title: &str, artist: &str, limit: u32) -> Result<Vec<(String, String)>> {
    let limit = limit.to_string();
    let v = call(
        key,
        &[("method", "track.getsimilar"), ("track", title), ("artist", artist), ("limit", &limit)],
    )
    .await?;
    Ok(v["similartracks"]["track"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Some((t["name"].as_str()?.to_string(), t["artist"]["name"].as_str()?.to_string())))
        .collect())
}
