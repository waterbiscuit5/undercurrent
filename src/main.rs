// Release builds on Windows: no console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Undercurrent: a lightweight Spotify interface.
//!
//! Audio comes from Spotify Soloist (official headless player, running as a
//! systemd user service). Undercurrent reads your library through the Web API,
//! keeps a live connection to Soloist for the player bar, and tells it what to play.

mod cache;
mod lastfm;
mod mpris;
mod soloist;
mod settings;
mod setup;
mod spotify;
mod theme;
mod tint;
mod update;
mod window_state;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use iced::{
    Padding,
    Alignment, Element, Font, Length, Subscription, Task, Theme,
    Color,
    Point, keyboard,
    widget::{
        Id, button, column, container, image, mouse_area, opaque, pin, row, rule, scrollable,
        slider, space, stack, svg, text, text_input, tooltip,
    },
};
use serde_json::Value;
use soloist::Remote;
use spotify::{
    Album, AlbumSummary, Api, Artist, ArtistSummary, DJ_URI, HomeEntry, HomeItem, HomeKind, PlayRequest, Playlist, Ref,
    SearchResults, Track,
};

/// Linux: the app id matches undercurrent.desktop, so launchers and Hyprland
/// rules can find the window. Other systems have no such setting.
fn platform_window() -> iced::window::settings::PlatformSpecific {
    #[cfg(target_os = "linux")]
    return iced::window::settings::PlatformSpecific {
        application_id: "undercurrent".into(),
        ..Default::default()
    };
    #[allow(unreachable_code)]
    iced::window::settings::PlatformSpecific::default()
}

/// Figtree (OFL, bundled in assets/fonts), used everywhere instead of the
/// system font. Bold text uses the same family with weight Bold.
pub const UI_FONT: Font = Font::with_name("Figtree");

fn main() -> iced::Result {
    // Windows login item: start Soloist hidden, then exit without a window.
    #[cfg(windows)]
    if std::env::args().any(|a| a == "--start-soloist") {
        setup::run_at_login();
        return Ok(());
    }

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("undercurrent=info"))
        .init();

    iced::application(App::boot, App::update, App::view)
        .title("Undercurrent")
        .theme(|app: &App| app.colors.theme())
        .subscription(App::subscription)
        .font(include_bytes!("../assets/fonts/Figtree-Regular.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/Figtree-Bold.ttf").as_slice())
        .default_font(UI_FONT)
        .window(window_settings())
        .run()
}

/// The main window, at last time's size and position where that's wanted
/// (see window_state.rs).
fn window_settings() -> iced::window::Settings {
    let mut settings = iced::window::Settings {
        size: window_state::DEFAULT_SIZE,
        platform_specific: platform_window(),
        // Closing is handled in CloseRequested: save the window, pause the music.
        exit_on_close_request: false,
        // The window/taskbar icon (Windows, X11; Wayland uses the .desktop file's).
        icon: iced::window::icon::from_file_data(include_bytes!("../packaging/icons/256x256.png"), None).ok(),
        ..Default::default()
    };
    window_state::apply(&mut settings);
    settings
}

/// A list of tracks Undercurrent can show and play from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    Liked,
    Playlist(String), // playlist id
    Album(String),    // album id
    /// Song results for a search query.
    Search(String),
    /// Your liked songs by one artist (shown on their page).
    ArtistLiked(String),
    /// An artist's popular songs (search-based stand-in for top tracks).
    ArtistPopular(String),
    /// A home page song row: "on-repeat", "more-like" or "forgotten".
    Mix(String),
}

/// A page in the main area. Navigation keeps a history of these for Back.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum View {
    Home,
    Tracks(Source),
    Artist(String), // artist id
    Search(String), // query
    Settings,
}

/// What a right-click menu item does.
#[derive(Debug, Clone)]
enum MenuAction {
    Play(Source, usize),
    /// Skip ahead to a song in the queue (entry uid).
    SkipTo(String),
    /// Take a song out of the queue (entry uid).
    RemoveFromQueue(String),
    AddToQueue(String), // track uri
    /// Play just this song and let Spotify's autoplay follow it (track uri).
    StartRadio(String),
    Go(View),
    CopyLink(String), // track uri
    /// Open the playlist picker for the menu's song.
    AddToPlaylist(Track),
    /// Take the song out of the playlist it's being shown in (playlist id).
    RemoveFromPlaylist(String, Track),
}

/// The "Add to playlist" picker: the song, and where to show it.
struct Picker {
    track: Track,
    at: Point,
}

/// Lists whose songs play as song radio (the song, then Spotify's autoplay)
/// rather than continuing through the list: search results and Home's song
/// rows (On repeat, Forgotten favorites, More like …).
fn plays_as_radio(source: &Source) -> bool {
    matches!(source, Source::Search(_) | Source::Mix(_))
}

/// An open right-click menu: the song it's for and where it was opened.
struct Menu {
    track: Track,
    /// The list and position it was opened from; None for the now-playing
    /// cover and the queue, which have no list to play from.
    from: Option<(Source, usize)>,
    /// Its entry uid, when opened from the queue.
    queued: Option<String>,
    at: Point,
}



#[derive(Debug, Clone)]
enum Msg {
    SignedIn(Result<Api, String>),
    PlaylistsLoaded(Result<Vec<Playlist>, String>),
    Navigate(View),
    Back,
    TracksLoaded(Source, Result<Vec<Track>, String>),
    AlbumLoaded(String, Result<Album, String>),
    ArtistLoaded(String, Result<Artist, String>),
    SearchLoaded(String, Result<SearchResults, String>),
    SearchInput(String),
    /// The X in the search bar: empty it and go back to recent searches.
    ClearSearch,
    SearchSubmit,
    /// Run a recent search again.
    SearchAgain(String),
    /// Remove one from recent searches.
    ForgetSearch(String),
    Key(keyboard::Event),
    /// Right-clicked a song: open the menu for it at the cursor.
    OpenMenu(Source, usize),
    /// Right-click on the now-playing cover.
    OpenNowMenu,
    /// Right-clicked a song in the queue.
    OpenQueueMenu(usize),
    CloseMenu,
    /// A menu choice (the menu closes after any of these).
    MenuAction(MenuAction),
    /// ♥ on a song row, and on the player bar's current song.
    ToggleLike(Source, usize),
    ToggleLikeNow,
    /// Spotify answered a like/unlike: the song and whether it's now liked.
    LikeDone(Track, bool, Result<(), String>),
    /// A playlist Spotify won't show us: its link-preview name/cover, and
    /// whether Spotify says it's in your library.
    HiddenPlaylist(String, Result<(Playlist, bool), String>),
    /// Hidden playlists Spotify confirmed are in your library.
    HiddenSaved(Result<Vec<Playlist>, String>),
    /// Home's Try again, after your library or Home failed to load.
    RetryLoad,
    /// The add-to-library button on an album or someone else's playlist page.
    ToggleSaved(Source),
    /// Spotify answered: the album/playlist and whether it's now in your library.
    SavedDone(Source, bool, Result<(), String>),
    /// The + on a song row: pick a playlist for that song.
    OpenPicker(Source, usize),
    /// The player bar's +: pick a playlist for the current song.
    OpenPickerNow,
    ClosePicker,
    /// Clicked the `--loading` preview: carry on to the player.
    EndLoadingPreview,
    /// Clicked a playlist (by id) in the picker: add the song, or take it out
    /// if it's already there.
    TogglePlaylist(String),
    /// Spotify answered an add (true) or remove (false).
    PlaylistEdited(String, Track, bool, Result<(), String>),
    UserId(Result<(String, String), String>),
    /// The first-run setup screen.
    Setup(setup::Msg),
    /// GitHub answered "is there a newer version?".
    UpdateChecked(Result<Option<update::Release>, String>),
    /// The "Update" button in the top bar.
    UpdateClicked,
    UpdateApplied(Result<update::Applied, String>),
    UpdateRestart,
    /// Something on the settings page.
    Settings(settings::Msg),
    /// Soloist's expiry date (from its build date).
    SoloistExpiry(Option<chrono::NaiveDate>),
    /// A newer Soloist download was unzipped (or couldn't be).
    SoloistUpdated(Result<std::path::PathBuf, String>),
    OpenLink(&'static str),
    /// The window's close button (or Alt+F4, Cmd+Q…): pause, then quit.
    CloseRequested(iced::window::Id),
    /// The window's state was saved for next time: now close for real.
    Close(window_state::Snapshot),
    Quit,
    /// Open a link built at runtime (e.g. an album on open.spotify.com).
    OpenUrl(String),
    /// Notice bar buttons.
    StartSoloist,
    SoloistStarted(Result<String, String>),
    RetrySignIn,
    OpenSetup,
    /// "Check for updates" on the settings page got an answer.
    ManualUpdateChecked(Result<Option<update::Release>, String>),
    /// Clicked a track: play it and carry on through its list.
    PlayTrack(Source, usize),
    /// Web API couldn't start it in context; fall back to just this track.
    PlayTrackFailed(String, String), // track uri, error
    PlayUri(String),
    Soloist(soloist::Event),
    Mpris(mpris::Event),
    /// The window's native handle, once the window exists (Windows only).
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowHandle(Option<isize>),
    CoverLoaded(String, Result<image::Handle, String>),
    /// Show/hide the now-playing panel on the right.
    TogglePanel,
    /// Collapse/expand the library sidebar on the left.
    ToggleLibrary,
    /// Clicked a queue song: skip forward this many songs to reach it.
    SkipForward(usize),
    /// The colour picked from a cover (keyed by its URL).
    CoverColor(String, Option<Color>),
    /// Redraw while the panel colour fades to the new song's.
    Animate,
    ArtistImage(String, Result<image::Handle, String>), // artist id
    HomeLoaded(Result<Vec<HomeEntry>, String>),
    /// Home rows built from your listening (and Last.fm).
    ForYouLoaded(Result<ForYou, String>),
    SavedAlbumsLoaded(Result<Vec<AlbumSummary>, String>),
    /// A cover for a home tile/card (keyed by URL).
    ImageLoaded(String, Result<image::Handle, String>),
    /// ▶ on a home tile.
    PlayEntry(HomeEntry),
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
    /// Artist/album links for the player bar (ids parsed from Soloist's URIs).
    artist_refs: Vec<Ref>,
    album: String,
    album_id: Option<String>,
    duration_ms: u64,
    cover_url: Option<String>,
    /// What it's playing from (album/playlist/artist/collection/DJ).
    context_uri: String,
    context_kind: String,
    context_name: String,
    context_cover: Option<String>,
    /// 640 px cover for the now-playing panel, and 64 px for picking its colour.
    cover_large: Option<String>,
    cover_small: Option<String>,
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
    /// The playing song as a `Track`, for the song menu.
    fn as_track(&self) -> Option<Track> {
        if !self.uri.starts_with("spotify:track:") {
            return None;
        }
        Some(Track {
            uri: self.uri.clone(),
            name: self.title.clone(),
            artists: self.artists.clone(),
            artist_refs: self.artist_refs.clone(),
            album: self.album_id.clone().map(|id| Ref { id, name: self.album.clone() }),
            image_url: self.cover_url.clone(),
            duration_ms: self.duration_ms,
        })
    }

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
                let id_of = |uri: &str, kind: &str| {
                    uri.strip_prefix(&format!("spotify:{kind}:")).map(str::to_string)
                };
                self.artist_refs = deco["creators"]
                    .as_array()
                    .map(|c| {
                        c.iter()
                            .filter_map(|a| {
                                Some(Ref {
                                    id: id_of(a["entity"]["uri"].as_str()?, "artist")?,
                                    name: a["entity"]["decorations"]["identity"]["name"]
                                        .as_str()?
                                        .to_string(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.album_id = deco["parent"]["entity"]["uri"]
                    .as_str()
                    .and_then(|u| id_of(u, "album"));
                self.album = deco["parent"]["entity"]["decorations"]["identity"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.duration_ms = deco["playback"]["duration_ms"]
                    .as_u64()
                    .or_else(|| item["playback"]["duration_ms"].as_u64())
                    .unwrap_or(0);
                self.cover_url = cover_of(item, "default");
                self.cover_large = cover_of(item, "large").or_else(|| self.cover_url.clone());
                self.cover_small = cover_of(item, "small");
            } else {
                *self = Self { volume: self.volume, ..Self::default() };
            }
        }
        if let Some(ctx) = ev.get("context").filter(|c| c.is_object()) {
            self.context_uri = ctx["uri"].as_str().unwrap_or_default().to_string();
            self.context_kind = ctx["entity_type"].as_str().unwrap_or_default().to_string();
            self.context_name =
                ctx["decorations"]["identity"]["name"].as_str().unwrap_or_default().to_string();
            self.context_cover = cover_of(ctx, "default");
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

    /// Playing one song (plus autoplay) rather than an album/playlist; Soloist
    /// then ignores shuffle and repeat-all.
    fn single_song(&self) -> bool {
        self.context_uri.starts_with("spotify:track:")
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

/// Where an update is up to (the top bar's update button follows this).
#[derive(Debug, Clone, Default, PartialEq)]
enum UpdateState {
    #[default]
    Available,
    Downloading,
    /// AppImage swapped in; restart to use it.
    Restart,
    /// Installer/disk image opened.
    Opened,
    Failed,
}

#[derive(Default)]
struct App {
    api: Option<Api>,
    client_id: String,
    ws_url: String,
    device_name: String,
    remote: Option<Remote>,
    mpris: Option<mpris::Handle>,
    /// The window's native handle (Windows HWND), for the OS media controls.
    window_handle: Option<isize>,
    /// What we last told MPRIS, so we only send real changes.
    mpris_sent: mpris::State,
    playlists: Vec<Playlist>,
    /// Spotify's own playlists in your library (the Web API hides them), kept
    /// by Undercurrent; also shown in `playlists`.
    pinned: Vec<Playlist>,
    /// Spotify playlists you removed here (Spotify itself won't let apps remove them).
    unpinned: HashSet<String>,
    /// Playlists Spotify hides from apps: name, cover and Play, but no songs.
    hidden: HashSet<String>,
    /// Why your library or Home couldn't load (shown on Home with Try again).
    load_error: Option<String>,
    /// Those whose songs we've pieced together from Soloist's queue, and
    /// whether any were heard on shuffle (so the order isn't the playlist's).
    queue_lists: HashMap<String, bool>,
    /// Your playlists plus any seen in search results, by id (for page titles and playing).
    known_playlists: HashMap<String, Playlist>,
    /// Pages visited; the last one is showing. Back pops it.
    history: Vec<View>,
    /// Pages being fetched right now.
    pending: HashSet<View>,
    /// Track lists already fetched, so switching back is instant.
    tracks: HashMap<Source, Vec<Track>>,
    /// Lists refreshed from Spotify this session (others may be from the disk cache).
    fresh: HashSet<Source>,
    albums: HashMap<String, Album>,
    artists: HashMap<String, Artist>,
    searches: HashMap<String, SearchResults>,
    artist_images: HashMap<String, image::Handle>,
    /// Home page entries (recently played contexts), maybe from the disk cache.
    home: Vec<HomeEntry>,
    home_fresh: bool,
    /// Covers for home tiles, by URL, and the ones being downloaded.
    images: HashMap<String, image::Handle>,
    images_pending: HashSet<String>,
    search_input: String,
    menu: Option<Menu>,
    picker: Option<Picker>,
    /// Liked Songs as a set, for the ♥ buttons (kept in step with the list).
    liked: HashSet<String>,
    /// Your Spotify user id (which playlists you can add to) and display name.
    user_id: Option<String>,
    user_name: Option<String>,
    /// Settings page: cover cache size (once measured), last update-check result.
    cache_bytes: Option<u64>,
    update_note: String,
    /// Settings page: the device name as typed (saved with Save).
    device_draft: String,
    /// First-run setup, shown instead of the player until it's done.
    setup: Option<setup::Setup>,
    /// The library is on screen (from the disk cache or Spotify); until then
    /// the loading screen shows instead of an empty player.
    library_ready: bool,
    /// What closing the window does to the music (Settings).
    on_close: setup::OnClose,
    /// `--loading`: keep the loading screen up until clicked, to look at it.
    preview_loading: bool,
    /// Soloist said it isn't logged in to a Spotify account.
    soloist_unlinked: bool,
    /// Soloist said it's logged in to Spotify (linked), over its connection.
    soloist_logged_in: bool,
    /// A newer release, if there is one, and how far installing it has got.
    update: Option<update::Release>,
    update_state: UpdateState,
    /// When Soloist's connection dropped (Unix ms), to warn only if it stays down.
    soloist_down_since: Option<u64>,
    /// Spotify can't be reached at all (sign-in keeps retrying).
    offline: bool,
    /// Signing in failed for a reason other than being offline.
    sign_in_error: Option<String>,
    /// When this Soloist build stops working.
    soloist_expires: Option<chrono::NaiveDate>,
    /// Swapping in a newer Soloist download is in progress / failed for this zip.
    updating_soloist: bool,
    soloist_update_failed: Option<std::path::PathBuf>,
    /// Starting Soloist from the notice bar is in progress.
    starting_soloist: bool,
    /// When `status` last changed (Unix ms); short messages fade after a few seconds.
    status_at: u64,
    now: NowPlaying,
    cover: Option<(String, image::Handle)>,
    /// Upcoming songs (from Soloist's queue_changed).
    queue: Vec<QueueEntry>,
    /// Songs taken out of the queue, to skip when their turn comes.
    removals: Removals,
    /// Song the queue was last asked for, so we ask again when it changes.
    queue_for: String,
    /// The now-playing panel is shown unless hidden.
    hide_panel: bool,
    /// Library sidebar shrunk to a column of covers.
    library_collapsed: bool,
    /// Page (and its song count) whose row thumbnails were last requested.
    thumbs_for: Option<(View, usize)>,
    /// Albums saved to your library (sidebar).
    saved_albums: Vec<AlbumSummary>,
    /// Home rows from your listening; fetched once per launch.
    for_you: Option<ForYou>,
    for_you_pending: bool,
    /// Cached "Latest from your artists" and when it was fetched (Unix ms).
    latest: Vec<AlbumSummary>,
    latest_at: u64,
    lastfm_key: Option<String>,
    /// What you've played, newest first (saved; merged into Recents).
    played: Vec<HomeEntry>,
    /// Recent searches, newest first (saved).
    recent_searches: Vec<String>,
    /// Panel colour: fading from `tint_from` to `tint_to` since `tint_since` (Unix ms).
    tint_from: Option<Color>,
    tint_to: Option<Color>,
    tint_since: u64,
    /// Slider positions while being dragged (sent to Soloist on release).
    seek_drag: Option<f64>,
    volume_drag: Option<f64>,
    /// When the volume was last sent to Soloist during a drag (Unix ms).
    volume_sent_at: u64,
    status: String,
    colors: theme::Colors,
    /// Where the desktop's colours come from ("Noctalia", "your KDE accent
    /// colour", …), or None if it has none (then it's Harbor).
    theme_source: Option<&'static str>,
}

impl App {
    fn boot() -> (Self, Task<Msg>) {
        let (app, task) = Self::boot_inner();
        (app, Task::batch([task, window_handle_task()]))
    }

    fn boot_inner() -> (Self, Task<Msg>) {
        let force_setup = std::env::args().any(|a| a == "--setup");
        let config = spotify::load_config();
        if let Ok(cfg) = &config {
            theme::set_force_harbor(cfg.theme.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("harbor")));
        }
        log::info!("colors from {}", theme::current().1.unwrap_or("Harbor (built-in)"));
        let mut app = Self {
            ws_url: soloist::DEFAULT_WS.to_string(),
            device_name: setup::device_name(),
            colors: theme::current().0,
            theme_source: theme::current().1,
            history: vec![View::Home],
            preview_loading: std::env::args().any(|a| a == "--loading"),
            ..Self::default()
        };
        match config {
            Ok(cfg) if !force_setup && !cfg.client_id.trim().is_empty() => {
                let task = app.start(cfg);
                (app, task)
            }
            cfg => {
                // No config yet (or --setup): walk through setup first.
                let cfg = cfg.ok();
                if let Some(ws) = cfg.as_ref().and_then(|c| c.soloist_ws.clone()) {
                    app.ws_url = ws;
                }
                app.setup = Some(setup::Setup::new(cfg.map(|c| c.client_id).unwrap_or_default()));
                (app, Task::none())
            }
        }
    }

    /// Start the player: show the cached library and sign in.
    fn start(&mut self, cfg: spotify::Config) -> Task<Msg> {
        self.ws_url = cfg.soloist_ws.unwrap_or_else(|| soloist::DEFAULT_WS.to_string());
        self.device_name = setup::device_name();
        self.device_draft = self.device_name.clone();
        self.lastfm_key = cfg.lastfm_api_key.filter(|k| !k.trim().is_empty());
        self.on_close = setup::OnClose::load();
        self.status = "Signing in…".into();
        let app = self;
        // Show the last known library straight away; it refreshes after sign-in.
        if let Some(lib) = cache::load() {
            // An expired cache comes back with only your searches: still load first.
            app.library_ready = !lib.playlists.is_empty() || lib.liked.is_some();
            app.hidden = lib.pinned.iter().map(|p| p.id.clone()).collect();
            app.pinned = lib.pinned;
            app.unpinned = lib.unpinned.into_iter().collect();
            app.hidden.extend(lib.queue_lists.keys().cloned());
            app.queue_lists = lib.queue_lists;
            app.set_playlists(lib.playlists);
            if let Some(liked) = lib.liked {
                app.liked = liked.iter().map(|t| t.uri.clone()).collect();
                app.tracks.insert(Source::Liked, liked);
            }
            for (id, t) in lib.playlist_tracks {
                app.tracks.insert(Source::Playlist(id), t);
            }
            app.set_home(lib.home);
            app.played = lib.played;
            app.recent_searches = lib.searches;
            app.saved_albums = lib.albums;
            app.latest = lib.latest;
            app.latest_at = lib.latest_at;
            app.refresh_forgotten();
        }
        let covers = Task::batch([app.fetch_home_images(), app.fetch_playlist_images()]);
        app.client_id = cfg.client_id.clone();
        let sign_in = sign_in_task(cfg.client_id, Duration::ZERO);
        let prune = Task::perform(prune_image_cache(), |_| Msg::Animate);
        // A few seconds in, quietly ask GitHub whether there's a newer version.
        let update_check = Task::perform(
            async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                update::check(update::install_kind()).await.map_err(|e| format!("{e:#}"))
            },
            Msg::UpdateChecked,
        );
        // Older setups named every computer's Soloist plain "Undercurrent".
        let rename = Task::perform(setup::sync_device_name(), |_| Msg::Tick);
        // Soloist set to run only alongside Undercurrent: start it now.
        let soloist = match (app.on_close, setup::find_soloist()) {
            (setup::OnClose::StopSoloist, Some(bin)) => Task::perform(
                async move { setup::start_soloist_session(bin).await.map(|_| "Soloist is starting…".to_string()) },
                Msg::SoloistStarted,
            ),
            _ => Task::none(),
        };
        Task::batch([sign_in, covers, prune, update_check, rename, soloist])
    }

    fn subscription(&self) -> Subscription<Msg> {
        let mut subs = vec![
            soloist::subscription(self.ws_url.clone()).map(Msg::Soloist),
            mpris::subscription(self.window_handle).map(Msg::Mpris),
            iced::window::close_requests().map(Msg::CloseRequested),
            iced::time::every(Duration::from_secs(3)).map(|_| Msg::CheckTheme),
            // Only keys not used by a widget (so typing in search doesn't pause).
            keyboard::listen().map(Msg::Key),
            // Records cursor position and window size without producing messages.
            iced::event::listen_with(track_pointer),
        ];
        // Setup's Soloist checklist ticks itself as things get done.
        if self.setup.as_ref().is_some_and(|s| s.step == setup::Step::Soloist) {
            subs.push(iced::time::every(Duration::from_secs(2)).map(|_| Msg::Setup(setup::Msg::Recheck)));
        }
        if now_ms().saturating_sub(self.tint_since) < TINT_FADE_MS || self.showing_loading_screen() {
            subs.push(iced::time::every(Duration::from_millis(16)).map(|_| Msg::Animate));
        }
        if self.now.playing {
            // Redraw a few times a second so the progress bar moves.
            subs.push(iced::time::every(Duration::from_millis(250)).map(|_| Msg::Tick));
        }
        Subscription::batch(subs)
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        let before = self.status.clone();
        let task = self.handle(msg);
        if self.status != before {
            self.status_at = now_ms();
        }
        self.sync_mpris();
        Task::batch([task, self.fetch_row_thumbs()])
    }

    /// The page's own cover (playlist/album/Liked Songs), as a home entry so
    /// `entry_art` can draw it.
    fn header_entry(&self, view: &View) -> Option<HomeEntry> {
        match view {
            View::Tracks(Source::Liked) => Some(HomeEntry::Liked),
            View::Tracks(Source::Playlist(id)) => {
                self.known_playlists.get(id).map(|p| HomeEntry::Item(playlist_item(p)))
            }
            View::Tracks(Source::Album(id)) => self.albums.get(id).map(|a| {
                HomeEntry::Item(HomeItem {
                    kind: HomeKind::Album,
                    id: id.clone(),
                    name: a.summary.name.clone(),
                    subtitle: String::new(),
                    uri: a.summary.uri.clone(),
                    image_url: a.summary.image_url.clone(),
                })
            }),
            _ => None,
        }
    }

    /// Download cover thumbnails for the songs on the current page (and the
    /// page's own cover), once per page/list change.
    fn fetch_row_thumbs(&mut self) -> Task<Msg> {
        let mut lists: Vec<&Vec<Track>> = Vec::new();
        match self.current() {
            View::Tracks(Source::Album(_)) => {} // same cover on every row: none shown
            View::Tracks(s) => lists.extend(self.tracks.get(s)),
            View::Artist(id) => {
                lists.extend(self.tracks.get(&Source::ArtistPopular(id.clone())));
                lists.extend(self.tracks.get(&Source::ArtistLiked(id.clone())));
            }
            View::Search(q) => lists.extend(self.tracks.get(&Source::Search(q.clone()))),
            View::Home | View::Settings => {}
        }
        // Count the header cover too: an album's only becomes known once it loads.
        let has_header = self.header_entry(self.current()).is_some() as usize;
        let key = (self.current().clone(), lists.iter().map(|l| l.len()).sum::<usize>() + has_header);
        if self.thumbs_for.as_ref() == Some(&key) {
            return Task::none();
        }
        self.thumbs_for = Some(key);
        let mut urls: Vec<String> = lists
            .iter()
            .flat_map(|l| l.iter())
            .filter_map(|t| t.image_url.as_deref().map(thumb_url))
            .collect();
        if let Some(HomeEntry::Item(i)) = self.header_entry(self.current()) {
            urls.extend(i.image_url);
        }
        self.fetch_images(urls)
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
                    C::Next => return self.handle(Msg::Next),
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
                self.offline = false;
                self.sign_in_error = None;
                if let Some(s) = &mut self.setup {
                    s.busy = false;
                    s.note.clear();
                    s.step = setup::Step::Done;
                }
                self.api = Some(api.clone());
                return self.load_library(api);
            }
            Msg::RetryLoad => {
                let Some(api) = self.api.clone() else { return Task::none() };
                self.load_error = None;
                self.home_fresh = false;
                self.pending.remove(&View::Home);
                let home = self.ensure_loaded(&View::Home);
                return Task::batch([self.load_library(api), home]);
            }
            Msg::SignedIn(Err(e)) if e.starts_with(spotify::OFFLINE) => {
                // No internet yet (e.g. just woke up): keep trying quietly.
                self.offline = true;
                if self.status == "Signing in…" {
                    self.status.clear();
                }
                return sign_in_task(self.client_id.clone(), Duration::from_secs(5));
            }
            // A newer sign-in replaced this one (or setup went Back): nothing to show.
            Msg::SignedIn(Err(e)) if e.starts_with(spotify::SIGN_IN_CANCELLED) => {
                log::info!("an older browser sign-in was called off");
                if self.api.is_none() && self.status == "Signing in…" {
                    self.status.clear();
                }
            }
            Msg::SignedIn(Err(e)) => {
                log::warn!("sign-in failed: {e}");
                self.offline = false;
                if let Some(s) = &mut self.setup {
                    s.busy = false;
                    s.note = format!("Sign-in didn't work: {e}. Check the Client ID and the Redirect URI, then try again.");
                }
                self.status.clear();
                self.sign_in_error = Some(e);
            }
            Msg::SoloistExpiry(d) => {
                if let Some(d) = d {
                    log::info!("Soloist build expires {d}");
                }
                self.soloist_expires = d;
            }
            Msg::OpenLink(url) => setup::open_url(url),
            Msg::OpenUrl(url) => setup::open_url(&url),
            Msg::SoloistUpdated(r) => {
                self.updating_soloist = false;
                match r {
                    Ok(bin) => {
                        self.status = "Installed the new Soloist; restarting it…".into();
                        self.starting_soloist = true;
                        return Task::perform(setup::start_soloist(bin), Msg::SoloistStarted);
                    }
                    Err(e) => {
                        self.soloist_update_failed = setup::soloist_download();
                        self.status = format!("Couldn't install the new Soloist: {e}");
                    }
                }
            }
            Msg::StartSoloist => {
                let Some(bin) = setup::check().binary else {
                    return self.handle(Msg::OpenSetup);
                };
                self.starting_soloist = true;
                if self.on_close == setup::OnClose::StopSoloist {
                    // Just for this session; don't add it back to login items.
                    return Task::perform(
                        async move { setup::start_soloist_session(bin).await.map(|_| "Soloist is starting…".to_string()) },
                        Msg::SoloistStarted,
                    );
                }
                return Task::perform(setup::start_soloist(bin), Msg::SoloistStarted);
            }
            Msg::SoloistStarted(r) => {
                self.starting_soloist = false;
                if let Err(e) = r {
                    log::warn!("starting Soloist: {e}");
                    self.status = format!("Couldn't start Soloist: {e}");
                }
            }
            Msg::RetrySignIn => {
                self.sign_in_error = None;
                self.status = "Signing in…".into();
                return sign_in_task(self.client_id.clone(), Duration::ZERO);
            }
            Msg::OpenSetup => {
                let mut s = setup::Setup::new(self.client_id.clone());
                s.step = setup::Step::SpotifyApp;
                self.setup = Some(s);
            }
            Msg::Setup(m) => return self.on_setup(m),
            Msg::UpdateChecked(Ok(release)) => {
                if let Some(r) = &release {
                    log::info!("update available: {} -> {}", update::CURRENT, r.version);
                }
                self.update = release;
                self.update_state = UpdateState::Available;
            }
            Msg::UpdateChecked(Err(e)) => log::warn!("update check: {e}"),
            Msg::UpdateClicked => {
                let Some(r) = self.update.clone() else { return Task::none() };
                let kind = update::install_kind();
                // Package-manager and source installs update themselves: show what's new.
                if r.asset.is_none() || matches!(kind, update::Install::PackageManager | update::Install::Source) {
                    self.status = match kind {
                        update::Install::PackageManager => {
                            format!("Undercurrent {} is out: update it with your package manager", r.version)
                        }
                        update::Install::Source => format!("Undercurrent {} is out: git pull and rebuild", r.version),
                        _ => format!("Undercurrent {} is out", r.version),
                    };
                    setup::open_url(&r.page);
                    return Task::none();
                }
                self.update_state = UpdateState::Downloading;
                return Task::perform(
                    async move { update::apply(kind, r).await.map_err(|e| format!("{e:#}")) },
                    Msg::UpdateApplied,
                );
            }
            Msg::UpdateApplied(Ok(update::Applied::RestartNeeded)) => self.update_state = UpdateState::Restart,
            Msg::UpdateApplied(Ok(update::Applied::Opened)) => {
                self.update_state = UpdateState::Opened;
                self.status = "The new version's installer is open; quit Undercurrent once it asks".into();
            }
            Msg::UpdateApplied(Err(e)) => {
                self.update_state = UpdateState::Failed;
                self.status = format!("Update failed: {e}");
            }
            Msg::Settings(m) => return self.on_settings(m),
            Msg::WindowHandle(h) => self.window_handle = h,
            Msg::ManualUpdateChecked(r) => {
                self.update_note = match &r {
                    Ok(Some(rel)) => format!("Version {} is out: use the button at the top", rel.version),
                    Ok(None) => "You're up to date".into(),
                    Err(e) => format!("Couldn't check: {e}"),
                };
                if let Ok(rel) = r {
                    self.update = rel;
                    self.update_state = UpdateState::Available;
                }
            }
            Msg::CloseRequested(id) => {
                // First note the window's size and position for next launch.
                return window_state::snapshot(id).map(Msg::Close);
            }
            Msg::Close(snapshot) => {
                window_state::remember(snapshot);
                // Soloist is its own process and would keep playing with the
                // window gone, so (by default) pause it. Commands go out on a
                // background connection; give it a moment to send before quitting.
                let stop = self.on_close == setup::OnClose::StopSoloist;
                if self.on_close != setup::OnClose::KeepPlaying
                    && self.now.playing
                    && let Some(r) = &self.remote
                {
                    r.pause();
                }
                if self.remote.is_none() && !stop {
                    return iced::exit();
                }
                return Task::perform(
                    async move {
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        if stop {
                            setup::stop_soloist().await;
                        }
                    },
                    |_| Msg::Quit,
                );
            }
            Msg::Quit => return iced::exit(),
            Msg::UpdateRestart => {
                if let Err(e) = update::restart(&update::install_kind()) {
                    self.status = format!("Update failed: {e}");
                    return Task::none();
                }
                return iced::exit();
            }
            Msg::PlaylistsLoaded(Ok(p)) => {
                self.library_ready = true;
                self.load_error = None;
                self.set_playlists(p);
                self.status.clear();
                self.save_cache();
                // Playlists can fill the home grid, and the sidebar shows their covers.
                return Task::batch([self.fetch_home_images(), self.fetch_playlist_images()]);
            }
            Msg::PlaylistsLoaded(Err(e)) => {
                self.library_ready = true; // show the player and the error rather than spin forever
                self.status = friendly("load your playlists", &e);
                self.load_error = Some(format!("Couldn't load your library: {}.", why(&e)));
            }
            Msg::SavedAlbumsLoaded(Ok(albums)) => {
                self.saved_albums = albums;
                self.save_cache();
                return self.fetch_playlist_images();
            }
            Msg::SavedAlbumsLoaded(Err(e)) => log::warn!("saved albums: {e}"),
            Msg::ForYouLoaded(result) => {
                self.for_you_pending = false;
                match result {
                    Ok(mut f) => {
                        if f.latest_fresh {
                            self.latest = f.latest.clone();
                            self.latest_at = now_ms();
                            self.save_cache();
                        } else if f.latest.is_empty() {
                            f.latest = self.latest.clone(); // stale is better than nothing
                        }
                        self.tracks.insert(Source::Mix("on-repeat".into()), f.on_repeat.clone());
                        self.tracks.insert(Source::Mix("more-like".into()), f.more_like_tracks.clone());
                        let mut urls: Vec<String> = Vec::new();
                        urls.extend(f.on_repeat.iter().chain(&f.more_like_tracks).filter_map(|t| t.image_url.clone()));
                        urls.extend(f.top_artists.iter().chain(&f.similar).filter_map(|a| a.image_url.clone()));
                        urls.extend(f.latest.iter().filter_map(|a| a.image_url.clone()));
                        if let Some(e) = &f.lastfm_error {
                            log::warn!("{e}");
                        }
                        self.for_you = Some(f);
                        self.refresh_forgotten();
                        if let Some(t) = self.tracks.get(&Source::Mix("forgotten".into())) {
                            urls.extend(t.iter().filter_map(|t| t.image_url.clone()));
                        }
                        return self.fetch_images(urls);
                    }
                    Err(e) => log::warn!("home rows: {e}"),
                }
            }
            Msg::Navigate(view) => return self.navigate(view),
            Msg::Back => {
                if self.history.len() > 1 {
                    self.history.pop();
                }
            }
            Msg::TracksLoaded(source, result) => {
                self.pending.remove(&View::Tracks(source.clone()));
                match result {
                    Ok(t) => {
                        self.fresh.insert(source.clone());
                        if source == Source::Liked {
                            self.liked = t.iter().map(|t| t.uri.clone()).collect();
                        }
                        self.tracks.insert(source.clone(), t);
                        if matches!(source, Source::Liked | Source::Playlist(_)) {
                            self.save_cache();
                        }
                    }
                    Err(e) if matches!(source, Source::Playlist(_)) && (e.starts_with("404") || e.starts_with("403")) => {
                        // Since Feb 2026 apps only get the songs of your own playlists
                        // (403 for others'; Spotify's own are 404): show what we can.
                        let (Source::Playlist(id), Some(api)) = (source, self.api.clone()) else { return Task::none() };
                        self.pending.insert(View::Tracks(Source::Playlist(id.clone())));
                        return Task::perform(
                            {
                                let id = id.clone();
                                async move {
                                    let p = api.playlist_info(&id).await.map_err(|e| format!("{e:#}"))?;
                                    let saved = api.in_library(std::slice::from_ref(&p.uri)).await;
                                    Ok((p, saved.is_ok_and(|f| f.first() == Some(&true))))
                                }
                            },
                            move |r| Msg::HiddenPlaylist(id.clone(), r),
                        );
                    }
                    Err(e) => self.status = friendly("load the songs", &e),
                }
            }
            Msg::AlbumLoaded(id, result) => {
                self.pending.remove(&View::Tracks(Source::Album(id.clone())));
                match result {
                    Ok(album) => {
                        self.tracks.insert(Source::Album(id.clone()), album.tracks.clone());
                        self.albums.insert(id, album);
                    }
                    Err(e) => self.status = friendly("load the album", &e),
                }
            }
            Msg::ArtistLoaded(id, result) => {
                self.pending.remove(&View::Artist(id.clone()));
                match result {
                    Ok(artist) => {
                        let liked_by: Vec<Track> = self
                            .tracks
                            .get(&Source::Liked)
                            .map(|t| {
                                t.iter()
                                    .filter(|t| t.artist_refs.iter().any(|a| a.id == id))
                                    .cloned()
                                    .collect()
                            })
                            .unwrap_or_default();
                        self.tracks.insert(Source::ArtistLiked(id.clone()), liked_by);
                        self.tracks.insert(Source::ArtistPopular(id.clone()), artist.popular.clone());
                        let photo = artist.image_url.clone();
                        self.artists.insert(id.clone(), artist);
                        if let Some(url) = photo {
                            return Task::perform(fetch_image(url), move |r| Msg::ArtistImage(id.clone(), r));
                        }
                    }
                    Err(e) => self.status = friendly("load the artist", &e),
                }
            }
            Msg::SearchLoaded(q, result) => {
                self.pending.remove(&View::Search(q.clone()));
                match result {
                    Ok(r) => {
                        for p in &r.playlists {
                            self.known_playlists.entry(p.id.clone()).or_insert_with(|| p.clone());
                        }
                        self.tracks.insert(Source::Search(q.clone()), r.tracks.clone());
                        // Fetch the top result's cover and the artist photos.
                        let mut urls: Vec<String> =
                            r.artists.iter().filter_map(|a| a.image_url.clone()).collect();
                        if let Some(top) = top_result(&q, &r) {
                            urls.extend(top_image(&r, top));
                        }
                        self.searches.insert(q, r);
                        return self.fetch_images(urls);
                    }
                    Err(e) => self.status = friendly("search", &e),
                }
            }
            Msg::SearchInput(s) => self.search_input = s,
            Msg::ClearSearch => {
                self.search_input.clear();
                let focus = iced::widget::operation::focus(Id::new(SEARCH_ID));
                if matches!(self.current(), View::Search(q) if !q.is_empty()) {
                    return Task::batch([self.navigate(View::Search(String::new())), focus]);
                }
                return focus;
            }
            Msg::SearchSubmit => {
                let q = self.search_input.trim().to_string();
                // A pasted Spotify link opens that page instead of searching.
                if let Some(view) = view_for_link(&q) {
                    self.search_input.clear();
                    return self.navigate(view);
                }
                if !q.is_empty() {
                    self.recent_searches.retain(|s| !s.eq_ignore_ascii_case(&q));
                    self.recent_searches.insert(0, q.clone());
                    self.recent_searches.truncate(12);
                    self.save_cache();
                }
                // Empty search: the recent searches page.
                return self.navigate(View::Search(q));
            }
            Msg::SearchAgain(q) => {
                self.search_input = q;
                return self.handle(Msg::SearchSubmit);
            }
            Msg::ForgetSearch(q) => {
                self.recent_searches.retain(|s| *s != q);
                self.save_cache();
            }
            Msg::Key(ev) => return self.on_key(ev),
            Msg::OpenMenu(source, index) => {
                if let Some(track) = self.tracks.get(&source).and_then(|l| l.get(index)).cloned() {
                    self.menu = Some(Menu { track, from: Some((source, index)), queued: None, at: cursor_position() });
                }
            }
            Msg::OpenNowMenu => {
                if let Some(track) = self.now.as_track() {
                    self.menu = Some(Menu { track, from: None, queued: None, at: cursor_position() });
                }
            }
            Msg::OpenQueueMenu(index) => {
                if let Some(q) = self.queue.get(index)
                    && let Some(track) = q.track.clone()
                {
                    self.menu = Some(Menu { track, from: None, queued: Some(q.uid.clone()), at: cursor_position() });
                }
            }
            Msg::CloseMenu => self.menu = None,
            Msg::MenuAction(action) => {
                self.menu = None;
                match action {
                    MenuAction::Play(source, index) => return self.play_track(source, index),
                    MenuAction::SkipTo(uid) => {
                        // By uid: the queue may have moved while the menu was open.
                        if let Some(n) = self.queue.iter().find(|q| q.uid == uid).map(|q| q.ahead) {
                            return self.handle(Msg::SkipForward(n));
                        }
                    }
                    MenuAction::RemoveFromQueue(uid) => {
                        self.queue.retain(|q| q.uid != uid);
                        self.removals.remove(uid);
                        self.status = "Removed from queue".into();
                        if let Some(r) = &self.remote {
                            r.get_queue(QUEUE_LOOKAHEAD); // fill the gap at the end
                        }
                    }
                    MenuAction::AddToQueue(uri) => match &self.remote {
                        Some(r) => {
                            r.add_to_queue(&uri);
                            r.get_queue(QUEUE_LOOKAHEAD);
                            self.status = "Added to queue".into();
                        }
                        None => self.status = "Soloist isn't running, so there's no queue to add to".into(),
                    },
                    MenuAction::StartRadio(uri) => return self.start_radio(uri),
                    MenuAction::Go(view) => return self.navigate(view),
                    MenuAction::AddToPlaylist(t) => return self.open_picker(t),
                    MenuAction::RemoveFromPlaylist(id, t) => return self.edit_playlist(id, t, false),
                    MenuAction::CopyLink(uri) => {
                        let id = uri.rsplit(':').next().unwrap_or_default();
                        self.status = "Link copied".into();
                        return iced::clipboard::write(format!("https://open.spotify.com/track/{id}"));
                    }
                }
            }
            Msg::ToggleLike(source, index) => {
                if let Some(t) = self.tracks.get(&source).and_then(|l| l.get(index)).cloned() {
                    return self.toggle_like(t);
                }
            }
            Msg::ToggleLikeNow => {
                if let Some(t) = self.now_track() {
                    return self.toggle_like(t);
                }
            }
            Msg::LikeDone(t, liked, Ok(())) => {
                self.status = if liked { "Added to Liked Songs" } else { "Removed from Liked Songs" }.into();
                self.save_cache();
                log::info!("{} {}", if liked { "liked" } else { "unliked" }, t.uri);
            }
            Msg::LikeDone(t, liked, Err(e)) => {
                // Undo what the button already showed.
                self.mark_liked(&t, !liked);
                self.status = friendly(if liked { "like it" } else { "unlike it" }, &e);
            }
            Msg::HiddenPlaylist(id, result) => {
                let source = Source::Playlist(id.clone());
                self.pending.remove(&View::Tracks(source.clone()));
                match result {
                    Ok((p, saved)) => {
                        self.hidden.insert(id.clone());
                        self.known_playlists.insert(id, p.clone());
                        self.tracks.entry(source.clone()).or_default();
                        self.fresh.insert(source);
                        let spotify_made = p.owner_id == "spotify";
                        if spotify_made && saved && !self.unpinned.contains(&p.id) && !self.pinned.iter().any(|x| x.id == p.id) {
                            self.set_pinned(&p, true);
                        }
                        self.save_cache();
                        return Task::batch([self.fetch_playlist_images(), self.fetch_row_thumbs()]);
                    }
                    Err(e) => {
                        log::warn!("playlist preview: {e}");
                        self.status = "Spotify couldn't find it".into();
                    }
                }
            }
            Msg::HiddenSaved(Ok(found)) => {
                for p in &found {
                    self.hidden.insert(p.id.clone());
                    self.known_playlists.insert(p.id.clone(), p.clone());
                    self.set_pinned(p, true);
                }
                if !found.is_empty() {
                    log::info!("found {} Spotify playlists in your library", found.len());
                    self.save_cache();
                    return self.fetch_playlist_images();
                }
            }
            Msg::HiddenSaved(Err(e)) => log::warn!("library check: {e}"),
            Msg::ToggleSaved(source) => return self.toggle_saved(source),
            Msg::SavedDone(source, saved, Ok(())) => {
                self.status = if saved { "Added to Your Library" } else { "Removed from Your Library" }.into();
                self.save_cache();
                log::info!("{} {source:?}", if saved { "saved" } else { "unsaved" });
            }
            Msg::SavedDone(source, saved, Err(e)) => {
                self.mark_saved(&source, !saved); // undo what the button already showed
                self.status = friendly(if saved { "add it to your library" } else { "remove it from your library" }, &e);
            }
            Msg::OpenPicker(source, index) => {
                if let Some(t) = self.tracks.get(&source).and_then(|l| l.get(index)).cloned() {
                    return self.open_picker(t);
                }
            }
            Msg::OpenPickerNow => {
                if let Some(t) = self.now_track() {
                    return self.open_picker(t);
                }
            }
            Msg::ClosePicker => self.picker = None,
            Msg::EndLoadingPreview => self.preview_loading = false,
            Msg::TogglePlaylist(id) => {
                // The picker stays open, like Spotify's, so several can be ticked.
                let Some(t) = self.picker.as_ref().map(|p| p.track.clone()) else { return Task::none() };
                let source = Source::Playlist(id.clone());
                if !self.tracks.contains_key(&source) && self.pending.contains(&View::Tracks(source)) {
                    return Task::none(); // still finding out whether it's in there
                }
                let add = !self.in_playlist(&id, &t.uri);
                return self.edit_playlist(id, t, add);
            }
            Msg::PlaylistEdited(id, t, added, result) => {
                let name = self.known_playlists.get(&id).map_or("the playlist".into(), |p| p.name.clone());
                match result {
                    Ok(()) => {
                        self.status = if added { format!("Added to {name}") } else { format!("Removed from {name}") };
                        log::info!("{} {} {id}", if added { "added" } else { "removed" }, t.uri);
                    }
                    Err(e) => {
                        let what = if added { format!("add it to {name}") } else { format!("remove it from {name}") };
                        self.status = friendly(&what, &e);
                        // Undo what the list already shows by reloading it from Spotify.
                        let source = Source::Playlist(id);
                        self.fresh.remove(&source);
                        return self.ensure_loaded(&View::Tracks(source));
                    }
                }
            }
            Msg::UserId(Ok((id, name))) => {
                self.user_id = Some(id);
                self.user_name = Some(name);
            }
            Msg::UserId(Err(e)) => log::warn!("user id: {e}"),
            Msg::PlayTrack(source, index) => return self.play_track(source, index),
            Msg::PlayTrackFailed(uri, e) => {
                log::warn!("Web API play failed: {e}");
                self.status = "Couldn't start the playlist from that song, so playing just the song".into();
                if let Some(r) = &self.remote {
                    r.play_uri(&uri);
                }
            }
            Msg::PlayUri(uri) => match &self.remote {
                Some(r) => r.play_uri(&uri),
                None => self.status = "Soloist isn't running, so nothing can play".into(),
            },
            Msg::Soloist(ev) => return self.on_soloist(ev),
            Msg::Mpris(ev) => return self.on_mpris(ev),
            Msg::CoverLoaded(url, Ok(handle)) => {
                if self.now.cover_url.as_deref() == Some(url.as_str()) {
                    self.cover = Some((url, handle));
                }
            }
            Msg::CoverLoaded(_, Err(e)) => log::warn!("cover art: {e}"),
            Msg::TogglePanel => self.hide_panel = !self.hide_panel,
            Msg::ToggleLibrary => self.library_collapsed = !self.library_collapsed,
            Msg::CoverColor(url, color) => {
                // Ignore it if the song changed again while we were working it out.
                if self.now.cover_small.as_deref() == Some(url.as_str()) {
                    self.tint_from = Some(self.panel_tint());
                    self.tint_to = color;
                    self.tint_since = now_ms();
                }
            }
            Msg::Animate => {}
            Msg::SkipForward(n) => {
                // Soloist has no "skip to"; quick repeated skips land on the right song.
                if let Some(r) = &self.remote {
                    self.removals.passing(n);
                    for _ in 0..n {
                        r.next();
                    }
                }
            }
            Msg::ArtistImage(id, Ok(handle)) => {
                self.artist_images.insert(id, handle);
            }
            Msg::ArtistImage(_, Err(e)) => log::warn!("artist photo: {e}"),
            Msg::HomeLoaded(result) => {
                self.pending.remove(&View::Home);
                match result {
                    Ok(entries) => {
                        // Spotify-made playlists you've played: is any of them saved?
                        let spotify_made: Vec<Playlist> = entries
                            .iter()
                            .filter_map(|e| match e {
                                HomeEntry::Item(i) if i.kind == HomeKind::Playlist && i.subtitle == "Playlist · Spotify" => {
                                    Some(Playlist {
                                        id: i.id.clone(),
                                        name: i.name.clone(),
                                        uri: i.uri.clone(),
                                        owner: "Spotify".into(),
                                        owner_id: "spotify".into(),
                                        collaborative: false,
                                        image_url: i.image_url.clone(),
                                    })
                                }
                                _ => None,
                            })
                            .collect();
                        self.home_fresh = true;
                        self.set_home(entries);
                        self.save_cache();
                        return Task::batch([self.fetch_home_images(), self.check_hidden_saved(spotify_made)]);
                    }
                    Err(e) => {
                        self.status = friendly("load Home", &e);
                        self.load_error.get_or_insert(format!("Couldn't load Home: {}.", why(&e)));
                    }
                }
            }
            Msg::ImageLoaded(url, result) => {
                self.images_pending.remove(&url);
                match result {
                    Ok(h) => {
                        self.images.insert(url, h);
                    }
                    Err(e) => log::warn!("cover {url}: {e}"),
                }
            }
            Msg::PlayEntry(entry) => {
                return match entry {
                    HomeEntry::Dj => self.handle(Msg::PlayUri(DJ_URI.into())),
                    HomeEntry::Liked => self.play_track(Source::Liked, 0),
                    HomeEntry::Item(i) => self.handle(Msg::PlayUri(i.uri)),
                };
            }
            Msg::Tick => {
                // Clients poll the position; keep it fresh while playing.
                if let Some(h) = &self.mpris {
                    h.send(mpris::Update::Position(self.now.current_position()));
                }
            }
            Msg::CheckTheme => {
                // Expiring soon and a newer Soloist downloaded? Swap it in.
                if self.soloist_days_left().is_some_and(|d| d <= SOLOIST_WARN_DAYS) && !self.updating_soloist {
                    if let Some(zip) =
                        setup::newer_soloist_download().filter(|z| Some(z) != self.soloist_update_failed.as_ref())
                    {
                        self.updating_soloist = true;
                        self.status = "Found a new Soloist in Downloads, installing it…".into();
                        return Task::perform(setup::unpack_soloist(zip), Msg::SoloistUpdated);
                    }
                }
                if !self.status.is_empty() && now_ms().saturating_sub(self.status_at) > STATUS_FADE_MS {
                    self.status.clear();
                }
                // Wallpaper or accent colour changed?
                let (colors, source) = theme::current();
                if colors != self.colors {
                    self.colors = colors;
                }
                self.theme_source = source;
            }
            Msg::TogglePlay => {
                if let Some(r) = &self.remote {
                    if self.now.playing { r.pause() } else { r.resume() }
                }
            }
            Msg::Next => return self.handle(Msg::SkipForward(self.removals.to_next())),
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
                    // Song radio only supports repeating the song.
                    let next = match self.now.repeat.as_str() {
                        "off" | "" if self.now.single_song() => "track",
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
            Msg::VolumeDrag(v) => {
                self.volume_drag = Some(v);
                // Live while dragging, but at most every 60 ms so Soloist isn't
                // flooded; the release below always sends the final value.
                let now = now_ms();
                if let Some(r) = &self.remote
                    && now.saturating_sub(self.volume_sent_at) >= 60
                    && v as u8 != self.now.volume
                {
                    r.set_volume(v as u8);
                    self.now.volume = v as u8;
                    self.volume_sent_at = now;
                }
            }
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
                remote.get_queue(QUEUE_LOOKAHEAD);
                self.remote = Some(remote);
                self.soloist_down_since = None;
                // (Re)read the expiry: this may be a newly installed Soloist.
                return Task::perform(setup::soloist_expiry(), Msg::SoloistExpiry);
            }
            soloist::Event::Disconnected(reason) => {
                // The notice bar says so if it stays down; details go to the log.
                if self.soloist_down_since.is_none() {
                    log::warn!("Soloist connection: {reason}");
                    self.soloist_down_since = Some(now_ms());
                }
                self.remote = None;
                self.now.playing = false;
            }
            soloist::Event::Message(v) => {
                match v["type"].as_str() {
                    Some("error") => {
                        let msg = v["message"].as_str().unwrap_or("error");
                        log::warn!("Soloist error: {msg}");
                        self.status = format!("Soloist couldn't do that ({msg})");
                    }
                    Some("auth_state") if v["logged_in"] == true => {
                        self.soloist_unlinked = false;
                        self.soloist_logged_in = true;
                    }
                    Some("auth_state") if v["logged_in"] == false => {
                        self.soloist_unlinked = true;
                        self.soloist_logged_in = false;
                    }
                    Some("queue_changed") => {
                        let upcoming: Vec<Value> = v["upcoming"].as_array().cloned().unwrap_or_default();
                        let ids = upcoming.iter().map(|e| (entry_uid(e), e["item"]["uri"].as_str().unwrap_or_default().to_string()));
                        let skip = self.removals.update(ids.collect(), &self.now.uri);
                        self.queue = upcoming
                            .iter()
                            .enumerate()
                            .filter_map(|(i, e)| QueueEntry::parse(e, i + 1))
                            .filter(|q| !self.removals.contains(&q.uid))
                            .take(QUEUE_LEN as usize)
                            .collect();
                        if skip {
                            let _ = self.handle(Msg::Next); // only sends commands
                        }
                        let urls = self.queue.iter().filter_map(|q| q.cover.clone()).collect();
                        // The rest of the playlist, in order: all apps get for others' playlists.
                        let ahead: Vec<Track> = upcoming
                            .iter()
                            .take_while(|e| e["source"] != "autoplay")
                            .filter(|e| e["source"] == "context")
                            .filter_map(|e| track_from_queue(&e["item"]))
                            .collect();
                        let learned = self.learn_from_queue(ahead);
                        return Task::batch([self.fetch_images(urls), learned]);
                    }
                    _ => self.now.apply(&v),
                }
                // Soloist re-syncs position after seeks (from anywhere); pass the jump on.
                if v["type"] == "position_sync"
                    && let Some(h) = &self.mpris
                {
                    h.send(mpris::Update::Seeked(self.now.current_position()));
                }
                let mut tasks = Vec::new();
                // Started playing from somewhere new: remember it for Recents.
                if let Some(entry) = self.context_entry()
                    && self.played.first().map(entry_key) != Some(entry_key(&entry))
                {
                    let key = entry_key(&entry);
                    self.played.retain(|e| entry_key(e) != key);
                    self.played.insert(0, entry);
                    self.played.truncate(40);
                    self.save_cache();
                    tasks.push(self.fetch_home_images());
                }
                // New song: ask for the queue again (it moved on), and get the big cover.
                if self.now.uri != self.queue_for {
                    self.queue_for = self.now.uri.clone();
                    if self.removals.started(&self.now.uri) {
                        let _ = self.handle(Msg::Next); // only sends commands
                    }
                    if let Some(r) = &self.remote {
                        r.get_queue(QUEUE_LOOKAHEAD);
                    }
                    tasks.push(self.fetch_images(self.now.cover_large.clone().into_iter().collect()));
                    if let Some(url) = self.now.cover_small.clone() {
                        tasks.push(Task::perform(tint::cover_color(url.clone()), move |c| {
                            Msg::CoverColor(url.clone(), c)
                        }));
                    }
                }
                // New song: fetch its cover if we don't have it.
                if let Some(url) = self.now.cover_url.clone()
                    && self.cover.as_ref().map(|(u, _)| u) != Some(&url)
                {
                    tasks.push(Task::perform(fetch_image(url.clone()), move |r| {
                        Msg::CoverLoaded(url.clone(), r)
                    }));
                }
                return Task::batch(tasks);
            }
        }
        Task::none()
    }

    fn current(&self) -> &View {
        self.history.last().expect("history is never empty")
    }

    /// Open a page (unless it's already showing) and fetch what it needs.
    fn navigate(&mut self, view: View) -> Task<Msg> {
        if self.current() != &view {
            self.history.push(view.clone());
        }
        self.ensure_loaded(&view)
    }

    /// Fetch a page's data if we don't have it. Liked Songs and playlists are
    /// refreshed once per session even when the disk cache already has them.
    fn ensure_loaded(&mut self, view: &View) -> Task<Msg> {
        if *view == View::Settings {
            // Measure the cover cache for the Storage row.
            return Task::perform(
                async { image_cache_dir().map_or(0, |d| dir_size(&d)) },
                |n| Msg::Settings(settings::Msg::CacheSize(n)),
            );
        }
        let Some(api) = self.api.clone() else {
            return Task::none(); // signed in yet? SignedIn calls this again.
        };
        let have = match view {
            View::Settings => true,
            View::Home => self.home_fresh,
            View::Tracks(s @ (Source::Liked | Source::Playlist(_))) => self.fresh.contains(s),
            View::Tracks(Source::Album(id)) => self.albums.contains_key(id),
            View::Tracks(_) => true, // Search / ArtistLiked lists come with their pages.
            View::Artist(id) => self.artists.contains_key(id),
            View::Search(q) => q.is_empty() || self.searches.contains_key(q),
        };
        if have || !self.pending.insert(view.clone()) {
            return Task::none();
        }
        let err = |e: anyhow::Error| format!("{e:#}");
        match view.clone() {
            View::Settings => Task::none(), // handled above
            View::Home => {
                let recent = {
                    let api = api.clone();
                    Task::perform(async move { api.recent_contexts().await.map_err(err) }, Msg::HomeLoaded)
                };
                if self.for_you.is_some() || self.for_you_pending {
                    return recent;
                }
                self.for_you_pending = true;
                let key = self.lastfm_key.clone();
                const TWELVE_HOURS: u64 = 12 * 3600 * 1000;
                let cached = (!self.latest.is_empty() && now_ms().saturating_sub(self.latest_at) < TWELVE_HOURS)
                    .then(|| self.latest.clone());
                Task::batch([recent, Task::perform(load_for_you(api, key, cached), Msg::ForYouLoaded)])
            }
            View::Tracks(Source::Album(id)) => Task::perform(
                {
                    let id = id.clone();
                    async move { api.album(&id).await.map_err(err) }
                },
                move |r| Msg::AlbumLoaded(id.clone(), r),
            ),
            View::Tracks(source) => Task::perform(
                {
                    let source = source.clone();
                    async move {
                        match &source {
                            Source::Playlist(id) => api.playlist_tracks(id).await,
                            _ => api.liked_tracks().await,
                        }
                        .map_err(err)
                    }
                },
                move |r| Msg::TracksLoaded(source.clone(), r),
            ),
            View::Artist(id) => Task::perform(
                {
                    let id = id.clone();
                    async move { api.artist(&id).await.map_err(err) }
                },
                move |r| Msg::ArtistLoaded(id.clone(), r),
            ),
            View::Search(q) => Task::perform(
                {
                    let q = q.clone();
                    async move { api.search(&q).await.map_err(err) }
                },
                move |r| Msg::SearchLoaded(q.clone(), r),
            ),
        }
    }

    /// Take new home entries; their playlists become known (for page titles).
    fn on_settings(&mut self, m: settings::Msg) -> Task<Msg> {
        use settings::Msg as M;
        match m {
            M::SetHarbor(on) => {
                if let Err(e) = setup::save_config("theme", on.then_some("harbor")) {
                    self.status = format!("Couldn't save the setting: {e:#}");
                }
                theme::set_force_harbor(on);
                (self.colors, self.theme_source) = theme::current();
            }
            M::SetOnClose(o) => {
                let was = self.on_close;
                self.on_close = o;
                if let Err(e) = o.save() {
                    self.status = format!("Couldn't save the setting: {e:#}");
                }
                // Switching to or from "Close Soloist too" changes whether
                // Soloist starts at login.
                let stop_now = o == setup::OnClose::StopSoloist;
                if stop_now != (was == setup::OnClose::StopSoloist)
                    && let Some(bin) = setup::find_soloist()
                {
                    return Task::perform(setup::set_soloist_autostart(bin, !stop_now), |r| {
                        Msg::SoloistStarted(r.map(|_| String::new()))
                    });
                }
            }
            M::RunSetup => {
                let mut s = setup::Setup::new(self.client_id.clone());
                s.step = setup::Step::SpotifyApp;
                self.setup = Some(s);
            }
            M::ClearCache => {
                self.cache_bytes = None;
                return Task::perform(
                    async {
                        if let Some(dir) = image_cache_dir() {
                            let _ = tokio::fs::remove_dir_all(&dir).await;
                        }
                        0
                    },
                    |n| Msg::Settings(M::CacheSize(n)),
                );
            }
            M::CacheSize(n) => self.cache_bytes = Some(n),
            M::DeviceNameInput(v) => self.device_draft = v,
            M::SaveDeviceName => {
                let name = setup::clean_device_name(&self.device_draft);
                if let Err(e) = setup::save_config("device_name", (!name.is_empty()).then_some(name.as_str())) {
                    self.status = format!("Couldn't save the name: {e:#}");
                    return Task::none();
                }
                self.device_name = setup::device_name();
                self.device_draft = self.device_name.clone();
                self.status = format!("Renamed to \"{}\". Soloist is restarting…", self.device_name);
                return Task::perform(setup::sync_device_name(), |_| Msg::Tick);
            }
            M::SignOut => {
                if let Err(e) = spotify::sign_out() {
                    self.status = format!("Couldn't sign out: {e:#}");
                    return Task::none();
                }
                self.api = None;
                self.user_id = None;
                self.user_name = None;
                let mut s = setup::Setup::new(self.client_id.clone());
                s.step = setup::Step::SignIn;
                self.setup = Some(s);
            }
            M::CheckUpdates => {
                self.update_note = "Checking…".into();
                return Task::perform(
                    async { update::check(update::install_kind()).await.map_err(|e| format!("{e:#}")) },
                    Msg::ManualUpdateChecked,
                );
            }
            M::OpenUrl(url) => setup::open_url(url),
        }
        Task::none()
    }

    fn on_setup(&mut self, m: setup::Msg) -> Task<Msg> {
        use setup::{Msg as M, Step};
        let unlinked = self.soloist_unlinked;
        let logged_in = self.soloist_logged_in && self.remote.is_some();
        let running = self.remote.is_some();
        let Some(s) = &mut self.setup else { return Task::none() };
        // Start Soloist without a click once it's installed and has its key.
        let auto_start = |s: &mut setup::Setup| -> Task<Msg> {
            match &s.checks.binary {
                Some(bin) if s.checks.key_saved && !running && !s.busy => {
                    s.busy = true;
                    s.note = "Starting Soloist…".into();
                    Task::perform(setup::start_soloist(bin.clone()), |r| Msg::Setup(setup::Msg::SoloistStarted(r)))
                }
                _ => Task::none(),
            }
        };
        // Files on disk say what's set up; Soloist itself (once running) is the
        // final word on being linked, and a key that was just saved counts.
        let recheck = |s: &mut setup::Setup| {
            s.checks = setup::check();
            s.checks.key_saved |= s.key_saved_now;
            s.checks.linked = (s.checks.linked && !unlinked) || logged_in;
        };
        match m {
            M::Next => match s.step {
                Step::Welcome => s.step = Step::SpotifyApp,
                Step::SpotifyApp => match setup::save_client_id(&s.client_id) {
                    Ok(()) => {
                        s.note.clear();
                        recheck(s);
                        s.step = Step::Soloist;
                    }
                    Err(e) => s.note = format!("Couldn't save the config: {e:#}"),
                },
                Step::Soloist => {
                    s.note.clear();
                    s.step = Step::SignIn;
                }
                Step::SignIn | Step::Done => {}
            },
            M::Back => {
                s.note.clear();
                let leaving_sign_in = s.step == Step::SignIn;
                s.step = match s.step {
                    Step::SpotifyApp => Step::Welcome,
                    Step::Soloist => Step::SpotifyApp,
                    Step::SignIn => Step::Soloist,
                    other => other,
                };
                if leaving_sign_in {
                    // Leaving while the browser sign-in waits: call it off.
                    s.busy = false;
                    return Task::perform(spotify::cancel_browser_sign_in(), |_| Msg::Animate);
                }
            }
            M::ClientIdInput(v) => s.client_id = v.trim().to_string(),
            M::OpenUrl(url) => setup::open_url(url),
            M::CopyRedirect => {
                s.note = "Redirect URI copied.".into();
                return iced::clipboard::write(setup::REDIRECT_URI.to_string());
            }
            M::ApiKeyInput(v) => s.api_key = v,
            M::SaveKey => {
                let Some(bin) = s.checks.binary.clone() else { return Task::none() };
                s.busy = true;
                s.note = "Saving the key…".into();
                let key = s.api_key.clone();
                return Task::perform(setup::save_api_key(bin, key), |r| Msg::Setup(M::KeySaved(r)));
            }
            M::KeySaved(r) => {
                s.busy = false;
                match r {
                    Ok(()) => {
                        s.api_key.clear();
                        s.key_saved_now = true;
                        s.note = "Key saved.".into();
                        recheck(s);
                        return auto_start(s);
                    }
                    Err(e) => s.note = e,
                }
                recheck(s);
            }
            M::Unpacked(r) => {
                s.unpacking = false;
                match r {
                    Ok(bin) => {
                        s.note = format!("Unzipped Soloist to {}", bin.parent().unwrap_or(&bin).display());
                        recheck(s);
                        return auto_start(s);
                    }
                    Err(e) => {
                        s.unpack_failed = setup::soloist_download();
                        s.note = format!("Found Soloist in Downloads but {e}");
                    }
                }
            }
            M::StartSoloist => {
                let Some(bin) = s.checks.binary.clone() else { return Task::none() };
                s.busy = true;
                s.note = "Starting Soloist…".into();
                return Task::perform(setup::start_soloist(bin), |r| Msg::Setup(M::SoloistStarted(r)));
            }
            M::SoloistStarted(r) => {
                s.busy = false;
                s.note = match r {
                    Ok(m) => m,
                    Err(e) => format!("Couldn't start Soloist: {e}"),
                };
                recheck(s);
            }
            M::Recheck => {
                recheck(s);
                // Downloaded but not unzipped yet? Do it for them.
                if s.checks.binary.is_none() && !s.unpacking {
                    if let Some(zip) = setup::soloist_download().filter(|z| Some(z) != s.unpack_failed.as_ref()) {
                        s.unpacking = true;
                        s.note = "Found Soloist in Downloads, unzipping it…".into();
                        return Task::perform(setup::unpack_soloist(zip), |r| Msg::Setup(M::Unpacked(r)));
                    }
                }
            }
            M::SignIn => {
                s.busy = true;
                s.note.clear();
                match spotify::load_config() {
                    Ok(cfg) => return self.start(cfg),
                    Err(e) => {
                        s.busy = false;
                        s.note = format!("{e:#}");
                    }
                }
            }
            M::Finish => self.setup = None,
        }
        Task::none()
    }

    /// Like or unlike a song: the ♥ changes at once, and changes back if
    /// Spotify refuses.
    fn toggle_like(&mut self, t: Track) -> Task<Msg> {
        let Some(api) = self.api.clone() else { return Task::none() };
        let like = !self.liked.contains(&t.uri);
        self.mark_liked(&t, like);
        let uri = t.uri.clone();
        Task::perform(
            async move { api.set_saved(&uri, like).await.map_err(|e| format!("{e:#}")) },
            move |r| Msg::LikeDone(t.clone(), like, r),
        )
    }

    /// Whether an album or playlist page's subject is in your library, or None
    /// where there's no add-to-library button (your own playlists, other pages).
    fn saved_state(&self, source: &Source) -> Option<bool> {
        match source {
            Source::Album(id) => Some(self.saved_albums.iter().any(|a| a.id == *id)),
            Source::Playlist(id) => {
                let p = self.known_playlists.get(id)?;
                let mine = self.user_id.as_ref().is_some_and(|me| *me == p.owner_id);
                (!mine).then(|| self.playlists.iter().any(|x| x.id == *id))
            }
            _ => None,
        }
    }

    fn toggle_saved(&mut self, source: Source) -> Task<Msg> {
        let Some(api) = self.api.clone() else { return Task::none() };
        let Some(saved) = self.saved_state(&source) else { return Task::none() };
        let uri = match &source {
            Source::Album(id) => self.albums.get(id).map(|a| a.summary.uri.clone()),
            Source::Playlist(id) => self.known_playlists.get(id).map(|p| p.uri.clone()),
            _ => None,
        };
        let Some(uri) = uri else { return Task::none() };
        let save = !saved;
        if let Source::Playlist(id) = &source
            && self.known_playlists.get(id).is_some_and(|p| p.owner_id == "spotify")
        {
            // Spotify won't let apps save or remove its own playlists (it
            // answers 500), so these live in Undercurrent's sidebar only.
            if let Some(p) = self.known_playlists.get(id).cloned() {
                self.set_pinned(&p, save);
                self.save_cache();
                self.status = if save { "Added to Your Library in Undercurrent" } else { "Removed from Your Library in Undercurrent" }.into();
            }
            return Task::none();
        }
        self.mark_saved(&source, save);
        Task::perform(
            async move { api.set_saved(&uri, save).await.map_err(|e| format!("{e:#}")) },
            move |r| Msg::SavedDone(source.clone(), save, r),
        )
    }

    /// Show an album or playlist as in your library or not (the sidebar list).
    /// Newly saved ones go to the top, as in Spotify's Recents order.
    fn mark_saved(&mut self, source: &Source, saved: bool) {
        match source {
            Source::Album(id) => {
                self.saved_albums.retain(|a| a.id != *id);
                if saved && let Some(a) = self.albums.get(id) {
                    self.saved_albums.insert(0, a.summary.clone());
                }
            }
            Source::Playlist(id) => {
                self.playlists.retain(|p| p.id != *id);
                if saved && let Some(p) = self.known_playlists.get(id) {
                    self.playlists.insert(0, p.clone());
                }
            }
            _ => {}
        }
    }

    /// Show a song as liked or not, in the ♥ set and the Liked Songs list.
    fn mark_liked(&mut self, t: &Track, liked: bool) {
        if liked {
            self.liked.insert(t.uri.clone());
        } else {
            self.liked.remove(&t.uri);
        }
        if let Some(list) = self.tracks.get_mut(&Source::Liked) {
            list.retain(|x| x.uri != t.uri);
            if liked {
                list.insert(0, t.clone()); // newest first, like Spotify's
            }
        }
    }

    /// The playing song as a list entry (for ♥ and the playlist picker).
    fn now_track(&self) -> Option<Track> {
        let n = &self.now;
        (!n.uri.is_empty() && n.uri.starts_with("spotify:track:")).then(|| Track {
            uri: n.uri.clone(),
            name: n.title.clone(),
            artists: n.artists.clone(),
            artist_refs: n.artist_refs.clone(),
            album: n.album_id.as_ref().map(|id| Ref { id: id.clone(), name: n.album.clone() }),
            image_url: n.cover_url.clone(),
            duration_ms: n.duration_ms,
        })
    }

    /// Open the playlist picker for a song, and load any of your playlists we
    /// haven't seen yet so their ticks are right (once; the disk cache keeps them).
    fn open_picker(&mut self, t: Track) -> Task<Msg> {
        self.picker = Some(Picker { track: t, at: cursor_position() });
        let missing: Vec<View> = self
            .editable_playlists()
            .map(|p| View::Tracks(Source::Playlist(p.id.clone())))
            .filter(|v| matches!(v, View::Tracks(s) if !self.tracks.contains_key(s)))
            .collect();
        Task::batch(missing.iter().map(|v| self.ensure_loaded(v)).collect::<Vec<_>>())
    }

    /// Add a song to a playlist or take it out. The list changes at once;
    /// if Spotify refuses, the playlist is reloaded.
    fn edit_playlist(&mut self, id: String, t: Track, add: bool) -> Task<Msg> {
        let Some(api) = self.api.clone() else { return Task::none() };
        if let Some(list) = self.tracks.get_mut(&Source::Playlist(id.clone())) {
            if add {
                list.push(t.clone());
            } else {
                list.retain(|x| x.uri != t.uri);
            }
            self.save_cache();
        }
        let uri = t.uri.clone();
        Task::perform(
            {
                let id = id.clone();
                async move {
                    if add { api.add_to_playlist(&id, &uri).await } else { api.remove_from_playlist(&id, &uri).await }
                        .map_err(|e| format!("{e:#}"))
                }
            },
            move |r| Msg::PlaylistEdited(id.clone(), t.clone(), add, r),
        )
    }

    /// Is this song in the playlist, as far as we've loaded it?
    fn in_playlist(&self, id: &str, uri: &str) -> bool {
        self.tracks
            .get(&Source::Playlist(id.to_string()))
            .is_some_and(|l| l.iter().any(|t| t.uri == uri))
    }

    /// Playlists you can add songs to: your own and collaborative ones.
    /// (Before we know your user id, all of them; Spotify refuses the rest.)
    fn editable_playlists(&self) -> impl Iterator<Item = &Playlist> {
        self.playlists.iter().filter(|p| {
            p.collaborative || self.user_id.as_ref().is_none_or(|me| p.owner_id.is_empty() || *me == p.owner_id)
        })
    }

    fn set_home(&mut self, entries: Vec<HomeEntry>) {
        for e in &entries {
            if let HomeEntry::Item(i) = e
                && i.kind == HomeKind::Playlist
            {
                self.known_playlists.entry(i.id.clone()).or_insert_with(|| Playlist {
                    id: i.id.clone(),
                    name: i.name.clone(),
                    uri: i.uri.clone(),
                    owner: i.subtitle.strip_prefix("Playlist · ").unwrap_or_default().to_string(),
                    owner_id: String::new(),
                    collaborative: false,
                    image_url: i.image_url.clone(),
                });
            }
        }
        self.home = entries;
    }

    /// The home grid: DJ, Liked Songs, then recent things, topped up with
    /// your own playlists if you haven't played much recently. Always 8.
    fn home_grid(&self) -> Vec<HomeEntry> {
        let mut grid = vec![HomeEntry::Dj, HomeEntry::Liked];
        let add = |e: HomeEntry, grid: &mut Vec<HomeEntry>| {
            if grid.len() < 8 && !grid.iter().any(|g| entry_key(g) == entry_key(&e)) {
                grid.push(e);
            }
        };
        for e in self.recents() {
            add(e, &mut grid);
        }
        for p in &self.playlists {
            add(HomeEntry::Item(playlist_item(p)), &mut grid);
        }
        grid
    }

    /// Sidebar covers for your playlists and saved albums.
    fn fetch_playlist_images(&mut self) -> Task<Msg> {
        let urls = self
            .playlists
            .iter()
            .map(|p| p.image_url.clone())
            .chain(self.saved_albums.iter().map(|a| a.image_url.clone()))
            .flatten()
            .collect();
        self.fetch_images(urls)
    }

    /// "Forgotten favourites": older liked songs you're not playing lately,
    /// a different handful each day.
    fn refresh_forgotten(&mut self) {
        let Some(liked) = self.tracks.get(&Source::Liked) else { return };
        let recent: HashSet<&str> = self
            .for_you
            .iter()
            .flat_map(|f| f.on_repeat.iter())
            .map(|t| t.uri.as_str())
            .collect();
        // Liked Songs is newest first: skip the recent part.
        let skip = if liked.len() > 300 { 150 } else { liked.len() / 2 };
        let pool: Vec<&Track> = liked.iter().skip(skip).filter(|t| !recent.contains(t.uri.as_str())).collect();
        let mut seed = now_ms() / 86_400_000; // today's date
        let mut picked: Vec<Track> = Vec::new();
        let mut used = HashSet::new();
        for _ in 0..pool.len().min(15) * 3 {
            if picked.len() >= 15 {
                break;
            }
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let i = ((seed >> 33) as usize) % pool.len();
            if used.insert(i) {
                picked.push(pool[i].clone());
            }
        }
        self.tracks.insert(Source::Mix("forgotten".into()), picked);
    }

    fn mix_title(&self, s: &Source) -> String {
        match s {
            Source::Mix(m) if m == "on-repeat" => "On repeat".into(),
            Source::Mix(m) if m == "forgotten" => "Forgotten favorites".into(),
            Source::Mix(m) if m == "more-like" => match &self.for_you {
                Some(f) if !f.more_like.is_empty() => format!("More like {}", f.more_like),
                _ => "More like this".into(),
            },
            _ => "Songs".into(),
        }
    }

    /// A square (or round) cover with a title and subtitle underneath.
    fn cover_card(&self, url: Option<&String>, title: String, sub: String, round: bool, msg: Msg) -> Element<'_, Msg> {
        let c = self.colors;
        const SIZE: f32 = 150.0;
        let radius = if round { SIZE / 2.0 } else { 6.0 };
        let art: Element<'_, Msg> = match url.and_then(|u| self.images.get(u)) {
            Some(h) => image(h.clone())
                .width(SIZE)
                .height(SIZE)
                .content_fit(iced::ContentFit::Cover)
                .border_radius(radius)
                .into(),
            None => container(space()).width(SIZE).height(SIZE).style(move |_| container::Style {
                background: Some(Color { a: 0.08, ..c.fg }.into()),
                border: iced::Border { radius: radius.into(), ..Default::default() },
                ..container::Style::default()
            }).into(),
        };
        button(
            column![
                art,
                card_text(title, 14.0, SIZE, c.fg),
                card_text(sub, 12.0, SIZE, c.fg_dim),
            ]
            .spacing(6),
        )
        .padding(8)
        .style(hover_row(c, false))
        .on_press(msg)
        .into()
    }

    /// A titled, sideways-scrolling row of cards; the title links to `all` if given.
    fn card_row<'a>(&'a self, title: String, all: Option<View>, cards: Vec<Element<'a, Msg>>) -> Element<'a, Msg> {
        let c = &self.colors;
        // Owned title (section() borrows its text).
        let title_el = || -> Element<'a, Msg> {
            container(text(title.clone()).size(18).color(c.fg).font(Font {
                weight: iced::font::Weight::Bold,
                ..UI_FONT
            }))
            .padding([8, 0])
            .into()
        };
        let heading: Element<'_, Msg> = match all {
            Some(v) => row![
                title_el(),
                space().width(Length::Fill),
                link("Show all", 13.0, c.fg_dim, c).on_press(Msg::Navigate(v)),
            ]
            .align_y(Alignment::Center)
            .into(),
            None => title_el(),
        };
        let mut r = row![].spacing(6);
        for card in cards {
            r = r.push(card);
        }
        column![
            heading,
            scrollable(r).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4).spacing(6),
            )),
        ]
        .spacing(6)
        .into()
    }

    /// A row of song cards from a Mix list; clicking plays from that song.
    fn song_row(&self, mix: &str) -> Option<Element<'_, Msg>> {
        let source = Source::Mix(mix.into());
        let tracks = self.tracks.get(&source).filter(|t| !t.is_empty())?;
        let cards = tracks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                self.cover_card(
                    t.image_url.as_ref(),
                    t.name.clone(),
                    t.artists.clone(),
                    false,
                    Msg::PlayTrack(source.clone(), i),
                )
            })
            .collect();
        Some(self.card_row(self.mix_title(&source), Some(View::Tracks(source.clone())), cards))
    }

    fn artist_row<'a>(&'a self, title: String, artists: &'a [ArtistSummary]) -> Option<Element<'a, Msg>> {
        if artists.is_empty() {
            return None;
        }
        let cards = artists
            .iter()
            .map(|a| {
                self.cover_card(
                    a.image_url.as_ref(),
                    a.name.clone(),
                    "Artist".into(),
                    true,
                    Msg::Navigate(View::Artist(a.id.clone())),
                )
            })
            .collect();
        Some(self.card_row(title, None, cards))
    }

    /// Home rows below Recents.
    fn for_you_rows(&self) -> Vec<Element<'_, Msg>> {
        let mut rows = Vec::new();
        rows.extend(self.song_row("on-repeat"));
        if let Some(f) = &self.for_you {
            rows.extend(self.artist_row("Your top artists".into(), &f.top_artists));
            if !f.similar_to.is_empty() {
                rows.extend(self.artist_row(format!("Because you listen to {}", f.similar_to), &f.similar));
            }
        }
        rows.extend(self.song_row("more-like"));
        if let Some(f) = &self.for_you
            && !f.latest.is_empty()
        {
            let cards = f
                .latest
                .iter()
                .map(|a| {
                    self.cover_card(
                        a.image_url.as_ref(),
                        a.name.clone(),
                        format!("{} · {}", a.year, a.artists),
                        false,
                        Msg::Navigate(View::Tracks(Source::Album(a.id.clone()))),
                    )
                })
                .collect();
            rows.push(self.card_row("Latest from your artists".into(), None, cards));
        }
        rows.extend(self.song_row("forgotten"));
        rows
    }

    /// Recents: what Undercurrent saw you play, then Spotify's history, no repeats.
    fn recents(&self) -> Vec<HomeEntry> {
        let mut out: Vec<HomeEntry> = Vec::new();
        for e in self.played.iter().chain(self.home.iter()) {
            if !out.iter().any(|o| entry_key(o) == entry_key(e)) {
                out.push(e.clone());
            }
        }
        out
    }

    /// The thing currently playing from, as a Recents entry.
    fn context_entry(&self) -> Option<HomeEntry> {
        let n = &self.now;
        let uri = n.context_uri.as_str();
        if uri.is_empty() {
            return None;
        }
        if uri == DJ_URI {
            return Some(HomeEntry::Dj);
        }
        if uri.ends_with(":collection") || n.context_kind == "collection" {
            return Some(HomeEntry::Liked);
        }
        let id = uri.rsplit(':').next()?.to_string();
        let (kind, subtitle) = match uri.split(':').nth(1)? {
            "playlist" => {
                let owner = self.known_playlists.get(&id).map(|p| p.owner.clone()).unwrap_or_default();
                (HomeKind::Playlist, if owner.is_empty() { "Playlist".into() } else { format!("Playlist · {owner}") })
            }
            "album" => (HomeKind::Album, if n.album == n.context_name && !n.artists.is_empty() {
                format!("Album · {}", n.artists)
            } else {
                "Album".into()
            }),
            "artist" => (HomeKind::Artist, "Artist".into()),
            _ => return None,
        };
        if n.context_name.is_empty() {
            return None;
        }
        Some(HomeEntry::Item(HomeItem {
            kind,
            id,
            name: n.context_name.clone(),
            subtitle,
            uri: uri.to_string(),
            image_url: n.context_cover.clone(),
        }))
    }

    /// Download covers for everything on the home page we don't have yet.
    fn fetch_home_images(&mut self) -> Task<Msg> {
        let urls = self
            .home_grid()
            .iter()
            .chain(self.recents().iter())
            .filter_map(|e| match e {
                HomeEntry::Item(i) => i.image_url.clone(),
                _ => None,
            })
            .collect();
        self.fetch_images(urls)
    }

    /// Download images (by URL) we don't have and aren't already fetching.
    fn fetch_images(&mut self, urls: Vec<String>) -> Task<Msg> {
        let mut tasks = Vec::new();
        for url in urls {
            if !self.images.contains_key(&url) && self.images_pending.insert(url.clone()) {
                tasks.push(Task::perform(fetch_image(url.clone()), move |r| {
                    Msg::ImageLoaded(url.clone(), r)
                }));
            }
        }
        Task::batch(tasks)
    }

    /// Fetch your playlists, saved albums, Liked Songs, user id and the page
    /// you're on (after sign-in, and on Home's Try again).
    fn load_library(&mut self, api: Api) -> Task<Msg> {
        self.status = "Loading your library…".into();
        let albums_api = api.clone();
        let id_api = api.clone();
        let playlists = Task::perform(
            async move { api.playlists().await.map_err(|e| format!("{e:#}")) },
            Msg::PlaylistsLoaded,
        );
        // Refresh Liked Songs too (used for "your liked songs" on artist pages).
        let albums = Task::perform(
            async move { albums_api.saved_albums().await.map_err(|e| format!("{e:#}")) },
            Msg::SavedAlbumsLoaded,
        );
        let user_id = Task::perform(
            async move { id_api.user_id().await.map_err(|e| format!("{e:#}")) },
            Msg::UserId,
        );
        self.fresh.remove(&Source::Liked);
        let mut tasks = vec![playlists, albums, user_id, self.ensure_loaded(&View::Tracks(Source::Liked))];
        tasks.push(self.ensure_loaded(&self.current().clone()));
        Task::batch(tasks)
    }

    /// Your playlists from Spotify, plus the Spotify-made ones Undercurrent keeps.
    fn set_playlists(&mut self, mut playlists: Vec<Playlist>) {
        for p in &self.pinned {
            if !playlists.iter().any(|x| x.id == p.id) {
                playlists.push(p.clone());
            }
        }
        for p in &playlists {
            self.known_playlists.insert(p.id.clone(), p.clone());
        }
        self.playlists = playlists;
    }

    /// Put a Spotify-made playlist in the sidebar (or take it out), and remember it.
    fn set_pinned(&mut self, p: &Playlist, pinned: bool) {
        self.pinned.retain(|x| x.id != p.id);
        self.playlists.retain(|x| x.id != p.id);
        if pinned {
            self.unpinned.remove(&p.id);
            self.pinned.insert(0, p.clone());
            self.playlists.insert(0, p.clone());
        } else {
            self.unpinned.insert(p.id.clone());
        }
    }

    /// Is this a playlist whose songs Spotify won't show us? Since Feb 2026
    /// that's every playlist that isn't yours (or collaborative).
    fn is_blocked_playlist(&self, id: &str) -> bool {
        if self.hidden.contains(id) {
            return true;
        }
        let Some(me) = &self.user_id else { return false };
        match self.known_playlists.get(id) {
            Some(p) => !p.collaborative && !p.owner_id.is_empty() && p.owner_id != *me,
            // Your own playlists all come from /me/playlists; an unknown one isn't yours.
            None => self.library_ready,
        }
    }

    /// While a playlist we can't list is playing, Soloist's queue shows what's
    /// coming up from it: stitch that into the playlist's song list and keep it.
    fn learn_from_queue(&mut self, ahead: Vec<Track>) -> Task<Msg> {
        let n = &self.now;
        let Some(id) = n.context_uri.strip_prefix("spotify:playlist:").map(str::to_string) else { return Task::none() };
        if n.context_uri == DJ_URI || !self.is_blocked_playlist(&id) {
            return Task::none();
        }
        let mut window: Vec<Track> = self.now_track().into_iter().collect();
        window.extend(ahead);
        if window.is_empty() {
            return Task::none();
        }
        let shuffled = self.now.shuffle;
        let source = Source::Playlist(id.clone());
        let known = self.tracks.get(&source).cloned().unwrap_or_default();
        let merged = merge_seen(&known, &window, shuffled);
        let was_shuffled = self.queue_lists.get(&id).copied().unwrap_or(false);
        self.queue_lists.insert(id.clone(), shuffled || (was_shuffled && !known.is_empty()));
        self.hidden.insert(id);
        if merged.iter().map(|t| &t.uri).eq(known.iter().map(|t| &t.uri)) {
            return Task::none();
        }
        let showing = *self.current() == View::Tracks(source.clone());
        self.tracks.insert(source, merged);
        self.save_cache();
        if showing { self.fetch_row_thumbs() } else { Task::none() }
    }

    /// Ask Spotify which of the hidden playlists we've come across are in your
    /// library (it will say, though it won't list them), to fill the sidebar.
    fn check_hidden_saved(&self, candidates: Vec<Playlist>) -> Task<Msg> {
        let Some(api) = self.api.clone() else { return Task::none() };
        let candidates: Vec<Playlist> = candidates
            .into_iter()
            .filter(|p| !self.unpinned.contains(&p.id) && !self.pinned.iter().any(|x| x.id == p.id))
            .collect();
        if candidates.is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                let uris: Vec<String> = candidates.iter().map(|p| p.uri.clone()).collect();
                let flags = api.in_library(&uris).await.map_err(|e| format!("{e:#}"))?;
                Ok(candidates.into_iter().zip(flags).filter(|(_, saved)| *saved).map(|(p, _)| p).collect())
            },
            Msg::HiddenSaved,
        )
    }

    fn save_cache(&self) {
        let mut lib = cache::Library {
            playlists: self.playlists.clone(),
            liked: self.tracks.get(&Source::Liked).cloned(),
            home: self.home.clone(),
            played: self.played.clone(),
            searches: self.recent_searches.clone(),
            albums: self.saved_albums.clone(),
            pinned: self.pinned.clone(),
            unpinned: self.unpinned.iter().cloned().collect(),
            queue_lists: self.queue_lists.clone(),
            latest: self.latest.clone(),
            latest_at: self.latest_at,
            ..Default::default()
        };
        for (source, tracks) in &self.tracks {
            if let Source::Playlist(id) = source {
                lib.playlist_tracks.insert(id.clone(), tracks.clone());
            }
        }
        cache::save(&mut lib);
    }

    fn on_key(&mut self, ev: keyboard::Event) -> Task<Msg> {
        use keyboard::{Key, key::Named};
        let keyboard::Event::KeyPressed { key, modifiers, .. } = ev else {
            return Task::none();
        };
        match key.as_ref() {
            Key::Named(Named::Escape) if self.picker.is_some() => self.picker = None,
            Key::Named(Named::Escape) if self.menu.is_some() => self.menu = None,
            Key::Named(Named::Space) => return self.handle(Msg::TogglePlay),
            Key::Character("f") if modifiers.command() => {
                let focus = iced::widget::operation::focus(Id::new(SEARCH_ID));
                if self.search_input.trim().is_empty() {
                    return Task::batch([self.navigate(View::Search(String::new())), focus]);
                }
                return focus;
            }
            Key::Named(Named::ArrowLeft) if modifiers.alt() => return self.handle(Msg::Back),
            _ => {}
        }
        Task::none()
    }

    /// Song radio: play just this song through Soloist, which then keeps going
    /// with Spotify's autoplay (similar songs). The Web API has no
    /// recommendations for apps like this, but Soloist's autoplay is Spotify's own.
    fn start_radio(&mut self, track_uri: String) -> Task<Msg> {
        match &self.remote {
            Some(r) => {
                r.play_uri(&track_uri);
                Task::none()
            }
            None => {
                self.status = "Soloist isn't running, so nothing can play".into();
                Task::none()
            }
        }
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
            Source::Playlist(id) => match self.known_playlists.get(id) {
                Some(p) => PlayRequest::Context {
                    context_uri: p.uri.clone(),
                    start_uri: track_uri.clone(),
                },
                None => PlayRequest::Tracks(vec![track_uri.clone()]),
            },
            Source::Album(id) => match self.albums.get(id) {
                Some(a) => PlayRequest::Context {
                    context_uri: a.summary.uri.clone(),
                    start_uri: track_uri.clone(),
                },
                None => PlayRequest::Tracks(vec![track_uri.clone()]),
            },
            // Search results and Home's song rows play as song radio:
            // Spotify's own recommendations after it, not the rest of the list.
            s if plays_as_radio(s) => return self.start_radio(track_uri),
            // No context URI for these; hand over the list from here (up to 100).
            Source::Liked
            | Source::ArtistLiked(_)
            | Source::Search(_)
            | Source::ArtistPopular(_)
            | Source::Mix(_) => {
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
        if let Some(s) = &self.setup {
            return setup::view(s, self.colors, self.remote.is_some()).map(Msg::Setup);
        }
        if self.showing_loading_screen() {
            return self.loading_screen();
        }
        // The sidebar and now-playing panel run the full height of the window;
        // the top bar (home + search) sits over the middle column only.
        let mut middle = column![self.top_bar(), self.page()].height(Length::Fill);
        if let Some(bar) = self.notice_bar() {
            middle = middle.push(bar);
        }
        if !self.status.is_empty() {
            middle = middle.push(container(text(&self.status).size(12).color(self.colors.fg_dim)).padding([4, 12]));
        }
        let mut layout = row![self.sidebar(), rule::vertical(1), middle].height(Length::Fill);
        if let Some(panel) = self.now_panel() {
            layout = layout.push(rule::vertical(1)).push(panel);
        }
        // A soft light glow from the top of the window, fading out about a
        // third of the way down (like Spotify's).
        let (bg, fg) = (self.colors.bg, self.colors.fg);
        let glow = iced::gradient::Linear::new(std::f32::consts::PI) // top -> bottom
            .add_stop(0.0, theme::mix(bg, fg, 0.10))
            .add_stop(0.12, theme::mix(bg, fg, 0.05))
            .add_stop(0.35, bg);
        let layout = container(layout).height(Length::Fill).style(move |_| container::Style {
            background: Some(iced::Background::Gradient(glow.into())),
            ..container::Style::default()
        });
        let surface = self.colors.surface;
        let base = column![layout]
            .push(rule::horizontal(1))
            .push(container(self.player_bar()).style(move |_| surface_style(surface)));
        // Always a stack, so opening a menu doesn't change the widget tree
        // under it (which would reset every scroll position to the top).
        let overlay: Element<'_, Msg> = self.playlist_picker().or_else(|| self.context_menu()).unwrap_or_else(|| space().into());
        stack![base, overlay].into()
    }

    /// Only on a launch with nothing cached (first run, or after clearing the
    /// cache); otherwise the last known library shows straight away.
    fn showing_loading_screen(&self) -> bool {
        self.setup.is_none() && (!self.library_ready || self.preview_loading)
    }

    /// The app icon, the name, what's happening, and a sliding bar. Problems
    /// (offline, sign-in failed) show underneath with their fix buttons.
    fn loading_screen(&self) -> Element<'_, Msg> {
        let c = self.colors;
        let what = if self.offline {
            "Waiting for the internet…"
        } else if self.sign_in_error.is_some() {
            "Couldn't sign in"
        } else if self.api.is_some() {
            "Loading your library…"
        } else {
            "Signing in…"
        };

        // Indeterminate bar: a short pill gliding back and forth along a track.
        const TRACK: f32 = 180.0;
        const PILL: f32 = 56.0;
        const PERIOD_MS: u64 = 1600;
        let phase = (now_ms() % PERIOD_MS) as f32 / PERIOD_MS as f32; // 0..1
        let swing = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos(); // eased 0..1..0
        let pill = container(space()).width(PILL).height(4).style(move |_| container::Style {
            background: Some(c.accent.into()),
            border: iced::Border { radius: 2.0.into(), ..Default::default() },
            ..container::Style::default()
        });
        let bar = container(row![space().width(swing * (TRACK - PILL)), pill]).width(TRACK).height(4).style(
            move |_| container::Style {
                background: Some(Color { a: 0.10, ..c.fg }.into()),
                border: iced::Border { radius: 2.0.into(), ..Default::default() },
                ..container::Style::default()
            },
        );
        let busy = !self.offline && self.sign_in_error.is_none();

        let mut col = column![
            svg(ICONS.app.clone()).width(96).height(96),
            text("Undercurrent").size(28).font(Font { weight: iced::font::Weight::Bold, ..UI_FONT }),
            text(what).size(14).color(c.fg_dim),
        ]
        .spacing(14)
        .align_x(Alignment::Center);
        if busy {
            col = col.push(container(bar).padding([6, 0]));
        }
        let middle: Element<'_, Msg> = if self.preview_loading {
            let hint = text("Preview (--loading): click to continue").size(12).color(c.fg_dim);
            mouse_area(column![container(col).center(Length::Fill), container(hint).padding(12).center_x(Length::Fill)])
                .on_press(Msg::EndLoadingPreview)
                .into()
        } else {
            container(col).center(Length::Fill).into()
        };
        let mut page = column![middle].height(Length::Fill);
        if let Some(bar) = self.notice_bar() {
            page = page.push(bar);
        }
        let (bg, fg) = (c.bg, c.fg);
        let glow = iced::gradient::Linear::new(std::f32::consts::PI)
            .add_stop(0.0, theme::mix(bg, fg, 0.10))
            .add_stop(0.12, theme::mix(bg, fg, 0.05))
            .add_stop(0.35, bg);
        container(page)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(iced::Background::Gradient(glow.into())),
                text_color: Some(fg),
                ..container::Style::default()
            })
            .into()
    }

    /// The right-click menu, drawn over everything. Clicking anywhere outside
    /// it (left or right) closes it.
    fn context_menu(&self) -> Option<Element<'_, Msg>> {
        let m = self.menu.as_ref()?;
        let t = &m.track;
        let c = self.colors;
        let item = |label: String, action: MenuAction| {
            button(text(label).size(14))
                .width(Length::Fill)
                .padding([7, 12])
                .style(hover_row(self.colors, false))
                .on_press(Msg::MenuAction(action))
        };
        let mut items = column![];
        if let Some((source, index)) = &m.from {
            items = items.push(item("Play".into(), MenuAction::Play(source.clone(), *index)));
        }
        if let Some(uid) = &m.queued {
            items = items.push(item("Play".into(), MenuAction::SkipTo(uid.clone())));
            items = items.push(item("Remove from queue".into(), MenuAction::RemoveFromQueue(uid.clone())));
        }
        items = items.push(item("Add to queue".into(), MenuAction::AddToQueue(t.uri.clone())));
        // Where songs already play as radio, "Play" covers it.
        if !m.from.as_ref().is_some_and(|(s, _)| plays_as_radio(s)) {
            items = items.push(item("Start radio".into(), MenuAction::StartRadio(t.uri.clone())));
        }
        if let Some(a) = &t.album {
            items = items.push(item(
                "Go to album".into(),
                MenuAction::Go(View::Tracks(Source::Album(a.id.clone()))),
            ));
        }
        for a in &t.artist_refs {
            let label = if t.artist_refs.len() == 1 { "Go to artist".into() } else { format!("Go to {}", a.name) };
            items = items.push(item(label, MenuAction::Go(View::Artist(a.id.clone()))));
        }
        items = items.push(item("Add to playlist…".into(), MenuAction::AddToPlaylist(t.clone())));
        let removable = match &m.from {
            Some((Source::Playlist(id), _)) => self.editable_playlists().any(|p| p.id == *id).then(|| id.clone()),
            _ => None,
        };
        if let Some(id) = &removable {
            items = items.push(item(
                "Remove from this playlist".into(),
                MenuAction::RemoveFromPlaylist(id.clone(), t.clone()),
            ));
        }
        items = items.push(item("Copy song link".into(), MenuAction::CopyLink(t.uri.clone())));

        const W: f32 = 230.0;
        // Play?, unqueue?, queue, radio?, album?, artists, playlist, remove?, copy link.
        let rows = (m.from.is_some() || m.queued.is_some()) as usize
            + m.queued.is_some() as usize
            + 1
            + !m.from.as_ref().is_some_and(|(s, _)| plays_as_radio(s)) as usize
            + t.album.is_some() as usize
            + t.artist_refs.len()
            + 1
            + removable.is_some() as usize
            + 1;
        let h = rows as f32 * 32.0 + 12.0;
        // Keep the menu on screen: flip left/up near the right/bottom edges.
        let (win_w, win_h) = window_size();
        let x = if m.at.x + W > win_w { (m.at.x - W).max(0.0) } else { m.at.x };
        let y = if m.at.y + h > win_h { (m.at.y - h).max(0.0) } else { m.at.y };

        let panel = container(items.width(W))
            .padding(6)
            .style(move |_| container::Style {
                background: Some(c.surface.into()),
                border: iced::Border { radius: 10.0.into(), width: 1.0, color: Color { a: 0.15, ..c.fg } },
                shadow: iced::Shadow {
                    color: Color { a: 0.45, ..Color::BLACK },
                    offset: iced::Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                },
                ..container::Style::default()
            });
        let catcher = mouse_area(container(space()).width(Length::Fill).height(Length::Fill))
            .on_press(Msg::CloseMenu)
            .on_right_press(Msg::CloseMenu);
        Some(opaque(stack![catcher, pin(opaque(panel)).x(x).y(y)]).into())
    }

    /// The "Add to playlist" picker: your playlists with covers; ones that
    /// already have the song are ticked. Drawn over everything like the menu.
    fn playlist_picker(&self) -> Option<Element<'_, Msg>> {
        let p = self.picker.as_ref()?;
        let c = self.colors;
        let mut list = column![].spacing(1);
        let mut n = 0;
        for pl in self.editable_playlists() {
            n += 1;
            let cover: Element<'_, Msg> = match pl.image_url.as_ref().and_then(|u| self.images.get(u)) {
                Some(h) => image(h.clone()).width(32).height(32).border_radius(4.0).into(),
                None => container(space()).width(32).height(32).style(move |_| container::Style {
                    background: Some(Color { a: 0.08, ..c.fg }.into()),
                    border: iced::Border { radius: 4.0.into(), ..Default::default() },
                    ..container::Style::default()
                }).into(),
            };
            // Ticked = the song is in it; click to add or take it out. A playlist
            // we're still loading shows a faint circle and can't be clicked yet.
            let known = self.tracks.contains_key(&Source::Playlist(pl.id.clone()));
            let has = self.in_playlist(&pl.id, &p.track.uri);
            let tick: Element<'_, Msg> = match (known, has) {
                (_, true) => icon(&ICONS.check_circle, 18.0, c.accent),
                (true, false) => icon(&ICONS.circle, 18.0, c.fg_dim),
                (false, false) => icon(&ICONS.circle, 18.0, Color { a: 0.3, ..c.fg_dim }),
            };
            let line = row![
                cover,
                text(&pl.name).size(14).width(Length::Fill).wrapping(text::Wrapping::None),
                container(tick).width(24).height(24),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            list = list.push(
                button(line)
                    .width(Length::Fill)
                    .padding([5, 8])
                    .style(hover_row(c, false))
                    .on_press_maybe((known || !self.pending.contains(&View::Tracks(Source::Playlist(pl.id.clone()))))
                        .then(|| Msg::TogglePlaylist(pl.id.clone()))),
            );
        }
        if n == 0 {
            list = list.push(container(text("No playlists you can add to").size(13).color(c.fg_dim)).padding(8));
        }

        const W: f32 = 280.0;
        let list_h = (n.max(1) as f32 * 43.0).min(360.0);
        let h = list_h + 60.0;
        let header = column![
            text("Save to playlist").size(13).color(c.fg_dim),
            text(&p.track.name).size(14).wrapping(text::Wrapping::None),
        ]
        .spacing(2)
        .padding([4, 8]);
        let body = column![header, scrollable(list).height(list_h)].spacing(6).width(W);

        let (win_w, win_h) = window_size();
        let x = if p.at.x + W > win_w { (p.at.x - W).max(0.0) } else { p.at.x };
        let y = if p.at.y + h > win_h { (p.at.y - h).max(0.0) } else { p.at.y };
        let panel = container(body).padding(6).style(move |_| container::Style {
            background: Some(c.surface.into()),
            border: iced::Border { radius: 10.0.into(), width: 1.0, color: Color { a: 0.15, ..c.fg } },
            shadow: iced::Shadow {
                color: Color { a: 0.45, ..Color::BLACK },
                offset: iced::Vector::new(0.0, 6.0),
                blur_radius: 18.0,
            },
            ..container::Style::default()
        });
        let catcher = mouse_area(container(space()).width(Length::Fill).height(Length::Fill))
            .on_press(Msg::ClosePicker)
            .on_right_press(Msg::ClosePicker);
        Some(opaque(stack![catcher, pin(opaque(panel)).x(x).y(y)]).into())
    }

    /// Top strip with a rounded search pill, centred like Spotify's.
    fn top_bar(&self) -> Element<'_, Msg> {
        let c = self.colors;
        let input = text_input("What do you want to play?  (Ctrl+F)", &self.search_input)
            .id(Id::new(SEARCH_ID))
            .on_input(Msg::SearchInput)
            .on_submit(Msg::SearchSubmit)
            .padding([8, 4])
            .size(14)
            .style(move |t, st| text_input::Style {
                // The pill around it draws the background and border.
                background: Color::TRANSPARENT.into(),
                border: iced::Border::default(),
                placeholder: c.fg_dim,
                value: c.fg,
                ..text_input::default(t, st)
            });
        let pill = container(
            // Fixed-size svg: icon() fills its parent, which would stretch the pill.
            row![
                // Click the magnifier for recent searches.
                button(
                    svg(ICONS.search.clone())
                        .width(16)
                        .height(16)
                        .style(move |_, _| svg::Style { color: Some(c.fg_dim) }),
                )
                .padding(4)
                .style(hover_row(c, false))
                .on_press(Msg::Navigate(View::Search(String::new()))),
                input
            ]
            // X to clear, only when there's something to clear.
            .push((!self.search_input.is_empty()).then(|| {
                button(
                    svg(ICONS.close.clone())
                        .width(16)
                        .height(16)
                        .style(move |_, _| svg::Style { color: Some(c.fg_dim) }),
                )
                .padding(4)
                .style(hover_row(c, false))
                .on_press(Msg::ClearSearch)
            }))
                .spacing(6)
                .align_y(Alignment::Center),
        )
        .padding([0, 14])
        .width(SEARCH_W)
        .style(move |_| container::Style {
            background: Some(c.surface.into()),
            border: iced::Border {
                radius: 22.0.into(),
                width: 1.0,
                color: Color { a: 0.12, ..c.fg },
            },
            ..container::Style::default()
        });
        let on_home = *self.current() == View::Home;
        let home = button(icon(&ICONS.home, 22.0, if on_home { c.fg } else { c.fg_dim }))
            .width(48)
            .height(48)
            .padding(0)
            .style(move |_, status| button::Style {
                background: Some(
                    match status {
                        button::Status::Hovered => Color { a: 0.14, ..c.fg },
                        _ => c.surface,
                    }
                    .into(),
                ),
                border: iced::Border { radius: 24.0.into(), ..Default::default() },
                ..button::Style::default()
            })
            .on_press(Msg::Navigate(View::Home));
        // Home + search in the middle; the update button (when there is one) on the
        // right, with an equal space on the left so the middle stays centred.
        let middle = row![home, pill].spacing(8).align_y(Alignment::Center);
        let on_settings = *self.current() == View::Settings;
        let gear = button(icon(&ICONS.settings, 20.0, if on_settings { c.fg } else { c.fg_dim }))
            .width(40)
            .height(40)
            .padding(0)
            .style(move |_, status| button::Style {
                background: matches!(status, button::Status::Hovered)
                    .then(|| Color { a: 0.12, ..c.fg }.into()),
                border: iced::Border { radius: 20.0.into(), ..Default::default() },
                ..button::Style::default()
            })
            .on_press(Msg::Navigate(View::Settings));
        let right = row![].push(self.update_button()).push(gear).spacing(10).align_y(Alignment::Center);
        let update_btn: Element<'_, Msg> = container(right).align_right(Length::Fill).into();
        container(
            row![space().width(Length::Fill), middle, update_btn].align_y(Alignment::Center),
        )
        .padding([10, 16])
        .into()
    }

    /// Days until this Soloist build stops working (negative once it has).
    fn soloist_days_left(&self) -> Option<i64> {
        self.soloist_expires.map(|d| (d - chrono::Local::now().date_naive()).num_days())
    }

    /// A bar for problems that stop Undercurrent working, worded plainly, with a
    /// button to fix it where there is one. Only the most important one shows.
    fn notice_bar(&self) -> Option<Element<'_, Msg>> {
        let c = self.colors;
        let soloist_down = self
            .soloist_down_since
            .is_some_and(|t| now_ms().saturating_sub(t) > SOLOIST_GRACE_MS);
        let mut buttons: Vec<(&str, Option<Msg>)> = Vec::new();
        let message: String = if self.offline {
            "No internet connection. Undercurrent will reconnect by itself.".into()
        } else if let Some(e) = &self.sign_in_error {
            buttons.push(("Sign in again", Some(Msg::RetrySignIn)));
            buttons.push(("Open setup", Some(Msg::OpenSetup)));
            if e.contains("INVALID_CLIENT") || e.contains("invalid_client") {
                "Spotify didn't recognize the Client ID. Check it in setup.".into()
            } else {
                "Couldn't sign in to Spotify.".into()
            }
        } else if soloist_down {
            let checks = setup::check();
            if checks.binary.is_none() {
                buttons.push(("Open setup", Some(Msg::OpenSetup)));
                "Spotify Soloist isn't installed, so nothing can play.".into()
            } else {
                let label = if self.starting_soloist { "Starting…" } else { "Start Soloist" };
                buttons.push((label, (!self.starting_soloist).then_some(Msg::StartSoloist)));
                buttons.push(("Open setup", Some(Msg::OpenSetup)));
                "Spotify Soloist isn't running, so nothing can play.".into()
            }
        } else if let Some(days) = self.soloist_days_left().filter(|d| *d <= SOLOIST_WARN_DAYS) {
            let ours = setup::find_soloist().is_some_and(|b| setup::soloist_is_ours(&b));
            let how = if ours {
                buttons.push(("Download page", Some(Msg::OpenLink(setup::SOLOIST_DOWNLOADS_URL))));
                "Download the new one into Downloads and Undercurrent installs it for you."
            } else {
                "Update it the way you installed it (e.g. spotify-soloist-bin from the AUR)."
            };
            if self.updating_soloist {
                "Installing the new Soloist…".into()
            } else if days < 0 {
                format!("This Soloist build has expired, so nothing can play. {how}")
            } else {
                let when = match days {
                    0 => "today".to_string(),
                    1 => "tomorrow".to_string(),
                    n => format!("in {n} days"),
                };
                format!("Spotify Soloist stops working {when} (builds last 90 days). {how}")
            }
        } else if self.soloist_unlinked && self.remote.is_some() {
            format!(
                "Soloist isn't linked to your Spotify account yet. Open Spotify on your phone, tap the devices button and pick \"{}\" once.",
                self.device_name
            )
        } else {
            return None;
        };

        let mut bar = row![text(message).size(13).width(Length::Fill)].spacing(8).align_y(Alignment::Center);
        for (label, msg) in buttons {
            bar = bar.push(
                button(text(label).size(12))
                    .padding([5, 12])
                    .style(move |_, st| button::Style {
                        background: Some(
                            Color { a: if matches!(st, button::Status::Hovered) { 0.22 } else { 0.12 }, ..c.fg }.into(),
                        ),
                        text_color: c.fg,
                        border: iced::Border { radius: 14.0.into(), ..Default::default() },
                        ..button::Style::default()
                    })
                    .on_press_maybe(msg),
            );
        }
        // Inner padding on the tinted box, then a margin around it.
        let boxed = container(bar).padding([8, 14]).style(move |_| container::Style {
            background: Some(Color { a: 0.16, ..c.danger }.into()),
            border: iced::Border { radius: 10.0.into(), width: 1.0, color: Color { a: 0.35, ..c.danger } },
            ..container::Style::default()
        });
        Some(container(boxed).padding(Padding { left: 12.0, right: 12.0, top: 0.0, bottom: 6.0 }).into())
    }

    /// The top bar's update pill: what it says follows the update's progress.
    fn update_button(&self) -> Option<Element<'_, Msg>> {
        let r = self.update.as_ref()?;
        let c = self.colors;
        let (label, msg) = match self.update_state {
            UpdateState::Available => (format!("Update to {}", r.version), Some(Msg::UpdateClicked)),
            UpdateState::Downloading => (format!("Downloading {}…", r.version), None),
            UpdateState::Restart => ("Restart to update".to_string(), Some(Msg::UpdateRestart)),
            UpdateState::Opened => ("Installer opened".to_string(), None),
            UpdateState::Failed => ("Update failed, retry".to_string(), Some(Msg::UpdateClicked)),
        };
        Some(
            button(text(label).size(13).color(c.on_accent))
                .padding([7, 14])
                .style(move |_, st| {
                    let hover = matches!(st, button::Status::Hovered | button::Status::Pressed);
                    button::Style {
                        background: Some(if hover { theme::mix(c.accent, c.fg, 0.15) } else { c.accent }.into()),
                        text_color: c.on_accent,
                        border: iced::Border { radius: 16.0.into(), ..Default::default() },
                        ..button::Style::default()
                    }
                })
                .on_press_maybe(msg)
                .into(),
        )
    }

    /// Library sidebar, Spotify-style: covers with names, or (collapsed) just
    /// a slim column of covers with the name on hover.
    fn sidebar(&self) -> Element<'_, Msg> {
        let c = self.colors;
        let collapsed = self.library_collapsed;
        let bold = Font { weight: iced::font::Weight::Bold, ..UI_FONT };

        // Header: library icon (toggles), plus the title when expanded.
        // Fixed-size svg: icon() fills its parent, which would stretch the button.
        let mut head = row![
            svg(ICONS.library.clone())
                .width(20)
                .height(20)
                .style(move |_, _| svg::Style { color: Some(c.fg_dim) })
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if !collapsed {
            head = head.push(text("Your Library").size(15).font(bold).color(c.fg));
        }
        let toggle = button(head)
        .padding([8, 10])
        .style(hover_row(c, false))
        .on_press(Msg::ToggleLibrary);

        let mut entries: Vec<(HomeEntry, Option<View>)> = vec![
            (HomeEntry::Dj, None),
            (HomeEntry::Liked, Some(View::Tracks(Source::Liked))),
        ];
        for p in &self.playlists {
            entries.push((HomeEntry::Item(playlist_item(p)), Some(View::Tracks(Source::Playlist(p.id.clone())))));
        }
        for a in &self.saved_albums {
            let item = HomeItem {
                kind: HomeKind::Album,
                id: a.id.clone(),
                name: a.name.clone(),
                subtitle: format!("{} · {}", capitalise(&a.kind), a.artists),
                uri: a.uri.clone(),
                image_url: a.image_url.clone(),
            };
            entries.push((HomeEntry::Item(item), Some(View::Tracks(Source::Album(a.id.clone())))));
        }

        let mut list = column![].spacing(2);
        for (entry, view) in entries {
            let selected = view.as_ref() == Some(self.current());
            let playing = entry_key(&entry) == self.playing_key();
            let msg = match &view {
                Some(v) => Msg::Navigate(v.clone()),
                None => Msg::PlayUri(DJ_URI.into()), // DJ just plays
            };
            let name = Self::entry_name(&entry).to_string();
            let art = self.entry_art(&entry, LIB_COVER);
            let face: Element<'_, Msg> = if collapsed {
                art
            } else {
                let sub = match &entry {
                    HomeEntry::Dj => "Your personal DJ".to_string(),
                    HomeEntry::Liked => format!("Playlist · {}", self.count_label(&Source::Liked)),
                    HomeEntry::Item(i) => i.subtitle.clone(),
                };
                row![
                    art,
                    column![
                        text(name.clone())
                            .size(14)
                            .color(if playing { c.accent } else { c.fg })
                            .wrapping(text::Wrapping::None),
                        text(sub).size(12).color(c.fg_dim).wrapping(text::Wrapping::None),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .spacing(10)
                .align_y(Alignment::Center)
                .into()
            };
            let btn = button(face)
                .width(if collapsed { Length::Shrink } else { Length::Fill })
                .padding(6)
                .style(hover_row(c, selected))
                .on_press(msg);
            list = list.push(if collapsed {
                Element::from(tooltip(
                    btn,
                    container(text(name).size(13))
                        .padding([4, 8])
                        .style(move |_| container::Style {
                            background: Some(c.surface.into()),
                            text_color: Some(c.fg),
                            border: iced::Border { radius: 6.0.into(), width: 1.0, color: Color { a: 0.15, ..c.fg } },
                            ..container::Style::default()
                        }),
                    tooltip::Position::Right,
                ))
            } else {
                btn.into()
            });
        }

        let surface = self.colors.surface;
        // Collapsed, the scrollbar gets its own thin lane beside the covers
        // (the sidebar widens by that much) instead of drawing over them.
        let list = scrollable(list).height(Length::Fill);
        let list = if collapsed {
            list.direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(4).scroller_width(4).spacing(LIB_SCROLL_GAP),
            ))
        } else {
            list
        };
        container(
            column![toggle, list]
                .spacing(6)
                .padding(8)
                .align_x(if collapsed { Alignment::Center } else { Alignment::Start }),
        )
        .width(if collapsed { LIB_COVER + 12.0 + 16.0 + 4.0 + LIB_SCROLL_GAP } else { 280.0 })
        .height(Length::Fill)
        .style(move |_| surface_style(surface))
        .into()
    }

    /// Key of what's playing from (to highlight it in the sidebar).
    fn playing_key(&self) -> String {
        match self.context_entry() {
            Some(e) => entry_key(&e),
            None => String::new(),
        }
    }

    /// The main area: whatever page is on top of the history.
    fn page(&self) -> Element<'_, Msg> {
        let c = &self.colors;
        let view = self.current();
        let bold = Font {
            weight: iced::font::Weight::Bold,
            ..UI_FONT
        };
        let back = button(icon(&ICONS.back, 18.0, if self.history.len() > 1 { c.fg } else { c.fg_dim }))
            .width(34)
            .height(34)
            .padding(0)
            .style(button::text)
            .on_press_maybe((self.history.len() > 1).then_some(Msg::Back));
        // Albums and playlists play from song 1 (like Spotify's Play button);
        // otherwise, with shuffle on, Spotify would start anywhere.
        let first_song = match view {
            View::Tracks(s @ (Source::Album(_) | Source::Playlist(_)))
                if self.tracks.get(s).is_some_and(|t| !t.is_empty())
                    && !matches!(s, Source::Playlist(id) if self.hidden.contains(id)) =>
            {
                Some(Msg::PlayTrack(s.clone(), 0))
            }
            _ => None,
        };
        let play_btn = |uri: String| {
            button(text("▶  Play").size(14))
                .padding([6, 16])
                .style(button::primary)
                .on_press(first_song.clone().unwrap_or(Msg::PlayUri(uri)))
        };

        // Title row: back, title, optional Play; subtitle below.
        let (title, subtitle, play): (String, Option<Element<'_, Msg>>, Option<String>) = match view {
            View::Home => (greeting(), None, None),
            View::Settings => ("Settings".into(), None, None),
            View::Tracks(Source::Liked) => (
                "Liked Songs".into(),
                Some(dim(self.count_label(&Source::Liked), c)),
                None,
            ),
            View::Tracks(Source::Playlist(id)) => {
                let p = self.known_playlists.get(id);
                let owner = p.map(|p| p.owner.clone()).unwrap_or_default();
                let mut sub = if self.hidden.contains(id) {
                    match self.tracks.get(&Source::Playlist(id.clone())).map_or(0, Vec::len) {
                        0 => String::new(),
                        1 => "1 song so far".into(),
                        n => format!("{n} songs so far"),
                    }
                } else {
                    self.count_label(&Source::Playlist(id.clone()))
                };
                if !owner.is_empty() && sub.is_empty() {
                    sub = format!("Playlist · {owner}");
                } else if !owner.is_empty() {
                    sub = format!("Playlist · {owner} · {sub}");
                }
                (
                    p.map_or("Playlist".into(), |p| p.name.clone()),
                    Some(dim(sub, c)),
                    p.map(|p| p.uri.clone()),
                )
            }
            View::Tracks(Source::Album(id)) => match self.albums.get(id) {
                Some(a) => {
                    let kind = capitalise(&a.summary.kind);
                    let sub = row![dim(format!("{kind} · "), c)]
                        .push(artist_links(&a.artist_refs, c, 13.0))
                        .push(dim(format!(" · {} · {} songs", a.summary.year, a.tracks.len()), c))
                        .align_y(Alignment::Center);
                    (a.summary.name.clone(), Some(sub.into()), Some(a.summary.uri.clone()))
                }
                None => ("Album".into(), None, None),
            },
            View::Search(q) if q.is_empty() => ("Recent searches".into(), None, None),
            View::Tracks(Source::Search(q)) | View::Search(q) => {
                (format!("Results for \u{201c}{q}\u{201d}"), None, None)
            }
            View::Tracks(Source::ArtistLiked(_) | Source::ArtistPopular(_)) => {
                ("Songs".into(), None, None)
            }
            View::Tracks(s @ Source::Mix(_)) => (self.mix_title(s), Some(dim(self.count_label(s), c)), None),
            View::Artist(id) => match self.artists.get(id) {
                Some(a) => (a.name.clone(), Some(dim("Artist".into(), c)), Some(a.uri.clone())),
                None => ("Artist".into(), None, None),
            },
        };
        let mut title_row = row![back].spacing(10).align_y(Alignment::Center);
        // Round profile photo on artist pages.
        if let View::Artist(id) = view
            && let Some(photo) = self.artist_images.get(id)
        {
            title_row = title_row.push(
                image(photo.clone())
                    .width(ARTIST_PHOTO)
                    .height(ARTIST_PHOTO)
                    .content_fit(iced::ContentFit::Cover)
                    .border_radius(ARTIST_PHOTO / 2.0),
            );
        }
        // Playlist, album and Liked Songs pages: a big centred cover with the
        // title, info and Play stacked under it; it scrolls away with the songs.
        let mut hero: Option<Element<'_, Msg>> = None;
        if let Some(entry) = self.header_entry(view) {
            let mut col = column![
                self.entry_art(&entry, HERO_COVER),
                space().height(6),
                text(title).size(30).font(bold),
            ]
            .push(subtitle)
            .spacing(6)
            .align_x(Alignment::Center);
            if let Some(uri) = play {
                // Spotify's terms want its content attributed and linked back:
                // a small Spotify icon beside Play opens the page in Spotify.
                let tip = |b: Element<'static, Msg>, label: &'static str| {
                    iced::widget::tooltip(
                        b,
                        container(text(label).size(12)).padding([4, 8]).style(move |_| container::Style {
                            background: Some(c.surface.into()),
                            border: iced::Border { radius: 6.0.into(), width: 1.0, color: Color { a: 0.15, ..c.fg } },
                            ..container::Style::default()
                        }),
                        iced::widget::tooltip::Position::Bottom,
                    )
                };
                let mut actions = row![play_btn(uri.clone())].spacing(12).align_y(Alignment::Center);
                // Add to / remove from your library, like Spotify's circled + and tick.
                if let View::Tracks(source) = view
                    && let Some(saved) = self.saved_state(source)
                {
                    let msg = Some(Msg::ToggleSaved(source.clone()));
                    let (btn, label) = if saved {
                        (round_icon_button(&ICONS.check_circle, 26.0, c.accent, msg, &c), "Remove from Your Library")
                    } else {
                        (round_icon_button(&ICONS.plus, 26.0, c.fg_dim, msg, &c), "Add to Your Library")
                    };
                    actions = actions.push(tip(btn, label));
                }
                if let Some(url) = open_spotify_url(&uri) {
                    let link = round_icon_button(&ICONS.spotify, 21.0, c.fg, Some(Msg::OpenUrl(url)), &c);
                    actions = actions.push(tip(link, "Open in Spotify"));
                }
                col = col.push(space().height(4)).push(actions);
            }
            hero = Some(container(col).center_x(Length::Fill).into());
        } else {
            // Title with its subtitle underneath, as one block beside the back button/photo.
            // No empty subtitle line: it would push the title above the back button's centre.
            title_row = title_row.push(column![text(title).size(26).font(bold)].push(subtitle).spacing(2));
            if let Some(uri) = play {
                title_row = title_row.push(space().width(6)).push(play_btn(uri));
            }
        }
        let header = title_row;

        let loading = self.pending.contains(view);
        let body: Element<'_, Msg> = match view {
            View::Home => page_scroll(self.home_body()),
            View::Settings => page_scroll(
                settings::view(
                    settings::Info {
                        harbor: theme::force_harbor() || self.theme_source.is_none(),
                        desktop_source: self.theme_source,
                        soloist_running: self.remote.is_some(),
                        on_close: self.on_close,
                        soloist_expires: self.soloist_expires,
                        soloist_linked: self.soloist_logged_in
                            || (!self.soloist_unlinked && setup::soloist_linked()),
                        account: self.user_name.as_deref().filter(|_| self.api.is_some()),
                        cache_bytes: self.cache_bytes,
                        update_note: &self.update_note,
                        device_name: &self.device_name,
                        device_draft: &self.device_draft,
                    },
                    self.colors,
                )
                .map(Msg::Settings),
            ),
            View::Tracks(source) => {
                let list: Element<'_, Msg> = match self.tracks.get(source) {
                    Some(tracks) if matches!(source, Source::Playlist(id) if self.hidden.contains(id)) => {
                        let Source::Playlist(id) = source else { unreachable!() };
                        let note = if tracks.is_empty() {
                            "Press Play to see the songs. Spotify only shows apps like Undercurrent the songs in your own playlists, so they're filled in from what's coming up while it plays."
                        } else if self.queue_lists.get(id).copied().unwrap_or(false) {
                            "Filled in from what came up while it played, partly on shuffle, so the order may not match and songs may be missing."
                        } else {
                            "Filled in from what came up while it played, so songs may be missing. Spotify only shows apps the songs in your own playlists."
                        };
                        let note = container(dim(note.into(), c)).center_x(Length::Fill);
                        if tracks.is_empty() {
                            note.into()
                        } else {
                            column![note, self.track_list(source, tracks)].spacing(12).into()
                        }
                    }
                    Some(tracks) => self.track_list(source, tracks),
                    None if loading => dim("Loading…".into(), c),
                    None => dim(String::new(), c),
                };
                let content: Element<'_, Msg> = match hero {
                    Some(h) => column![h, list].spacing(24).into(),
                    None => list,
                };
                page_scroll(content)
            }
            View::Artist(id) => match self.artists.get(id) {
                Some(a) => page_scroll(self.artist_body(a)),
                None => dim(if loading { "Loading…".into() } else { String::new() }, c),
            },
            View::Search(q) if q.is_empty() => page_scroll(self.recent_searches_body()),
            View::Search(q) => match self.searches.get(q) {
                Some(r) => page_scroll(self.search_body(q, r)),
                None => dim(if loading { "Searching…".into() } else { String::new() }, c),
            },
        };

        // No right padding, so the scrollbar sits flush against the divider;
        // the header and scrolled content pad themselves instead.
        let header = container(header).padding(Padding { right: PAGE_PAD, ..Padding::ZERO });
        column![header, body]
            .spacing(16)
            .padding(Padding { top: PAGE_PAD, right: 0.0, bottom: PAGE_PAD, left: PAGE_PAD })
            .width(Length::Fill)
            .into()
    }

    fn home_body(&self) -> Element<'_, Msg> {
        let c = &self.colors;
        // Shortcut grid: 4 across when there's room, fewer when the window is
        // narrow (or Windows' display scaling makes it so), so names fit.
        let grid = self.home_grid();
        let rows = iced::widget::responsive(move |size| {
            let cols = (((size.width + 8.0) / (TILE_MIN_W + 8.0)) as usize).clamp(1, 4);
            let mut rows = column![].spacing(8);
            for chunk in grid.chunks(cols) {
                let mut r = row![].spacing(8);
                for e in chunk {
                    r = r.push(self.home_tile(e));
                }
                // Keep a short last row's tiles the same width as the rest.
                for _ in chunk.len()..cols {
                    r = r.push(space().width(Length::FillPortion(1)));
                }
                rows = rows.push(r);
            }
            rows.into()
        })
        .height(Length::Shrink);
        let mut col = column![rows].spacing(10);

        // Recents: big covers in a sideways-scrolling row.
        let recents = self.recents();
        if !recents.is_empty() {
            let mut cards = row![].spacing(14);
            for e in recents.into_iter().take(14) {
                cards = cards.push(self.home_card_owned(e));
            }
            col = col.push(section("Recents", c)).push(
                scrollable(cards).direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4).scroller_width(4).spacing(6),
                )),
            );
        } else if let Some(problem) = &self.load_error {
            col = col.push(
                column![
                    text(problem.clone()).size(14).color(c.fg),
                    button(text("Try again").size(14))
                        .padding([6, 16])
                        .style(button::primary)
                        .on_press(Msg::RetryLoad),
                ]
                .spacing(10),
            );
        } else if !self.home_fresh {
            col = col.push(dim("Loading your recent listening…".into(), c));
        }
        for r in self.for_you_rows() {
            col = col.push(space().height(6)).push(r);
        }
        col.into()
    }

    /// Where clicking a home entry goes.
    fn entry_msg(e: &HomeEntry) -> Msg {
        match e {
            HomeEntry::Dj => Msg::PlayUri(DJ_URI.into()),
            HomeEntry::Liked => Msg::Navigate(View::Tracks(Source::Liked)),
            HomeEntry::Item(i) => Msg::Navigate(match i.kind {
                HomeKind::Playlist => View::Tracks(Source::Playlist(i.id.clone())),
                HomeKind::Album => View::Tracks(Source::Album(i.id.clone())),
                HomeKind::Artist => View::Artist(i.id.clone()),
            }),
        }
    }

    /// Cover art for an entry: downloaded image, or an accent tile for DJ/Liked.
    fn entry_art(&self, e: &HomeEntry, size: f32) -> Element<'_, Msg> {
        let c = self.colors;
        let radius = if matches!(e, HomeEntry::Item(HomeItem { kind: HomeKind::Artist, .. })) {
            size / 2.0 // artists are round, like Spotify
        } else {
            6.0
        };
        let mark: Option<Element<'_, Msg>> = match e {
            HomeEntry::Dj => Some(
                svg(ICONS.dj.clone())
                    .width(size * 0.5)
                    .height(size * 0.5)
                    .style(move |_, _| svg::Style { color: Some(c.on_accent) })
                    .into(),
            ),
            HomeEntry::Liked => Some(
                text("♥")
                    .size(size * 0.38)
                    .color(c.on_accent)
                    .font(Font { weight: iced::font::Weight::Bold, ..UI_FONT })
                    .into(),
            ),
            HomeEntry::Item(_) => None,
        };
        if let Some(mark) = mark {
            return container(mark)
            .width(size)
            .height(size)
            .center(size)
            .style(move |_| container::Style {
                background: Some(c.accent.into()),
                border: iced::Border { radius: radius.into(), ..Default::default() },
                ..container::Style::default()
            })
            .into();
        }
        let url = match e {
            HomeEntry::Item(i) => i.image_url.as_ref(),
            _ => None,
        };
        match url.and_then(|u| self.images.get(u)) {
            Some(h) => image(h.clone())
                .width(size)
                .height(size)
                .content_fit(iced::ContentFit::Cover)
                .border_radius(radius)
                .into(),
            None => container(space())
                .width(size)
                .height(size)
                .style(move |_| container::Style {
                    background: Some(Color { a: 0.08, ..c.fg }.into()),
                    border: iced::Border { radius: radius.into(), ..Default::default() },
                    ..container::Style::default()
                })
                .into(),
        }
    }

    fn entry_name(e: &HomeEntry) -> &str {
        match e {
            HomeEntry::Dj => "DJ",
            HomeEntry::Liked => "Liked Songs",
            HomeEntry::Item(i) => &i.name,
        }
    }

    /// A grid shortcut: small cover, bold name, ▶ on the right.
    fn home_tile(&self, e: &HomeEntry) -> Element<'_, Msg> {
        let c = self.colors;
        let play = button(icon(&ICONS.play, 14.0, c.on_accent))
            .width(30)
            .height(30)
            .padding(0)
            .style(|t, st| {
                let mut s = button::primary(t, st);
                s.border.radius = 15.0.into();
                s
            })
            .on_press(Msg::PlayEntry(e.clone()));
        let inner = row![
            self.entry_art(e, TILE),
            // Wraps (breaking long words if it must) and is clipped to its
            // space, so it never runs under the play button.
            container(
                text(Self::entry_name(e).to_string())
                    .size(14)
                    .font(Font { weight: iced::font::Weight::Bold, ..UI_FONT })
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
            )
            .width(Length::Fill)
            .max_height(TILE)
            .clip(true),
            play,
            space().width(4),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        button(inner)
            .width(Length::FillPortion(1))
            .height(TILE)
            .padding(0)
            .style(move |_, status| button::Style {
                background: Some(
                    match status {
                        button::Status::Hovered | button::Status::Pressed => Color { a: 0.14, ..c.fg },
                        _ => Color { a: 0.07, ..c.fg },
                    }
                    .into(),
                ),
                text_color: c.fg,
                border: iced::Border { radius: 6.0.into(), ..Default::default() },
                ..button::Style::default()
            })
            .on_press(Self::entry_msg(e))
            .into()
    }

    fn home_card_owned(&self, e: HomeEntry) -> Element<'_, Msg> {
        self.home_card(&e)
    }

    /// A Recents card: big cover, name, subtitle.
    fn home_card(&self, e: &HomeEntry) -> Element<'_, Msg> {
        let c = &self.colors;
        let sub = match e {
            HomeEntry::Dj => "Your personal DJ".to_string(),
            HomeEntry::Liked => "Playlist".to_string(),
            HomeEntry::Item(i) => i.subtitle.clone(),
        };
        button(
            column![
                self.entry_art(e, CARD),
                card_text(Self::entry_name(e).to_string(), 14.0, CARD, c.fg),
                card_text(sub, 12.0, CARD, c.fg_dim),
            ]
            .spacing(6),
        )
        .padding(8)
        .style(hover_row(self.colors, false))
        .on_press(Self::entry_msg(e))
        .into()
    }

    fn recent_searches_body(&self) -> Element<'_, Msg> {
        let c = self.colors;
        if self.recent_searches.is_empty() {
            return dim("Nothing yet. Searches you make show up here.".into(), &c);
        }
        let mut col = column![].spacing(1).max_width(560);
        for q in &self.recent_searches {
            let forget = button(text("✕").size(13).color(c.fg_dim))
                .padding([4, 10])
                .style(hover_row(c, false))
                .on_press(Msg::ForgetSearch(q.clone()));
            let row = row![
                svg(ICONS.search.clone())
                    .width(16)
                    .height(16)
                    .style(move |_, _| svg::Style { color: Some(c.fg_dim) }),
                text(q.clone()).size(14).width(Length::Fill),
                forget,
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            col = col.push(
                button(row)
                    .width(Length::Fill)
                    .padding([6, 12])
                    .style(hover_row(c, false))
                    .on_press(Msg::SearchAgain(q.clone())),
            );
        }
        col.into()
    }

    fn count_label(&self, source: &Source) -> String {
        match self.tracks.get(source) {
            Some(t) if t.len() == 1 => "1 song".into(),
            Some(t) => format!("{} songs", t.len()),
            None => String::new(),
        }
    }

    fn track_list<'a>(&'a self, source: &Source, tracks: &'a [Track]) -> Element<'a, Msg> {
        self.track_range(source, tracks, 0..tracks.len(), true)
    }

    /// Rows `range` of a list (indices stay those of the full list, so clicking
    /// plays from the right place).
    fn track_range<'a>(
        &'a self,
        source: &Source,
        tracks: &'a [Track],
        range: std::ops::Range<usize>,
        album_column: bool,
    ) -> Element<'a, Msg> {
        // On an album page every song has the same album, so skip that column.
        let show_album = album_column && !matches!(source, Source::Album(_));
        let mut list = column![].spacing(1);
        for i in range.start..range.end.min(tracks.len()) {
            let t = &tracks[i];
            let current = t.uri == self.now.uri;
            // Album pages: every row would show the same cover, so none.
            let thumb = match source {
                Source::Album(_) => None,
                _ => Some(t.image_url.as_deref().map(thumb_url).and_then(|u| self.images.get(&u))),
            };
            let liked = self.liked.contains(&t.uri);
            list = list.push(track_row(i, t, current, liked, source.clone(), show_album, thumb, &self.colors));
        }
        list.into()
    }

    /// An artist card: round photo, name, "Artist".
    fn artist_card<'a>(&'a self, a: &'a spotify::ArtistSummary) -> Element<'a, Msg> {
        let c = self.colors;
        const SIZE: f32 = 130.0;
        let photo: Element<'_, Msg> = match a.image_url.as_ref().and_then(|u| self.images.get(u)) {
            Some(h) => image(h.clone())
                .width(SIZE)
                .height(SIZE)
                .content_fit(iced::ContentFit::Cover)
                .border_radius(SIZE / 2.0)
                .into(),
            None => container(space()).width(SIZE).height(SIZE).style(move |_| container::Style {
                background: Some(Color { a: 0.08, ..c.fg }.into()),
                border: iced::Border { radius: (SIZE / 2.0).into(), ..Default::default() },
                ..container::Style::default()
            }).into(),
        };
        button(
            column![
                photo,
                card_text(a.name.clone(), 14.0, SIZE, c.fg),
                card_text("Artist".into(), 12.0, SIZE, c.fg_dim),
            ]
            .spacing(6),
        )
        .padding(8)
        .style(hover_row(self.colors, false))
        .on_press(Msg::Navigate(View::Artist(a.id.clone())))
        .into()
    }

    /// Spotify-style top result card: big cover, name, type line, play button.
    fn top_card<'a>(&'a self, q: &str, r: &'a SearchResults, top: Top) -> Element<'a, Msg> {
        let c = self.colors;
        let source = Source::Search(q.to_string());
        let (name, kind, on_open, on_play, round): (&str, String, Msg, Msg, bool) = match top {
            Top::Artist(i) => {
                let a = &r.artists[i];
                (&a.name, "Artist".into(), Msg::Navigate(View::Artist(a.id.clone())),
                 Msg::PlayUri(format!("spotify:artist:{}", a.id)), true)
            }
            Top::Track(i) => {
                let t = &r.tracks[i];
                (&t.name, format!("Song · {}", t.artists), Msg::PlayTrack(source.clone(), i),
                 Msg::PlayTrack(source, i), false)
            }
            Top::Album(i) => {
                let a = &r.albums[i];
                (&a.name, format!("{} · {}", capitalise(&a.kind), a.artists),
                 Msg::Navigate(View::Tracks(Source::Album(a.id.clone()))), Msg::PlayUri(a.uri.clone()), false)
            }
            Top::Playlist(i) => {
                let p = &r.playlists[i];
                let by = if p.owner.is_empty() { "Playlist".into() } else { format!("Playlist · {}", p.owner) };
                (&p.name, by, Msg::Navigate(View::Tracks(Source::Playlist(p.id.clone()))),
                 Msg::PlayUri(p.uri.clone()), false)
            }
        };
        const SIZE: f32 = 100.0;
        let radius = if round { SIZE / 2.0 } else { 6.0 };
        let art: Element<'_, Msg> = match top_image(r, top).and_then(|u| self.images.get(&u)) {
            Some(h) => image(h.clone())
                .width(SIZE)
                .height(SIZE)
                .content_fit(iced::ContentFit::Cover)
                .border_radius(radius)
                .into(),
            None => container(space()).width(SIZE).height(SIZE).style(move |_| container::Style {
                background: Some(Color { a: 0.08, ..c.fg }.into()),
                border: iced::Border { radius: radius.into(), ..Default::default() },
                ..container::Style::default()
            }).into(),
        };
        let play = button(icon(&ICONS.play, 18.0, c.on_accent))
            .width(44)
            .height(44)
            .padding(0)
            .style(|t, st| {
                let mut s = button::primary(t, st);
                s.border.radius = 22.0.into();
                s
            })
            .on_press(on_play);
        let body = column![
            art,
            space().height(10),
            text(name.to_string()).size(28).font(Font { weight: iced::font::Weight::Bold, ..UI_FONT }),
            row![text(kind).size(13).color(c.fg_dim).width(Length::Fill), play].align_y(Alignment::Center),
        ]
        .spacing(4);
        button(body)
            .width(Length::Fill)
            .padding(18)
            .style(move |_, status| button::Style {
                background: Some(
                    match status {
                        button::Status::Hovered | button::Status::Pressed => Color { a: 0.12, ..c.fg },
                        _ => Color { a: 0.06, ..c.fg },
                    }
                    .into(),
                ),
                text_color: c.fg,
                border: iced::Border { radius: 8.0.into(), ..Default::default() },
                ..button::Style::default()
            })
            .on_press(on_open)
            .into()
    }

    fn artist_body<'a>(&'a self, a: &'a Artist) -> Element<'a, Msg> {
        let c = &self.colors;
        let mut col = column![].spacing(10);
        let popular = Source::ArtistPopular(a.id.clone());
        if let Some(t) = self.tracks.get(&popular).filter(|t| !t.is_empty()) {
            col = col.push(section("Popular", c)).push(self.track_list(&popular, t));
        }
        let liked = Source::ArtistLiked(a.id.clone());
        if let Some(t) = self.tracks.get(&liked).filter(|t| !t.is_empty()) {
            col = col.push(section("Your liked songs", c)).push(self.track_list(&liked, t));
        }
        let (albums, singles): (Vec<_>, Vec<_>) = a.albums.iter().partition(|x| x.kind == "album");
        if !albums.is_empty() {
            col = col.push(section("Albums", c));
            for x in albums {
                col = col.push(album_row(x, false, c));
            }
        }
        if !singles.is_empty() {
            col = col.push(section("Singles & EPs", c));
            for x in singles {
                col = col.push(album_row(x, false, c));
            }
        }
        if let Some(e) = &a.albums_error {
            col = col.push(section("Albums", c)).push(dim(format!("Couldn't load albums: {e}"), c));
        }
        col.into()
    }

    fn search_body<'a>(&'a self, q: &str, r: &'a SearchResults) -> Element<'a, Msg> {
        let c = &self.colors;
        let mut col = column![].spacing(10);
        if r.tracks.is_empty() && r.albums.is_empty() && r.artists.is_empty() && r.playlists.is_empty() {
            return dim("No results.".into(), c);
        }
        let source = Source::Search(q.to_string());
        // Top row: top result card beside the first 4 songs, like Spotify.
        let top = top_result(q, r);
        if top.is_some() || !r.tracks.is_empty() {
            let mut top_row = row![].spacing(20);
            if let Some(top) = top {
                top_row = top_row.push(
                    column![section("Top result", c), self.top_card(q, r, top)].width(Length::FillPortion(2)),
                );
            }
            if !r.tracks.is_empty() {
                top_row = top_row.push(
                    column![section("Songs", c), self.track_range(&source, &r.tracks, 0..4, false)]
                        .width(Length::FillPortion(3)),
                );
            }
            col = col.push(top_row);
        }
        if !r.artists.is_empty() {
            // Round photo cards, like Spotify's (and the Recents row on Home).
            col = col.push(section("Artists", c));
            let mut cards = row![].spacing(14);
            for a in &r.artists {
                cards = cards.push(self.artist_card(a));
            }
            col = col.push(scrollable(cards).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4).spacing(6),
            )));
        }
        if !r.albums.is_empty() {
            col = col.push(section("Albums", c));
            for x in &r.albums {
                col = col.push(album_row(x, true, c));
            }
        }
        if r.tracks.len() > 4 {
            col = col
                .push(section("More songs", c))
                .push(self.track_range(&source, &r.tracks, 4..r.tracks.len(), true));
        }
        if !r.playlists.is_empty() {
            col = col.push(section("Playlists", c));
            for p in &r.playlists {
                let sub = if p.owner.is_empty() { String::new() } else { format!("by {}", p.owner) };
                col = col.push(
                    button(
                        row![text(p.name.clone()).size(14).width(Length::Fill), dim_sized(sub, c, 12.0)]
                            .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([6, 12])
                    .style(hover_row(*c, false))
                    .on_press(Msg::Navigate(View::Tracks(Source::Playlist(p.id.clone())))),
                );
            }
        }
        col.into()
    }

    /// The panel's colour right now (mid-fade between songs), or the plain
    /// background if there's no cover colour.
    fn panel_tint(&self) -> Color {
        let bg = self.colors.bg;
        let dark = theme::luminance(bg) < 0.5;
        let to = self.tint_to.map_or(bg, |c| tint::for_background(c, dark));
        let from = self.tint_from.unwrap_or(bg);
        let t = (now_ms().saturating_sub(self.tint_since) as f32 / TINT_FADE_MS as f32).min(1.0);
        let t = t * t * (3.0 - 2.0 * t); // ease in and out
        theme::mix(from, to, t)
    }

    fn panel_shown(&self) -> bool {
        !self.hide_panel && !self.now.uri.is_empty()
    }

    /// The right-hand now-playing panel: big cover, song, artists, then the
    /// queue. Hidden while nothing is playing or when toggled off.
    fn now_panel(&self) -> Option<Element<'_, Msg>> {
        if !self.panel_shown() {
            return None;
        }
        let c = self.colors;
        let now = &self.now;
        let bold = Font { weight: iced::font::Weight::Bold, ..UI_FONT };
        let cover: Element<'_, Msg> = match now.cover_large.as_ref().and_then(|u| self.images.get(u)) {
            // Fixed square size: Fill inside a scrollable lets it grow to 640 px.
            Some(h) => image(h.clone())
                .width(PANEL_COVER)
                .height(PANEL_COVER)
                .content_fit(iced::ContentFit::Cover)
                .border_radius(8.0)
                .into(),
            None => container(space())
                .width(PANEL_COVER)
                .height(PANEL_COVER)
                .style(move |_| container::Style {
                    background: Some(Color { a: 0.08, ..c.fg }.into()),
                    border: iced::Border { radius: 8.0.into(), ..Default::default() },
                    ..container::Style::default()
                })
                .into(),
        };
        let title: Element<'_, Msg> = match &now.album_id {
            Some(id) => link(&now.title, 20.0, c.fg, &c)
                .on_press(Msg::Navigate(View::Tracks(Source::Album(id.clone()))))
                .into(),
            None => text(&now.title).size(20).into(),
        };
        let artists: Element<'_, Msg> = if now.artist_refs.is_empty() {
            text(&now.artists).size(14).color(c.fg_dim).into()
        } else {
            artist_links(&now.artist_refs, &c, 14.0)
        };
        // Right-click the cover for the song menu.
        let cover = mouse_area(cover).on_right_press(Msg::OpenNowMenu);
        let mut col = column![
            text("Now playing").size(13).font(bold).color(c.fg_dim),
            space().height(4),
            cover,
            space().height(6),
            title,
            artists,
        ]
        .spacing(4);

        if !self.queue.is_empty() {
            // In play order, with a heading wherever the source changes.
            let mut last: Option<&str> = None;
            for (i, q) in self.queue.iter().enumerate() {
                if last != Some(q.source.as_str()) {
                    last = Some(&q.source);
                    let label = match q.source.as_str() {
                        "queue" => "Next in queue".to_string(),
                        "autoplay" => "Autoplay: similar songs".to_string(),
                        _ if !now.context_name.is_empty() => format!("Next from: {}", now.context_name),
                        _ => "Next up".to_string(),
                    };
                    col = col.push(space().height(14)).push(text(label).size(14).font(bold));
                }
                col = col.push(self.queue_row(i, q));
            }
        }
        // Cover colour at the top, fading into the normal background further
        // down, like Spotify's panel.
        let tint = self.panel_tint();
        let bg = c.bg;
        let gradient = iced::gradient::Linear::new(std::f32::consts::PI) // top -> bottom
            .add_stop(0.0, tint)
            .add_stop(0.3, theme::mix(tint, bg, 0.25))
            .add_stop(0.6, theme::mix(tint, bg, 0.7))
            .add_stop(0.9, bg);
        Some(
            container(scrollable(container(col).width(PANEL_W).padding([14, 16])).height(Length::Fill))
                .width(PANEL_W)
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(iced::Background::Gradient(gradient.into())),
                    ..container::Style::default()
                })
                .into(),
        )
    }

    fn queue_row<'a>(&'a self, index: usize, q: &'a QueueEntry) -> Element<'a, Msg> {
        let c = self.colors;
        let thumb: Element<'_, Msg> = match q.cover.as_ref().and_then(|u| self.images.get(u)) {
            Some(h) => image(h.clone()).width(40).height(40).border_radius(4.0).into(),
            None => container(space()).width(40).height(40).style(move |_| container::Style {
                background: Some(Color { a: 0.08, ..c.fg }.into()),
                border: iced::Border { radius: 4.0.into(), ..Default::default() },
                ..container::Style::default()
            }).into(),
        };
        let row = row![
            thumb,
            column![
                text(&q.title).size(13).wrapping(text::Wrapping::None),
                text(&q.artists).size(12).color(c.fg_dim).wrapping(text::Wrapping::None),
            ]
            .spacing(1)
            .width(Length::Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        mouse_area(
            button(row)
                .width(Length::Fill)
                .padding([4, 6])
                .style(hover_row(c, false))
                .on_press(Msg::SkipForward(q.ahead)),
        )
        .on_right_press(Msg::OpenQueueMenu(index))
        .into()
    }

    fn player_bar(&self) -> Element<'_, Msg> {
        let now = &self.now;
        let connected = self.remote.is_some();
        let has_track = !now.uri.is_empty();

        // Left: cover + title/artist. The panel shows a big cover, so the bar
        // only has one while the panel is hidden.
        let cover: Element<'_, Msg> = match &self.cover {
            _ if self.panel_shown() => space().width(0).into(),
            Some((url, handle)) if now.cover_url.as_ref() == Some(url) => {
                image(handle.clone()).width(COVER).height(COVER).into()
            }
            _ => container(text("")).width(COVER).height(COVER).into(),
        };
        // Title opens the album; each artist name opens that artist.
        let title: Element<'_, Msg> = match (&now.album_id, has_track) {
            (Some(id), true) => link(&now.title, 14.0, self.colors.fg, &self.colors)
                .on_press(Msg::Navigate(View::Tracks(Source::Album(id.clone()))))
                .into(),
            _ => text(if has_track { now.title.as_str() } else { "Nothing playing" }).size(14).into(),
        };
        let artists: Element<'_, Msg> = if now.artist_refs.is_empty() {
            text(&now.artists).size(12).color(self.colors.fg_dim).into()
        } else {
            artist_links(&now.artist_refs, &self.colors, 12.0)
        };
        let info = column![title, artists]
        .spacing(2)
        .width(Length::Fill);
        // ♥ and + sit after the song info, as separate one-click buttons.
        let can_save = self.now_track().is_some() && self.api.is_some();
        let heart = heart_button(
            self.liked.contains(&now.uri),
            18.0,
            can_save.then_some(Msg::ToggleLikeNow),
            &self.colors,
        );
        let plus = small_icon_button(&ICONS.plus, 18.0, can_save.then_some(Msg::OpenPickerNow), &self.colors);
        let left = row![
            cover,
            row![info, heart, plus].spacing(2).align_y(Alignment::Center)
        ]
            .spacing(if self.panel_shown() { 0 } else { 14 })
            .align_y(Alignment::Center)
            .width(320);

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
            // When on: accent icon on a soft accent circle, so it's obvious at a glance.
            let lit = on && msg.is_some();
            let face = icon(handle, 20.0, tint);
            button(container(face).center(Length::Fill))
                .width(40)
                .height(40)
                .padding(0)
                .style(move |_, status| {
                    let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
                    let alpha = match (lit, hover) {
                        (true, true) => 0.26,
                        (true, false) => 0.18,
                        (false, true) => 0.08,
                        (false, false) => 0.0,
                    };
                    let base = if lit { c.accent } else { c.fg };
                    button::Style {
                        background: (alpha > 0.0).then(|| Color { a: alpha, ..base }.into()),
                        border: iced::Border { radius: 20.0.into(), ..Default::default() },
                        ..button::Style::default()
                    }
                })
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
            icon_btn(&ICONS.shuffle, now.shuffle && !now.single_song(), enabled(Msg::ToggleShuffle, has_track && !now.single_song())),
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
        let panel_btn = button(icon(
            &ICONS.panel,
            18.0,
            if self.hide_panel { c.fg_dim } else { c.accent },
        ))
        .width(36)
        .height(32)
        .padding(0)
        .style(button::text)
        .on_press(Msg::TogglePanel);
        let right = row![
            panel_btn,
            space().width(6),
            text("Vol").size(12).color(c.fg_dim),
            slider(0.0..=100.0, volume, Msg::VolumeDrag)
                .on_release(Msg::VolumeRelease)
                .width(110),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        // align_right(w) also sets the width, so give it 320 (not Fill) to match the
        // left side; otherwise the controls end up left of centre.
        let right = container(right).align_right(320);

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
    liked: bool,
    source: Source,
    show_album: bool,
    // None: no cover column. Some(None): cover not loaded yet (placeholder).
    thumb: Option<Option<&image::Handle>>,
    c: &theme::Colors,
) -> Element<'a, Msg> {
    let name_color = if current { c.accent } else { c.fg };
    let colors = *c;
    let thumb: Option<Element<'a, Msg>> = thumb.map(|h| match h {
        Some(h) => image(h.clone()).width(THUMB).height(THUMB).border_radius(4.0).into(),
        None => container(space())
            .width(THUMB)
            .height(THUMB)
            .style(move |_| container::Style {
                background: Some(Color { a: 0.08, ..colors.fg }.into()),
                border: iced::Border { radius: 4.0.into(), ..Default::default() },
                ..container::Style::default()
            })
            .into(),
    });
    let artists: Element<'a, Msg> = if t.artist_refs.is_empty() {
        text(&t.artists).size(12).color(c.fg_dim).into()
    } else {
        artist_links(&t.artist_refs, c, 12.0)
    };
    let mut line = row![text((index + 1).to_string()).size(13).width(36).color(c.fg_dim)]
        .spacing(12)
        .align_y(Alignment::Center);
    if let Some(thumb) = thumb {
        line = line.push(thumb);
    }
    line = line.push(column![text(&t.name).size(14).color(name_color), artists].width(Length::FillPortion(3)));
    if show_album {
        let album: Element<'a, Msg> = match &t.album {
            Some(a) => link(&a.name, 13.0, c.fg_dim, c)
                .on_press(Msg::Navigate(View::Tracks(Source::Album(a.id.clone()))))
                .into(),
            None => text("").into(),
        };
        line = line.push(container(album).width(Length::FillPortion(2)));
    }
    line = line.push(
        row![
            heart_button(liked, 16.0, Some(Msg::ToggleLike(source.clone(), index)), c),
            small_icon_button(&ICONS.plus, 16.0, Some(Msg::OpenPicker(source.clone(), index)), c),
        ]
        .spacing(0),
    );
    line = line.push(text(fmt_time(t.duration_ms)).size(13).color(c.fg_dim).width(40));

    // Clicking the row plays; the artist/album links inside take their own clicks.
    // Right-click opens the song menu.
    mouse_area(
        button(line)
            .width(Length::Fill)
            .padding([6, 12])
            .style(hover_row(*c, current))
            .on_press(Msg::PlayTrack(source.clone(), index)),
    )
    .on_right_press(Msg::OpenMenu(source, index))
    .into()
}

/// One album in a list: name (+ artists) and year; click to open it.
fn album_row<'a>(a: &'a spotify::AlbumSummary, show_artists: bool, c: &theme::Colors) -> Element<'a, Msg> {
    let mut left = column![text(&a.name).size(14)];
    if show_artists {
        left = left.push(text(&a.artists).size(12).color(c.fg_dim));
    }
    button(
        row![left.width(Length::Fill), text(&a.year).size(13).color(c.fg_dim)]
            .spacing(12)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([6, 12])
    .style(hover_row(*c, false))
    .on_press(Msg::Navigate(View::Tracks(Source::Album(a.id.clone()))))
    .into()
}

/// List rows and cards: no background until hovered, then a soft highlight
/// (stronger while pressed). `current` keeps a faint highlight, e.g. the
/// playing song.
fn hover_row(c: theme::Colors, current: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let alpha = match status {
            button::Status::Pressed => 0.14,
            button::Status::Hovered => 0.08,
            _ if current => 0.06,
            _ => 0.0,
        };
        button::Style {
            background: (alpha > 0.0).then(|| Color { a: alpha, ..c.fg }.into()),
            text_color: c.fg,
            border: iced::Border { radius: 6.0.into(), ..Default::default() },
            ..button::Style::default()
        }
    }
}

/// Text that acts like a link: no background, brightens on hover.
fn link<'a>(label: &str, size: f32, color: Color, c: &theme::Colors) -> button::Button<'a, Msg> {
    let hover = c.fg;
    button(text(label.to_string()).size(size))
        .padding(0)
        .style(move |_, status| button::Style {
            text_color: match status {
                button::Status::Hovered | button::Status::Pressed => hover,
                _ => color,
            },
            background: None,
            ..button::Style::default()
        })
}

/// "Artist A, Artist B", each name opening that artist's page.
fn artist_links<'a>(refs: &[Ref], c: &theme::Colors, size: f32) -> Element<'a, Msg> {
    let mut r = row![].align_y(Alignment::Center);
    for (i, a) in refs.iter().enumerate() {
        if i > 0 {
            r = r.push(text(", ").size(size).color(c.fg_dim));
        }
        r = r.push(link(&a.name, size, c.fg_dim, c).on_press(Msg::Navigate(View::Artist(a.id.clone()))));
    }
    r.into()
}

fn section<'a>(title: &'a str, c: &theme::Colors) -> Element<'a, Msg> {
    container(text(title).size(18).color(c.fg).font(Font {
        weight: iced::font::Weight::Bold,
        ..UI_FONT
    }))
    .padding([8, 0])
    .into()
}

fn dim<'a>(s: String, c: &theme::Colors) -> Element<'a, Msg> {
    dim_sized(s, c, 13.0)
}

fn dim_sized<'a>(s: String, c: &theme::Colors, size: f32) -> Element<'a, Msg> {
    text(s).size(size).color(c.fg_dim).into()
}

fn capitalise(s: &str) -> String {
    let mut ch = s.chars();
    ch.next().map(|f| f.to_uppercase().chain(ch).collect()).unwrap_or_default()
}

// Cursor position and window size, kept up to date by `track_pointer`.
// iced doesn't say where a right-click happened, and turning every mouse move
// into a message would redraw the whole window constantly, so we stash these
// quietly instead and read them when a menu opens.
static CURSOR_X: AtomicU32 = AtomicU32::new(0);
static CURSOR_Y: AtomicU32 = AtomicU32::new(0);
static WIN_W: AtomicU32 = AtomicU32::new(0);
static WIN_H: AtomicU32 = AtomicU32::new(0);

fn track_pointer(ev: iced::Event, _: iced::event::Status, _: iced::window::Id) -> Option<Msg> {
    match ev {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            CURSOR_X.store(position.x.to_bits(), Ordering::Relaxed);
            CURSOR_Y.store(position.y.to_bits(), Ordering::Relaxed);
        }
        iced::Event::Window(iced::window::Event::Resized(size))
        | iced::Event::Window(iced::window::Event::Opened { size, .. }) => {
            WIN_W.store(size.width.to_bits(), Ordering::Relaxed);
            WIN_H.store(size.height.to_bits(), Ordering::Relaxed);
        }
        // The mouse's side "back" button goes back a page, like Alt+←.
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Back)) => {
            return Some(Msg::Back);
        }
        _ => {}
    }
    None
}

fn cursor_position() -> Point {
    Point::new(
        f32::from_bits(CURSOR_X.load(Ordering::Relaxed)),
        f32::from_bits(CURSOR_Y.load(Ordering::Relaxed)),
    )
}

fn window_size() -> (f32, f32) {
    let w = f32::from_bits(WIN_W.load(Ordering::Relaxed));
    let h = f32::from_bits(WIN_H.load(Ordering::Relaxed));
    // Before the first resize event, assume the starting size.
    if w > 0.0 { (w, h) } else { (1100.0, 720.0) }
}

/// Home rows built from your own listening, plus Last.fm suggestions.
#[derive(Debug, Clone, Default)]
struct ForYou {
    on_repeat: Vec<Track>,
    top_artists: Vec<ArtistSummary>,
    /// Newest release from each of your top artists, newest first.
    latest: Vec<AlbumSummary>,
    /// Last.fm: artists similar to `similar_to` (one of your top artists).
    similar_to: String,
    similar: Vec<ArtistSummary>,
    /// Last.fm: songs similar to `more_like` (one of your top songs).
    more_like: String,
    more_like_tracks: Vec<Track>,
    lastfm_error: Option<String>,
    /// `latest` was fetched now (rather than reused from the cache).
    latest_fresh: bool,
}

async fn load_for_you(
    api: Api,
    lastfm_key: Option<String>,
    cached_latest: Option<Vec<AlbumSummary>>,
) -> Result<ForYou, String> {
    use futures_util::future::join_all;
    let err = |e: anyhow::Error| format!("{e:#}");
    let (tracks, artists) = tokio::join!(api.top_tracks("short_term", 20), api.top_artists("medium_term", 12));
    let mut f = ForYou { on_repeat: tracks.map_err(err)?, top_artists: artists.map_err(err)?, ..ForYou::default() };

    // Reuse the cached row if it's recent: it costs ~10 requests.
    if let Some(cached) = cached_latest {
        f.latest = cached;
    } else {
        // One at a time, stopping at the first error (e.g. a rate limit), so a
        // block isn't hit 10 times at once.
        let mut latest: Vec<AlbumSummary> = Vec::new();
        for a in f.top_artists.iter().take(10) {
            match api.latest_release(&a.id).await {
                Ok(r) => latest.extend(r),
                Err(e) => {
                    log::warn!("latest releases: {e:#}");
                    break;
                }
            }
        }
        latest.sort_by(|a, b| b.released.cmp(&a.released));
        latest.dedup_by(|a, b| a.id == b.id);
        f.latest_fresh = !latest.is_empty();
        f.latest = latest;
    }

    let Some(key) = lastfm_key else { return Ok(f) };
    // Rotate the seeds daily through your top 5, so the rows change.
    let day = (now_ms() / 86_400_000) as usize;
    if !f.top_artists.is_empty() {
        let seed = f.top_artists[day % f.top_artists.len().min(5)].clone();
        match lastfm::similar_artists(&key, &seed.name, 16).await {
            Ok(names) => {
                let found = join_all(names.iter().map(|n| api.find_artist(n))).await;
                let mut seen = HashSet::from([seed.id.clone()]);
                f.similar = found
                    .into_iter()
                    .filter_map(|r| r.ok().flatten())
                    .filter(|a| seen.insert(a.id.clone()))
                    .take(12)
                    .collect();
                f.similar_to = seed.name;
            }
            Err(e) => f.lastfm_error = Some(format!("{e:#}")),
        }
    }
    if !f.on_repeat.is_empty() {
        let seed = f.on_repeat[day % f.on_repeat.len().min(5)].clone();
        let artist = seed.artist_refs.first().map_or(seed.artists.clone(), |a| a.name.clone());
        match lastfm::similar_tracks(&key, &seed.name, &artist, 20).await {
            Ok(pairs) => {
                let found = join_all(pairs.iter().map(|(t, a)| api.find_track(t, a))).await;
                let mut seen = HashSet::from([seed.uri.clone()]);
                f.more_like_tracks = found
                    .into_iter()
                    .filter_map(|r| r.ok().flatten())
                    .filter(|t| seen.insert(t.uri.clone()))
                    .take(15)
                    .collect();
                f.more_like = seed.name;
            }
            Err(e) => f.lastfm_error = Some(format!("{e:#}")),
        }
    }
    Ok(f)
}

/// One line of card text: shortened with "…" to fit `width`, and clipped as
/// a safety net (iced has no built-in ellipsis).
fn card_text<'a>(s: String, size: f32, width: f32, color: Color) -> Element<'a, Msg> {
    container(text(ellipsize(&s, width, size)).size(size).color(color).wrapping(text::Wrapping::None))
        .width(width)
        .clip(true)
        .into()
}

/// Cut `s` so it fits roughly `width` px at font `size`, ending in "…".
/// Widths are estimates: wide (CJK) characters ~1 em, capitals ~0.68 em,
/// narrow letters ~0.3 em, the rest ~0.55 em.
fn ellipsize(s: &str, width: f32, size: f32) -> String {
    let w = |ch: char| -> f32 {
        let em = if ch as u32 >= 0x1100 && !ch.is_ascii() {
            1.0
        } else if "iljtfI.,:;'|!() ".contains(ch) {
            0.3
        } else if ch.is_uppercase() || "mwMW".contains(ch) {
            0.68
        } else {
            0.55
        };
        em * size
    };
    if s.chars().map(w).sum::<f32>() <= width {
        return s.to_string();
    }
    let budget = width - w('…');
    let mut used = 0.0;
    let mut out = String::new();
    for ch in s.chars() {
        used += w(ch);
        if used > budget {
            break;
        }
        out.push(ch);
    }
    format!("{}…", out.trim_end())
}

/// Identity of a home entry, for removing duplicates.
fn entry_key(e: &HomeEntry) -> String {
    match e {
        HomeEntry::Dj => DJ_URI.to_string(),
        HomeEntry::Liked => "liked".to_string(),
        HomeEntry::Item(i) => i.uri.clone(),
    }
}

/// Which search result is shown as the top result (index into its list).
#[derive(Debug, Clone, Copy)]
enum Top {
    Artist(usize),
    Track(usize),
    Album(usize),
    Playlist(usize),
}

/// Spotify's API has no "top result", so pick one. Spotify's search already
/// copes with typos (its first artist for "dir straits" is Dire Straits), so we
/// take the first result of each type and choose the one whose name is closest
/// to what was typed, allowing for typos (Damerau-Levenshtein similarity,
/// 0..1). Ties go to artists, then songs, albums, playlists. If nothing is
/// close, the first song wins, as on Spotify.
fn top_result(q: &str, r: &SearchResults) -> Option<Top> {
    let q = q.trim().to_lowercase();
    let candidates = [
        (r.artists.first().map(|a| a.name.as_str()), Top::Artist(0), 0.03),
        (r.tracks.first().map(|t| t.name.as_str()), Top::Track(0), 0.02),
        (r.albums.first().map(|a| a.name.as_str()), Top::Album(0), 0.01),
        (r.playlists.first().map(|p| p.name.as_str()), Top::Playlist(0), 0.0),
    ];
    let best = candidates
        .iter()
        .filter_map(|(name, top, bias)| {
            let name = (*name)?.to_lowercase();
            let mut score = strsim::normalized_damerau_levenshtein(&q, &name);
            // A partial query ("dire" for "Dire Straits") is a strong match too.
            if q.len() >= 3 && name.starts_with(&q) {
                score = score.max(0.8);
            }
            let score = score + bias;
            Some((score, *top))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0));
    match best {
        Some((score, top)) if score >= 0.6 => Some(top),
        _ if !r.tracks.is_empty() => Some(Top::Track(0)),
        _ if !r.artists.is_empty() => Some(Top::Artist(0)),
        _ => None,
    }
}

fn top_image(r: &SearchResults, top: Top) -> Option<String> {
    match top {
        Top::Artist(i) => r.artists.get(i)?.image_url.clone(),
        Top::Track(i) => r.tracks.get(i)?.image_url.clone(),
        Top::Album(i) => r.albums.get(i)?.image_url.clone(),
        Top::Playlist(i) => r.playlists.get(i)?.image_url.clone(),
    }
}

/// Widget id of the search box (Ctrl+F focuses it).
const SEARCH_ID: &str = "search";

/// Download an image, keeping a copy in ~/.cache/undercurrent/images so it shows
/// instantly next time. (Spotify image URLs end in a unique id, so that's the
/// file name; the content behind a URL never changes.)
async fn fetch_image(url: String) -> Result<image::Handle, String> {
    let file = image_cache_dir().zip(url.rsplit('/').next().filter(|n| {
        !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric())
    }))
    .map(|(dir, name)| dir.join(name));
    if let Some(f) = &file
        && let Ok(bytes) = tokio::fs::read(f).await
    {
        return Ok(image::Handle::from_bytes(bytes));
    }
    let bytes = reqwest::get(&url)
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    if let Some(f) = &file {
        let _ = tokio::fs::create_dir_all(f.parent().unwrap()).await;
        let _ = tokio::fs::write(f, &bytes).await;
    }
    Ok(image::Handle::from_bytes(bytes))
}

/// Total size of the files in a folder (not recursive; the image cache is flat).
fn dir_size(dir: &std::path::Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
        .unwrap_or(0)
}

fn image_cache_dir() -> Option<std::path::PathBuf> {
    dirs::cache_dir().map(|d| d.join("undercurrent/images"))
}

/// Keep the image cache under ~100 MB by deleting the least recently written
/// files. Run once at startup, in the background.
async fn prune_image_cache() {
    const LIMIT: u64 = 100 * 1024 * 1024;
    let Some(dir) = image_cache_dir() else { return };
    let Ok(mut rd) = tokio::fs::read_dir(&dir).await else { return };
    let mut files = Vec::new();
    while let Ok(Some(e)) = rd.next_entry().await {
        if let Ok(m) = e.metadata().await {
            files.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path()));
        }
    }
    // Covers are Spotify content too: none older than the library cache's limit.
    let cutoff = SystemTime::now() - Duration::from_millis(cache::MAX_AGE_MS);
    let mut kept = Vec::with_capacity(files.len());
    for f in files {
        if f.0 < cutoff {
            let _ = tokio::fs::remove_file(&f.2).await;
        } else {
            kept.push(f);
        }
    }
    let mut files = kept;
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort(); // oldest first
    for (_, len, path) in files {
        if total <= LIMIT {
            break;
        }
        if tokio::fs::remove_file(&path).await.is_ok() {
            total -= len;
        }
    }
}

/// The 64 px version of a Spotify album cover URL (same image id, different
/// size prefix): 300 px `ab67616d00001e02`, 640 px `ab67616d0000b273`.
fn thumb_url(url: &str) -> String {
    url.replace("ab67616d00001e02", "ab67616d00004851").replace("ab67616d0000b273", "ab67616d00004851")
}

/// Home grid tile height (and its cover size) and Recents card cover size.
/// Width of the search pill in the top bar.
const SEARCH_W: f32 = 440.0;
/// Space around page content.
const PAGE_PAD: f32 = 20.0;
const TILE: f32 = 56.0;
/// Narrowest a home shortcut tile gets before the grid drops a column.
const TILE_MIN_W: f32 = 210.0;
const CARD: f32 = 150.0;

fn playlist_item(p: &Playlist) -> HomeItem {
    spotify::playlist_home_item(p)
}

/// The page for a Spotify link (open.spotify.com/…, with or without
/// /intl-xx/ or ?si=…) or URI (spotify:playlist:…): playlists, albums, artists.
fn view_for_link(s: &str) -> Option<View> {
    let s = s.trim();
    let (kind, id) = if let Some(rest) = s.strip_prefix("spotify:") {
        rest.split_once(':')?
    } else {
        let path = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
        let path = path.strip_prefix("open.spotify.com/")?;
        let path = path.split(['?', '#']).next()?;
        let mut parts = path.split('/').filter(|p| !p.is_empty() && !p.starts_with("intl-"));
        (parts.next()?, parts.next()?)
    };
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    match kind {
        "playlist" => Some(View::Tracks(Source::Playlist(id.into()))),
        "album" => Some(View::Tracks(Source::Album(id.into()))),
        "artist" => Some(View::Artist(id.into())),
        _ => None,
    }
}

/// "Good morning/afternoon/evening", from the local hour.
fn greeting() -> String {
    use chrono::Timelike;
    let hour = chrono::Local::now().hour();
    match hour {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
    .into()
}

/// Artist page photo diameter in pixels.
const ARTIST_PHOTO: f32 = 160.0;

/// Sign in to Spotify after `delay` (used to retry while offline).
fn sign_in_task(client_id: String, delay: Duration) -> Task<Msg> {
    Task::perform(
        async move {
            tokio::time::sleep(delay).await;
            Api::sign_in(client_id).await
        },
        |r| Msg::SignedIn(r.map_err(|e| format!("{e:#}"))),
    )
}

/// Windows: ask for the window's HWND (the media overlay needs it). Elsewhere
/// there's nothing to fetch.
fn window_handle_task() -> Task<Msg> {
    #[cfg(windows)]
    {
        use iced::window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        return iced::window::latest()
            .and_then(|id| {
                iced::window::run(id, |w| match w.window_handle().map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(h)) => Some(h.hwnd.get()),
                    _ => None,
                })
            })
            .map(Msg::WindowHandle);
    }
    #[allow(unreachable_code)]
    Task::none()
}

/// Warn this many days before the Soloist build expires.
const SOLOIST_WARN_DAYS: i64 = 14;

/// Tests that change environment variables take turns (tests run in parallel).
#[cfg(test)]
pub static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Short status messages fade after this long.
const STATUS_FADE_MS: u64 = 6000;

/// Soloist has to be gone this long before the notice bar says so (it
/// reconnects within a couple of seconds after a restart or at startup).
const SOLOIST_GRACE_MS: u64 = 5000;

/// A plain-language version of an error for the status line ("Couldn't load
/// the album: Spotify is having trouble…"). The full error goes to the log.
fn friendly(action: &str, e: &str) -> String {
    log::warn!("couldn't {action}: {e}");
    format!("Couldn't {action}: {}.", why(e))
}

/// Plain words for an error from Spotify (or the network). Errors from
/// `Api::check` look like "403 Forbidden on /me/playlists: <Spotify's message>".
fn why(e: &str) -> String {
    let lower = e.to_lowercase();
    // "403 Forbidden", even with context in front ("loading x: 403 Forbidden on /…").
    let status = e.split(" on /").next().unwrap_or(e).rsplit(": ").next().unwrap_or(e).trim();
    // Spotify's own message, when it sent a real one.
    let said = e
        .split_once(" on /")
        .and_then(|(_, rest)| rest.split_once(": "))
        .map(|(_, m)| m.trim().trim_end_matches('.'))
        .filter(|m| !m.is_empty() && *m != "no details" && !m.eq_ignore_ascii_case("forbidden"));
    if let Some(rest) = e.split("for another ").nth(1) {
        format!("Spotify asked Undercurrent to slow down. Try again in {}", rest.trim())
    } else if lower.contains("error sending request")
        || lower.contains("dns")
        || lower.contains("timed out")
        || e.contains(spotify::OFFLINE)
    {
        "can't reach Spotify. Check your internet connection".into()
    } else if lower.contains("premium subscription required for the owner") {
        "the Spotify account that owns your developer app needs Premium. If Premium only just started, \
         Spotify can take a few hours to notice"
            .into()
    } else if lower.contains("may not be registered") || lower.contains("not registered") {
        "this Spotify account isn't on your developer app's list. Add it under User Management at \
         developer.spotify.com/dashboard"
            .into()
    } else if lower.contains("premium required") {
        "playing music needs Spotify Premium on the account you signed in with".into()
    } else if lower.contains("no active device") {
        "Soloist isn't connected to Spotify. Check it's running, and linked in Settings".into()
    } else if lower.contains("restriction violated") {
        "Spotify won't allow that for what's playing right now".into()
    } else if status.starts_with("401") {
        "Spotify signed you out. Restart Undercurrent to sign in again".into()
    } else if status.starts_with("403") {
        match said {
            Some(m) => format!("Spotify refused: \u{201c}{m}\u{201d}"),
            None => "Spotify doesn't let apps like Undercurrent do that".into(),
        }
    } else if status.starts_with("404") {
        "Spotify couldn't find it".into()
    } else if status.starts_with('5') {
        "Spotify is having trouble right now. Try again in a bit".into()
    } else if let Some(m) = said {
        format!("Spotify said \u{201c}{m}\u{201d}")
    } else {
        "something went wrong. Try again in a moment".into()
    }
}

/// Cover size at the top of playlist/album pages (Spotify's is ~232).
const HERO_COVER: f32 = 232.0;

/// Song row thumbnail size.
const THUMB: f32 = 40.0;

/// Sidebar cover size.
const LIB_COVER: f32 = 44.0;
/// Gap between the collapsed library's covers and its scrollbar.
const LIB_SCROLL_GAP: f32 = 4.0;

/// Now-playing panel width, and how many upcoming songs it lists.
const PANEL_W: f32 = 340.0;
/// Panel cover: the panel width minus its padding.
const PANEL_COVER: f32 = PANEL_W - 32.0;
const QUEUE_LEN: u32 = 20;
/// How far ahead Soloist will tell us (it stops at 80): enough to fill in the
/// songs of a playlist Spotify won't list for apps.
const QUEUE_LOOKAHEAD: u32 = 80;
/// How long the panel colour takes to fade to a new song's.
const TINT_FADE_MS: u64 = 700;

/// Soloist's id for a queue entry; the same song queued twice has two.
fn entry_uid(v: &Value) -> String {
    v["uid"].as_str().or_else(|| v["item"]["uri"].as_str()).unwrap_or_default().to_string()
}

/// Songs taken out of the queue. Soloist can't remove one, so we hide them and
/// skip each when its turn comes (while Undercurrent is running).
#[derive(Default)]
struct Removals {
    /// Everything upcoming as Soloist last told us: (uid, uri).
    upcoming: Vec<(String, String)>,
    removed: HashSet<String>,
    /// A removed song (uri) that just left the front of the queue: it's about
    /// to play, or already is.
    due: Option<String>,
}

impl Removals {
    fn remove(&mut self, uid: String) {
        self.removed.insert(uid);
    }

    fn contains(&self, uid: &str) -> bool {
        self.removed.contains(uid)
    }

    /// Skips needed to reach the next song that wasn't removed.
    fn to_next(&self) -> usize {
        1 + self.upcoming.iter().take_while(|(uid, _)| self.contains(uid)).count()
    }

    /// We're skipping `n` songs ahead: removed ones on the way are dealt with.
    fn passing(&mut self, n: usize) {
        for (uid, _) in self.upcoming.drain(..n.min(self.upcoming.len())) {
            self.removed.remove(&uid);
        }
    }

    /// Soloist's queue changed. True if a removed song is now playing.
    fn update(&mut self, upcoming: Vec<(String, String)>, playing: &str) -> bool {
        let still: HashSet<&String> = upcoming.iter().map(|(uid, _)| uid).collect();
        if let Some((uid, uri)) = self.upcoming.first()
            && self.removed.contains(uid)
            && !still.contains(uid)
        {
            self.due = Some(uri.clone());
        }
        self.removed.retain(|uid| still.contains(uid));
        self.upcoming = upcoming;
        self.due.take_if(|uri| uri == playing).is_some()
    }

    /// A new song started. True if it's one that was removed.
    fn started(&mut self, playing: &str) -> bool {
        self.due.take().is_some_and(|uri| uri == playing)
    }
}

/// An upcoming song in Soloist's queue.
#[derive(Debug, Clone)]
struct QueueEntry {
    uid: String,
    /// Skips it takes to get here (removed songs before it count too).
    ahead: usize,
    title: String,
    artists: String,
    cover: Option<String>,
    /// "queue" (you added it), "context" (the album/playlist playing) or
    /// "autoplay" (Spotify's similar songs once that runs out).
    source: String,
    /// For the song menu; None for things that aren't songs (e.g. episodes).
    track: Option<Track>,
}

impl QueueEntry {
    fn parse(v: &Value, ahead: usize) -> Option<Self> {
        let item = &v["item"];
        let deco = &item["decorations"];
        let artists: Vec<&str> = deco["creators"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["entity"]["decorations"]["identity"]["name"].as_str())
            .collect();
        Some(Self {
            uid: entry_uid(v),
            ahead,
            title: deco["identity"]["name"].as_str()?.to_string(),
            artists: artists.join(", "),
            cover: cover_of(item, "small"),
            source: v["source"].as_str().unwrap_or("context").to_string(),
            track: track_from_queue(item),
        })
    }
}

/// A cover URL of the given size ("small" 64, "default" 300, "large" 640)
/// from a Soloist item, falling back to the first one.
/// A song from Soloist's queue, in the same shape as the Web API's.
fn track_from_queue(item: &Value) -> Option<Track> {
    let uri = item["uri"].as_str().filter(|u| u.starts_with("spotify:track:"))?;
    let deco = &item["decorations"];
    let artist_refs: Vec<Ref> = deco["creators"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let e = &a["entity"];
            Some(Ref {
                id: e["uri"].as_str()?.rsplit(':').next()?.to_string(),
                name: e["decorations"]["identity"]["name"].as_str()?.to_string(),
            })
        })
        .collect();
    let album = &deco["parent"]["entity"];
    Some(Track {
        uri: uri.to_string(),
        name: deco["identity"]["name"].as_str()?.to_string(),
        artists: artist_refs.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
        album: album["uri"].as_str().and_then(|u| u.strip_prefix("spotify:album:")).map(|id| Ref {
            id: id.to_string(),
            name: album["decorations"]["identity"]["name"].as_str().unwrap_or_default().to_string(),
        }),
        artist_refs,
        image_url: cover_of(item, "default"),
        duration_ms: deco["playback"]["duration_ms"].as_u64().unwrap_or(0),
    })
}

/// Fold a run of songs just seen playing (the current one and what's next)
/// into what we already knew of a playlist. In order: the run replaces the
/// matching stretch, so songs before and after it are kept. On shuffle the
/// order means nothing, so new songs just go on the end.
fn merge_seen(known: &[Track], run: &[Track], shuffled: bool) -> Vec<Track> {
    let mut out: Vec<Track> = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |t: &Track, out: &mut Vec<Track>| {
        if seen.insert(t.uri.clone()) {
            out.push(t.clone());
        }
    };
    // Line up on the first song of the run we already know.
    let start = (!shuffled).then(|| run.iter().find_map(|r| known.iter().position(|t| t.uri == r.uri))).flatten();
    match start {
        Some(i) => {
            known[..i].iter().for_each(|t| push(t, &mut out));
            run.iter().for_each(|t| push(t, &mut out));
            known[i..].iter().for_each(|t| push(t, &mut out));
        }
        None => {
            known.iter().for_each(|t| push(t, &mut out));
            run.iter().for_each(|t| push(t, &mut out));
        }
    }
    out
}

fn cover_of(item: &Value, size: &str) -> Option<String> {
    let covers = item["decorations"]["visual_identity"]["cover"].as_array()?;
    covers
        .iter()
        .find(|i| i["size"] == size)
        .or_else(|| covers.first())
        .and_then(|i| i["url"].as_str())
        .map(str::to_string)
}

/// Player-bar cover size in pixels.
const COVER: f32 = 56.0;

/// Control icons, embedded at build time (see assets/icons/README.md to swap them).
struct Icons {
    back: svg::Handle,
    library: svg::Handle,
    panel: svg::Handle,
    dj: svg::Handle,
    home: svg::Handle,
    search: svg::Handle,
    close: svg::Handle,
    play: svg::Handle,
    pause: svg::Handle,
    prev: svg::Handle,
    next: svg::Handle,
    shuffle: svg::Handle,
    repeat: svg::Handle,
    repeat_one: svg::Handle,
    heart: svg::Handle,
    heart_filled: svg::Handle,
    settings: svg::Handle,
    plus: svg::Handle,
    check_circle: svg::Handle,
    circle: svg::Handle,
    /// The app icon, in its own colours (not tinted).
    app: svg::Handle,
    /// Spotify's icon (attribution + "Open in Spotify"); shown in one plain
    /// colour, since its brand rules keep the green for black/white backgrounds.
    spotify: svg::Handle,
}

/// `spotify:album:ID` → `https://open.spotify.com/album/ID` (albums, playlists,
/// artists and songs).
fn open_spotify_url(uri: &str) -> Option<String> {
    let mut parts = uri.split(':');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("spotify"), Some(kind @ ("album" | "playlist" | "artist" | "track")), Some(id), None) if !id.is_empty() => {
            Some(format!("https://open.spotify.com/{kind}/{id}"))
        }
        _ => None,
    }
}

static ICONS: LazyLock<Icons> = LazyLock::new(|| {
    let h = |bytes: &'static [u8]| svg::Handle::from_memory(bytes);
    Icons {
        back: h(include_bytes!("../assets/icons/back.svg")),
        library: h(include_bytes!("../assets/icons/library.svg")),
        panel: h(include_bytes!("../assets/icons/panel.svg")),
        dj: h(include_bytes!("../assets/icons/dj.svg")),
        home: h(include_bytes!("../assets/icons/home.svg")),
        search: h(include_bytes!("../assets/icons/search.svg")),
        close: h(include_bytes!("../assets/icons/close.svg")),
        play: h(include_bytes!("../assets/icons/play.svg")),
        pause: h(include_bytes!("../assets/icons/pause.svg")),
        prev: h(include_bytes!("../assets/icons/prev.svg")),
        next: h(include_bytes!("../assets/icons/next.svg")),
        shuffle: h(include_bytes!("../assets/icons/shuffle.svg")),
        repeat: h(include_bytes!("../assets/icons/repeat.svg")),
        repeat_one: h(include_bytes!("../assets/icons/repeat-one.svg")),
        heart: h(include_bytes!("../assets/icons/heart.svg")),
        settings: h(include_bytes!("../assets/icons/settings.svg")),
        heart_filled: h(include_bytes!("../assets/icons/heart-filled.svg")),
        plus: h(include_bytes!("../assets/icons/plus.svg")),
        check_circle: h(include_bytes!("../assets/icons/check-circle.svg")),
        circle: h(include_bytes!("../assets/icons/circle.svg")),
        app: h(include_bytes!("../assets/undercurrent.svg")),
        spotify: h(include_bytes!("../assets/icons/spotify.svg")),
    }
});

/// The ♥ button: filled accent when liked, a dim outline when not.
fn heart_button<'a>(liked: bool, size: f32, msg: Option<Msg>, c: &theme::Colors) -> Element<'a, Msg> {
    let (handle, tint) = match (&msg, liked) {
        (_, true) => (&ICONS.heart_filled, c.accent),
        (Some(_), false) => (&ICONS.heart, c.fg_dim),
        (None, false) => (&ICONS.heart, Color { a: 0.35, ..c.fg_dim }),
    };
    round_icon_button(handle, size, tint, msg, c)
}

/// A small round icon button (dim icon, soft circle on hover).
fn small_icon_button<'a>(handle: &svg::Handle, size: f32, msg: Option<Msg>, c: &theme::Colors) -> Element<'a, Msg> {
    let tint = if msg.is_some() { c.fg_dim } else { Color { a: 0.35, ..c.fg_dim } };
    round_icon_button(handle, size, tint, msg, c)
}

fn round_icon_button<'a>(
    handle: &svg::Handle,
    size: f32,
    tint: Color,
    msg: Option<Msg>,
    c: &theme::Colors,
) -> Element<'a, Msg> {
    let fg = c.fg;
    let box_size = size + 14.0;
    button(icon(handle, size, tint))
        .width(box_size)
        .height(box_size)
        .padding(0)
        .style(move |_, status| {
            let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hover.then(|| Color { a: 0.08, ..fg }.into()),
                border: iced::Border { radius: (box_size / 2.0).into(), ..Default::default() },
                ..button::Style::default()
            }
        })
        .on_press_maybe(msg)
        .into()
}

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

/// A page's vertical scroll area: content keeps its right margin while the
/// scrollbar runs along the very edge of the page.
fn page_scroll<'a>(content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    scrollable(container(content).padding(Padding { right: PAGE_PAD, ..Padding::ZERO }))
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn pasted_links_open_pages() {
        let drake = Some(View::Tracks(Source::Playlist("37i9dQZF1DX7QOv5kjbU68".into())));
        assert_eq!(view_for_link("https://open.spotify.com/playlist/37i9dQZF1DX7QOv5kjbU68?si=abc123"), drake);
        assert_eq!(view_for_link("  open.spotify.com/intl-de/playlist/37i9dQZF1DX7QOv5kjbU68 "), drake);
        assert_eq!(view_for_link("spotify:playlist:37i9dQZF1DX7QOv5kjbU68"), drake);
        assert_eq!(view_for_link("https://open.spotify.com/album/abc"), Some(View::Tracks(Source::Album("abc".into()))));
        assert_eq!(view_for_link("https://open.spotify.com/artist/xyz"), Some(View::Artist("xyz".into())));
        assert_eq!(view_for_link("drake"), None);
        assert_eq!(view_for_link("https://open.spotify.com/track/abc"), None);
        assert_eq!(view_for_link("https://example.com/playlist/abc"), None);
    }

    fn songs(names: &str) -> Vec<Track> {
        names
            .chars()
            .map(|c| Track {
                uri: format!("spotify:track:{c}"),
                name: c.to_string(),
                artists: String::new(),
                artist_refs: vec![],
                album: None,
                image_url: None,
                duration_ms: 0,
            })
            .collect()
    }

    fn names(t: &[Track]) -> String {
        t.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn errors_in_plain_words() {
        let owner = "403 Forbidden on /me: Active premium subscription required for the owner of the app. When the subscription status changes, it can take a few hours before requests are allowed again.";
        assert!(why(owner).contains("owns your developer app needs Premium"));
        assert!(why("403 Forbidden on /me: Check settings on developer.spotify.com/dashboard, the user may not be registered.").contains("User Management"));
        assert!(why("404 Not Found on /me/player/play: Player command failed: No active device found").contains("Soloist isn't connected"));
        assert_eq!(why("403 Forbidden on /playlists/x/items: Forbidden"), "Spotify doesn't let apps like Undercurrent do that");
        assert_eq!(why("403 Forbidden on /x: no details"), "Spotify doesn't let apps like Undercurrent do that");
        assert_eq!(why("403 Forbidden on /x: Something new."), "Spotify refused: \u{201c}Something new\u{201d}");
        assert_eq!(why("400 Bad Request on /x: Invalid limit"), "Spotify said \u{201c}Invalid limit\u{201d}");
        assert!(why("Spotify is rate-limiting this (/me) for another 4 min").ends_with("4 min"));
        assert!(why("503 Service Unavailable on /me: no details").contains("having trouble"));
        assert_eq!(why("loading the album: 404 Not Found on /albums/x: no details"), "Spotify couldn't find it");
    }

    #[test]
    fn removed_songs_get_skipped() {
        // Entries are (uid, song).
        let q = |ids: &[(&str, &str)]| ids.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let (r1, r2, x) = (("1", "r"), ("2", "s"), ("3", "x"));

        // Queue update first, then the song change.
        let mut m = Removals::default();
        assert!(!m.update(q(&[r1, x]), "now"));
        assert_eq!(m.to_next(), 1);
        m.remove("1".into());
        assert_eq!(m.to_next(), 2, "Next jumps over it");
        assert!(!m.update(q(&[x]), "now"));
        assert!(m.started("r"));
        assert!(!m.started("r"), "only once: playing it later on purpose works");

        // Song change first, then the queue update; two removed in a row.
        let mut m = Removals::default();
        m.update(q(&[r1, r2, x]), "now");
        m.remove("1".into());
        m.remove("2".into());
        assert!(!m.started("r"));
        assert!(m.update(q(&[r2, x]), "r"));
        assert_eq!(m.to_next(), 2);
        m.passing(2);
        assert!(!m.update(q(&[]), "x"));

        // Same song queued twice, one removed: the other still plays.
        let mut m = Removals::default();
        m.update(q(&[("1", "r"), ("2", "r"), x]), "now");
        m.remove("2".into());
        assert!(!m.update(q(&[("2", "r"), x]), "now"));
        assert!(!m.started("r"));
        assert!(m.update(q(&[x]), "r"));

        // Jumping past a removed song, or playing something else, forgets it.
        let mut m = Removals::default();
        m.update(q(&[x, r1, r2]), "now");
        m.remove("1".into());
        m.passing(3);
        assert!(!m.update(q(&[]), "s"));
        m.update(q(&[x, r1]), "now");
        m.remove("1".into());
        assert!(!m.update(q(&[x]), "other"));
        assert!(!m.started("r"));
    }

    #[test]
    fn queue_runs_stitch_into_a_playlist() {
        // First play from the top, then later listening reaches further.
        assert_eq!(names(&merge_seen(&[], &songs("abcd"), false)), "abcd");
        assert_eq!(names(&merge_seen(&songs("abcd"), &songs("cdef"), false)), "abcdef");
        // Started in the middle, then from the top: earlier songs slot in front.
        assert_eq!(names(&merge_seen(&songs("cdef"), &songs("abc"), false)), "abcdef");
        // Repeat wraps around to the start: no duplicates.
        assert_eq!(names(&merge_seen(&songs("abcdef"), &songs("efab"), false)), "abcdef");
        // Shuffle: new songs only get added.
        assert_eq!(names(&merge_seen(&songs("abc"), &songs("dbx"), true)), "abcdx");
    }
}
