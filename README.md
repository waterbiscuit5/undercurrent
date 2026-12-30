<p align="center"><img src="assets/undercurrent.svg" width="128" alt="Undercurrent icon"></p>

# Undercurrent

A lightweight, native desktop player for Spotify, written in Rust. Music for
the background: it starts instantly, stays out of the way, and takes its colors
from your desktop.

![Undercurrent's Home page, in colors taken from the desktop's accent color](docs/screenshots/home.png)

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

All versions and release notes are on the
[Releases page](https://github.com/waterbiscuit5/undercurrent/releases).
Once installed, Undercurrent tells you when there's a new version and updates
itself.

The builds aren't signed (signing costs money every year), so your system
will warn you the first time:

- **Windows:** SmartScreen says "Windows protected your PC". Click
  **More info**, then **Run anyway**.
- **macOS:** open the app once, then go to **System Settings → Privacy &
  Security** and click **Open Anyway**. The Mac version is new and hasn't been
  tested much yet; please [open an issue](https://github.com/waterbiscuit5/undercurrent/issues)
  if something's off.
- **Linux:** make the AppImage executable (`chmod +x Undercurrent-x86_64.AppImage`)
  and run it.

## What you need

- **Spotify Premium** (Soloist only plays for Premium accounts)
- Windows 10/11 (x64), a Mac with **Apple Silicon** (M1 or newer), or 64-bit
  Linux. Intel Macs and Windows on ARM aren't supported, because Spotify
  doesn't make Soloist for them

## Setup

The first time you open Undercurrent, a setup screen walks you through it.
It takes about five minutes:

1. **Your own Spotify app.** Spotify only lets each developer app have a
   handful of users, so everyone makes their own (it's free). Setup links you
   to the [developer dashboard](https://developer.spotify.com/dashboard), shows
   the redirect URI to paste in (`http://127.0.0.1:8888/callback`), and asks
   for the app's **Client ID**.
2. **Spotify Soloist.** Download it from Spotify's
   [downloads page](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates)
   (Undercurrent can't ship it for you; Spotify doesn't allow that). Leave it in
   your Downloads folder and Undercurrent finds and unpacks it. Then paste your
   Soloist API key, and Undercurrent starts Soloist for you.
3. **Link Soloist** to your account once: open Spotify on your phone or
   computer (same Wi-Fi), open the devices list and pick
   **Undercurrent (your computer's name)**. Not in the list? Your computer's
   [firewall](#good-to-know) may be blocking your phone.
4. **Sign in** in your browser. After that it remembers you.

Soloist builds stop working 90 days after they're built. Undercurrent warns you
two weeks ahead; download a new one into Downloads and it installs it for you.

To see the setup screen again, open Settings (the gear) or start Undercurrent
with `--setup`.

## Features

- Home page built from your own listening: recents, on repeat, your top
  artists, latest releases from your artists, forgotten favorites
- Liked Songs, your playlists and saved albums in a collapsible sidebar,
  including Spotify-made playlists you've saved (like "This Is …" and your mixes)
- Album and artist pages; search for songs, albums, artists and playlists, or
  paste a Spotify link to open it
- Add albums and other people's playlists to your library from their page
- ♥ to like a song in one click; + to add it to playlists or take it out
- Now-playing panel with a big cover and the queue, tinted by the cover's color
- Right-click menu on songs, including in the queue: play, add to or remove from
  the queue and playlists, go to album/artist, copy link
- DJ
- Media keys, headphone buttons and your system's now-playing controls
- Keyboard: Space play/pause, Ctrl+F search, Alt+← or the mouse back button to go back
- Follows your system's accent color, or a built-in navy and blue theme:

  ![The built-in navy and blue theme](docs/screenshots/home-harbor.png)
- Library cached on disk, so it opens instantly

## How light is it?

In a quick, unscientific check on Fedora (KDE), with the same song playing
and both apps sitting on their Home page, Undercurrent and Soloist together
used **116 MB** of memory against **968 MB** for the Spotify app. That's PSS,
which splits shared memory fairly between processes, summed over every
process each app runs (Spotify's 11, Undercurrent's 1 plus Soloist's 2).
Your numbers will vary with your system, library and how long it's been
running.

## Good to know

- Spotify's Web API no longer gives apps like this recommendations, editorial
  playlists or Made For You mixes, so Home is built from your own listening
  instead. Spotify's song radio still works, though: a song you play from
  search or from Home's song rows (On repeat, Forgotten favorites, More
  like …) is followed by Spotify's own autoplay picks rather than the rest of
  the list. **Start radio** in any song's right-click menu does the same.
- Spotify only shows apps like this the songs in **your own** playlists. Other
  people's playlists and Spotify's own ("This Is …", mixes, editorial ones)
  open with their cover and a Play button, and their songs fill in from what's
  coming up while they play, so a page can be incomplete until you've listened
  through. Spotify also won't let apps save its own playlists to your library,
  so those are kept in Undercurrent's sidebar only.
- Spotify rate-limits developer apps (limits unpublished). Undercurrent caches
  what it can and backs off when asked, but restarting it dozens of times in a
  row can still get some features blocked for a few hours.
- On the [Noctalia](https://github.com/noctalia-dev/noctalia) desktop it follows
  your wallpaper's colors.
- Undercurrent not showing up on your phone while linking? A firewall on your
  computer may be blocking it. Soloist picks a new port each time it starts, so
  allow your phone's IP address (it's in the phone's Wi-Fi settings) rather than
  a port. On Linux with ufw, for a phone at `192.168.1.50`:

  ```sh
  sudo ufw allow from 192.168.1.50 to any proto tcp
  # once it's linked, close it again:
  sudo ufw delete allow from 192.168.1.50 to any proto tcp
  ```

  With firewalld, this lasts until the next reload or restart:

  ```sh
  sudo firewall-cmd --add-rich-rule='rule family="ipv4" source address="192.168.1.50" accept'
  ```

  On Windows, allow Soloist through Windows Firewall on private networks. On a
  Mac, allow incoming connections for it in System Settings > Network > Firewall.
- Stuck at the Soloist step after downloading the wrong build (arm64 instead of
  x86_64)? Version 0.1.1 and later sort that out by themselves. On 0.1.0 (Linux), remove the
  wrong copy, then reopen Undercurrent with the right download in Downloads:

  ```sh
  rm -r ~/.local/share/undercurrent/soloist
  sed -i '/^soloist_path/d' ~/.config/undercurrent/config.toml
  ```

## Privacy

Undercurrent has no servers of its own and collects nothing. It only talks to:

- **Spotify**, to sign you in, load your library and covers, and play music
  (through Soloist, running on your own computer)
- **GitHub**, to check for a newer version of Undercurrent
- **Last.fm**, only if you add your own Last.fm API key

Your sign-in token, settings and a cache of your library and covers stay on
your computer. **Sign out** in Settings removes the token; you can also remove
Undercurrent's access at any time from your
[Spotify account's apps page](https://www.spotify.com/account/apps/).

## Build from source

You'll need [Rust](https://rustup.rs). On Linux, also `pkg-config`,
`libxkbcommon-dev` and `libwayland-dev` (or your distro's equivalents).

```sh
git clone https://github.com/waterbiscuit5/undercurrent
cd undercurrent
cargo build --release
./target/release/undercurrent
```

On Linux, setup can create and start a systemd user service for Soloist. If you
run Soloist yourself, Undercurrent expects its WebSocket on `127.0.0.1:24879`
(`soloist --ws 127.0.0.1:24879`). Settings are saved in `config.toml` in your
config folder (`~/.config/undercurrent/` on Linux).

## License

[MIT](LICENSE) © 2026 waterbiscuit5

The bundled [Figtree](https://github.com/erikdkennedy/figtree) font is under the
[SIL Open Font License](assets/fonts/Figtree-OFL.txt).
