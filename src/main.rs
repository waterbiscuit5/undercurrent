//! Rustify: a lightweight Spotify interface.
//!
//! Audio comes from Spotify Soloist (official headless player, running as a
//! systemd user service). Rustify reads your library through the Web API and
//! tells Soloist what to play.

mod soloist;
mod spotify;

use std::collections::HashMap;

use iced::{
    Alignment, Element, Font, Length, Task, Theme,
    widget::{button, column, container, row, rule, scrollable, space, text},
};
use spotify::{Api, Playlist, Track};

fn main() -> iced::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("rustify=info"))
        .init();

    iced::application(App::boot, App::update, App::view)
        .title("Rustify")
        .theme(|_: &App| Theme::TokyoNight)
        .window_size((1100.0, 700.0))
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
    Play(String, String), // uri, label for the status line
    Played(String, Result<(), String>),
}

#[derive(Default)]
struct App {
    api: Option<Api>,
    ws_url: String,
    playlists: Vec<Playlist>,
    selected: Option<Source>,
    /// Track lists already fetched, so switching back is instant.
    tracks: HashMap<Source, Vec<Track>>,
    loading: bool,
    status: String,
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
            status: "Signing in…".into(),
            ..Self::default()
        };
        let sign_in = Task::perform(Api::sign_in(cfg.client_id), |r| {
            Msg::SignedIn(r.map_err(|e| format!("{e:#}")))
        });
        (app, sign_in)
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::SignedIn(Ok(api)) => {
                self.api = Some(api.clone());
                self.status = "Loading your library…".into();
                let playlists = Task::perform(
                    async move { api.playlists().await.map_err(|e| format!("{e:#}")) },
                    Msg::PlaylistsLoaded,
                );
                Task::batch([playlists, self.select(Source::Liked)])
            }
            Msg::SignedIn(Err(e)) => {
                self.status = format!("Sign-in failed: {e}");
                Task::none()
            }
            Msg::PlaylistsLoaded(Ok(p)) => {
                self.playlists = p;
                self.status.clear();
                Task::none()
            }
            Msg::PlaylistsLoaded(Err(e)) => {
                self.status = format!("Couldn't load playlists: {e}");
                Task::none()
            }
            Msg::Select(source) => self.select(source),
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
                Task::none()
            }
            Msg::Play(uri, label) => {
                self.status = format!("Starting {label}…");
                let ws = self.ws_url.clone();
                Task::perform(
                    async move { soloist::play(&ws, &uri).await.map_err(|e| format!("{e:#}")) },
                    move |r| Msg::Played(label.clone(), r),
                )
            }
            Msg::Played(label, Ok(())) => {
                self.status = format!("▶ {label}");
                Task::none()
            }
            Msg::Played(_, Err(e)) => {
                self.status = format!("Couldn't play: {e}");
                Task::none()
            }
        }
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

    fn view(&self) -> Element<'_, Msg> {
        let body = row![self.sidebar(), rule::vertical(1), self.track_list()].height(Length::Fill);
        let status_bar = container(text(&self.status).size(13)).padding([6, 12]);
        column![body, rule::horizontal(1), status_bar].into()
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
            text("Library").size(12),
            item("♥  Liked Songs", Source::Liked),
            space().height(8),
            text("Playlists").size(12),
        ]
        .spacing(2)
        .padding(8);
        for p in &self.playlists {
            list = list.push(item(&p.name, Source::Playlist(p.id.clone())));
        }
        container(scrollable(list)).width(260).height(Length::Fill).into()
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

        let mut header = row![text(title.clone()).size(26).font(Font {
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
                    .on_press(Msg::Play(uri, title)),
            );
        }

        let content: Element<'_, Msg> = if self.loading {
            text("Loading…").into()
        } else if let Some(tracks) = self.tracks.get(source) {
            let mut list = column![].spacing(1);
            for (i, t) in tracks.iter().enumerate() {
                list = list.push(track_row(i + 1, t));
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
}

fn track_row(n: usize, t: &Track) -> Element<'_, Msg> {
    let secs = t.duration_ms / 1000;
    let line = row![
        text(n.to_string()).size(13).width(36),
        column![text(&t.name).size(14), text(&t.artists).size(12)].width(Length::Fill),
        text(format!("{}:{:02}", secs / 60, secs % 60)).size(13),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    button(line)
        .width(Length::Fill)
        .padding([6, 12])
        .style(button::text)
        .on_press(Msg::Play(
            t.uri.clone(),
            format!("{} – {}", t.name, t.artists),
        ))
        .into()
}
