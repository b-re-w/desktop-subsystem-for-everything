//! Downloads a publisher's image, and what DSL updates itself from, with the host's own `curl`,
//! which Windows and macOS have and a Linux package of DSL asks for. It checks who it speaks to
//! with the host's certificates, goes through the proxy the host's settings name for the address,
//! and goes on where a download that was cut off ended.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use dsx_api::update::download::{Fetch, FileFetch};
use dsx_proxy::{host, Way};

use crate::distros::Pin;

/// Downloads the image of `pin` to `to`. Whoever calls this checks the image's sum.
pub fn fetch(pin: &Pin, to: &Path) -> Result<(), String> {
    let have = std::fs::metadata(to).map_or(0, |file| file.len());
    if have == pin.download {
        return Ok(());
    }
    if have > pin.download {
        std::fs::remove_file(to).map_err(|why| format!("{}: {why}", to.display()))?;
    }
    let curl = program();
    let mut last = String::new();
    // The host names every way there it knows, the first choice first.
    for way in host::ways(&pin.url) {
        let status = Command::new(&curl)
            .args(arguments(pin, &way))
            .arg("--output")
            .arg(to)
            .arg(&pin.url)
            .stdin(std::process::Stdio::null())
            .status();
        match status {
            Ok(status) if status.success() => return Ok(()),
            Ok(status) => {
                last = format!(
                    "{} could not be downloaded: curl ended with {status}",
                    pin.url
                )
            }
            Err(why) if why.kind() == io::ErrorKind::NotFound => {
                return Err("curl is not installed, so DSL cannot download a distribution".into())
            }
            Err(why) => return Err(format!("{}: {why}", curl.display())),
        }
    }
    Err(last)
}

/// Fetches what DSL updates itself from: an https address with curl, and the path of a file, which
/// only a build of DSL for a test names.
pub struct Web;

impl Fetch for Web {
    fn fetch(&self, url: &str, out: &mut dyn Write) -> Result<u64, String> {
        if !url.contains("://") {
            return FileFetch.fetch(url, out);
        }
        let curl = program();
        let mut last = format!("{url}: the host names no way there");
        for way in host::ways(url) {
            let mut child = Command::new(&curl)
                .args(["--disable", "--fail", "--location", "--proto", "=https"])
                .args(["--silent", "--show-error"])
                .args(proxy(&way))
                .args(["--", url])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|why| format!("{}: {why}", curl.display()))?;
            let mut body = child.stdout.take().expect("the output is a pipe");
            let copied = io::copy(&mut body, out);
            // One that still writes ends now.
            drop(body);
            let status = child.wait().map_err(|why| why.to_string())?;
            match copied {
                Ok(length) if status.success() => return Ok(length),
                // Another way would write behind what is there already.
                Ok(length) if length > 0 => return Err(format!("{url}: the download was cut off")),
                Ok(_) => last = format!("{url} could not be downloaded: curl ended with {status}"),
                Err(why) => return Err(format!("{url}: {why}")),
            }
        }
        Err(last)
    }
}

/// The curl of the host itself where it has one, not one that is first on the user's path.
fn program() -> PathBuf {
    if cfg!(windows) {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        PathBuf::from(windows).join("System32").join("curl.exe")
    } else if cfg!(target_os = "macos") {
        "/usr/bin/curl".into()
    } else {
        "curl".into()
    }
}

fn arguments(pin: &Pin, way: &Way) -> Vec<String> {
    // No settings file of the user's, as the first of all.
    let mut words: Vec<String> = [
        "--disable",
        "--fail",
        "--location",
        "--proto",
        "=https",
        "--progress-bar",
        "--retry",
        "3",
        "--continue-at",
        "-",
        "--max-filesize",
    ]
    .map(str::to_owned)
    .into();
    words.push(pin.download.to_string());
    words.extend(proxy(way));
    words
}

fn proxy(way: &Way) -> Vec<String> {
    match way {
        Way::Direct => ["--noproxy", "*"].map(str::to_owned).into(),
        // The host's user is asked by a proxy that wants to know them, as by its other programs.
        Way::Http(name, port) => vec![
            "--proxy".to_owned(),
            format!("http://{name}:{port}"),
            "--proxy-anyauth".to_owned(),
            "--proxy-user".to_owned(),
            ":".to_owned(),
        ],
        Way::Socks(name, port) => vec!["--proxy".to_owned(), format!("socks5h://{name}:{port}")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::distros::{pin, Processor};

    #[test]
    fn a_download_goes_the_way_the_host_says_and_only_over_https() {
        let pin = pin("ubuntu-24.04", Processor::X86_64).unwrap();
        let direct = arguments(&pin, &Way::Direct);
        assert!(direct.windows(2).any(|pair| pair == ["--proto", "=https"]));
        assert!(direct.windows(2).any(|pair| pair == ["--noproxy", "*"]));
        let through = arguments(&pin, &Way::Http("proxy.example".into(), 8080));
        assert!(through.contains(&"http://proxy.example:8080".to_owned()));
        assert!(through.contains(&pin.download.to_string()));
    }

    #[test]
    fn a_whole_download_is_not_fetched_again() {
        let path = std::env::temp_dir().join(format!("dsl-fetch-{}", std::process::id()));
        std::fs::write(&path, b"image").unwrap();
        let mut pin = pin("ubuntu-24.04", Processor::X86_64).unwrap();
        (pin.download, pin.url) = (5, "https://dsl.invalid/image".into());
        assert_eq!(fetch(&pin, &path), Ok(()));
        std::fs::remove_file(&path).unwrap();
    }
}
