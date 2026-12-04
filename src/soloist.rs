//! Talking to Spotify Soloist, the headless player, over its local WebSocket API.

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub const DEFAULT_WS: &str = "ws://127.0.0.1:24879";

/// Tell Soloist to play a track, album or playlist URI.
///
/// Opens a short-lived connection per command for now; the player bar
/// (step 3) will keep one connection open to receive live updates.
pub async fn play(ws_url: &str, uri: &str) -> Result<()> {
    let (mut ws, _) = connect_async(ws_url).await.with_context(|| {
        format!("can't reach Soloist at {ws_url}; is it running? (systemctl --user status soloist)")
    })?;
    ws.send(Message::text(
        json!({ "type": "command", "command": "play", "uri": uri }).to_string(),
    ))
    .await?;

    // Wait for Soloist to accept (or reject) the command.
    while let Some(msg) = ws.next().await {
        let Message::Text(text) = msg? else { continue };
        let ev: Value = serde_json::from_str(&text)?;
        match ev["type"].as_str() {
            Some("command_result") if ev["command"] == "play" => return Ok(()),
            Some("error") => bail!("Soloist: {}", ev["message"].as_str().unwrap_or("error")),
            _ => {}
        }
    }
    bail!("Soloist closed the connection")
}
