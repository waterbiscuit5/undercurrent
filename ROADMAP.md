# Rustify roadmap

## Now
- [x] Step 1: sign in (OAuth, token cached in `~/.cache/rustify/`) and play one song
  - Audio: Spotify Soloist (official headless player), systemd user service `soloist.service`, WebSocket API on 127.0.0.1:24879
  - librespot was dropped: Spotify refuses its audio keys for this account (librespot issue #1649)
- [x] Step 2: iced window: sidebar (Liked Songs + playlists), track list, click to play
- [x] Step 2b: player bar (pause/skip/progress, live via a persistent Soloist connection); clicking a track should continue through the playlist; album art
- [ ] Step 3: Noctalia-ish theme; replace the font-character control symbols (⏮ ⏸ ⏭) with real SVG icons (pause currently sits slightly off-centre)
- [ ] Step 4: system media integration (MPRIS): keyboard media keys + headphone buttons (play/pause/skip), now playing in the top bar and the desktop Spotify widget. Soloist doesn't register as a media player itself, so Rustify has to
  - Undecided: a small background part so media keys work with the window closed. Probably unneeded, since Rustify will live in the Hyprland scratchpad (always running, just hidden)

## Later
- Search
- Queue view, shuffle/repeat, volume
- Synced lyrics (needs an unofficial source)

## Maybe: publish on GitHub
Only if it turns out good. Things to sort out first:
- Users need Premium + their own Soloist API key (Soloist binaries can't be redistributed; point to the AUR/official download)
- Each user brings their own Client ID (dev-mode apps only allow a few approved accounts); README explains the setup
- Name: `rustify` is already taken on crates.io (unrelated library), and "-ify" sits close to Spotify's trademark. Consider renaming
- No Spotify logo or branding
- Licence: MIT (librespot, iced, rspotify are all permissively licensed)
- Clean up code and history (early commits use my real email; rewrite to the GitHub no-reply before pushing)
