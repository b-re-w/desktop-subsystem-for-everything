//! The windows of Windows for it, which are a program's of their own (`dsl-approve`): each has one thread for its
//! messages, and one that hangs does not hold up DSL's service.
//!
//! What is asked goes to the program over its input, and the answer comes over its output, which no other program
//! has. So what it ends with says nothing.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use dsx_apps::consent::{
    credentials, elevate, elevates_without_dialog, hello_supported, new_key, open_key,
    policy_value, sign, ConsentWindow, Elevated, Ended, Hello, Whose,
};

use super::{not_asked, Question, Said, Way};

/// The program that shows them, beside the service.
pub const PROGRAM: &str = "dsl-approve.exe";

/// What it is started with to run as an administrator, which is all that it does then.
const ELEVATED: &str = "--elevated";
/// What it ends with then, which nothing that fails does.
const DID: u32 = 0x4453;

/// The account's key for this, by which Windows Hello asks.
const KEY: &str = "Desktop Subsystem for Linux root consent";

/// The number of the group of this program's icons.
const ICON: u16 = dsx_exe_resources::ICON_GROUP_ID;

const BETWEEN: char = '\0';

pub fn ask(question: &Question) -> Result<Said, String> {
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    ask_by(&own.with_file_name(PROGRAM), question)
}

fn ask_by(program: &Path, question: &Question) -> Result<Said, String> {
    let failed = |why: std::io::Error| format!("{}: {why}", program.display());
    let mut shows = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let (input, output) = (shows.stdin.take(), shows.stdout.take());
    let (mut input, mut output) = input.zip(output).ok_or("it has no pipes")?;
    input.write_all(line(question).as_bytes()).map_err(failed)?;
    drop(input);
    let mut said = String::new();
    output.read_to_string(&mut said).map_err(failed)?;
    let _ = shows.wait();
    match said.split_at_checked(1) {
        Some(("y", "")) => Ok(Said::Yes),
        Some(("n", "")) => Ok(Said::No),
        Some(("p", typed)) => Ok(Said::Typed(typed.to_owned())),
        Some(("x", why)) => Err(why.to_owned()),
        _ => Err("it said nothing".to_owned()),
    }
}

fn line(question: &Question) -> String {
    let way = match question.way {
        Way::Hello => "hello",
        Way::Uac => "uac",
        Way::Password => "password",
        Way::Tell => "tell",
    };
    let wrong = if question.was_wrong { "1" } else { "0" };
    [way, wrong, &question.user, &question.text].join(&BETWEEN.to_string())
}

fn read(line: &str) -> Option<Question> {
    let mut parts = line.splitn(4, BETWEEN);
    Some(Question {
        way: match parts.next()? {
            "hello" => Way::Hello,
            "uac" => Way::Uac,
            "password" => Way::Password,
            "tell" => Way::Tell,
            _ => return None,
        },
        was_wrong: parts.next()? == "1",
        user: parts.next()?.to_owned(),
        text: parts.next()?.to_owned(),
    })
}

/// `dsl-approve`: shows the question on its input.
pub fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some(ELEVATED) {
        std::process::exit(DID as i32);
    }
    let mut asked = String::new();
    let _ = std::io::stdin().read_to_string(&mut asked);
    let Some(question) = read(&asked) else {
        return ExitCode::FAILURE;
    };
    let said = match show(&question) {
        Ok(Said::Yes) => "y".to_owned(),
        Ok(Said::No) | Err(Ended::Refused) => "n".to_owned(),
        Ok(Said::Typed(password)) => format!("p{password}"),
        Err(Ended::Unavailable(why)) => {
            // After a consent there is the password still. After that there is nothing.
            if question.way == Way::Password {
                tell(&not_asked(crate::integration::menu::language(), &why));
            }
            format!("x{why}")
        }
    };
    let _ = std::io::stdout().write_all(said.as_bytes());
    ExitCode::SUCCESS
}

fn show(question: &Question) -> Result<Said, Ended> {
    let unavailable = |why: &str| Ended::Unavailable(why.to_owned());
    if question.way == Way::Hello && !hello_supported() {
        return Err(unavailable("Windows Hello is not set up"));
    }
    let silent = || {
        elevates_without_dialog(
            policy_value("EnableLUA"),
            policy_value("ConsentPromptBehaviorAdmin"),
        )
    };
    if question.way == Way::Uac && silent() {
        return Err(unavailable(
            "this computer gives an administrator's rights without asking",
        ));
    }
    if question.way == Way::Tell {
        tell(&question.text);
        return Ok(Said::No);
    }
    // Windows' own windows have no room for who asks, so this one is there beside them.
    let name = "Desktop Subsystem for Linux";
    let window = ConsentWindow::new(name, &question.text, ICON).map_err(Ended::Unavailable)?;
    match question.way {
        Way::Hello => hello(),
        Way::Tell => Ok(Said::No),
        Way::Uac => {
            let own = std::env::current_exe().map_err(|why| Ended::Unavailable(why.to_string()))?;
            match elevate(&own, ELEVATED) {
                Elevated::Ended(DID) => Ok(Said::Yes),
                Elevated::Refused => Ok(Said::No),
                _ => Err(unavailable(
                    "Windows could not ask for an administrator's rights",
                )),
            }
        }
        Way::Password => {
            let whose = Whose::Named {
                name: &question.user,
                was_wrong: question.was_wrong,
            };
            let typed = credentials(window.handle(), name, &question.text, whose)?;
            let password = String::from_utf8_lossy(typed.password.as_bytes());
            Ok(Said::Typed(password.into_owned()))
        }
    }
}

/// Hello signs with a key of this only after it knew the person. The first time it makes the key, for which it
/// asks as well.
fn hello() -> Result<Said, Ended> {
    let mut asked = [0u8; 32];
    getrandom::getrandom(&mut asked).map_err(|why| Ended::Unavailable(why.to_string()))?;
    let signed = match open_key(KEY)? {
        Some(key) => matches!(sign(&key, &asked)?, Hello::Done(_)),
        None => matches!(new_key(KEY, &asked)?, Hello::Done(_)),
    };
    Ok(if signed { Said::Yes } else { Said::No })
}

fn tell(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_SETFOREGROUND,
    };
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let (text, name) = (wide(text), wide("Desktop Subsystem for Linux"));
    // SAFETY: two strings that end with a zero, which outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            name.as_ptr(),
            MB_ICONERROR | MB_SETFOREGROUND,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr29_a_question_reaches_the_program_that_shows_it() {
        let question = Question {
            way: Way::Password,
            text: "a\nb".into(),
            user: "ana".into(),
            was_wrong: true,
        };
        assert_eq!(read(&line(&question)), Some(question));
        assert_eq!(read(""), None);
    }

    /// A program that is not there is why nobody was asked, and no answer.
    #[test]
    fn l_fr29_without_its_program_nothing_is_said_for_the_user() {
        let question = read("uac\x000\0ana\0text").unwrap();
        assert!(ask_by(Path::new(r"C:\none\dsl-approve.exe"), &question).is_err());
    }
}
