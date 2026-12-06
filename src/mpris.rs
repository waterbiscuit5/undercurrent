//! The system's media controls: media keys, headphone buttons, and the
//! "now playing" panels (Linux top bars and widgets; Windows' media overlay and
//! lock screen; macOS's Control Centre). Soloist doesn't register itself, so
//! Undercurrent does it on its behalf.
//!
//! Linux uses MPRIS on D-Bus (mpris-server). Windows and macOS use souvlaki,
//! which wraps their media APIs; Windows needs the app window's handle (HWND).
//!
//! The mpris-server player is single-threaded, while iced runs its work across
//! threads, so the player lives on its own thread and we talk to it through
//! channels: `State` snapshots go in, `Command`s (button presses) come out.

#[cfg(target_os = "linux")]
use std::time::Duration;

use iced::Subscription;
#[cfg(target_os = "linux")]
use iced::futures::SinkExt;
#[cfg(target_os = "linux")]
use mpris_server::{LoopStatus, Metadata, PlaybackStatus, Player, Time, TrackId};
use tokio::sync::mpsc;

/// What MPRIS clients should see. Sent whenever it might have changed; the
/// player thread only touches D-Bus properties that actually differ.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub uri: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub duration_ms: u64,
    pub art_url: Option<String>,
    pub playing: bool,
    pub volume: u8,
    pub shuffle: bool,
    /// "off", "context" or "track".
    pub repeat: String,
    pub can_prev: bool,
    pub can_next: bool,
}

#[derive(Debug, Clone)]
pub enum Update {
    State(State),
    /// Current position; clients poll it, so keep it fresh while playing.
    Position(u64),
    /// The user jumped to a new position (tells clients not to extrapolate).
    Seeked(u64),
}

/// Requests from media keys, headphones, the top bar, etc.
#[derive(Debug, Clone)]
pub enum Command {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
    /// Relative seek in milliseconds (may be negative).
    SeekBy(i64),
    /// Absolute position in milliseconds.
    SetPosition(u64),
    SetVolume(u8),
    SetShuffle(bool),
    /// "off", "context" or "track".
    SetRepeat(String),
    Raise,
}

#[derive(Debug, Clone)]
pub enum Event {
    Ready(Handle),
    Command(Command),
    Failed(String),
}

/// Sends updates to the MPRIS player thread.
#[derive(Debug, Clone)]
pub struct Handle(mpsc::UnboundedSender<Update>);

impl Handle {
    pub fn send(&self, update: Update) {
        let _ = self.0.send(update);
    }
}

/// Windows and macOS. `hwnd` is the app window's handle, which Windows needs
/// (so there's nothing to do there until it's known); macOS ignores it.
#[cfg(not(target_os = "linux"))]
pub fn subscription(hwnd: Option<isize>) -> Subscription<Event> {
    if cfg!(windows) && hwnd.is_none() {
        return Subscription::none();
    }
    Subscription::run_with(hwnd, |h| os::stream(*h))
}

#[cfg(target_os = "linux")]
pub fn subscription(_hwnd: Option<isize>) -> Subscription<Event> {
    Subscription::run(|| {
        iced::stream::channel(32, async |mut out: iced::futures::channel::mpsc::Sender<Event>| {
            let (update_tx, update_rx) = mpsc::unbounded_channel();
            let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
            let (err_tx, mut err_rx) = mpsc::unbounded_channel::<String>();

            std::thread::Builder::new()
                .name("mpris".into())
                .spawn(move || {
                    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                        Ok(rt) => rt,
                        Err(e) => return drop(err_tx.send(e.to_string())),
                    };
                    let local = tokio::task::LocalSet::new();
                    if let Err(e) = local.block_on(&rt, serve(update_rx, cmd_tx)) {
                        let _ = err_tx.send(e.to_string());
                    }
                })
                .expect("spawn mpris thread");

            let _ = out.send(Event::Ready(Handle(update_tx))).await;
            loop {
                tokio::select! {
                    Some(cmd) = cmd_rx.recv() => { let _ = out.send(Event::Command(cmd)).await; }
                    Some(err) = err_rx.recv() => {
                        let _ = out.send(Event::Failed(err)).await;
                        break;
                    }
                    else => break,
                }
            }
            std::future::pending::<()>().await;
        })
    })
}

#[cfg(target_os = "linux")]
async fn serve(
    mut updates: mpsc::UnboundedReceiver<Update>,
    cmds: mpsc::UnboundedSender<Command>,
) -> mpris_server::zbus::Result<()> {
    // Bus name org.mpris.MediaPlayer2.undercurrent; desktop entry links it to undercurrent.desktop.
    let player = Player::builder("undercurrent")
        .identity("Undercurrent")
        .desktop_entry("undercurrent")
        .can_raise(true)
        .can_play(true)
        .can_pause(true)
        .can_seek(true)
        .can_control(true)
        .build()
        .await?;

    let send = |c: Command| {
        let tx = cmds.clone();
        move |_: &Player| {
            let _ = tx.send(c.clone());
        }
    };
    player.connect_play_pause(send(Command::PlayPause));
    player.connect_play(send(Command::Play));
    player.connect_pause(send(Command::Pause));
    player.connect_stop(send(Command::Pause));
    player.connect_next(send(Command::Next));
    player.connect_previous(send(Command::Previous));
    player.connect_raise(send(Command::Raise));
    {
        let tx = cmds.clone();
        player.connect_seek(move |_, offset| {
            let _ = tx.send(Command::SeekBy(offset.as_micros() / 1000));
        });
    }
    {
        let tx = cmds.clone();
        player.connect_set_position(move |_, _, pos| {
            let _ = tx.send(Command::SetPosition((pos.as_micros() / 1000).max(0) as u64));
        });
    }
    {
        let tx = cmds.clone();
        player.connect_set_volume(move |_, v| {
            let _ = tx.send(Command::SetVolume((v.clamp(0.0, 1.0) * 100.0).round() as u8));
        });
    }
    {
        let tx = cmds.clone();
        player.connect_set_shuffle(move |_, on| {
            let _ = tx.send(Command::SetShuffle(on));
        });
    }
    {
        let tx = cmds.clone();
        player.connect_set_loop_status(move |_, status| {
            let mode = match status {
                LoopStatus::None => "off",
                LoopStatus::Track => "track",
                LoopStatus::Playlist => "context",
            };
            let _ = tx.send(Command::SetRepeat(mode.into()));
        });
    }

    tokio::task::spawn_local(player.run());

    let mut last = State::default();
    while let Some(update) = updates.recv().await {
        match update {
            Update::Position(ms) => player.set_position(Time::from_millis(ms as i64)),
            Update::Seeked(ms) => {
                player.set_position(Time::from_millis(ms as i64));
                player.seeked(Time::from_millis(ms as i64)).await?;
            }
            Update::State(s) => {
                apply(&player, &last, &s).await?;
                last = s;
            }
        }
    }
    // App closed: give in-flight D-Bus replies a moment, then drop the player.
    tokio::time::sleep(Duration::from_millis(50)).await;
    Ok(())
}

#[cfg(target_os = "linux")]
async fn apply(player: &Player, old: &State, new: &State) -> mpris_server::zbus::Result<()> {
    let track_changed = old.uri != new.uri
        || old.title != new.title
        || old.artists != new.artists
        || old.album != new.album
        || old.duration_ms != new.duration_ms
        || old.art_url != new.art_url;
    if track_changed {
        let mut meta = Metadata::builder()
            .title(new.title.clone())
            .artist(new.artists.clone())
            .album(new.album.clone())
            .length(Time::from_millis(new.duration_ms as i64))
            .trackid(track_id(&new.uri));
        if let Some(url) = &new.art_url {
            meta = meta.art_url(url.clone());
        }
        player.set_metadata(meta.build()).await?;
    }
    if old.playing != new.playing || old.uri != new.uri {
        let status = if new.uri.is_empty() {
            PlaybackStatus::Stopped
        } else if new.playing {
            PlaybackStatus::Playing
        } else {
            PlaybackStatus::Paused
        };
        player.set_playback_status(status).await?;
    }
    if old.volume != new.volume {
        player.set_volume(new.volume as f64 / 100.0).await?;
    }
    if old.shuffle != new.shuffle {
        player.set_shuffle(new.shuffle).await?;
    }
    if old.repeat != new.repeat {
        let status = match new.repeat.as_str() {
            "track" => LoopStatus::Track,
            "context" => LoopStatus::Playlist,
            _ => LoopStatus::None,
        };
        player.set_loop_status(status).await?;
    }
    if old.can_next != new.can_next {
        player.set_can_go_next(new.can_next).await?;
    }
    if old.can_prev != new.can_prev {
        player.set_can_go_previous(new.can_prev).await?;
    }
    Ok(())
}

/// MPRIS track IDs are D-Bus object paths: spotify:track:ID -> /org/undercurrent/track/ID.
#[cfg(target_os = "linux")]
fn track_id(uri: &str) -> TrackId {
    let id: String = uri
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    if id.is_empty() {
        return TrackId::NO_TRACK;
    }
    TrackId::try_from(format!("/org/undercurrent/track/{id}")).unwrap_or(TrackId::NO_TRACK)
}

/// Windows/macOS media controls through souvlaki. Its controls object isn't
/// thread-safe, so like MPRIS it lives on its own thread, fed through channels.
#[cfg(not(target_os = "linux"))]
mod os {
    use std::time::Duration;

    use iced::futures::{SinkExt, Stream};
    use souvlaki::{
        MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection,
    };
    use tokio::sync::mpsc;

    use super::{Command, Event, Handle, State, Update};

    pub fn stream(hwnd: Option<isize>) -> impl Stream<Item = Event> {
        iced::stream::channel(32, async move |mut out: iced::futures::channel::mpsc::Sender<Event>| {
            let (update_tx, update_rx) = mpsc::unbounded_channel();
            let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
            let (err_tx, mut err_rx) = mpsc::unbounded_channel::<String>();
            std::thread::Builder::new()
                .name("media-controls".into())
                .spawn(move || {
                    if let Err(e) = serve(hwnd, update_rx, cmd_tx) {
                        let _ = err_tx.send(e);
                    }
                })
                .expect("spawn media controls thread");

            let _ = out.send(Event::Ready(Handle(update_tx))).await;
            loop {
                tokio::select! {
                    Some(cmd) = cmd_rx.recv() => { let _ = out.send(Event::Command(cmd)).await; }
                    Some(err) = err_rx.recv() => {
                        let _ = out.send(Event::Failed(err)).await;
                        break;
                    }
                    else => break,
                }
            }
            std::future::pending::<()>().await;
        })
    }

    fn serve(
        hwnd: Option<isize>,
        mut updates: mpsc::UnboundedReceiver<Update>,
        cmds: mpsc::UnboundedSender<Command>,
    ) -> Result<(), String> {
        let config = PlatformConfig {
            display_name: "Undercurrent",
            dbus_name: "undercurrent",
            hwnd: hwnd.map(|h| h as *mut std::ffi::c_void),
        };
        let mut controls = MediaControls::new(config).map_err(|e| format!("{e:?}"))?;
        controls
            .attach(move |ev| {
                let cmd = match ev {
                    MediaControlEvent::Play => Command::Play,
                    MediaControlEvent::Pause | MediaControlEvent::Stop => Command::Pause,
                    MediaControlEvent::Toggle => Command::PlayPause,
                    MediaControlEvent::Next => Command::Next,
                    MediaControlEvent::Previous => Command::Previous,
                    MediaControlEvent::Seek(dir) => Command::SeekBy(signed(dir, 10_000)),
                    MediaControlEvent::SeekBy(dir, d) => Command::SeekBy(signed(dir, d.as_millis() as i64)),
                    MediaControlEvent::SetPosition(MediaPosition(p)) => Command::SetPosition(p.as_millis() as u64),
                    MediaControlEvent::SetVolume(v) => Command::SetVolume((v.clamp(0.0, 1.0) * 100.0).round() as u8),
                    MediaControlEvent::SetShuffle(on) => Command::SetShuffle(on),
                    MediaControlEvent::Raise => Command::Raise,
                    _ => return,
                };
                let _ = cmds.send(cmd);
            })
            .map_err(|e| format!("{e:?}"))?;

        let mut last = State::default();
        let mut position = 0u64;
        // blocking_recv: this is a plain thread, not part of a tokio runtime.
        while let Some(update) = updates.blocking_recv() {
            match update {
                // Frequent while playing; the OS moves its progress bar along
                // by itself, so only remember it for the next status change.
                Update::Position(ms) => position = ms,
                Update::Seeked(ms) => {
                    position = ms;
                    let _ = controls.set_playback(playback(&last, position));
                }
                Update::State(s) => {
                    let track_changed = s.uri != last.uri
                        || s.title != last.title
                        || s.artists != last.artists
                        || s.album != last.album
                        || s.art_url != last.art_url
                        || s.duration_ms != last.duration_ms;
                    if track_changed {
                        let artist = s.artists.join(", ");
                        let _ = controls.set_metadata(MediaMetadata {
                            title: Some(&s.title),
                            album: Some(&s.album),
                            artist: Some(&artist),
                            cover_url: s.art_url.as_deref(),
                            duration: Some(Duration::from_millis(s.duration_ms)),
                        });
                    }
                    if track_changed || s.playing != last.playing {
                        let _ = controls.set_playback(playback(&s, position));
                    }
                    last = s;
                }
            }
        }
        Ok(())
    }

    fn signed(dir: SeekDirection, ms: i64) -> i64 {
        match dir {
            SeekDirection::Forward => ms,
            SeekDirection::Backward => -ms,
        }
    }

    fn playback(s: &State, position: u64) -> MediaPlayback {
        let progress = Some(MediaPosition(Duration::from_millis(position)));
        if s.uri.is_empty() {
            MediaPlayback::Stopped
        } else if s.playing {
            MediaPlayback::Playing { progress }
        } else {
            MediaPlayback::Paused { progress }
        }
    }
}
