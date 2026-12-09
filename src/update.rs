//! Check for updates, only when asked. Uses the curl program that comes with Linux and with
//! Windows 10 and 11, so Pagewright carries no networking code of its own.

use anyhow::{anyhow, bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

const REPO: &str = "mrichman45/pagewright";
#[cfg(windows)]
const ASSET: &str = "Pagewright.exe";
#[cfg(not(windows))]
const ASSET: &str = "pagewright-linux-x64.tar.gz";

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub size: u64,
}

/// Program to start once the window has closed
static RESTART: Mutex<Option<PathBuf>> = Mutex::new(None);
pub fn restart_into(exe: PathBuf) {
    *RESTART.lock().unwrap() = Some(exe);
}
/// Called after the window closes
pub fn restart() {
    if let Some(exe) = RESTART.lock().unwrap().take() {
        let _ = crate::tools::quiet(&mut Command::new(exe)).spawn();
    }
}
/// On Windows the replaced program is kept as Pagewright.old.exe until the next start.
pub fn clean_up() {
    #[cfg(windows)]
    if let Ok(e) = std::env::current_exe() {
        let _ = std::fs::remove_file(e.with_file_name("Pagewright.old.exe"));
    }
}

fn curl() -> Command {
    let mut c = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    crate::tools::quiet(&mut c);
    c.args(["-fsSL", "--proto", "=https", "--connect-timeout", "20", "-A", concat!("Pagewright/", env!("CARGO_PKG_VERSION"))]);
    c
}

fn parse(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn newer(a: &str, b: &str) -> bool {
    parse(a) > parse(b)
}

/// The newest release, if it is newer than this one
pub fn check() -> Result<Option<Release>> {
    let out = curl()
        .args(["-H", "Accept: application/vnd.github+json", &format!("https://api.github.com/repos/{REPO}/releases/latest")])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|_| anyhow!("Checking for updates needs the curl program, which comes with Windows 10 and 11 and with Linux."))?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr);
        if e.contains("404") {
            bail!("No releases were found. The pagewright repository on GitHub must be public, with at least one release.");
        }
        bail!("Could not reach GitHub. Check the internet connection and try again.");
    }
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).context("GitHub sent an answer Pagewright could not read.")?;
    let tag = j["tag_name"].as_str().unwrap_or_default();
    // For testing the whole path: pretend to be an older version
    let mine = std::env::var("PAGEWRIGHT_AS_VERSION").unwrap_or(env!("CARGO_PKG_VERSION").into());
    if !newer(tag, &mine) {
        return Ok(None);
    }
    let a = j["assets"].as_array().and_then(|a| a.iter().find(|a| a["name"] == ASSET)).ok_or_else(|| anyhow!("Version {} has no {ASSET} to download yet.", tag.trim_start_matches('v')))?;
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        notes: j["body"].as_str().unwrap_or_default().trim().to_string(),
        url: a["url"].as_str().unwrap_or_default().to_string(),
        size: a["size"].as_u64().unwrap_or(0),
    }))
}

/// Downloads with progress; `step` returns false to stop.
fn download(r: &Release, to: &Path, step: &mut dyn FnMut(f64) -> bool) -> Result<()> {
    let _ = std::fs::remove_file(to);
    let mut child = curl().args(["-H", "Accept: application/octet-stream"]).arg("-o").arg(to).arg(&r.url).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|_| anyhow!("Downloading needs the curl program."))?;
    loop {
        if let Some(s) = child.try_wait()? {
            if !s.success() {
                bail!("The download did not finish. Check the internet connection and try again.");
            }
            break;
        }
        let got = std::fs::metadata(to).map(|m| m.len()).unwrap_or(0);
        if !step(got as f64 / r.size.max(1) as f64) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(to);
            bail!(crate::tools::CANCELED);
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    let got = std::fs::metadata(to).map(|m| m.len()).unwrap_or(0);
    if r.size > 0 && got != r.size {
        let _ = std::fs::remove_file(to);
        bail!("The download was incomplete ({got} of {} bytes). Try again.", r.size);
    }
    Ok(())
}

/// Makes sure a downloaded program starts and is the version expected
fn runs(exe: &Path, version: &str) -> Result<()> {
    let out = crate::tools::quiet(&mut Command::new(exe)).arg("--version").stdout(Stdio::piped()).stderr(Stdio::null()).output()?;
    let said = String::from_utf8_lossy(&out.stdout);
    if !said.contains(version) {
        bail!("The downloaded program did not start properly, so nothing was changed.");
    }
    Ok(())
}

/// Downloads and puts the new version in place. Returns the program to start afterwards.
pub fn install(r: &Release, dir: &Path, step: &mut dyn FnMut(f64) -> bool) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let _ = dir;
        let exe = std::env::current_exe()?;
        let new = exe.with_file_name("Pagewright.new.exe");
        let old = exe.with_file_name("Pagewright.old.exe");
        if download(r, &new, step).is_err() {
            // The folder may not be writable: leave the new version in Downloads instead.
            let d = dirs::download_dir().ok_or_else(|| anyhow!("Could not save the update."))?.join(ASSET);
            download(r, &d, step)?;
            bail!("Pagewright can't change its own folder, so the new version was saved to {}. Close Pagewright and use that one instead.", d.display());
        }
        runs(&new, &r.version).inspect_err(|_| { let _ = std::fs::remove_file(&new); })?;
        let _ = std::fs::remove_file(&old);
        // A running program can be renamed on Windows, though not deleted.
        std::fs::rename(&exe, &old).context("Could not move the old version aside.")?;
        if let Err(e) = std::fs::rename(&new, &exe) {
            let _ = std::fs::rename(&old, &exe);
            return Err(e).context("Could not put the new version in place.");
        }
        step(1.);
        Ok(exe)
    }
    #[cfg(not(windows))]
    {
        let tgz = dir.join(ASSET);
        download(r, &tgz, step)?;
        let st = crate::tools::quiet(&mut Command::new("tar")).arg("xzf").arg(&tgz).arg("-C").arg(dir).status()?;
        let pkg = dir.join("pagewright-linux");
        if !st.success() || !pkg.join("install.sh").is_file() {
            bail!("The download could not be unpacked.");
        }
        runs(&pkg.join("pagewright"), &r.version)?;
        let out = crate::tools::quiet(&mut Command::new("sh")).arg(pkg.join("install.sh")).current_dir(&pkg).stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
        if !out.status.success() {
            bail!("Installing the update failed: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
        }
        step(1.);
        Ok(dirs::home_dir().ok_or_else(|| anyhow!("No home folder."))?.join(".local/lib/pagewright/pagewright"))
    }
}

#[cfg(test)]
mod t {
    #[test]
    fn versions() {
        assert!(super::newer("v0.8.10", "0.8.2"));
        assert!(super::newer("v1.0.0", "0.9.9"));
        assert!(!super::newer("v0.8.2", "0.8.2"));
        assert!(!super::newer("v0.8.1", "0.8.2"));
    }
}
