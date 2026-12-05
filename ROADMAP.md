# Rustify roadmap

## Now
- [x] Step 1: sign in (OAuth, token cached in `~/.cache/rustify/`) and play one song
  - Audio: Spotify Soloist (official headless player), systemd user service `soloist.service`, WebSocket API on 127.0.0.1:24879
  - librespot was dropped: Spotify refuses its audio keys for this account (librespot issue #1649)
- [x] Step 2: iced window: sidebar (Liked Songs + playlists), track list, click to play
- [x] Step 2b: player bar (pause/skip/progress, live via a persistent Soloist connection); clicking a track should continue through the playlist; album art
- [x] Step 3: Noctalia-ish theme; replace the font-character control symbols (⏮ ⏸ ⏭) with real SVG icons (pause currently sits slightly off-centre)
- [x] Step 4: system media integration (MPRIS): keyboard media keys + headphone buttons (play/pause/skip), now playing in the top bar and the desktop Spotify widget. Soloist doesn't register as a media player itself, so Rustify has to
  - Undecided: a small background part so media keys work with the window closed. Probably unneeded, since Rustify will live in the Hyprland scratchpad (always running, just hidden)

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
- Mouse back button

Nice to have
- [x] Keyboard shortcuts: Space play/pause, Ctrl+F search, Alt+← back (arrow-key seeking not done)
- [x] Cache the library on disk for instant startup (~/.cache/rustify/library.json), refresh in background
- Devices picker like Spotify's (send to phone/speaker) (maybe). Possible: Web API lists devices and can
  transfer playback (scopes already granted). Catch: when playing elsewhere, Soloist isn't playing, so the
  player bar has to follow the Web API's player state instead of Soloist's events

Home page: [x] built 2026-12-04 (greeting, 4×2 shortcut grid, Recents row, home button, cached)
- [x] Recents also from Rustify's own play history (Spotify's misses albums)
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

## Maybe: publish on GitHub
Only if it turns out good. Things to sort out first:
- Package as a Flatpak (user wants this, 2026-12-04). Permissions: network (Spotify + Soloist on localhost),
  --own-name=org.mpris.MediaPlayer2.rustify (media keys), read ~/.config/gtk-4.0/noctalia.css (theme).
  Soloist can't be bundled (closed source, no redistribution). Preferred plan: Rustify downloads it itself
  on first run from Spotify's CDN (https://soloist-builds.spotifycdn.com/soloist_release_x86_64.tar.gz,
  the same URL the AUR package uses), stores it in its app data, starts it itself (no systemd unit), and
  re-downloads when the 90-day build nears expiry. Alternative: Flathub extra-data (like the Spotify
  Flatpak), but that pins a checksum while the CDN URL always serves the latest build.
  Check Spotify's Soloist terms on automated downloads before publishing. Each user still needs
  Premium, a Soloist API key and their own Spotify developer app (onboarding flow in-app)
- Users need Premium + their own Soloist API key (Soloist binaries can't be redistributed; point to the AUR/official download)
- Each user brings their own Client ID (dev-mode apps only allow a few approved accounts); README explains the setup
- Name: `rustify` is already taken on crates.io (unrelated library), and "-ify" sits close to Spotify's trademark. Consider renaming
- No Spotify logo or branding
- Licence: MIT (librespot, iced, rspotify are all permissively licensed)
- Clean up code and history (early commits use my real email; rewrite to the GitHub no-reply before pushing)
