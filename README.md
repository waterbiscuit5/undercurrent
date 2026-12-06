<p align="center"><img src="assets/undercurrent.svg" width="128" alt="Undercurrent icon"></p>

# Undercurrent

A lightweight Spotify desktop client written in Rust. Music for the background:
it starts instantly, stays out of the way, and doesn't eat your RAM like the
official Electron app.

<!-- TODO: screenshot -->

Audio plays through [Spotify Soloist](https://developer.spotify.com/documentation/soloist),
Spotify's official headless player. Undercurrent is the window around it: your
library, search, and controls.

> Undercurrent is an unofficial hobby project. It is not made by, endorsed by
> or affiliated with Spotify.

## Download

<p align="center">
  <a href="https://github.com/waterbiscuit5/undercurrent/releases/latest/download/Undercurrent-Setup.exe"><b>Windows</b> (installer)</a> ·
  <a href="https://github.com/waterbiscuit5/undercurrent/releases/latest/download/Undercurrent.dmg"><b>macOS</b> (Apple Silicon)</a> ·
  <a href="https://github.com/waterbiscuit5/undercurrent/releases/latest/download/Undercurrent-x86_64.AppImage"><b>Linux</b> (AppImage)</a>
</p>

Arch Linux: `paru -S undercurrent` (AUR). All versions and release notes are on the
[Releases page](https://github.com/waterbiscuit5/undercurrent/releases). Undercurrent
updates itself once installed.

The first time you open it, a setup screen walks you through everything it needs.
You'll need **Spotify Premium**.

## Features

- Home page built from your own listening: recents, on repeat, your top
  artists, latest releases from your artists, forgotten favourites
- Liked Songs, your playlists and saved albums in a collapsible sidebar
- Album and artist pages; search for songs, albums, artists and playlists
- ♥ to like a song in one click, and + to add it to a playlist
- Now-playing panel with a big cover and the queue, tinted by the cover's colour
- Right-click menu on songs: play, add to queue, add to playlist, go to album/artist, copy link
- DJ
- Media keys, headphone buttons and desktop now-playing widgets (MPRIS)
- Keyboard: Space play/pause, Ctrl+F search, Alt+← or the mouse back button to go back
- Library cached on disk, so it opens instantly

## Requirements

- **Spotify Premium** (Soloist only plays for Premium accounts)
- **Linux** for now. Soloist also runs on Windows and Apple Silicon Macs, and
  versions for those are planned
- Rust (to build it) and PipeWire (for Soloist's audio)

## Setup

This takes about ten minutes the first time. A built-in setup screen is planned
to replace most of these steps.

### 1. Install Soloist and get an API key

Download Soloist from Spotify's
[downloads page](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates)
(Arch users: `spotify-soloist-bin` in the AUR), then save your key:

```sh
# Create a key on Spotify for Developers (the account needs Premium), then:
soloist setup-api-key        # paste the key, press Enter
```

**Soloist builds expire 90 days after they're built.** When it stops starting,
download a newer one from the same page.

### 2. Run Soloist in the background

Undercurrent talks to Soloist over a local WebSocket. A systemd user service
keeps it running; save this as `~/.config/systemd/user/soloist.service`:

```ini
[Unit]
Description=Spotify Soloist (headless player for Undercurrent)
After=network-online.target pipewire.service

[Service]
ExecStart=/usr/bin/soloist --device-name Undercurrent --ws 127.0.0.1:24879 --cache-size 1024
Restart=on-failure

[Install]
WantedBy=default.target
```

```sh
systemctl --user enable --now soloist.service
```

The first time, Soloist has to be linked to your account: open Spotify on your
phone or computer (same network), open the devices list and pick
**Undercurrent** once. (Or run `soloist -n Undercurrent --pair` and do the same.)

### 3. Create your own Spotify app

Spotify only lets each developer app have a handful of users, so everyone uses
their own (it's free):

1. Go to the [Spotify developer dashboard](https://developer.spotify.com/dashboard)
   and create an app
2. Add the redirect URI `http://127.0.0.1:8888/callback`
3. Tick **Web API**, save, and copy the app's **Client ID**

### 4. Configure Undercurrent

Create `~/.config/undercurrent/config.toml`:

```toml
client_id = "your Client ID"

# Optional:
# device_name = "Undercurrent"            # if you gave Soloist another --device-name
# soloist_ws = "ws://127.0.0.1:24879"     # if Soloist listens elsewhere
# lastfm_api_key = "..."                  # "Because you listen to…" rows on Home
```

### 5. Build and run

```sh
git clone https://github.com/waterbiscuit5/undercurrent
cd undercurrent
cargo build --release
./target/release/undercurrent
```

The first launch opens your browser to sign in to Spotify. After that it
remembers you.

## Good to know

- Spotify's Web API no longer gives apps like this recommendations, editorial
  playlists or Made For You mixes, so Home is built from your own listening
  instead.
- Spotify rate-limits developer apps (limits unpublished). Undercurrent caches
  what it can and backs off when asked, but restarting it dozens of times in a
  row can still get some features blocked for a few hours.
- Out of the box it uses a deep navy and blue theme. On the
  [Noctalia](https://github.com/noctalia-dev/noctalia) desktop it follows your
  wallpaper's colours instead.

## Roadmap

See [ROADMAP.md](ROADMAP.md).

## Licence

[MIT](LICENSE) © 2026 waterbiscuit5
