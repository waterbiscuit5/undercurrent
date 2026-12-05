//! Talking to Spotify Soloist, the headless player, over its local WebSocket API.
//!
//! One connection stays open for the life of the app: Soloist pushes playback
//! events down it, and we send commands up it. If Soloist goes away (restart,
//! update) we keep retrying every couple of seconds.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iced::Subscription;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub const DEFAULT_WS: &str = "ws://127.0.0.1:24879";

/// Sends commands to Soloist through the open connection.
#[derive(Debug, Clone)]
pub struct Remote(mpsc::UnboundedSender<Value>);

impl Remote {
    fn send(&self, cmd: Value) {
        // If the connection just dropped, the command is lost; the UI shows
        // "disconnected" and the user can press again once it's back.
        let _ = self.0.send(cmd);
    }
    fn command(&self, name: &str) {
        self.send(json!({ "type": "command", "command": name }));
    }
    pub fn play_uri(&self, uri: &str) {
        self.send(json!({ "type": "command", "command": "play", "uri": uri }));
    }
    /// Queue a track to play after the current one (track URIs only).
    pub fn add_to_queue(&self, uri: &str) {
        self.send(json!({ "type": "command", "command": "add_to_queue", "uri": uri }));
    }
    pub fn resume(&self) {
        self.command("play");
    }
    pub fn pause(&self) {
        self.command("pause");
    }
    pub fn next(&self) {
        self.command("skip_next");
    }
    pub fn prev(&self) {
        self.command("skip_prev");
    }
    pub fn seek(&self, position_ms: u64) {
        self.send(json!({ "type": "command", "command": "seek", "position_ms": position_ms }));
    }
    pub fn set_volume(&self, volume: u8) {
        self.send(json!({ "type": "command", "command": "set_volume", "volume": volume }));
    }
    /// "off", "context" or "track". Soloist has two flags, so set both.
    pub fn set_repeat(&self, mode: &str) {
        let flag = |cmd: &str, on: bool| json!({ "type": "command", "command": cmd, "enabled": on });
        self.send(flag("set_repeat_track", mode == "track"));
        self.send(flag("set_repeat_context", mode == "context"));
    }
    /// Ask for the upcoming songs; the answer comes back as `queue_changed`.
    pub fn get_queue(&self, limit: u32) {
        self.send(json!({ "type": "command", "command": "get_queue", "limit": limit }));
    }
    pub fn set_shuffle(&self, enabled: bool) {
        self.send(json!({ "type": "command", "command": "set_shuffle", "enabled": enabled }));
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Connected(Remote),
    Disconnected(String),
    /// Any JSON event from Soloist (playback_state, track_changed, ...).
    Message(Value),
}

/// Keep a connection to Soloist open and report what happens on it.
pub fn subscription(ws_url: String) -> Subscription<Event> {
    Subscription::run_with(ws_url, |url| {
        let url = url.clone();
        iced::stream::channel(100, async move |mut out: iced::futures::channel::mpsc::Sender<Event>| {
            loop {
                match connect_async(url.as_str()).await {
                    Ok((ws, _)) => {
                        let (mut sink, mut stream) = ws.split();
                        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
                        let _ = out.try_send(Event::Connected(Remote(tx)));
                        let reason = loop {
                            tokio::select! {
                                msg = stream.next() => match msg {
                                    Some(Ok(Message::Text(text))) => {
                                        if let Ok(v) = serde_json::from_str::<Value>(&text) {
                                            let _ = out.send(Event::Message(v)).await;
                                        }
                                    }
                                    Some(Ok(_)) => {}
                                    Some(Err(e)) => break e.to_string(),
                                    None => break "Soloist closed the connection".to_string(),
                                },
                                cmd = rx.recv() => {
                                    let Some(cmd) = cmd else { continue };
                                    if let Err(e) = sink.send(Message::text(cmd.to_string())).await {
                                        break e.to_string();
                                    }
                                }
                            }
                        };
                        let _ = out.send(Event::Disconnected(reason)).await;
                    }
                    Err(e) => {
                        let _ = out
                            .send(Event::Disconnected(format!(
                                "can't reach Soloist ({e}); is it running? systemctl --user status soloist"
                            )))
                            .await;
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
    })
}
