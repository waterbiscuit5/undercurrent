//! Rustify: a lightweight Spotify interface.
//!
//! Audio comes from Spotify Soloist (official headless player, running as a
//! systemd user service). Rustify reads your library through the Web API,
//! keeps a live connection to Soloist for the player bar, and tells it what to play.

mod mpris;
mod soloist;
mod spotify;
mod theme;

use std::{
    collections::HashMap,
    sync::LazyLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use iced::{
    Alignment, Element, Font, Length, Subscription, Task,
    Color,
    widget::{button, column, container, image, row, rule, scrollable, slider, space, svg, text},
};
use serde_json::Value;
use soloist::Remote;
use spotify::{Api, PlayRequest, Playlist, Track};

fn main() -> iced::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("rustify=info"))
        .init();

    iced::application(App::boot, App::update, App::view)
        .title("Rustify")
        .theme(|app: &App| app.colors.theme())
        .subscription(App::subscription)
        .window(iced::window::Settings {
            size: iced::Size::new(1100.0, 720.0),
            // Matches rustify.desktop, so launchers and Hyprland rules can find the window.
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: "rustify".into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .run()
}

/// What's selected in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    Liked,
    Playlist(String), // playlist id
}

#[derive(Debug, Clone)]
enum Msg {
    SignedIn(Result<Api, String>),
    PlaylistsLoaded(Result<Vec<Playlist>, String>),
    Select(Source),
    TracksLoaded(Source, Result<Vec<Track>, String>),
    /// Clicked a track: play it and carry on through its list.
    PlayTrack(Source, usize),
    /// Web API couldn't start it in context; fall back to just this track.
    PlayTrackFailed(String, String), // track uri, error
    PlayUri(String),
    Soloist(soloist::Event),
    Mpris(mpris::Event),
    CoverLoaded(String, Result<image::Handle, String>),
    Tick,
    /// Periodic check whether Noctalia's colours changed (wallpaper change).
    CheckTheme,
    TogglePlay,
    Next,
    Prev,
    ToggleShuffle,
    CycleRepeat,
    SeekDrag(f64),
    SeekRelease,
    VolumeDrag(f64),
    VolumeRelease,
}

/// What Soloist says is playing.
#[derive(Default)]
struct NowPlaying {
    uri: String,
    title: String,
    artists: String,
    artist_list: Vec<String>,
    album: String,
    duration_ms: u64,
    cover_url: Option<String>,
    playing: bool,
    position_ms: u64,
    /// When `position_ms` was measured (Unix ms), to extrapolate between updates.
    position_at: u64,
    speed: f64,
    volume: u8,
    shuffle: bool,
    /// "off", "context" or "track".
    repeat: String,
    can_prev: bool,
    can_next: bool,
}

impl NowPlaying {
    /// Soloist sends full snapshots and small per-field updates; take whatever
    /// fields this message has.
    fn apply(&mut self, ev: &Value) {
        if let Some(item) = ev.get("item") {
            if item.is_object() {
                let deco = &item["decorations"];
                self.uri = item["uri"].as_str().unwrap_or_default().to_string();
                self.title = deco["identity"]["name"].as_str().unwrap_or_default().to_string();
                self.artist_list = deco["creators"]
                    .as_array()
                    .or_else(|| item["creators"].as_array())
                    .map(|c| {
                        c.iter()
                            .filter_map(|a| a["entity"]["decorations"]["identity"]["name"].as_str())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                self.artists = self.artist_list.join(", ");
                self.album = deco["parent"]["entity"]["decorations"]["identity"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.duration_ms = deco["playback"]["duration_ms"]
                    .as_u64()
                    .or_else(|| item["playback"]["duration_ms"].as_u64())
                    .unwrap_or(0);
                self.cover_url = deco["visual_identity"]["cover"].as_array().and_then(|c| {
                    c.iter()
                        .find(|i| i["size"] == "default")
                        .or_else(|| c.first())
                        .and_then(|i| i["url"].as_str())
                        .map(str::to_string)
                });
            } else {
                *self = Self { volume: self.volume, ..Self::default() };
            }
        }
        if let Some(status) = ev["status"].as_str() {
            self.playing = status == "playing";
        }
        if let Some(pos) = ev.get("position").filter(|p| p.is_object()) {
            self.position_ms = pos["position_ms"].as_u64().unwrap_or(0);
            self.position_at = pos["timestamp_ms"].as_u64().unwrap_or_else(now_ms);
            self.speed = pos["speed"].as_f64().unwrap_or(1.0);
        }
        if let Some(v) = ev["volume"].as_u64() {
            self.volume = v.min(100) as u8;
        }
        if let Some(s) = ev["options"]["shuffle"].as_bool() {
            self.shuffle = s;
        }
        if let Some(r) = ev["options"]["repeat"].as_str() {
            self.repeat = r.to_string();
        }
        if let Some(actions) = ev.get("available_actions").and_then(Value::as_object) {
            self.can_prev = actions.contains_key("skip_prev");
            self.can_next = actions.contains_key("skip_next");
        }
    }

    fn current_position(&self) -> u64 {
        if !self.playing {
            return self.position_ms;
        }
        let elapsed = now_ms().saturating_sub(self.position_at) as f64 * self.speed;
        (self.position_ms + elapsed as u64).min(self.duration_ms)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

#[derive(Default)]
struct App {
    api: Option<Api>,
    ws_url: String,
    device_name: String,
    remote: Option<Remote>,
    mpris: Option<mpris::Handle>,
    /// What we last told MPRIS, so we only send real changes.
    mpris_sent: mpris::State,
    playlists: Vec<Playlist>,
    selected: Option<Source>,
    /// Track lists already fetched, so switching back is instant.
    tracks: HashMap<Source, Vec<Track>>,
    loading: bool,
    now: NowPlaying,
    cover: Option<(String, image::Handle)>,
    /// Slider positions while being dragged (sent to Soloist on release).
    seek_drag: Option<f64>,
    volume_drag: Option<f64>,
    status: String,
    colors: theme::Colors,
    theme_modified: Option<SystemTime>,
}

impl App {
    fn boot() -> (Self, Task<Msg>) {
        let cfg = match spotify::load_config() {
            Ok(c) => c,
            Err(e) => {
                return (
                    Self {
                        status: format!("{e:#}"),
                        ..Self::default()
                    },
                    Task::none(),
                );
            }
        };
        let app = Self {
            ws_url: cfg
                .soloist_ws
                .unwrap_or_else(|| soloist::DEFAULT_WS.to_string()),
            device_name: cfg.device_name.unwrap_or_else(|| "Rustify".to_string()),
            status: "Signing in…".into(),
            colors: theme::load().unwrap_or_default(),
            theme_modified: theme::modified(),
            ..Self::default()
        };
        let sign_in = Task::perform(Api::sign_in(cfg.client_id), |r| {
            Msg::SignedIn(r.map_err(|e| format!("{e:#}")))
        });
        (app, sign_in)
    }

    fn subscription(&self) -> Subscription<Msg> {
        let mut subs = vec![
            soloist::subscription(self.ws_url.clone()).map(Msg::Soloist),
            mpris::subscription().map(Msg::Mpris),
            iced::time::every(Duration::from_secs(3)).map(|_| Msg::CheckTheme),
        ];
        if self.now.playing {
            // Redraw a few times a second so the progress bar moves.
            subs.push(iced::time::every(Duration::from_millis(250)).map(|_| Msg::Tick));
        }
        Subscription::batch(subs)
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        let task = self.handle(msg);
        self.sync_mpris();
        task
    }

    /// Tell MPRIS (top bar, widget, media keys) about any change in what's playing.
    fn sync_mpris(&mut self) {
        let Some(h) = &self.mpris else { return };
        let n = &self.now;
        let state = mpris::State {
            uri: n.uri.clone(),
            title: n.title.clone(),
            artists: n.artist_list.clone(),
            album: n.album.clone(),
            duration_ms: n.duration_ms,
            art_url: n.cover_url.clone(),
            playing: n.playing,
            volume: n.volume,
            shuffle: n.shuffle,
            repeat: n.repeat.clone(),
            can_prev: n.can_prev,
            can_next: n.can_next,
        };
        if state != self.mpris_sent {
            h.send(mpris::Update::State(state.clone()));
            h.send(mpris::Update::Position(n.current_position()));
            self.mpris_sent = state;
        }
    }

    fn on_mpris(&mut self, ev: mpris::Event) -> Task<Msg> {
        use mpris::Command as C;
        match ev {
            mpris::Event::Ready(h) => {
                self.mpris = Some(h);
                self.mpris_sent = mpris::State::default();
            }
            mpris::Event::Failed(e) => {
                log::warn!("MPRIS unavailable: {e}");
                self.status = format!("Media keys unavailable: {e}");
            }
            mpris::Event::Command(cmd) => {
                let Some(r) = &self.remote else { return Task::none() };
                match cmd {
                    C::PlayPause => if self.now.playing { r.pause() } else { r.resume() },
                    C::Play => r.resume(),
                    C::Pause => r.pause(),
                    C::Next => r.next(),
                    C::Previous => r.prev(),
                    C::SeekBy(delta) => {
                        let pos = (self.now.current_position() as i64 + delta)
                            .clamp(0, self.now.duration_ms as i64) as u64;
                        r.seek(pos);
                    }
                    C::SetPosition(ms) => r.seek(ms.min(self.now.duration_ms)),
                    C::SetVolume(v) => r.set_volume(v),
                    C::SetShuffle(on) => r.set_shuffle(on),
                    C::SetRepeat(mode) => r.set_repeat(&mode),
                    C::Raise => {
                        return iced::window::latest()
                            .and_then(iced::window::gain_focus);
                    }
                }
            }
        }
        Task::none()
    }

    fn handle(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::SignedIn(Ok(api)) => {
                self.api = Some(api.clone());
                self.status = "Loading your library…".into();
                let playlists = Task::perform(
                    async move { api.playlists().await.map_err(|e| format!("{e:#}")) },
                    Msg::PlaylistsLoaded,
                );
                return Task::batch([playlists, self.select(Source::Liked)]);
            }
            Msg::SignedIn(Err(e)) => self.status = format!("Sign-in failed: {e}"),
            Msg::PlaylistsLoaded(Ok(p)) => {
                self.playlists = p;
                self.status.clear();
            }
            Msg::PlaylistsLoaded(Err(e)) => self.status = format!("Couldn't load playlists: {e}"),
            Msg::Select(source) => return self.select(source),
            Msg::TracksLoaded(source, result) => {
                if self.selected.as_ref() == Some(&source) {
                    self.loading = false;
                }
                match result {
                    Ok(t) => {
                        self.tracks.insert(source, t);
                    }
                    Err(e) => self.status = format!("Couldn't load tracks: {e}"),
                }
            }
            Msg::PlayTrack(source, index) => return self.play_track(source, index),
            Msg::PlayTrackFailed(uri, e) => {
                log::warn!("Web API play failed: {e}");
                self.status = format!("Couldn't start the playlist from there ({e}), playing just the song");
                if let Some(r) = &self.remote {
                    r.play_uri(&uri);
                }
            }
            Msg::PlayUri(uri) => match &self.remote {
                Some(r) => r.play_uri(&uri),
                None => self.status = "Not connected to Soloist".into(),
            },
            Msg::Soloist(ev) => return self.on_soloist(ev),
            Msg::Mpris(ev) => return self.on_mpris(ev),
            Msg::CoverLoaded(url, Ok(handle)) => {
                if self.now.cover_url.as_deref() == Some(url.as_str()) {
                    self.cover = Some((url, handle));
                }
            }
            Msg::CoverLoaded(_, Err(e)) => log::warn!("cover art: {e}"),
            Msg::Tick => {
                // Clients poll the position; keep it fresh while playing.
                if let Some(h) = &self.mpris {
                    h.send(mpris::Update::Position(self.now.current_position()));
                }
            }
            Msg::CheckTheme => {
                let modified = theme::modified();
                if modified != self.theme_modified {
                    self.theme_modified = modified;
                    if let Some(c) = theme::load() {
                        self.colors = c;
                    }
                }
            }
            Msg::TogglePlay => {
                if let Some(r) = &self.remote {
                    if self.now.playing { r.pause() } else { r.resume() }
                }
            }
            Msg::Next => {
                if let Some(r) = &self.remote {
                    r.next();
                }
            }
            Msg::Prev => {
                if let Some(r) = &self.remote {
                    r.prev();
                }
            }
            Msg::ToggleShuffle => {
                if let Some(r) = &self.remote {
                    r.set_shuffle(!self.now.shuffle);
                }
            }
            Msg::CycleRepeat => {
                if let Some(r) = &self.remote {
                    // off -> whole playlist -> this song -> off
                    let next = match self.now.repeat.as_str() {
                        "off" | "" => "context",
                        "context" => "track",
                        _ => "off",
                    };
                    r.set_repeat(next);
                }
            }
            Msg::SeekDrag(v) => self.seek_drag = Some(v),
            Msg::SeekRelease => {
                if let (Some(v), Some(r)) = (self.seek_drag.take(), &self.remote) {
                    r.seek(v as u64);
                    // Move the bar now rather than waiting for Soloist's echo.
                    self.now.position_ms = v as u64;
                    self.now.position_at = now_ms();
                    if let Some(h) = &self.mpris {
                        h.send(mpris::Update::Seeked(v as u64));
                    }
                }
            }
            Msg::VolumeDrag(v) => self.volume_drag = Some(v),
            Msg::VolumeRelease => {
                if let (Some(v), Some(r)) = (self.volume_drag.take(), &self.remote) {
                    r.set_volume(v as u8);
                    self.now.volume = v as u8;
                }
            }
        }
        Task::none()
    }

    fn on_soloist(&mut self, ev: soloist::Event) -> Task<Msg> {
        match ev {
            soloist::Event::Connected(remote) => {
                self.remote = Some(remote);
                if self.status.starts_with("Not connected") || self.status.starts_with("Soloist:") {
                    self.status.clear();
                }
            }
            soloist::Event::Disconnected(reason) => {
                self.remote = None;
                self.now.playing = false;
                self.status = format!("Not connected to Soloist: {reason}");
            }
            soloist::Event::Message(v) => {
                match v["type"].as_str() {
                    Some("error") => {
                        self.status = format!("Soloist: {}", v["message"].as_str().unwrap_or("error"));
                    }
                    Some("auth_state") if v["logged_in"] == false => {
                        self.status =
                            "Soloist isn't logged in; pick \"Rustify\" once from the Spotify app".into();
                    }
                    _ => self.now.apply(&v),
                }
                // Soloist re-syncs position after seeks (from anywhere); pass the jump on.
                if v["type"] == "position_sync"
                    && let Some(h) = &self.mpris
                {
                    h.send(mpris::Update::Seeked(self.now.current_position()));
                }
                // New song: fetch its cover if we don't have it.
                if let Some(url) = self.now.cover_url.clone()
                    && self.cover.as_ref().map(|(u, _)| u) != Some(&url)
                {
                    return Task::perform(fetch_image(url.clone()), move |r| {
                        Msg::CoverLoaded(url.clone(), r)
                    });
                }
            }
        }
        Task::none()
    }

    /// Show a source, fetching its tracks unless we already have them.
    fn select(&mut self, source: Source) -> Task<Msg> {
        self.selected = Some(source.clone());
        if self.tracks.contains_key(&source) {
            self.loading = false;
            return Task::none();
        }
        let Some(api) = self.api.clone() else {
            return Task::none();
        };
        self.loading = true;
        Task::perform(
            {
                let source = source.clone();
                async move {
                    match &source {
                        Source::Liked => api.liked_tracks().await,
                        Source::Playlist(id) => api.playlist_tracks(id).await,
                    }
                    .map_err(|e| format!("{e:#}"))
                }
            },
            move |r| Msg::TracksLoaded(source.clone(), r),
        )
    }

    /// Play a clicked track and keep going through its playlist (or Liked Songs).
    fn play_track(&mut self, source: Source, index: usize) -> Task<Msg> {
        let Some(tracks) = self.tracks.get(&source) else {
            return Task::none();
        };
        let Some(track) = tracks.get(index) else {
            return Task::none();
        };
        let track_uri = track.uri.clone();
        let req = match &source {
            Source::Playlist(id) => match self.playlists.iter().find(|p| &p.id == id) {
                Some(p) => PlayRequest::Context {
                    context_uri: p.uri.clone(),
                    start_uri: track_uri.clone(),
                },
                None => PlayRequest::Tracks(vec![track_uri.clone()]),
            },
            // Liked Songs has no context URI; hand over the next 100 tracks.
            Source::Liked => {
                PlayRequest::Tracks(tracks.iter().skip(index).take(100).map(|t| t.uri.clone()).collect())
            }
        };
        let (Some(api), device) = (self.api.clone(), self.device_name.clone()) else {
            return Task::none();
        };
        Task::perform(
            async move { api.play_on(&device, req).await.map_err(|e| format!("{e:#}")) },
            move |r| match r {
                Ok(()) => Msg::Tick,
                Err(e) => Msg::PlayTrackFailed(track_uri.clone(), e),
            },
        )
    }

    fn view(&self) -> Element<'_, Msg> {
        let body = row![self.sidebar(), rule::vertical(1), self.track_list()].height(Length::Fill);
        let mut layout = column![body];
        if !self.status.is_empty() {
            layout = layout.push(container(text(&self.status).size(12)).padding([4, 12]));
        }
        let surface = self.colors.surface;
        layout
            .push(rule::horizontal(1))
            .push(container(self.player_bar()).style(move |_| surface_style(surface)))
            .into()
    }

    fn sidebar(&self) -> Element<'_, Msg> {
        let item = |label: &str, source: Source| {
            let selected = self.selected.as_ref() == Some(&source);
            button(text(label.to_string()).size(14))
                .width(Length::Fill)
                .padding([6, 12])
                .style(if selected { button::primary } else { button::text })
                .on_press(Msg::Select(source))
        };

        let mut list = column![
            text("Library").size(12).color(self.colors.fg_dim),
            item("♥  Liked Songs", Source::Liked),
            space().height(8),
            text("Playlists").size(12).color(self.colors.fg_dim),
        ]
        .spacing(2)
        .padding(8);
        for p in &self.playlists {
            list = list.push(item(&p.name, Source::Playlist(p.id.clone())));
        }
        let surface = self.colors.surface;
        container(scrollable(list))
            .width(260)
            .height(Length::Fill)
            .style(move |_| surface_style(surface))
            .into()
    }

    fn track_list(&self) -> Element<'_, Msg> {
        let Some(source) = &self.selected else {
            return container(text("")).width(Length::Fill).into();
        };

        let (title, context_uri) = match source {
            Source::Liked => ("Liked Songs".to_string(), None),
            Source::Playlist(id) => {
                let p = self.playlists.iter().find(|p| &p.id == id);
                (
                    p.map_or("Playlist".into(), |p| p.name.clone()),
                    p.map(|p| p.uri.clone()),
                )
            }
        };

        let mut header = row![text(title).size(26).font(Font {
            weight: iced::font::Weight::Bold,
            ..Font::DEFAULT
        })]
        .spacing(16)
        .align_y(Alignment::Center);
        if let Some(uri) = context_uri {
            header = header.push(
                button(text("▶  Play").size(14))
                    .padding([6, 16])
                    .style(button::primary)
                    .on_press(Msg::PlayUri(uri)),
            );
        }

        let content: Element<'_, Msg> = if self.loading {
            text("Loading…").into()
        } else if let Some(tracks) = self.tracks.get(source) {
            let mut list = column![].spacing(1);
            for (i, t) in tracks.iter().enumerate() {
                let current = t.uri == self.now.uri;
                list = list.push(track_row(i, t, current, source.clone(), &self.colors));
            }
            scrollable(list).height(Length::Fill).into()
        } else {
            text("").into()
        };

        column![header, content]
            .spacing(16)
            .padding(20)
            .width(Length::Fill)
            .into()
    }

    fn player_bar(&self) -> Element<'_, Msg> {
        let now = &self.now;
        let connected = self.remote.is_some();
        let has_track = !now.uri.is_empty();

        // Left: cover + title/artist.
        let cover: Element<'_, Msg> = match &self.cover {
            Some((url, handle)) if now.cover_url.as_ref() == Some(url) => {
                image(handle.clone()).width(COVER).height(COVER).into()
            }
            _ => container(text("")).width(COVER).height(COVER).into(),
        };
        let info = column![
            text(if has_track { now.title.as_str() } else { "Nothing playing" }).size(14),
            text(&now.artists).size(12).color(self.colors.fg_dim),
        ]
        .spacing(2)
        .width(Length::Fill);
        let left = row![cover, info].spacing(14).align_y(Alignment::Center).width(320);

        // Centre: controls + progress.
        let c = self.colors;
        let enabled = |m: Msg, ok: bool| (connected && ok).then_some(m);
        // Plain icon button; `on` tints it with the accent (shuffle/repeat).
        let icon_btn = |handle: &svg::Handle, on: bool, msg: Option<Msg>| {
            let tint = match (&msg, on) {
                (None, _) => Color { a: 0.35, ..c.fg_dim },
                (Some(_), true) => c.accent,
                (Some(_), false) => c.fg,
            };
            button(icon(handle, 20.0, tint))
                .width(40)
                .height(36)
                .padding(0)
                .style(button::text)
                .on_press_maybe(msg)
        };
        let repeat_icon = if now.repeat == "track" { &ICONS.repeat_one } else { &ICONS.repeat };
        // Round accent play/pause button.
        let play = button(icon(
            if now.playing { &ICONS.pause } else { &ICONS.play },
            20.0,
            c.on_accent,
        ))
        .width(42)
        .height(42)
        .padding(0)
        .style(|t, st| {
            let mut s = button::primary(t, st);
            s.border.radius = 21.0.into();
            s
        })
        .on_press_maybe(enabled(Msg::TogglePlay, has_track));
        // Symmetric row (icon, icon, play, icon, icon) so play/pause is centred.
        let controls = row![
            icon_btn(&ICONS.shuffle, now.shuffle, enabled(Msg::ToggleShuffle, has_track)),
            icon_btn(&ICONS.prev, false, enabled(Msg::Prev, now.can_prev)),
            play,
            icon_btn(&ICONS.next, false, enabled(Msg::Next, now.can_next)),
            icon_btn(repeat_icon, now.repeat != "off", enabled(Msg::CycleRepeat, has_track)),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let duration = now.duration_ms.max(1) as f64;
        let position = self.seek_drag.unwrap_or(now.current_position() as f64);
        let progress = row![
            text(fmt_time(position as u64)).size(11).color(c.fg_dim),
            slider(0.0..=duration, position, Msg::SeekDrag)
                .on_release(Msg::SeekRelease)
                .width(Length::Fill),
            text(fmt_time(now.duration_ms)).size(11).color(c.fg_dim),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let centre = column![controls, progress]
            .spacing(4)
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .max_width(560);

        // Right: volume.
        let volume = self.volume_drag.unwrap_or(now.volume as f64);
        let right = row![
            text("Vol").size(12).color(c.fg_dim),
            slider(0.0..=100.0, volume, Msg::VolumeDrag)
                .on_release(Msg::VolumeRelease)
                .width(110),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let right = container(right).width(320).align_right(Length::Fill);

        container(
            row![left, container(centre).center_x(Length::Fill), right]
                .spacing(16)
                .align_y(Alignment::Center),
        )
        .padding([10, 16])
        .into()
    }
}

fn track_row<'a>(
    index: usize,
    t: &'a Track,
    current: bool,
    source: Source,
    c: &theme::Colors,
) -> Element<'a, Msg> {
    let line = row![
        text((index + 1).to_string()).size(13).width(36).color(c.fg_dim),
        column![
            text(&t.name).size(14).color(if current { c.accent } else { c.fg }),
            text(&t.artists).size(12).color(c.fg_dim),
        ]
        .width(Length::Fill),
        text(fmt_time(t.duration_ms)).size(13).color(c.fg_dim),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    button(line)
        .width(Length::Fill)
        .padding([6, 12])
        .style(if current { button::secondary } else { button::text })
        .on_press(Msg::PlayTrack(source, index))
        .into()
}

async fn fetch_image(url: String) -> Result<image::Handle, String> {
    let bytes = reqwest::get(&url)
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    Ok(image::Handle::from_bytes(bytes))
}

/// Player-bar cover size in pixels.
const COVER: f32 = 56.0;

/// Control icons, embedded at build time (see assets/icons/README.md to swap them).
struct Icons {
    play: svg::Handle,
    pause: svg::Handle,
    prev: svg::Handle,
    next: svg::Handle,
    shuffle: svg::Handle,
    repeat: svg::Handle,
    repeat_one: svg::Handle,
}

static ICONS: LazyLock<Icons> = LazyLock::new(|| {
    let h = |bytes: &'static [u8]| svg::Handle::from_memory(bytes);
    Icons {
        play: h(include_bytes!("../assets/icons/play.svg")),
        pause: h(include_bytes!("../assets/icons/pause.svg")),
        prev: h(include_bytes!("../assets/icons/prev.svg")),
        next: h(include_bytes!("../assets/icons/next.svg")),
        shuffle: h(include_bytes!("../assets/icons/shuffle.svg")),
        repeat: h(include_bytes!("../assets/icons/repeat.svg")),
        repeat_one: h(include_bytes!("../assets/icons/repeat-one.svg")),
    }
});

/// An icon of `size` px, tinted `color`, centred in whatever holds it.
fn icon<'a>(handle: &svg::Handle, size: f32, color: Color) -> Element<'a, Msg> {
    container(
        svg(handle.clone())
            .width(size)
            .height(size)
            .style(move |_, _| svg::Style { color: Some(color) }),
    )
    .center(Length::Fill)
    .into()
}

fn surface_style(bg: Color) -> container::Style {
    container::Style {
        background: Some(bg.into()),
        ..container::Style::default()
    }
}
