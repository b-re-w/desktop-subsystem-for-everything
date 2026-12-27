//! `dsw system`: which files the guest's system is started from, and an image of it where this computer has
//! none that can be used.
//!
//! The maker gives the image on a page of its own, which makes an address for whoever asks there, so the
//! user gets it there: DSW opens that page and nothing else, and only when the user says so. What the user
//! got is compared with the page's own list of sums before it is used.

use std::fs::File;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use dsw_system::image::Image;
use dsw_system::kept::{self, Kept, EDITION};
use dsw_system::source::{choose, Source};
use dsw_system::{sums, Files};
use dsx_api::web::{Policy, Web};

/// How large the image is, for whoever is about to get it.
const LARGE: &str = "about 9 GB";
/// The longest page of the maker's that is read.
const LONGEST_PAGE: u64 = 8 << 20;

const USAGE: &str = "usage: dsw system [ready [behind] | get | use <image> [<edition>]]";

pub fn command(words: &[String]) -> ExitCode {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        [] => says(),
        ["ready"] => ready(false),
        ["ready", "behind"] => ready(true),
        ["get"] => get(),
        ["use", image] => take(Path::new(image), EDITION),
        ["use", image, edition] => take(Path::new(image), edition),
        _ => Err(USAGE.to_owned()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("dsw: {why}");
            ExitCode::FAILURE
        }
    }
}

fn says() -> Result<(), String> {
    let (_, said) = dsw_system::files()?;
    println!("{said}");
    Ok(())
}

/// Makes ahead what a guest's first start would wait for, `behind` other programs where nobody waits for it.
fn ready(behind: bool) -> Result<(), String> {
    if behind {
        dsw_system::go_behind()?;
    }
    if !dsw_system::ready(&|line| println!("{line}"))? {
        println!("the guest's system is ready");
    }
    Ok(())
}

fn get() -> Result<(), String> {
    match choose(&dsw_system::facts())? {
        Source::Host { release, .. } => {
            println!(
                "nothing is to be got: this computer's own files are {}",
                release.name
            );
            Ok(())
        }
        Source::Image { why } => {
            println!("An image of the guest's system is needed: {why}.");
            println!("It is {LARGE}. Its maker gives it on this page, for x64 and as an ISO:");
            println!("  {}", sums::PAGE);
            println!("Then: dsw system use <the image>");
            open(sums::PAGE)
        }
    }
}

/// Has the user's browser show `page`.
fn open(page: &str) -> Result<(), String> {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut opener = Command::new(program);
    opener.arg(page).stdin(Stdio::null()).stdout(Stdio::null());
    // How it ended says nothing: that of Windows ends with 1 whatever became of the page.
    let done = opener.spawn().and_then(|mut opener| opener.wait());
    done.map(drop)
        .map_err(|why| format!("opening the page: {why}: open it yourself"))
}

fn take(image: &Path, edition: &str) -> Result<(), String> {
    let image = std::path::absolute(image).map_err(|why| format!("{}: {why}", image.display()))?;
    let failed = |why: std::io::Error| format!("{}: {why}", image.display());
    // What can be told at once comes before what takes a while.
    let system = Image::open(&image).and_then(|open| open.system(edition));
    let release = system.map_err(failed)?.release();
    let release = release.map_err(|why| format!("{}: {why}", image.display()))?;
    let mut file = File::open(&image).map_err(failed)?;
    let len = file.metadata().map_err(failed)?.len().max(1);
    // Before its sum: whoever writes to it meanwhile makes it another one.
    let identity = dsw_system::identity::of(&file).map_err(failed)?;
    let mut screen = std::io::stderr();
    // Only a person reads how far it is.
    let is_read = screen.is_terminal();
    let mut told = None;
    let sum = sums::of(&mut file, &mut |all| {
        let percent = all * 100 / len;
        if is_read && told != Some(percent) {
            told = Some(percent);
            let _ = write!(screen, "\rcomparing the image: {percent}%");
        }
    });
    if told.is_some() {
        eprintln!();
    }
    let sum = sum.map_err(failed)?;
    if !sums::is_known(&sum) && !is_on_page(&sum)? {
        return Err(format!(
            "{} is not an image that its maker gives now: its SHA-256 is not on {}. Get it there again",
            image.display(),
            sums::PAGE
        ));
    }
    let edition = edition.to_owned();
    let kept = Kept {
        image,
        edition,
        identity,
    };
    kept.write(&kept::folder()?)?;
    println!(
        "the guest is started from {} ({}, build {}) where this computer's own files cannot be used. The \
         image is read where it is: leave it there",
        kept.image.display(),
        release.name,
        release.build
    );
    Ok(())
}

fn is_on_page(sum: &sums::Sum) -> Result<bool, String> {
    let web = Web::new(format!("DSW/{}", env!("CARGO_PKG_VERSION")));
    let mut page = Vec::new();
    web.get(sums::PAGE, &Policy::document(LONGEST_PAGE), &mut page)
        .map_err(|why| format!("asking the maker's page which images are theirs: {why}"))?;
    let known = sums::on_page(&String::from_utf8_lossy(&page));
    if known.is_empty() {
        return Err(format!(
            "the maker's page {} says no sums that can be read here, so the image cannot be compared",
            sums::PAGE
        ));
    }
    Ok(known.contains(sum))
}
