//! The variables an app starts with: those of the user, with what its installer changed of them in
//! the app's own keys.

use std::ptr::null_mut;

use dsx_base::user::OwnedHandle;
use windows_sys::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::keys::{texts, Text};
use crate::{failed, wide};

/// Where the host keeps the variables of every user and those of one, below their roots.
const OF_EVERYONE: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
const OF_USER: &str = "Environment";
/// The variable that is both of everyone's and of the user's, one after the other.
const PATH: &str = "Path";

type Variable = (String, String);

/// The variables a program of this user starts with, and not those this one has, which its
/// terminal may have changed, as the host takes them. `keys` is the app's own key below the user's.
///
/// An installer that asks for an administrator's rights starts without them: it needs none for the
/// app's own files and keys.
pub fn of_app(keys: &str) -> Result<Vec<u16>, String> {
    let everyone = texts(HKEY_CURRENT_USER, &format!(r"{keys}\MACHINE\{OF_EVERYONE}"))?;
    let user = texts(HKEY_CURRENT_USER, &format!(r"{keys}\USER\{OF_USER}"))?;
    let mut all = of_user()?;
    if !everyone.is_empty() || !user.is_empty() {
        let on_host = [
            texts(HKEY_LOCAL_MACHINE, OF_EVERYONE)?,
            texts(HKEY_CURRENT_USER, OF_USER)?,
        ];
        change(&mut all, &on_host, &[everyone, user]);
    }
    set(&mut all, "__COMPAT_LAYER", "RunAsInvoker".to_owned());
    // The host looks for a variable in a sorted list.
    all.sort_by_key(|(name, _)| name.to_uppercase());
    let mut block: Vec<u16> = (all.iter())
        .flat_map(|(name, value)| wide(&format!("{name}={value}")))
        .collect();
    block.push(0);
    Ok(block)
}

fn of_user() -> Result<Vec<Variable>, String> {
    let mut token = null_mut();
    let mut block = null_mut();
    // SAFETY: this process's own token; the block is a list of texts that each end with a zero,
    // with an empty one at the end, and is given back below.
    unsafe {
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut token,
        ) == 0
        {
            return Err(failed("opening this user's token"));
        }
        let token = OwnedHandle(token);
        if CreateEnvironmentBlock(&mut block, token.0, 0) == 0 {
            return Err(failed("reading the user's variables"));
        }
        let (mut at, mut all) = (block.cast::<u16>().cast_const(), Vec::new());
        while *at != 0 {
            let length = (0..).take_while(|end| *at.add(*end) != 0).count();
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(at, length));
            // The host's own names for the folders of its drives begin with the sign.
            let first = text.chars().next().map_or(0, char::len_utf8);
            if let Some(sign) = text[first..].find('=') {
                let (name, value) = text.split_at(first + sign);
                all.push((name.to_owned(), value[1..].to_owned()));
            }
            at = at.add(length + 1);
        }
        DestroyEnvironmentBlock(block);
        Ok(all)
    }
}

fn same(one: &str, other: &str) -> bool {
    one.to_uppercase() == other.to_uppercase()
}

fn set(all: &mut Vec<Variable>, name: &str, value: String) {
    match all.iter_mut().find(|(known, _)| same(known, name)) {
        Some((_, old)) => *old = value,
        None => all.push((name.to_owned(), value)),
    }
}

/// `text` with the values of the variables it names between signs.
fn expanded(text: &str, all: &[Variable]) -> String {
    let mut parts = text.split('%');
    let mut whole = parts.next().unwrap_or_default().to_owned();
    while let Some(part) = parts.next() {
        let rest = parts.clone().next();
        let known = all.iter().find(|(name, _)| same(name, part));
        match (known, rest) {
            (Some((_, value)), Some(rest)) => {
                whole.push_str(value);
                whole.push_str(rest);
                parts.next();
            }
            // One that is not there stays as it is written.
            _ => {
                whole.push('%');
                whole.push_str(part);
            }
        }
    }
    whole
}

/// Changes `all`, which the host made of `on_host`, to what it would have made had the variables of
/// `own` been written there: those of everyone, then those of the user.
fn change(all: &mut Vec<Variable>, on_host: &[Vec<Text>; 2], own: &[Vec<Text>; 2]) {
    let named =
        |list: &[Text], name: &str| list.iter().find(|text| same(&text.name, name)).cloned();
    let value = |text: &Text, all: &[Variable]| match text.expands {
        true => expanded(&text.text, all),
        false => text.text.clone(),
    };
    for (which, list) in own.iter().enumerate() {
        // Those that name others come after them.
        let (later, first): (Vec<_>, Vec<_>) = list.iter().partition(|text| text.expands);
        for text in first.into_iter().chain(later) {
            let is_users = which == 0 && named(&on_host[1], &text.name).is_some();
            if !is_users && !same(&text.name, PATH) {
                let value = value(text, all);
                set(all, &text.name, value);
            }
        }
    }
    if own.iter().any(|list| named(list, PATH).is_some()) {
        let parts = [0, 1]
            .map(|which| named(&own[which], PATH).or_else(|| named(&on_host[which], PATH)))
            .into_iter()
            .flatten()
            .map(|text| value(&text, all).trim_end_matches(';').to_owned())
            .filter(|part| !part.is_empty());
        let path = parts.collect::<Vec<_>>().join(";");
        set(all, PATH, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_an_installer_starts_with_the_users_variables_and_no_question() {
        let block = of_app(r"Software\DSW\no such app").unwrap();
        assert!(block.ends_with(&[0, 0]));
        let text = String::from_utf16_lossy(&block).to_uppercase();
        let all: Vec<&str> = text.split('\0').filter(|line| !line.is_empty()).collect();
        assert!(all.contains(&"__COMPAT_LAYER=RUNASINVOKER"));
        assert!(all.iter().any(|line| line.starts_with("USERPROFILE=")));
    }

    #[test]
    fn w_fr11_an_app_starts_with_the_variables_its_installer_set() {
        let text = |name: &str, text: &str, expands| Text {
            name: name.to_owned(),
            text: text.to_owned(),
            expands,
        };
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let mut all = vec![
            pair("PATH", r"C:\Windows;C:\Me\bin"),
            pair("SystemRoot", r"C:\Windows"),
            pair("EDITOR", "mine"),
        ];
        let on_host = [
            vec![text("Path", "%SystemRoot%", true)],
            vec![
                text("Path", r"C:\Me\bin;", false),
                text("Editor", "mine", false),
            ],
        ];
        let own = [
            vec![
                text("APP_BIN", r"%APP_HOME%\bin", true),
                text("APP_HOME", r"C:\Program Files\App", false),
                text("Editor", "the app's", false),
                text("Path", r"%SystemRoot%;%APP_BIN%;%NO SUCH%;100%", true),
            ],
            vec![text("APP_OPTIONS", "50%", true)],
        ];
        change(&mut all, &on_host, &own);
        all.sort();
        assert_eq!(
            all,
            [
                pair("APP_BIN", r"C:\Program Files\App\bin"),
                pair("APP_HOME", r"C:\Program Files\App"),
                pair("APP_OPTIONS", "50%"),
                pair("EDITOR", "mine"),
                pair(
                    "PATH",
                    r"C:\Windows;C:\Program Files\App\bin;%NO SUCH%;100%;C:\Me\bin"
                ),
                pair("SystemRoot", r"C:\Windows"),
            ]
        );
    }
}
