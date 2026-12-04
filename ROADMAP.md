# Rustify roadmap

## Now
- [x] Step 1: sign in (OAuth, token cached in `~/.cache/rustify/`) and play one song
  - Audio: Spotify Soloist (official headless player), systemd user service `soloist.service`, WebSocket API on 127.0.0.1:24879
  - librespot was dropped: Spotify refuses its audio keys for this account (librespot issue #1649)
- [x] Step 2: iced window: sidebar (Liked Songs + playlists), track list, click to play
- [x] Step 2b: player bar (pause/skip/progress, live via a persistent Soloist connection); clicking a track should continue through the playlist; album art
- [x] Step 3: Noctalia-ish theme; replace the font-character control symbols (⏮ ⏸ ⏭) with real SVG icons (pause currently sits slightly off-centre)
- [ ] Step 4: system media integration (MPRIS): keyboard media keys + headphone buttons (play/pause/skip), now playing in the top bar and the desktop Spotify widget. Soloist doesn't register as a media player itself, so Rustify has to
  - Undecided: a small background part so media keys work with the window closed. Probably unneeded, since Rustify will live in the Hyprland scratchpad (always running, just hidden)

## Feel like normal Spotify (brainstorm 2026-12-04)
Navigation
- Click a song's album/artist (in lists and the player bar) to open its page
- Album pages and artist pages
- Back button (wanted); forward maybe
- Search (songs, albums, artists, playlists) (wanted)

Now playing
- Big cover art lives in the right-side now-playing panel; the player bar keeps its small 56 px thumbnail
  for now (probably removed once the right panel exists)
- Right-side "now playing" panel like Spotify's: big cover, song info, queue ("Next up") (queue view wanted)

Library actions
- Add to playlist (needs playlist-modify scopes → one re-consent)
- Like/unlike songs (♥) (needs user-library-modify) (wanted). MUST be its own one-click ♥ button,
  separate from add-to-playlist. Don't merge them like Spotify's current "+"/save button
- Right-click menu on songs: add to queue, add to playlist, go to album/artist, copy link (wanted)

Nice to have
- Keyboard shortcuts (space play/pause, arrows seek, Ctrl+F search) (most likely)
- Cache the library on disk for instant startup, refresh in background (wanted)
- Devices picker like Spotify's (send to phone/speaker) (maybe). Possible: Web API lists devices and can
  transfer playback (scopes already granted). Catch: when playing elsewhere, Soloist isn't playing, so the
  player bar has to follow the Web API's player state instead of Soloist's events

DJ
- DJ button: confirmed working 2026-12-04. Soloist plays DJ from
  `play spotify:playlist:37i9dQZF1EYkqdzj48dyYq` (just send that URI)

Caveats
- Spotify's Web API has dropped/restricted recommendations, related artists and its own
  algorithmic playlists (Discover Weekly, Daily Mix) for apps like this, so a home page with
  recommendations probably isn't possible. Check each feature against the real API first.
  Playback of these still works through Soloist if we know the URI (that's how DJ works).

Skipped for now
- Lyrics (rarely used; would need an unofficial source)

## Maybe: publish on GitHub
Only if it turns out good. Things to sort out first:
- Users need Premium + their own Soloist API key (Soloist binaries can't be redistributed; point to the AUR/official download)
- Each user brings their own Client ID (dev-mode apps only allow a few approved accounts); README explains the setup
- Name: `rustify` is already taken on crates.io (unrelated library), and "-ify" sits close to Spotify's trademark. Consider renaming
- No Spotify logo or branding
- Licence: MIT (librespot, iced, rspotify are all permissively licensed)
- Clean up code and history (early commits use my real email; rewrite to the GitHub no-reply before pushing)
