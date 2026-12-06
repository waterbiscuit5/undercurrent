# Undercurrent roadmap

## Now
- [x] Step 1: sign in (OAuth, token cached in `~/.cache/undercurrent/`) and play one song
  - Audio: Spotify Soloist (official headless player), systemd user service `soloist.service`, WebSocket API on 127.0.0.1:24879
  - librespot was dropped: Spotify refuses its audio keys for this account (librespot issue #1649)
- [x] Step 2: iced window: sidebar (Liked Songs + playlists), track list, click to play
- [x] Step 2b: player bar (pause/skip/progress, live via a persistent Soloist connection); clicking a track should continue through the playlist; album art
- [x] Step 3: Noctalia-ish theme; replace the font-character control symbols (⏮ ⏸ ⏭) with real SVG icons (pause currently sits slightly off-centre)
- [x] Step 4: system media integration (MPRIS): keyboard media keys + headphone buttons (play/pause/skip), now playing in the top bar and the desktop Spotify widget. Soloist doesn't register as a media player itself, so Undercurrent has to
  - Undecided: a small background part so media keys work with the window closed. Probably unneeded, since Undercurrent will live in the Hyprland scratchpad (always running, just hidden)

## Feel like normal Spotify (brainstorm 2026-12-04)
Navigation
- [x] Click a song's album/artist (in lists and the player bar) to open its page
- [x] Album pages and artist pages (artist top tracks + related artists are 403; artist page = your liked songs by them, albums, singles & EPs)
- [x] Back button (+ Alt+←); forward maybe
- [x] Search (songs, albums, artists, playlists); Spotify caps it at 10 results per type

Sidebar
- [x] Collapsible library sidebar with covers (playlists + saved albums); collapsed = slim column of covers

Now playing
- [x] Right-side panel: big cover, song info, queue in play order (click to skip to), tinted with the
  cover's colour. The bar's thumbnail hides while the panel is open

Library actions
- [x] Add to playlist: right-click → "Add to playlist…", or the + in the player bar. Picker lists your own and
  collaborative playlists; ticks ones that already have the song (clicking those doesn't add a duplicate).
  API: POST /playlists/{id}/items (the old /tracks is gone)
- [x] Like/unlike songs (♥): its own one-click button on every song row and in the player bar, separate
  from add-to-playlist. API: PUT/DELETE /me/library?uris=… (Feb 2026 replacement for /me/tracks).
  Liked state comes from the loaded Liked Songs list, so no extra "contains" requests
- [x] Right-click menu on songs: play, add to queue, go to album/artist, add to playlist, copy link

Ideas not started
- [x] Mouse back button (side button = Back)

Nice to have
- [x] Keyboard shortcuts: Space play/pause, Ctrl+F search, Alt+← back (arrow-key seeking not done)
- [x] Cache the library on disk for instant startup (~/.cache/undercurrent/library.json), refresh in background
- Devices picker like Spotify's (send to phone/speaker) (still maybe, 2026-12-05: sounds scary, not now). Possible: Web API lists devices and can
  transfer playback (scopes already granted). Catch: when playing elsewhere, Soloist isn't playing, so the
  player bar has to follow the Web API's player state instead of Soloist's events

Home page: [x] built 2026-12-04 (greeting, 4×2 shortcut grid, Recents row, home button, cached)
- [x] Recents also from Undercurrent's own play history (Spotify's misses albums)
- [x] On repeat, Your top artists, Latest from your artists, Forgotten favourites
- [x] Last.fm "Because you listen to" / "More like" rows (needs lastfm_api_key in config)
- Sections the user wants: your playlists, "Jump back in" (recent playlists/albums, from the
  `context` of recently played items), DJ (big button), recently played songs
- Layout (modelled on the real Spotify home, minus what the API blocks):
  1. Shortcut grid on top: 8 tiles, 4×2 (cover + name). DJ, Liked Songs, then the most recently
     played playlists/albums/artists (from recently played contexts). Click to open, ▶ to play
  2. "Recents" row below: big covers of recent playlists/albums/artists
  - Not included: "Picked for you" (recommendations), New Music Friday/Release Radar/editorial
    rows (blocked), Music/Podcasts/Audiobooks filters (music only)
- Needs scope `user-read-recently-played` (one more browser approval); recently-played
  returned "Insufficient client scope" before that, so recheck after granting
- Possible extras, not chosen: top artists/tracks (`user-top-read`), saved albums (works now),
  followed artists (`user-follow-read`), "new from artists you follow" (untested)
- Blocked: new releases, featured playlists, categories (403); recommendations (404);
  Made For You mixes can't be listed. DJ's playlist info is 404 but Soloist still plays it

DJ
- [x] DJ button in the sidebar. Confirmed working 2026-12-04. Soloist plays DJ from
  `play spotify:playlist:37i9dQZF1EYkqdzj48dyYq` (just send that URI)

Caveats
- Spotify's Web API has dropped/restricted recommendations, related artists and its own
  algorithmic playlists (Discover Weekly, Daily Mix) for apps like this, so a home page with
  recommendations probably isn't possible. Check each feature against the real API first.
  Playback of these still works through Soloist if we know the URI (that's how DJ works).

Skipped for now
- Arrow-key seeking (user doesn't want it, 2026-12-05)
- Lyrics (rarely used; would need an unofficial source)

## Publish (user wants to, maybe soon; decided 2026-12-05)
Order: name (later, not urgent) → in-app setup screen → Soloist handling → packages → history cleanup.

First release (user aims for 2026-12-05 evening): Linux, build from source. Checklist:
- [x] Pick a name: Undercurrent (crate, binary, app_id, MPRIS name, launcher, config/cache folders renamed)
- [x] Rewrite all commits' author email to the GitHub no-reply address (done 2026-12-05)
- [ ] README: what it is + screenshot, Premium needed, own Spotify dev app/Client ID (redirect
      http://127.0.0.1:8888/callback), Soloist + API key (link the official downloads page, 90-day expiry),
      running Soloist (systemd unit example), config.toml, cargo build, "unofficial, not affiliated with Spotify"
- [x] LICENSE: MIT, Copyright (c) 2026 waterbiscuit5
- [x] Cargo.toml description, license, authors
- [x] Test ♥, + and Add to playlist (2026-12-06, on Windows; ♥ needed a Content-Length fix. The + picker is now a checklist like Spotify's: click to add or remove; right-click has "Remove from this playlist")
- [ ] Skim ROADMAP.md for personal notes (school Wi-Fi, laptop details) before it goes public
- Later: read Spotify Developer Terms/Policy before announcing it anywhere

- [x] Setup screen (built 2026-12-05, src/setup.rs; shown when there's no config, or with `--setup`):
  Welcome → your Spotify app (dashboard link, copyable redirect URI, Client ID check) → Soloist checklist
  (installed / API key saved via `soloist setup-api-key` / running, can write + start the systemd user unit /
  linked, ticks itself every 2 s) → sign in → done. Expiry warning done 2026-12-05 (notice bar 14 days ahead, auto-installs a newer download, date in Settings); Windows Soloist start done; macOS start written 2026-12-05 (LaunchAgent; untested, needs a Mac).
  Original note: first-run onboarding instead of hand-writing config.toml. Steps: Premium check,
  create your own Spotify developer app + paste Client ID (redirect URI shown to copy), Soloist API key,
  get Soloist, sign in. Re-shown when something is missing (no Soloist, expired build, bad key)
- Soloist rules (checked 2026-12-05, developer.spotify.com/documentation/soloist/reference/downloads-and-updates):
  - "Do not redistribute Spotify Soloist archives or binaries directly. Link users to this page instead."
  - Automatic/programmatic downloads: NOT addressed either way. No auto-update mechanism or documented
    "latest" URL (the file names are unversioned, e.g. soloist_release_x86_64.tar.gz)
  - Each user generates their own API key; the key's account must have Premium. Builds expire 90 days
    after build date (expired builds exit with code 10; `soloist --version` shows the build time)
  - Builds: Linux x86_64/arm64/arm32, Apple Silicon Mac, Windows x86_64. No Intel Mac, no Windows ARM
  - Safest plan: setup screen links to the official downloads page; user downloads it, Undercurrent finds it
    (or user picks the file). Optional "Download it for me" button fetching from Spotify's own CDN (never
    rehosted; Spotifast-Soloist does this) is a grey area. Could ask on github.com/spotify/soloist/issues.
    Undercurrent should warn ~2 weeks before expiry and link the page again
  - Not yet read: developer.spotify.com/terms, /policy, /compliance-tips (may have branding/user rules)
- Goal (user, 2026-12-05): a polished program, "not another mildly confusing github repo that has to be
  manually updated". Nobody should need Rust; updates should just happen.
- Release formats (decided 2026-12-05):
  - [ ] Windows: .exe installer (NSIS; per-user install, no admin). MSI considered and skipped (it's for IT/enterprise rollout)
  - [ ] macOS: .dmg (Apple Silicon only, matching Soloist)
  - [ ] Linux: AppImage (builds and runs locally, 2026-12-05), AUR package (packaging/aur/PKGBUILD; publish
    after the first tag, with real sha256sums), Flatpak (Flathub; not started: needs a manifest with vendored
    crates via flatpak-cargo-generator, and Flathub review)
  - [ ] .github/workflows/release.yml: builds AppImage (Ubuntu 22.04), .exe (NSIS) and .dmg on a `v*` tag and
    makes a DRAFT release. Not run yet (repo not on GitHub). Windows/macOS haven't been compiled anywhere yet,
    so expect fixes on the first run (run it by hand from the Actions tab first)
  - Gotcha: cargo-packager saves its AppImage helpers as mode 764; appimagetool refuses them. The workflow
    chmods and retries
  - Tooling idea: cargo-packager builds exe (NSIS), dmg and AppImage from one config; AUR = PKGBUILD,
    Flatpak = manifest. GitHub Actions builds and attaches them to each tagged release
- [x] In-app update check (src/update.rs, 2026-12-05): asks GitHub's releases/latest 5 s after start; top-bar
  "Update to X" button. AppImage downloads + swaps itself, then "Restart to update" (restart goes through
  systemd-run so a launcher's unit doesn't take the new copy down with it). Windows opens the new installer,
  macOS the new .dmg (later: swap the .app in place and restart, like the AppImage; untested without a Mac); AUR/Flatpak/source builds just point to the release. Tested end to end with a fake
  release (UNDERCURRENT_UPDATE_URL env var points it elsewhere). No signature check: HTTPS from GitHub only
- [x] Soloist expiry: read the build date (`soloist --version`), warn ~2 weeks before the 90 days, link/download the new build
- [x] Settings page (src/settings.rs, gear in the top bar, 2026-12-05): theme (Match my desktop / Harbor, saved as
  config theme = "harbor"), Soloist running/linked + run setup again, cover cache size + clear, signed-in
  account + sign out, version + check for updates, GitHub/licence links, "unofficial" note
- [x] "Match my desktop" colours (2026-12-05): Noctalia palette, else the system accent (XDG portal; KDE
  kdeglobals / GNOME gsettings only when running that desktop; Windows registry DWM AccentColor; macOS
  AppleAccentColor) turned into a dark palette, else Harbor. Re-checked every 3 s. Tested on Linux with unit
  tests; Windows/macOS untested. Always dark (light mode not supported)
- Audience (user, 2026-12-05): people finding it on GitHub, so at least mildly technical. Setup can use the
  real terms; plain-language extras are a bonus, not a must
- [ ] Setup for non-technical people (later, low priority; user 2026-12-05): keep the real terms (Client ID, API key) so
  technical people can match Spotify's site, but balance with plain explanations/screenshots. Test: give the
  .dmg to a non-technical friend with a Mac + Premium and watch without helping
- [x] Friendly errors (2026-12-05): notice bar for blocking problems (offline; sign-in failed [Sign in again]
  [Open setup]; Soloist not installed/not running [Start Soloist] [Open setup], after a 5 s grace; Soloist not
  linked), plain wording for one-off errors via friendly() (details to the log), messages fade after 6 s
- [x] Loading screen (2026-12-06): icon, name, status and a sliding bar; only when nothing is cached (first run). Offline/sign-in problems show with their fix buttons. `--loading` keeps it up to look at. App font is now Figtree (OFL, assets/fonts)
- Can't fix: every user needs their own Spotify developer app (dev mode = 5 users; extended quota is for
  businesses). Unsigned builds show SmartScreen (Windows) / right-click → Open (macOS) warnings; Apple
  developer account is $99/yr if that ever matters
- Packages: Flatpak AND native apps for Windows, macOS (Apple Silicon only, matching Soloist) and Linux
  (user, 2026-12-05). Cross-platform gaps to fill:
  - [x] Make it compile on Windows/macOS: mpris-server gated to Linux (stub subscription elsewhere), libc
    replaced by chrono, token file chmod is unix-only (2026-12-05; untested until CI runs)
  - [x] Start Soloist on Windows and macOS (Windows done; macOS LaunchAgent written, untested)
  - [x] Media keys on Windows and macOS (2026-12-05): souvlaki (Windows SMTC with the window's HWND, macOS
    Now Playing) in mpris.rs's `os` module, same State/Command channels as MPRIS; Linux keeps mpris-server.
    Windows: tested on a Windows PC 2026-12-05 (overlay, cover, buttons work). macOS: untested (no Mac with Premium)
  - [x] Built-in default theme = Harbor palette (navy #06131d, blue #42a8ff; 2026-12-05). Noctalia still wins
    when its css exists; UNDERCURRENT_THEME=harbor forces the built-in one. Was:
    colours come from noctalia.css, which only exists on this machine.
    Everyone else needs a default theme (maybe follow the system's dark/light setting); keep reading
    noctalia.css when it's there
  - Soloist runs as a systemd user service here; elsewhere Undercurrent must start/stop it itself
  - Paths: dirs crate already handles config/cache per OS
- [x] Name: renamed Rustify → Undercurrent (2026-12-05): background music, always running underneath. Free on crates.io;
  no other Spotify client on GitHub uses it. (Reasons: an unrelated "rustify" Spotify client appeared on GitHub on 2026-12-02,
  `rustify` is taken on crates.io, and "-ify" sits close to Spotify's trademark)

Older notes:
- Package as a Flatpak (user wants this, 2026-12-04; superseded by the Publish list above). Permissions: network (Spotify + Soloist on localhost),
  --own-name=org.mpris.MediaPlayer2.undercurrent (media keys), read ~/.config/gtk-4.0/noctalia.css (theme).
  Soloist can't be bundled (closed source, no redistribution). Preferred plan: Undercurrent downloads it itself
  on first run from Spotify's CDN (https://soloist-builds.spotifycdn.com/soloist_release_x86_64.tar.gz,
  the same URL the AUR package uses), stores it in its app data, starts it itself (no systemd unit), and
  re-downloads when the 90-day build nears expiry. Alternative: Flathub extra-data (like the Spotify
  Flatpak), but that pins a checksum while the CDN URL always serves the latest build.
  Check Spotify's Soloist terms on automated downloads before publishing. Each user still needs
  Premium, a Soloist API key and their own Spotify developer app (onboarding flow in-app)
- Users need Premium + their own Soloist API key (Soloist binaries can't be redistributed; point to the AUR/official download)
- Each user brings their own Client ID (dev-mode apps only allow a few approved accounts); README explains the setup
- No Spotify logo or branding
- Licence: MIT (librespot, iced, rspotify are all permissively licensed)
- Clean up code and history (early commits use my real email; rewrite to the GitHub no-reply before pushing)
