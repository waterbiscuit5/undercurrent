//! First-run setup: walks a new user through everything Undercurrent needs
//! (their own Spotify app, Soloist and its API key, signing in), instead of
//! writing config.toml by hand. Shown when there's no config, or with --setup.

use std::path::PathBuf;

use anyhow::{Context, Result};
use iced::{
    Alignment, Color, Element, Length,
    widget::{button, column, container, row, space, svg, text, text_input},
};

use crate::theme::Colors;

pub const REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";
const DASHBOARD_URL: &str = "https://developer.spotify.com/dashboard";
pub const SOLOIST_DOWNLOADS_URL: &str =
    "https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates";
const SOLOIST_GUIDE_URL: &str = "https://developer.spotify.com/documentation/soloist/tutorials/getting-started";
/// What the Soloist service is started with (Undercurrent's defaults).
/// Soloist's arguments apart from the device name.
const SOLOIST_ARGS: &str = "--ws 127.0.0.1:24879 --cache-size 1024";

/// The name this computer's Soloist shows in Spotify's device list: the
/// `device_name` setting, else "Undercurrent (<computer name>)", so two
/// computers running Undercurrent can be told apart.
pub fn device_name() -> String {
    crate::spotify::load_config()
        .ok()
        .and_then(|c| c.device_name)
        .map(|n| clean_device_name(&n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| match computer_name() {
            Some(host) => format!("Undercurrent ({host})"),
            None => "Undercurrent".into(),
        })
}

/// Device names go into a command line: no quotes or control characters.
pub fn clean_device_name(name: &str) -> String {
    name.chars().filter(|c| !c.is_control() && *c != '"' && *c != '\\').take(64).collect::<String>().trim().to_string()
}

fn computer_name() -> Option<String> {
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok().map(|n| n.to_lowercase())
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        std::fs::read_to_string("/proc/sys/kernel/hostname").ok()
    }?;
    let name = clean_device_name(&name);
    (!name.is_empty()).then_some(name)
}

/// The command line for the login item / service: "<bin>" --device-name "<name>" ….
fn soloist_command(bin: &std::path::Path, name: &str) -> String {
    format!("\"{}\" --device-name \"{name}\" {SOLOIST_ARGS}", bin.display())
}

/// If Soloist starts at login under a different name (it was renamed, or set
/// up by an older version), set it up again with the right one and restart it.
pub async fn sync_device_name() {
    let name = device_name();
    // Windows: the login item must also be the current kind (Undercurrent
    // starting Soloist hidden, not soloist.exe in a console window).
    #[cfg(windows)]
    let current = autostart_command().is_some_and(|c| c == login_command(&name));
    #[cfg(not(windows))]
    let current = autostart_command().is_some_and(|c| {
        c.contains(&format!("\"{name}\"")) || c.contains(&format!("<string>{}</string>", xml_escape(&name)))
    });
    if !autostart_installed() || current {
        return;
    }
    if let Some(bin) = find_soloist() {
        log::info!("renaming Soloist's device to {}", device_name());
        if let Err(e) = start_soloist(bin).await {
            log::warn!("couldn't restart Soloist with the new name: {e}");
        }
    }
}

/// The command Soloist is started with at login, if it's set up to.
fn autostart_command() -> Option<String> {
    #[cfg(windows)]
    {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN_KEY).ok()?.get_value("Soloist").ok()
    }
    #[cfg(target_os = "macos")]
    return std::fs::read_to_string(launch_agent_path()?).ok();
    #[cfg(not(any(windows, target_os = "macos")))]
    std::fs::read_to_string(unit_path()?).ok()?.lines().find_map(|l| l.strip_prefix("ExecStart=").map(str::to_string))
}

#[cfg(not(windows))]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// macOS: Soloist runs as a LaunchAgent, which macOS starts at login (and
/// restarts if it crashes).
#[cfg(target_os = "macos")]
const LAUNCH_LABEL: &str = "io.github.waterbiscuit5.undercurrent.soloist";

#[cfg(target_os = "macos")]
fn launch_agent_path() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join("Library/LaunchAgents").join(format!("{LAUNCH_LABEL}.plist")))
}

/// macOS: write the LaunchAgent and (re)load it, which starts Soloist now.
#[cfg(target_os = "macos")]
async fn start_soloist_macos(bin: &std::path::Path) -> Result<String, String> {
    let plist = launch_agent_path().ok_or("no home folder")?;
    let mut args = vec![bin.display().to_string(), "--device-name".to_string(), device_name()];
    args.extend(SOLOIST_ARGS.split_whitespace().map(str::to_string));
    let args_xml: String = args.iter().map(|a| format!("    <string>{}</string>\n", xml_escape(a))).collect();
    let log = dirs::home_dir().map(|h| h.join("Library/Logs/Soloist.log")).unwrap_or_default();
    let contents = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         \x20 <key>Label</key>\n  <string>{LAUNCH_LABEL}</string>\n\
         \x20 <key>ProgramArguments</key>\n  <array>\n{args_xml}  </array>\n\
         \x20 <key>RunAtLoad</key>\n  <true/>\n\
         \x20 <key>KeepAlive</key>\n  <dict>\n    <key>SuccessfulExit</key>\n    <false/>\n  </dict>\n\
         \x20 <key>ThrottleInterval</key>\n  <integer>30</integer>\n\
         \x20 <key>StandardOutPath</key>\n  <string>{log}</string>\n\
         \x20 <key>StandardErrorPath</key>\n  <string>{log}</string>\n\
         </dict>\n</plist>\n",
        log = xml_escape(&log.display().to_string()),
    );
    std::fs::create_dir_all(plist.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&plist, contents).map_err(|e| e.to_string())?;

    let uid = tokio::process::Command::new("id").arg("-u").output().await.map_err(|e| e.to_string())?;
    let domain = format!("gui/{}", String::from_utf8_lossy(&uid.stdout).trim());
    // Unload an older copy (fine if there isn't one), then load the new one.
    let _ = tokio::process::Command::new("launchctl")
        .args(["bootout", &format!("{domain}/{LAUNCH_LABEL}")])
        .output()
        .await;
    let mut last_err = String::new();
    for _ in 0..5 {
        let out = tokio::process::Command::new("launchctl")
            .args(["bootstrap", &domain])
            .arg(&plist)
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            return Ok("Soloist is starting…".into());
        }
        // Unloading takes a moment; bootstrap fails until it's done.
        last_err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    Err(format!("launchctl couldn't start it: {last_err}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    SpotifyApp,
    Soloist,
    SignIn,
    Done,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Next,
    Back,
    ClientIdInput(String),
    OpenUrl(&'static str),
    CopyRedirect,
    ApiKeyInput(String),
    SaveKey,
    KeySaved(Result<(), String>),
    StartSoloist,
    SoloistStarted(Result<String, String>),
    /// A Soloist download was unzipped (or couldn't be).
    Unpacked(Result<PathBuf, String>),
    Recheck,
    SignIn,
    Finish,
}

/// What's in place for Soloist, from files on disk (cheap; re-checked every few seconds).
#[derive(Debug, Clone, Default)]
pub struct Checks {
    pub binary: Option<PathBuf>,
    pub key_saved: bool,
    pub service_installed: bool,
    pub linked: bool,
}

pub struct Setup {
    /// The API key was saved during this setup (wherever Soloist keeps it).
    pub key_saved_now: bool,
    /// Unzipping a Soloist download is in progress.
    pub unpacking: bool,
    /// A download that couldn't be unzipped (don't keep retrying it).
    pub unpack_failed: Option<PathBuf>,
    pub step: Step,
    pub client_id: String,
    pub api_key: String,
    pub checks: Checks,
    /// Something is running (saving the key, starting Soloist, signing in).
    pub busy: bool,
    /// Last result or error to show under the current step.
    pub note: String,
}

impl Setup {
    pub fn new(client_id: String) -> Self {
        Self {
            step: Step::Welcome,
            client_id,
            api_key: String::new(),
            checks: check(),
            busy: false,
            note: String::new(),
            unpacking: false,
            key_saved_now: false,
            unpack_failed: None,
        }
    }
}

/// Spotify Client IDs are 32 hex characters.
pub fn valid_client_id(s: &str) -> bool {
    let s = s.trim();
    s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn config_path() -> Result<PathBuf> {
    Ok(dirs::config_dir().context("no config dir")?.join("undercurrent/config.toml"))
}

/// Save the Client ID into config.toml, keeping any other settings already there.
pub fn save_client_id(id: &str) -> Result<()> {
    save_config("client_id", Some(id.trim()))
}

/// Read one text setting from config.toml, even if the rest is incomplete.
fn config_value(key: &str) -> Option<String> {
    let table: toml::Table = std::fs::read_to_string(config_path().ok()?).ok()?.parse().ok()?;
    table.get(key)?.as_str().map(str::to_string)
}

/// Set (or with `None`, remove) one setting in config.toml, keeping the rest.
pub fn save_config(key: &str, value: Option<&str>) -> Result<()> {
    let path = config_path()?;
    let mut table: toml::Table = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or_default();
    match value {
        Some(v) => table.insert(key.into(), toml::Value::String(v.to_string())),
        None => table.remove(key),
    };
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, toml::to_string(&table)?)?;
    Ok(())
}

/// Soloist's data folder (where it keeps its API key and login).
fn soloist_data() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        dirs::data_dir(),
        dirs::data_local_dir(), // Windows keeps some apps' data in Local, not Roaming
    ];
    let found: Vec<PathBuf> = candidates.into_iter().flatten().map(|d| d.join("soloist")).collect();
    found.iter().find(|d| d.is_dir()).cloned().or_else(|| found.into_iter().next())
}

/// Does Soloist start by itself at login (systemd unit / Windows Run key)?
fn autostart_installed() -> bool {
    #[cfg(windows)]
    {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN_KEY)
            .and_then(|k| k.get_value::<String, _>("Soloist"))
            .is_ok()
    }
    #[cfg(target_os = "macos")]
    return launch_agent_path().is_some_and(|p| p.is_file());
    #[cfg(not(any(windows, target_os = "macos")))]
    unit_path().is_some_and(|p| p.is_file())
}

#[cfg(windows)]
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

/// Windows: start Soloist in the background (no console window), and add it to
/// the login items so it starts with Windows from now on.
#[cfg(windows)]
fn start_soloist_windows(bin: &std::path::Path) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY).map_err(|e| e.to_string())?;
    let name = device_name();
    key.set_value("Soloist", &login_command(&name))
        .map_err(|e| format!("couldn't add Soloist to startup: {e}"))?;
    // Stop an old copy that's stuck, then start a fresh one.
    let _ = std::process::Command::new("taskkill")
        .args(["/IM", "soloist.exe", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    std::process::Command::new(bin)
        .arg("--device-name")
        .arg(&name)
        .args(SOLOIST_ARGS.split_whitespace())
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .spawn()
        .map_err(|e| format!("couldn't start {}: {e}", bin.display()))?;
    Ok("Soloist is starting…".into())
}

/// Windows: the login item. Undercurrent itself, started with
/// `--start-soloist`, launches Soloist exactly as the Start Soloist button
/// does: no console window, and retried if it can't start yet at login (see
/// `run_at_login`). Running soloist.exe straight from the Run key opened a
/// console window, and closing it (or Soloist failing early) left no player.
#[cfg(windows)]
fn login_command(name: &str) -> String {
    // The installed copy, so a dev build doesn't put itself in the login items.
    let installed = dirs::data_local_dir().map(|d| d.join("Undercurrent").join("undercurrent.exe"));
    let exe = installed
        .filter(|p| p.is_file())
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("undercurrent.exe"));
    format!("\"{}\" --start-soloist --device-name \"{name}\"", exe.display())
}

/// Windows, `undercurrent.exe --start-soloist` at login: start Soloist hidden
/// and stay until it's listening, trying again a few times if it quits early
/// (at login the network often isn't up yet). Soloist's output goes to
/// soloist.log in Undercurrent's config folder.
#[cfg(windows)]
pub fn run_at_login() {
    use std::{net::TcpStream, os::windows::process::CommandExt, time::Duration};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let args: Vec<String> = std::env::args().collect();
    let name = args
        .iter()
        .position(|a| a == "--device-name")
        .and_then(|i| args.get(i + 1))
        .map(|n| clean_device_name(n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(device_name);
    let addr: std::net::SocketAddr = SOLOIST_ARGS
        .split_whitespace()
        .skip_while(|a| *a != "--ws")
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or_else(|| ([127, 0, 0, 1], 24879).into());
    let listening = || TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok();
    let log_path = config_path().ok().and_then(|p| p.parent().map(|d| d.join("soloist.log")));
    let note = |msg: &str| {
        if let Some(p) = &log_path {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "[{}] undercurrent: {msg}", chrono::Local::now().format("%F %T"));
            }
        }
    };
    if let Some(p) = &log_path {
        let _ = std::fs::write(p, ""); // a fresh log each login
    }
    let Some(bin) = find_soloist() else {
        note("couldn't find soloist.exe; start it from Undercurrent's setup");
        return;
    };
    for attempt in 1..=6 {
        if listening() {
            note("Soloist is running");
            return;
        }
        let output = || {
            log_path
                .as_ref()
                .and_then(|p| std::fs::OpenOptions::new().append(true).open(p).ok())
                .map(std::process::Stdio::from)
                .unwrap_or_else(std::process::Stdio::null)
        };
        note(&format!("starting {} (try {attempt})", bin.display()));
        let mut child = match std::process::Command::new(&bin)
            .arg("--device-name")
            .arg(&name)
            .args(SOLOIST_ARGS.split_whitespace())
            .stdin(std::process::Stdio::null())
            .stdout(output())
            .stderr(output())
            .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                note(&format!("couldn't start it: {e}"));
                return;
            }
        };
        // Up to 30 s for it to start listening; if it quits, wait and retry.
        for _ in 0..30 {
            std::thread::sleep(Duration::from_secs(1));
            if listening() {
                note("Soloist is running");
                return;
            }
            if let Ok(Some(status)) = child.try_wait() {
                note(&format!("Soloist quit ({status}); trying again shortly"));
                break;
            }
        }
        if matches!(child.try_wait(), Ok(None)) {
            // Still running but not listening yet: leave it be, it may get there.
            note("Soloist is still starting; leaving it running");
            return;
        }
        std::thread::sleep(Duration::from_secs(10));
    }
    note("gave up after 6 tries; press Start Soloist in Undercurrent");
}

fn unit_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("systemd/user/soloist.service"))
}

/// Find the soloist program: on PATH, or where people tend to unpack it.
pub fn find_soloist() -> Option<PathBuf> {
    // The copy Undercurrent unzipped last, if it's still there.
    if let Some(p) = config_value("soloist_path").map(PathBuf::from) {
        if p.is_file() && runs_here(&p) {
            return Some(p);
        }
    }
    let exe = if cfg!(windows) { "soloist.exe" } else { "soloist" };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join("soloist"));
    }
    dirs.push("/opt/soloist".into());
    // Windows: the usual places for a program you unzipped yourself.
    if cfg!(windows) {
        if let Some(local) = dirs::data_local_dir() {
            dirs.push(local.join("Programs\\Soloist"));
            dirs.push(local.join("Soloist"));
        }
    }
    // A download someone unpacked themselves (or Safari did): Downloads/soloist…/
    if let Some(dl) = dirs::download_dir() {
        dirs.push(dl.clone());
        if let Ok(rd) = std::fs::read_dir(&dl) {
            dirs.extend(rd.flatten().map(|e| e.path()).filter(|p| {
                p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("soloist"))
            }));
        }
    }
    // Where we unzip downloads, and one folder down (zips often hold a folder).
    if let Some(dir) = install_dir() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            dirs.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
        dirs.push(dir);
    }
    // Skip a copy built for another kind of processor (say, the arm64 download
    // on an x86_64 PC): it can't run, and picking it would stall setup for good.
    dirs.into_iter().map(|d| d.join(exe)).find(|p| p.is_file() && runs_here(p))
}

/// The processor a program was built for ("x86_64" or "aarch64"), read from
/// its header (ELF on Linux, Mach-O on macOS, PE on Windows). `None` when it
/// can't tell, e.g. a macOS universal build, which runs on both.
fn binary_arch(bin: &std::path::Path) -> Option<&'static str> {
    use std::io::Read;
    let mut head = [0u8; 4096];
    let mut file = std::fs::File::open(bin).ok()?;
    let n = file.read(&mut head).ok()?;
    let head = &head[..n];
    let u16_le = |i: usize| Some(u16::from_le_bytes(head.get(i..i + 2)?.try_into().ok()?));
    let u32_le = |i: usize| Some(u32::from_le_bytes(head.get(i..i + 4)?.try_into().ok()?));
    if head.starts_with(b"\x7fELF") {
        let raw = head.get(18..20)?;
        let machine = if head.get(5) == Some(&2) { u16::from_be_bytes([raw[0], raw[1]]) } else { u16_le(18)? };
        return match machine {
            0x3e => Some("x86_64"),
            0xb7 => Some("aarch64"),
            _ => None,
        };
    }
    if head.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) {
        return match u32_le(4)? {
            0x0100_0007 => Some("x86_64"),
            0x0100_000c => Some("aarch64"),
            _ => None,
        };
    }
    if head.starts_with(b"MZ") {
        let pe = u32_le(0x3c)? as usize;
        if head.get(pe..pe + 4)? != b"PE\0\0" {
            return None;
        }
        return match u16_le(pe + 4)? {
            0x8664 => Some("x86_64"),
            0xaa64 => Some("aarch64"),
            _ => None,
        };
    }
    None
}

/// Can this computer run the program? Unknown builds get the benefit of the
/// doubt. Arm Macs and Windows on Arm also run x86_64 builds (Rosetta, emulation).
fn runs_here(bin: &std::path::Path) -> bool {
    let here = std::env::consts::ARCH;
    match binary_arch(bin) {
        None => true,
        Some(a) if a == here => true,
        Some("x86_64") => here == "aarch64" && (cfg!(target_os = "macos") || cfg!(windows)),
        Some(_) => false,
    }
}

/// The name people see on Spotify's downloads page for a processor type.
fn arch_label(arch: &str) -> &str {
    if arch == "aarch64" { "arm64" } else { arch }
}

/// Does a download's file name say it's for a different processor than this one?
fn names_other_arch(name: &str) -> bool {
    let n = name.to_lowercase();
    let arm = ["arm64", "aarch64"].iter().any(|t| n.contains(t));
    let x86 = ["x86_64", "amd64", "x64"].iter().any(|t| n.contains(t));
    match std::env::consts::ARCH {
        "x86_64" => arm && !x86,
        "aarch64" => x86 && !arm && !(cfg!(target_os = "macos") || cfg!(windows)),
        _ => false,
    }
}

/// Where Undercurrent unzips Soloist: %LOCALAPPDATA%\\Programs\\Soloist on
/// Windows, ~/.local/share/undercurrent/soloist elsewhere.
fn install_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        dirs::data_local_dir().map(|d| d.join("Programs").join("Soloist"))
    } else {
        dirs::data_dir().map(|d| d.join("undercurrent").join("soloist"))
    }
}

/// The newest Soloist download (.zip on Windows; .tar.gz on Linux and macOS)
/// in the Downloads folder, if there is one. One whose name says it's for
/// another processor is only picked when there's nothing else, so unpacking it
/// can explain what's wrong.
pub fn soloist_download() -> Option<PathBuf> {
    let rd = std::fs::read_dir(dirs::download_dir()?).ok()?;
    rd.flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.contains("soloist") && [".zip", ".tar.gz", ".tgz", ".tar"].iter().any(|x| n.ends_with(x))
        })
        .filter_map(|e| {
            let fits = !names_other_arch(&e.file_name().to_string_lossy());
            Some(((fits, e.metadata().ok()?.modified().ok()?), e.path()))
        })
        .max_by_key(|(k, _)| *k)
        .map(|(_, p)| p)
}

/// Unzip a Soloist download into its own folder under `install_dir()` (a
/// running Soloist can't be overwritten on Windows, so each version gets a
/// fresh folder), remember it as the one to use, and return its path.
pub async fn unpack_soloist(zip_path: PathBuf) -> Result<PathBuf, String> {
    tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        let name = zip_path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let stem = ["", ".zip", ".tar.gz", ".tgz", ".tar"]
            .iter()
            .rev()
            .find_map(|x| name.strip_suffix(x).filter(|_| !x.is_empty()))
            .unwrap_or("soloist")
            .to_string();
        let dest = install_dir().ok_or("no folder to unzip into")?.join(stem);
        let file = std::fs::File::open(&zip_path).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dest); // a half-finished earlier attempt
        std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        let lower = name.to_lowercase();
        if lower.ends_with(".zip") {
            zip::ZipArchive::new(file)
                .map_err(|e| format!("{name} isn't a zip file Undercurrent can open ({e})"))?
                .extract(&dest)
                .map_err(|e| format!("couldn't unzip it: {e}"))?;
        } else if lower.ends_with(".tar") {
            tar::Archive::new(file).unpack(&dest).map_err(|e| format!("couldn't unpack it: {e}"))?;
        } else {
            tar::Archive::new(flate2::read::GzDecoder::new(file))
                .unpack(&dest)
                .map_err(|e| format!("couldn't unpack it: {e}"))?;
        }
        let exe = if cfg!(windows) { "soloist.exe" } else { "soloist" };
        let bin = find_in(&dest, exe, 3).ok_or("the zip didn't contain the Soloist program")?;
        if !runs_here(&bin) {
            let built = binary_arch(&bin).map(arch_label).unwrap_or("other");
            let _ = std::fs::remove_dir_all(&dest);
            return Err(format!(
                "it's the {built} build, and this computer needs the {} one. Download that into \
                 Downloads and Undercurrent picks it up.",
                arch_label(std::env::consts::ARCH)
            ));
        }
        save_config("soloist_path", Some(&bin.to_string_lossy())).map_err(|e| e.to_string())?;
        Ok(bin)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Find a file by name in a folder or its subfolders (up to `depth` deep).
fn find_in(dir: &std::path::Path, name: &str, depth: usize) -> Option<PathBuf> {
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    entries.iter().find(|p| p.is_file() && p.file_name().is_some_and(|n| n == name)).cloned().or_else(|| {
        (depth > 0).then(|| entries.iter().filter(|p| p.is_dir()).find_map(|d| find_in(d, name, depth - 1))).flatten()
    })
}

/// Did Undercurrent install this Soloist (so it may replace it with a newer download)?
pub fn soloist_is_ours(bin: &std::path::Path) -> bool {
    install_dir().is_some_and(|d| bin.starts_with(d))
}

/// When Soloist stops working: its builds expire 90 days after the build date
/// that `soloist --version` prints ("… build 1796407327 (20261204) …").
/// Counted as 89 days, so a warning is never late.
pub async fn soloist_expiry() -> Option<chrono::NaiveDate> {
    // For testing the warning: UNDERCURRENT_SOLOIST_EXPIRES=2026-12-10
    if let Ok(d) = std::env::var("UNDERCURRENT_SOLOIST_EXPIRES") {
        return chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok();
    }
    let bin = find_soloist()?;
    let mut cmd = tokio::process::Command::new(&bin);
    cmd.arg("--version");
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = cmd.output().await.ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let built = text
        .split(['(', ')'])
        .find(|part| part.len() == 8 && part.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y%m%d").ok())?;
    Some(built + chrono::Days::new(89))
}

/// A Soloist download in Downloads that's newer than the Soloist in use, if
/// Undercurrent installed that one (otherwise the package manager updates it).
pub fn newer_soloist_download() -> Option<PathBuf> {
    let bin = find_soloist()?;
    if !soloist_is_ours(&bin) {
        return None;
    }
    let installed = std::fs::metadata(&bin).ok()?.modified().ok()?;
    let zip = soloist_download()?;
    (std::fs::metadata(&zip).ok()?.modified().ok()? > installed).then_some(zip)
}

/// Has Soloist been linked to a Spotify account?
pub fn soloist_linked() -> bool {
    check().linked
}

pub fn check() -> Checks {
    let data = soloist_data();
    Checks {
        binary: find_soloist(),
        key_saved: data.as_ref().is_some_and(|d| d.join("credentials/api_key").is_file()),
        service_installed: autostart_installed(),
        // Soloist makes a folder per Spotify user once it's been picked in the Spotify app.
        linked: data
            .as_ref()
            .and_then(|d| std::fs::read_dir(d.join("settings/Users")).ok())
            .is_some_and(|mut entries| entries.next().is_some()),
    }
}

/// `soloist setup-api-key`, with the key on stdin. Restarts the service if
/// there is one, so it picks the key up.
pub async fn save_api_key(bin: PathBuf, key: String) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let mut child = tokio::process::Command::new(&bin)
        .arg("setup-api-key")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't run {}: {e}", bin.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(format!("{}\n", key.trim()).as_bytes()).await.map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Soloist didn't accept the key: {}", err.trim()));
    }
    if unit_path().is_some_and(|p| p.is_file()) {
        let _ = systemctl(&["restart", "soloist.service"]).await;
    }
    Ok(())
}

async fn systemctl(args: &[&str]) -> Result<(), String> {
    let out = tokio::process::Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("couldn't run systemctl: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Run Soloist in the background as a systemd user service (Linux): write the
/// unit if there isn't one, then enable and start it.
pub async fn start_soloist(bin: PathBuf) -> Result<String, String> {
    #[cfg(windows)]
    return start_soloist_windows(&bin);
    #[cfg(target_os = "macos")]
    return start_soloist_macos(&bin).await;
    #[allow(unreachable_code)]
    if !cfg!(target_os = "linux") {
        return Err(format!("Start it yourself for now: {}", soloist_command(&bin, &device_name())));
    }
    let unit = unit_path().ok_or("no config folder")?;
    // (Re)write the unit when it's missing or out of date (e.g. renamed device).
    let contents = format!(
        "[Unit]\nDescription=Spotify Soloist (headless player for Undercurrent)\n\
         After=network-online.target pipewire.service\n\n\
         [Service]\nExecStart={}\nRestart=on-failure\n\n\
         [Install]\nWantedBy=default.target\n",
        soloist_command(&bin, &device_name())
    );
    if std::fs::read_to_string(&unit).ok().as_deref() != Some(contents.as_str()) {
        std::fs::create_dir_all(unit.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&unit, contents).map_err(|e| e.to_string())?;
        systemctl(&["daemon-reload"]).await?;
    }
    systemctl(&["enable", "--now", "soloist.service"]).await?;
    // `enable --now` doesn't restart one that's already running but stuck.
    systemctl(&["restart", "soloist.service"]).await?;
    Ok("Soloist is starting…".into())
}

/// What closing Undercurrent does to the music (config `on_close`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OnClose {
    /// Pause; Soloist stays running in the background, ready for next time.
    #[default]
    Pause,
    /// Leave the music playing (control it from Spotify on another device).
    KeepPlaying,
    /// Stop Soloist too; it then only runs while Undercurrent is open and
    /// doesn't start at login.
    StopSoloist,
}

impl OnClose {
    pub fn load() -> Self {
        match config_value("on_close").as_deref() {
            Some("keep_playing") => Self::KeepPlaying,
            Some("stop_soloist") => Self::StopSoloist,
            _ => Self::Pause,
        }
    }
    pub fn save(self) -> Result<()> {
        save_config(
            "on_close",
            match self {
                Self::Pause => None,
                Self::KeepPlaying => Some("keep_playing"),
                Self::StopSoloist => Some("stop_soloist"),
            },
        )
    }
}

/// Start Soloist for this session only (no login item); leaves one that's
/// already running alone. Used when Soloist runs only while Undercurrent is open.
pub async fn start_soloist_session(bin: PathBuf) -> Result<(), String> {
    #[cfg(not(any(windows, target_os = "macos")))]
    if unit_path().is_some_and(|p| p.is_file()) {
        return systemctl(&["start", "soloist.service"]).await;
    }
    if soloist_process_running().await {
        return Ok(());
    }
    let mut cmd = std::process::Command::new(&bin);
    cmd.arg("--device-name")
        .arg(device_name())
        .args(SOLOIST_ARGS.split_whitespace())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_0008); // CREATE_NO_WINDOW | DETACHED_PROCESS
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0); // its own group, so it isn't tied to a terminal
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("couldn't start {}: {e}", bin.display()))
}

/// Stop Soloist (when Undercurrent closes and it should only run alongside it).
pub async fn stop_soloist() {
    #[cfg(not(any(windows, target_os = "macos")))]
    if unit_path().is_some_and(|p| p.is_file()) {
        let _ = systemctl(&["stop", "soloist.service"]).await;
        return;
    }
    #[cfg(windows)]
    {
        let _ = tokio::process::Command::new("taskkill")
            .args(["/IM", "soloist.exe", "/F"])
            .creation_flags(0x0800_0000)
            .output()
            .await;
    }
    #[cfg(unix)]
    let _ = tokio::process::Command::new("pkill").args(["-x", "soloist"]).output().await;
}

async fn soloist_process_running() -> bool {
    #[cfg(windows)]
    {
        let out = tokio::process::Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq soloist.exe", "/NH"])
            .creation_flags(0x0800_0000)
            .output()
            .await;
        return out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("soloist.exe"));
    }
    #[allow(unreachable_code)]
    tokio::process::Command::new("pgrep").args(["-x", "soloist"]).output().await.is_ok_and(|o| o.status.success())
}

/// Soloist starting at login, or not. Off when it should only run while
/// Undercurrent is open; back on restores the usual login item (and restarts it).
pub async fn set_soloist_autostart(bin: PathBuf, on: bool) -> Result<(), String> {
    if on {
        return start_soloist(bin).await.map(|_| ());
    }
    #[cfg(windows)]
    {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, winreg::enums::KEY_WRITE) {
            let _ = key.delete_value("Soloist");
        }
    }
    #[cfg(target_os = "macos")]
    {
        // Unload the LaunchAgent (this stops Soloist) and remove it, so it
        // doesn't come back at login; Undercurrent starts it itself from now on.
        if let Ok(uid) = tokio::process::Command::new("id").arg("-u").output().await {
            let domain = format!("gui/{}", String::from_utf8_lossy(&uid.stdout).trim());
            let _ = tokio::process::Command::new("launchctl")
                .args(["bootout", &format!("{domain}/{LAUNCH_LABEL}")])
                .output()
                .await;
        }
        if let Some(p) = launch_agent_path() {
            let _ = std::fs::remove_file(p);
        }
        return start_soloist_session(bin).await;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    if unit_path().is_some_and(|p| p.is_file()) {
        // The unit stays, so `systemctl --user start` still works; it just isn't enabled at login.
        let _ = systemctl(&["disable", "soloist.service"]).await;
    }
    #[allow(unreachable_code)]
    Ok(())
}

pub fn open_url(url: &str) {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else if cfg!(windows) {
        std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if let Err(e) = result {
        log::warn!("couldn't open {url}: {e}");
    }
}

static LOGO: std::sync::LazyLock<svg::Handle> =
    std::sync::LazyLock::new(|| svg::Handle::from_memory(include_bytes!("../assets/undercurrent.svg")));

/// The setup screen: one centred card per step.
pub fn view<'a>(s: &'a Setup, c: Colors, soloist_running: bool) -> Element<'a, Msg> {
    let (number, title, body): (usize, &str, Element<'a, Msg>) = match s.step {
        Step::Welcome => (0, "Welcome to Undercurrent", welcome(c)),
        Step::SpotifyApp => (1, "Your Spotify app", spotify_app(s, c)),
        Step::Soloist => (2, "Spotify Soloist", soloist(s, c, soloist_running)),
        Step::SignIn => (3, "Sign in", sign_in(s, c)),
        Step::Done => (4, "You're all set", done(c)),
    };

    // Back / Continue along the bottom.
    let can_next = match s.step {
        Step::Welcome => true,
        Step::SpotifyApp => valid_client_id(&s.client_id),
        Step::Soloist => soloist_running && s.checks.linked,
        Step::SignIn | Step::Done => false,
    };
    let mut nav = row![].spacing(10).align_y(Alignment::Center);
    if !matches!(s.step, Step::Welcome | Step::Done) {
        nav = nav.push(button(text("Back").size(14)).padding([9, 18]).style(button::text).on_press(Msg::Back));
    }
    if s.step == Step::Soloist && !can_next {
        // Let people carry on and sort Soloist out later.
        nav = nav.push(
            button(text("Skip for now").size(14)).padding([9, 18]).style(button::text).on_press(Msg::Next),
        );
    }
    match s.step {
        Step::SignIn | Step::Done => {}
        Step::Welcome => nav = nav.push(primary("Get started", Some(Msg::Next))),
        _ => nav = nav.push(primary("Continue", can_next.then_some(Msg::Next))),
    }

    // Logo, step and title stacked in the middle; everything below centred too.
    let mut header = column![svg(LOGO.clone()).width(64).height(64)]
        .spacing(6)
        .align_x(Alignment::Center);
    if (1..=3).contains(&number) {
        header = header.push(text(format!("Step {number} of 3")).size(12).color(c.fg_dim));
    }
    header = header.push(text(title).size(26));
    let mut card = column![header, body].spacing(24).width(Length::Fill).align_x(Alignment::Center);
    if !s.note.is_empty() {
        card = card.push(centred(&s.note, 13.0, c.fg_dim));
    }
    card = card.push(nav);

    // A fixed-width card that's only as tall as what's in it.
    let panel = container(card).width(CARD_W).padding(36).style(move |_| container::Style {
        background: Some(c.surface.into()),
        border: iced::Border { radius: 16.0.into(), width: 1.0, color: Color { a: 0.10, ..c.fg } },
        ..container::Style::default()
    });
    container(panel).center(Length::Fill).padding(24).into()
}

const CARD_W: f32 = 600.0;

/// A line of text centred across the card.
fn centred<'a>(s: &'a str, size: f32, color: Color) -> Element<'a, Msg> {
    text(s).size(size).color(color).width(Length::Fill).center().into()
}

fn primary<'a>(label: &'a str, msg: Option<Msg>) -> Element<'a, Msg> {
    button(text(label).size(14))
        .padding([9, 20])
        .style(|t, st| {
            let mut s = button::primary(t, st);
            s.border.radius = 20.0.into();
            s
        })
        .on_press_maybe(msg)
        .into()
}

fn secondary<'a>(label: &'a str, msg: Option<Msg>, c: Colors) -> Element<'a, Msg> {
    button(text(label).size(13))
        .padding([7, 14])
        .style(move |_, st| {
            let hover = matches!(st, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Color { a: if hover { 0.16 } else { 0.09 }, ..c.fg }.into()),
                text_color: c.fg,
                border: iced::Border { radius: 16.0.into(), ..Default::default() },
                ..button::Style::default()
            }
        })
        .on_press_maybe(msg)
        .into()
}

fn para<'a>(s: &'a str, c: Colors) -> Element<'a, Msg> {
    centred(s, 14.0, c.fg_dim)
}

/// A numbered instruction: the line, centred, with anything that goes with it underneath.
fn item<'a>(n: usize, line: &'a str, extra: Option<Element<'a, Msg>>, c: Colors) -> Element<'a, Msg> {
    let mut col = column![text(format!("{n}. {line}")).size(14).color(c.fg).width(Length::Fill).center()]
        .spacing(8)
        .align_x(Alignment::Center);
    if let Some(e) = extra {
        col = col.push(e);
    }
    col.into()
}

/// A checklist mark: filled accent circle when done, faint ring when not.
fn mark<'a>(ok: bool, c: Colors) -> Element<'a, Msg> {
    container(text(if ok { "✓" } else { "" }).size(12).color(c.on_accent))
        .center(18)
        .style(move |_| container::Style {
            background: ok.then(|| c.accent.into()),
            border: iced::Border {
                radius: 9.0.into(),
                width: if ok { 0.0 } else { 1.5 },
                color: Color { a: 0.35, ..c.fg },
            },
            ..container::Style::default()
        })
        .into()
}

fn welcome<'a>(c: Colors) -> Element<'a, Msg> {
    column![
        para("A lightweight Spotify player for the background. It plays through Spotify Soloist, \
              Spotify's own headless player, so the sound is the real thing.", c),
        para("Setup takes about five minutes. You'll need:", c),
        column![
            centred("Spotify Premium", 14.0, c.fg),
            centred("A free Spotify developer app (we'll make one)", 14.0, c.fg),
            centred("Spotify Soloist and its API key", 14.0, c.fg),
        ]
        .spacing(6),
    ]
    .spacing(14)
    .align_x(Alignment::Center)
    .into()
}

fn spotify_app<'a>(s: &'a Setup, c: Colors) -> Element<'a, Msg> {
    let id_ok = valid_client_id(&s.client_id);
    let hint = if s.client_id.trim().is_empty() {
        ""
    } else if id_ok {
        "Looks good."
    } else {
        "A Client ID is 32 letters and numbers."
    };
    column![
        para("Spotify lets each developer app have only a few users, so everyone uses their own. It's free.", c),
        column![
            item(1, "Open the developer dashboard and create an app",
                Some(secondary("Open dashboard", Some(Msg::OpenUrl(DASHBOARD_URL)), c)), c),
            item(2, "Add this Redirect URI:", Some(
                row![
                    container(text(REDIRECT_URI).size(13).font(iced::Font::MONOSPACE))
                        .padding([6, 10])
                        .style(move |_| container::Style {
                            background: Some(Color { a: 0.07, ..c.fg }.into()),
                            border: iced::Border { radius: 6.0.into(), ..Default::default() },
                            ..container::Style::default()
                        }),
                    secondary("Copy", Some(Msg::CopyRedirect), c),
                ].spacing(8).align_y(Alignment::Center).into()), c),
            item(3, "Tick \"Web API\", save, and copy the app's Client ID", None, c),
        ]
        .spacing(18)
        .align_x(Alignment::Center),
        column![
            text_input("Client ID", &s.client_id)
                .on_input(Msg::ClientIdInput)
                .on_submit_maybe(id_ok.then_some(Msg::Next))
                .padding(10)
                .size(14)
                .align_x(Alignment::Center)
                .width(360),
            text(hint).size(12).color(if id_ok { c.accent } else { c.fg_dim }),
        ]
        .spacing(6)
        .align_x(Alignment::Center),
    ]
    .spacing(20)
    .align_x(Alignment::Center)
    .into()
}

fn soloist<'a>(s: &'a Setup, c: Colors, running: bool) -> Element<'a, Msg> {
    let ch = &s.checks;
    let busy = s.busy;
    let line = |ok: bool, label: &'a str, extra: Option<Element<'a, Msg>>| -> Element<'a, Msg> {
        let mut r = row![mark(ok, c), text(label).size(14)].spacing(10).align_y(Alignment::Center);
        if let Some(e) = extra {
            r = r.push(space().width(Length::Fill)).push(e);
        }
        r.into()
    };

    let mut list = column![].spacing(12).width(400);

    // 1. Installed
    list = list.push(line(
        ch.binary.is_some(),
        "Installed",
        ch.binary.is_none().then(|| secondary("Download page", Some(Msg::OpenUrl(SOLOIST_DOWNLOADS_URL)), c)),
    ));
    if ch.binary.is_none() {
        list = list.push(para(
            if cfg!(target_os = "linux") {
                "Download Soloist for your system into your Downloads folder and Undercurrent \
                 unzips it for you (Arch: or install spotify-soloist-bin from the AUR)."
            } else {
                "Download Soloist for your system into your Downloads folder and Undercurrent \
                 unzips it for you. Leave this window open."
            },
            c,
        ));
    }

    // 2. API key
    list = list.push(line(
        ch.key_saved,
        "API key saved",
        (!ch.key_saved).then(|| secondary("How to get one", Some(Msg::OpenUrl(SOLOIST_GUIDE_URL)), c)),
    ));
    if !ch.key_saved && ch.binary.is_some() {
        let can_save = !busy && !s.api_key.trim().is_empty();
        list = list.push(
            row![
                text_input("Paste your Soloist API key", &s.api_key)
                    .on_input(Msg::ApiKeyInput)
                    .on_submit_maybe(can_save.then_some(Msg::SaveKey))
                    .secure(true)
                    .padding(8)
                    .size(13),
                secondary("Save", can_save.then_some(Msg::SaveKey), c),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    // 3. Running
    let start_label = if ch.service_installed { "Start" } else { "Set up & start" };
    list = list.push(line(
        running,
        "Running",
        (!running).then(|| {
            secondary(start_label, (ch.binary.is_some() && ch.key_saved && !busy).then_some(Msg::StartSoloist), c)
        }),
    ));

    // 4. Linked to your account
    list = list.push(line(running && ch.linked, "Linked to your Spotify account", None));
    if running && !ch.linked {
        list = list.push(
            text(format!(
                "Open Spotify on your phone or computer (same network), tap the devices button and \
                 pick \"{}\" once. This ticks by itself when it's done.",
                device_name()
            ))
            .size(14)
            .color(c.fg_dim)
            .width(Length::Fill)
            .center(),
        );
        // Discovery is the fiddly part: Soloist announces itself on the network it
        // started on, and some networks (dorms, offices) block it altogether.
        list = list.push(
            row![
                text(
                    "Not showing up? Restart Soloist after changing networks. On Wi-Fi that hides \
                     devices from each other, use Spotify on this computer or a phone hotspot.",
                )
                .size(12)
                .color(c.fg_dim)
                .width(Length::Fill),
                secondary(
                    "Restart Soloist",
                    (ch.binary.is_some() && !busy).then_some(Msg::StartSoloist),
                    c
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );
        // Discovery can work while the firewall drops the connection that follows,
        // on a port Soloist picks anew each start.
        let firewall = if cfg!(windows) {
            "Still nothing? A firewall may be blocking your phone: allow Soloist through \
             Windows Firewall on private networks."
        } else if cfg!(target_os = "macos") {
            "Still nothing? A firewall may be blocking your phone: allow incoming connections \
             for Soloist in System Settings > Network > Firewall."
        } else {
            "Still nothing? A firewall (ufw, firewalld) may be blocking your phone. The README's \
             \"Good to know\" section has the commands to let it through."
        };
        list = list.push(text(firewall).size(12).color(c.fg_dim).width(Length::Fill));
    }

    column![
        para("Soloist is Spotify's official player without a window. Undercurrent is the window; Soloist plays the sound.", c),
        list,
        centred("Soloist builds expire after 90 days, so you'll need to download a new one now and then.", 12.0, c.fg_dim),
    ]
    .spacing(18)
    .align_x(Alignment::Center)
    .into()
}

fn sign_in<'a>(s: &'a Setup, c: Colors) -> Element<'a, Msg> {
    column![
        para("Last step: sign in to Spotify in your browser, so Undercurrent can show your library. \
              It remembers you after this.", c),
        primary(if s.busy { "Waiting for the browser…" } else { "Sign in with Spotify" },
            (!s.busy).then_some(Msg::SignIn)),
    ]
    .spacing(18)
    .align_x(Alignment::Center)
    .into()
}

fn done<'a>(c: Colors) -> Element<'a, Msg> {
    column![
        para("Everything's connected. Your library is loading in the background.", c),
        primary("Start listening", Some(Msg::Finish)),
    ]
    .spacing(18)
    .align_x(Alignment::Center)
    .into()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// A Soloist .tar.gz in Downloads gets unpacked, found and remembered.
    #[tokio::test]
    async fn unpacks_tar_gz_download() {
        let _env = crate::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("undercurrent-unpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dl, data, cfg) = (root.join("Downloads"), root.join("data"), root.join("config"));
        for d in [&dl, &data, &cfg] {
            std::fs::create_dir_all(d).unwrap();
        }
        // The Downloads folder comes from user-dirs.dirs in the config folder.
        std::fs::write(cfg.join("user-dirs.dirs"), format!("XDG_DOWNLOAD_DIR=\"{}\"\n", dl.display())).unwrap();
        // SAFETY: the only test touching these variables.
        unsafe {
            std::env::set_var("XDG_DATA_HOME", &data);
            std::env::set_var("XDG_CONFIG_HOME", &cfg);
        }
        // soloist_release_x86_64.tar.gz containing soloist_release/soloist
        let tgz = dl.join("soloist_release_x86_64.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(std::fs::File::create(&tgz).unwrap(), Default::default());
            let mut tar = tar::Builder::new(gz);
            let body = b"#!/bin/sh\necho fake soloist\n";
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            tar.append_data(&mut h, "soloist_release/soloist", &body[..]).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }
        assert_eq!(soloist_download(), Some(tgz.clone()));
        let bin = unpack_soloist(tgz).await.unwrap();
        assert!(bin.ends_with("undercurrent/soloist/soloist_release_x86_64/soloist_release/soloist"), "{bin:?}");
        assert!(soloist_is_ours(&bin));
        assert_eq!(find_soloist(), Some(bin.clone()), "remembered as soloist_path");
        use std::os::unix::fs::PermissionsExt;
        assert!(std::fs::metadata(&bin).unwrap().permissions().mode() & 0o111 != 0, "still executable");
        std::fs::remove_dir_all(&root).ok();
    }

    /// The start of a 64-bit little-endian ELF program for `machine`.
    fn elf(machine: u16) -> Vec<u8> {
        let mut h = vec![0u8; 64];
        h[..4].copy_from_slice(b"\x7fELF");
        h[4] = 2; // 64-bit
        h[5] = 1; // little-endian
        h[18..20].copy_from_slice(&machine.to_le_bytes());
        h
    }

    #[test]
    fn reads_program_arch() {
        let dir = std::env::temp_dir().join(format!("undercurrent-arch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cases: [(&str, Vec<u8>, Option<&str>); 4] = [
            ("x86", elf(0x3e), Some("x86_64")),
            ("arm", elf(0xb7), Some("aarch64")),
            ("script", b"#!/bin/sh\n".to_vec(), None),
            ("empty", vec![], None),
        ];
        for (name, body, want) in cases {
            let p = dir.join(name);
            std::fs::write(&p, body).unwrap();
            assert_eq!(binary_arch(&p), want, "{name}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The 2026-12-07 soft lock: the arm64 Soloist on an x86_64 PC. Setup must
    /// refuse it, not remember an installed one, and take the right download.
    #[cfg(target_arch = "x86_64")]
    #[tokio::test]
    async fn wrong_arch_soloist_never_sticks() {
        let _env = crate::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("undercurrent-arch-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dl, data, cfg) = (root.join("Downloads"), root.join("data"), root.join("config"));
        for d in [&dl, &data, &cfg] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(cfg.join("user-dirs.dirs"), format!("XDG_DOWNLOAD_DIR=\"{}\"\n", dl.display())).unwrap();
        // SAFETY: tests touching these variables hold ENV_LOCK.
        unsafe {
            std::env::set_var("XDG_DATA_HOME", &data);
            std::env::set_var("XDG_CONFIG_HOME", &cfg);
        }
        let make = |name: &str, body: &[u8]| {
            let path = dl.join(name);
            let gz = flate2::write::GzEncoder::new(std::fs::File::create(&path).unwrap(), Default::default());
            let mut tar = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            tar.append_data(&mut h, "soloist_release/soloist", body).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
            path
        };

        // Only the arm64 download: unpacking it fails with a clear reason.
        let arm = make("soloist_release_arm64.tar.gz", &elf(0xb7));
        assert_eq!(soloist_download(), Some(arm.clone()));
        let err = unpack_soloist(arm.clone()).await.unwrap_err();
        assert!(err.contains("arm64") && err.contains("x86_64"), "{err}");
        assert_eq!(find_soloist(), None);

        // Already installed by v0.1.0 and remembered: it's ignored, not "Installed".
        let stuck = data.join("undercurrent/soloist/soloist_release_arm64/soloist_release/soloist");
        std::fs::create_dir_all(stuck.parent().unwrap()).unwrap();
        std::fs::write(&stuck, elf(0xb7)).unwrap();
        save_config("soloist_path", Some(&stuck.to_string_lossy())).unwrap();
        assert_eq!(find_soloist(), None);

        // The x86_64 download is picked even though the arm64 one is newer.
        let x86 = make("soloist_release_x86_64.tar.gz", &elf(0x3e));
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(&arm).unwrap().set_modified(later).unwrap();
        assert_eq!(soloist_download(), Some(x86.clone()));
        let bin = unpack_soloist(x86).await.unwrap();
        assert_eq!(find_soloist(), Some(bin));
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn spots_other_arch_downloads() {
        assert!(names_other_arch("soloist_release_arm64.tar.gz"));
        assert!(names_other_arch("Soloist-AARCH64.zip"));
        assert!(!names_other_arch("soloist_release_x86_64.tar.gz"));
        assert!(!names_other_arch("soloist.tar.gz"));
    }
}
