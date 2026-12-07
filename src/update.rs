//! Update checks: is there a newer release on GitHub, and how do we install it?
//!
//! How an update is applied depends on how Undercurrent was installed:
//! an AppImage replaces itself, Windows runs the new installer silently and
//! starts again, macOS opens the new .dmg. Package-manager installs (AUR, Flatpak) and source builds are
//! updated the usual way, so for those we only say a new version is out.

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::Value;

const REPO: &str = "waterbiscuit5/undercurrent";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct Release {
    /// "0.2.0" (no leading v).
    pub version: String,
    /// The release page, for "what's new".
    pub page: String,
    /// The download for this kind of install, if the release has one.
    pub asset: Option<String>,
}

/// How this copy was installed, which decides how it updates.
#[derive(Debug, Clone, PartialEq)]
pub enum Install {
    /// Running from an AppImage at this path.
    AppImage(PathBuf),
    WindowsInstaller,
    MacDmg,
    /// Installed by a package manager (AUR, Flatpak): it updates it.
    PackageManager,
    /// Built from source (cargo build): pull and rebuild.
    Source,
}

pub fn install_kind() -> Install {
    if let Some(p) = std::env::var_os("APPIMAGE") {
        return Install::AppImage(PathBuf::from(p));
    }
    if std::env::var_os("FLATPAK_ID").is_some() {
        return Install::PackageManager;
    }
    if cfg!(windows) {
        return Install::WindowsInstaller;
    }
    if cfg!(target_os = "macos") {
        return Install::MacDmg;
    }
    match std::env::current_exe() {
        Ok(p) if p.starts_with("/usr") => Install::PackageManager,
        _ => Install::Source,
    }
}

/// "v0.10.2" -> (0, 10, 2); anything after a '-' (pre-release) is ignored.
fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split(['-', '+']).next()?;
    let mut parts = v.split('.').map(|p| p.parse::<u64>().ok());
    Some((parts.next()??, parts.next().flatten().unwrap_or(0), parts.next().flatten().unwrap_or(0)))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

/// Which release file suits this install.
fn pick_asset(assets: &[Value], kind: &Install) -> Option<String> {
    let arch = std::env::consts::ARCH; // "x86_64", "aarch64"
    let wanted = |name: &str| {
        let name = name.to_lowercase();
        match kind {
            Install::AppImage(_) => name.ends_with(".appimage") && name.contains(arch),
            Install::WindowsInstaller => name.ends_with("-setup.exe"),
            Install::MacDmg => name.ends_with(".dmg"),
            Install::PackageManager | Install::Source => false,
        }
    };
    assets
        .iter()
        .find(|a| a["name"].as_str().is_some_and(wanted))
        .and_then(|a| a["browser_download_url"].as_str())
        .map(str::to_string)
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        // GitHub's API refuses requests without a User-Agent.
        .user_agent(concat!("Undercurrent/", env!("CARGO_PKG_VERSION")))
        .build()
        .unwrap_or_default()
}

/// The latest release, if it's newer than this one. A missing or private
/// repo, or no releases yet, just means "no update".
pub async fn check(kind: Install) -> Result<Option<Release>> {
    // UNDERCURRENT_UPDATE_URL points at another releases/latest URL (for testing).
    let url = std::env::var("UNDERCURRENT_UPDATE_URL")
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{REPO}/releases/latest"));
    let resp = http()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let r: Value = resp.error_for_status()?.json().await?;
    let tag = r["tag_name"].as_str().context("release has no tag")?;
    if !is_newer(tag, CURRENT) {
        return Ok(None);
    }
    let assets = r["assets"].as_array().cloned().unwrap_or_default();
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        page: r["html_url"].as_str().unwrap_or_default().to_string(),
        asset: pick_asset(&assets, &kind),
    }))
}

/// Download a file over HTTPS to `dest`.
async fn download(url: &str, dest: &std::path::Path) -> Result<()> {
    let bytes = http()
        .get(url)
        .timeout(std::time::Duration::from_secs(600))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    if bytes.len() < 1024 {
        anyhow::bail!("the download looks broken ({} bytes)", bytes.len());
    }
    tokio::fs::write(dest, &bytes).await?;
    Ok(())
}

/// What happened after an update was applied.
#[derive(Debug, Clone)]
pub enum Applied {
    /// The new version is in place; restart to use it.
    RestartNeeded,
    /// An installer or disk image was opened; the user takes it from there.
    Opened,
}

/// Download and apply an update for this kind of install.
pub async fn apply(kind: Install, release: Release) -> Result<Applied> {
    let url = release.asset.context("this release has no download for your system")?;
    match kind {
        Install::AppImage(path) => {
            // Download next to the old one, then swap it in. Replacing a running
            // file is fine on Linux: the running copy keeps the old one open.
            let new = path.with_extension("new");
            download(&url, &new).await?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
            }
            std::fs::rename(&new, &path).context("couldn't replace the AppImage")?;
            Ok(Applied::RestartNeeded)
        }
        Install::WindowsInstaller => {
            // Downloaded now; installed by `restart` once this copy has quit
            // (a running .exe can't be overwritten).
            download(&url, &windows_installer_path()).await?;
            Ok(Applied::RestartNeeded)
        }
        Install::MacDmg => {
            let name = url.rsplit('/').next().unwrap_or("undercurrent-update");
            let dest = dirs::download_dir().unwrap_or_else(std::env::temp_dir).join(name);
            download(&url, &dest).await?;
            crate::setup::open_url(&dest.to_string_lossy());
            Ok(Applied::Opened)
        }
        Install::PackageManager | Install::Source => anyhow::bail!("update this one with your package manager"),
    }
}

/// Where the Windows update's installer waits until restart.
fn windows_installer_path() -> PathBuf {
    std::env::temp_dir().join("Undercurrent-update-setup.exe")
}

/// Windows: a hidden PowerShell waits for this copy to quit, runs the new
/// installer silently (per-user, so no admin prompt), deletes it, and starts
/// Undercurrent again (unless the installer already did).
#[cfg(windows)]
fn restart_windows() -> Result<()> {
    use std::os::windows::process::CommandExt;

    let exe = std::env::current_exe().context("couldn't find Undercurrent's executable")?;
    let installer = windows_installer_path();
    if !installer.is_file() {
        anyhow::bail!("the downloaded installer is missing");
    }

    // PowerShell single-quoted strings: a ' inside is written ''.
    let q = |p: &std::path::Path| format!("'{}'", p.display().to_string().replace('\'', "''"));
    let script = format!(
        "Start-Transcript -LiteralPath {log} -Force | Out-Null; \
         try {{ \
             Get-Process -Id {pid} -ErrorAction SilentlyContinue | Wait-Process -Timeout 30 -ErrorAction Stop; \
             $setup = Start-Process -FilePath {inst} -ArgumentList '/S' -Wait -PassThru -ErrorAction Stop; \
             if ($setup.ExitCode -ne 0) {{ throw ('Installer exited with code ' + $setup.ExitCode) }}; \
             $running = Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension({exe})) -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -eq {exe} }}; \
             if (-not $running) {{ Start-Process -FilePath {exe} -ErrorAction Stop }}; \
             Remove-Item -LiteralPath {inst} -ErrorAction SilentlyContinue; \
         }} catch {{ \
             Write-Host $_.ToString(); \
             exit 1; \
         }} finally {{ Stop-Transcript | Out-Null }}",
        pid = std::process::id(),
        log = q(&std::env::temp_dir().join("undercurrent-update.log")),
        inst = q(&installer),
        exe = q(&exe),
    );
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("couldn't start the Windows update helper")?;
    Ok(())
}

/// Start the updated copy again (AppImage), or install and restart (Windows).
///
/// If this copy runs inside a systemd unit (some launchers do that), the new
/// one must start in its own unit: when we quit, systemd stops everything left
/// in ours, the new copy included. Without systemd, a plain launch is fine.
pub fn restart(kind: &Install) -> Result<()> {
    #[cfg(windows)]
    if *kind == Install::WindowsInstaller {
        return restart_windows();
    }
    let Install::AppImage(path) = kind else { return Ok(()) };
    let via_systemd = std::process::Command::new("systemd-run")
        .args(["--user", "--quiet", "--collect"])
        .arg(path)
        .status()
        .is_ok_and(|s| s.success());
    if !via_systemd {
        std::process::Command::new(path).spawn().context("couldn't restart Undercurrent")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("v1", "0.9.0"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.1.0", "0.2.0"));
        assert!(!is_newer("v0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer("nonsense", "0.1.0"));
    }
}
