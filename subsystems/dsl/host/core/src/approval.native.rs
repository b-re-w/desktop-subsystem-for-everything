//! The window for a password on Linux and macOS: one of the desktop's own programs for that. The password comes
//! over its output alone. A consent in place of the password is not asked for here.

use std::process::{Command, Stdio};

use super::{Question, Said, Way};

#[cfg(target_os = "macos")]
fn programs(question: &Question) -> Vec<Command> {
    // The text is an argument, and no part of the script.
    const SCRIPT: &str = "on run argv\n\
        return text returned of (display dialog (item 1 of argv) default answer \"\" \
        with title \"DSL\" with icon caution with hidden answer)\n\
        end run";
    let mut asks = Command::new("/usr/bin/osascript");
    asks.args(["-e", SCRIPT, &question.text]);
    vec![asks]
}

#[cfg(not(target_os = "macos"))]
fn programs(question: &Question) -> Vec<Command> {
    let mut kde = Command::new("kdialog");
    kde.args(["--title", "DSL", "--password", &question.text]);
    let mut gnome = Command::new("zenity");
    gnome.args(["--title=DSL", "--entry", "--hide-text", "--no-markup"]);
    gnome.arg(format!("--text={}", question.text));
    vec![gnome, kde]
}

/// The desktop's own programs that say something, the first of which is there.
fn tellers(text: &str) -> Vec<Command> {
    let with = |program: &str, words: &[&str]| {
        let mut tells = Command::new(program);
        tells.args(words).arg(text);
        tells
    };
    if cfg!(target_os = "macos") {
        const SCRIPT: &str = "on run argv\n\
            display alert \"DSL\" message (item 1 of argv) as critical\n\
            end run";
        return vec![with("/usr/bin/osascript", &["-e", SCRIPT])];
    }
    vec![
        with(
            "zenity",
            &["--error", "--title=DSL", "--no-markup", "--text"],
        ),
        with("kdialog", &["--title", "DSL", "--error"]),
        with("notify-send", &["--urgency=critical", "DSL"]),
    ]
}

fn tell(text: &str) -> Result<Said, String> {
    let quiet = |tells: &mut Command| tells.stdout(Stdio::null()).stderr(Stdio::null()).status();
    let told = tellers(text).iter_mut().any(|tells| quiet(tells).is_ok());
    told.then_some(Said::No)
        .ok_or_else(|| "the desktop has no program that says something".to_owned())
}

pub fn ask(question: &Question) -> Result<Said, String> {
    if question.way == Way::Tell {
        return tell(&question.text);
    }
    let wrong = question.was_wrong.then(|| Question {
        // The sign is the same in every language.
        text: format!("✗ {}", question.text),
        ..question.clone()
    });
    for mut asks in programs(wrong.as_ref().unwrap_or(question)) {
        let done = asks.stdin(Stdio::null()).stderr(Stdio::null()).output();
        let Ok(done) = done else {
            continue;
        };
        if !done.status.success() {
            return Ok(Said::No);
        }
        let typed = String::from_utf8_lossy(&done.stdout);
        let typed = typed.strip_suffix('\n').unwrap_or(&typed);
        return Ok(Said::Typed(typed.to_owned()));
    }
    let why = "the desktop has no program that asks for a password (zenity or kdialog)";
    let language = crate::integration::menu::language();
    let _ = tell(&format!(
        "{}\n\n{}",
        question.text,
        super::not_asked(language, why)
    ));
    Err(why.to_owned())
}
