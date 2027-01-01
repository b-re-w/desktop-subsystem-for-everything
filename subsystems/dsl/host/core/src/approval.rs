//! Asks the user when a program of a distribution wants root's rights.
//!
//! The distribution has its own rights: what counts is the password of its user, which it checks itself. For the
//! questions of polkit, which have no terminal, the host has the window. The user may choose for a distribution
//! that Windows Hello or an administrator's consent counts in place of their own password there. Where they do
//! not consent, or cannot be asked, the password is asked for.
//!
//! What this keeps out is a program of a distribution: none can give itself the consent, as the guest's first
//! program passes on what only root asks, and the window says what the kernel and polkit say of the program. A
//! program of the same user's on the host is not kept out. It can open a shell of root's anyway.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use dsl_integration_protocol::root::{Answer, By, Request};
use dsx_base::ui_language::UiLanguage;
use dsx_base::ui_text::fill;

use crate::distros::display_name;
use crate::own_settings;

#[cfg(windows)]
#[path = "../../platform/windows/approval.rs"]
pub mod host;
#[cfg(not(windows))]
#[path = "approval.native.rs"]
mod host;

/// How the user is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Hello,
    Uac,
    Password,
    /// Not at all: they are told why it cannot be allowed.
    Tell,
}

/// What a window says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub way: Way,
    pub text: String,
    pub user: String,
    pub was_wrong: bool,
}

/// What came of one window.
#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    Yes,
    No,
    Typed(String),
}

/// Shows one window and waits for it. An error says why it could not be shown, as on a computer without Hello.
pub type Ask<'a> = &'a dyn Fn(&Question) -> Result<Said, String>;

/// One question at a time: each is over the others.
static ONE: Mutex<()> = Mutex::new(());

/// Asks for `asked`, as `AskRoot` has it, in the distribution `id`.
pub fn answer(state: &Path, id: &str, asked: &str) -> Result<Answer, String> {
    let request = Request::read(asked).ok_or("the guest's request is not one")?;
    let now = own_settings::now(state, id);
    let ways = [
        (now.root_with_hello, Way::Hello),
        (now.root_with_uac, Way::Uac),
    ];
    let ways = ways.into_iter().filter(|(on, _)| *on == Some(true));
    let ways: Vec<Way> = ways.map(|(_, way)| way).collect();
    let language = crate::integration::menu::language();
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    decide(&request, &ways, &display_name(id), language, &host::ask)
}

fn decide(
    request: &Request,
    ways: &[Way],
    system: &str,
    language: UiLanguage,
    ask: Ask<'_>,
) -> Result<Answer, String> {
    let question = |way| Question {
        way,
        text: text(request, way, system, language),
        user: plain(&request.user),
        was_wrong: request.was_wrong,
    };
    if !request.problem.is_empty() {
        let asks = text(request, Way::Tell, system, language);
        let why = not_asked(language, &plain(&request.problem));
        ask(&Question {
            text: format!("{asks}\n\n{why}"),
            ..question(Way::Tell)
        })?;
        return Ok(Answer::Refused);
    }
    // A password that was wrong was asked for after this.
    let counts = request.is_own && !request.was_wrong && cfg!(any(windows, test));
    for way in ways.iter().filter(|_| counts) {
        match ask(&question(*way)) {
            Ok(Said::Yes) => return Ok(Answer::Approved),
            Ok(_) => break,
            Err(why) => eprintln!("dsl: {way:?} does not ask for root's rights: {why}"),
        }
    }
    if request.by == By::Sudo {
        // It asks in its terminal.
        return Ok(Answer::Own);
    }
    Ok(match ask(&question(Way::Password))? {
        Said::Typed(password) => Answer::Password(password),
        _ => Answer::Refused,
    })
}

/// The sentences of a window: what is asked, for whose password, and that it could not be asked.
fn words(language: UiLanguage) -> [&'static str; 3] {
    match language {
        UiLanguage::English => [
            "{program} in {system} asks for root's rights:\n{command}",
            "Enter the password of {user} in {system}.",
            "It could not be asked for: {why}",
        ],
        UiLanguage::Korean => [
            "{system}의 {program}에서 루트 권한을 요청합니다.\n{command}",
            "{system}의 {user} 사용자 비밀번호를 입력하세요.",
            "권한을 물을 수 없습니다: {why}",
        ],
        UiLanguage::Japanese => [
            "{system} の {program} が root 権限を要求しています:\n{command}",
            "{system} のユーザー {user} のパスワードを入力してください。",
            "権限を確認できませんでした: {why}",
        ],
        UiLanguage::ChineseSimplified => [
            "{system} 中的 {program} 请求 root 权限：\n{command}",
            "请输入 {system} 中用户 {user} 的密码。",
            "无法询问权限：{why}",
        ],
        UiLanguage::ChineseTraditional => [
            "{system} 中的 {program} 要求 root 權限：\n{command}",
            "請輸入 {system} 中使用者 {user} 的密碼。",
            "無法詢問權限：{why}",
        ],
        UiLanguage::Spanish => [
            "{program} de {system} solicita permisos de root:\n{command}",
            "Escriba la contraseña de {user} en {system}.",
            "No se pudo preguntar: {why}",
        ],
        UiLanguage::French => [
            "{program} dans {system} demande les droits root :\n{command}",
            "Saisissez le mot de passe de {user} dans {system}.",
            "La demande n'a pas pu être affichée : {why}",
        ],
        UiLanguage::German => [
            "{program} in {system} fordert root-Rechte an:\n{command}",
            "Geben Sie das Kennwort von {user} in {system} ein.",
            "Die Abfrage war nicht möglich: {why}",
        ],
        UiLanguage::PortugueseBrazil => [
            "{program} em {system} solicita direitos de root:\n{command}",
            "Digite a senha de {user} em {system}.",
            "Não foi possível perguntar: {why}",
        ],
        UiLanguage::Russian => [
            "{program} в {system} запрашивает права root:\n{command}",
            "Введите пароль пользователя {user} в {system}.",
            "Не удалось задать вопрос: {why}",
        ],
        UiLanguage::Italian => [
            "{program} in {system} richiede i diritti di root:\n{command}",
            "Immetti la password di {user} in {system}.",
            "Impossibile chiedere: {why}",
        ],
        UiLanguage::Vietnamese => [
            "{program} trong {system} yêu cầu quyền root:\n{command}",
            "Nhập mật khẩu của {user} trong {system}.",
            "Không thể hỏi: {why}",
        ],
        UiLanguage::Indonesian => [
            "{program} di {system} meminta hak root:\n{command}",
            "Masukkan kata sandi {user} di {system}.",
            "Tidak dapat menanyakan: {why}",
        ],
        UiLanguage::Turkish => [
            "{system} içindeki {program} root yetkisi istiyor:\n{command}",
            "{system} içindeki {user} kullanıcısının parolasını girin.",
            "Sorulamadı: {why}",
        ],
    }
}

fn text(request: &Request, way: Way, system: &str, language: UiLanguage) -> String {
    let [asks, password, _] = words(language);
    let program = match request.program.as_str() {
        "" => "?".to_owned(),
        program => plain(program),
    };
    let (command, user) = (plain(&request.command), plain(&request.user));
    let values = [
        ("program", &*program),
        ("system", system),
        ("command", &*command),
        ("user", &*user),
    ];
    let asks = fill(asks, &values);
    match way {
        Way::Password => format!("{asks}\n\n{}", fill(password, &values)),
        _ => asks,
    }
}

/// Why nothing could be asked, for the user.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn not_asked(language: UiLanguage, why: &str) -> String {
    fill(words(language)[2], &[("why", why)])
}

/// A text of the guest's in one line that reads as it is written: without what ends a line or turns the
/// direction of what follows.
fn plain(text: &str) -> String {
    const MOST: usize = 200;
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let mut plain: String = (text.chars().take(MOST))
        .map(|c| if odd(c) { '\u{fffd}' } else { c })
        .collect();
    if text.chars().nth(MOST).is_some() {
        plain.push('…');
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn request(by: By) -> Request {
        Request {
            by,
            user: "ana".into(),
            is_own: true,
            was_wrong: false,
            program: "/usr/sbin/gparted".into(),
            command: "/usr/sbin/gparted /dev/sda".into(),
            problem: String::new(),
        }
    }

    /// The answer, and the windows that were shown for it.
    fn shown(
        request: &Request,
        ways: &[Way],
        says: impl Fn(Way) -> Result<Said, String>,
    ) -> (Result<Answer, String>, Vec<Way>) {
        let asked = RefCell::new(Vec::new());
        let ask = |question: &Question| {
            asked.borrow_mut().push(question.way);
            says(question.way)
        };
        let answer = decide(request, ways, "Ubuntu", UiLanguage::English, &ask);
        (answer, asked.into_inner())
    }

    fn is(answer: &Result<Answer, String>, wanted: &Answer) -> bool {
        answer.as_ref().is_ok_and(|answer| answer == wanted)
    }

    const BOTH: [Way; 2] = [Way::Hello, Way::Uac];

    #[test]
    fn l_fr29_without_a_choice_the_distributions_password_counts() {
        let typed = |_| Ok(Said::Typed("secret".into()));
        let (answer, windows) = shown(&request(By::Polkit), &[], typed);
        assert!(is(&answer, &Answer::Password("secret".into())));
        assert_eq!(windows, [Way::Password]);
        // `sudo` has a terminal, and asks there.
        let (answer, windows) = shown(&request(By::Sudo), &[], typed);
        assert!(is(&answer, &Answer::Own) && windows.is_empty());
        let (answer, _) = shown(&request(By::Polkit), &[], |_| Ok(Said::No));
        assert!(is(&answer, &Answer::Refused));
        // Nobody can be asked: that is said, and is no refusal.
        assert!(
            shown(&request(By::Polkit), &[], |_| Err("no window".into()))
                .0
                .is_err()
        );
    }

    #[test]
    fn l_fr29_a_consent_counts_and_without_one_the_password_does() {
        for by in [By::Sudo, By::Polkit] {
            let (answer, windows) = shown(&request(by), &BOTH, |_| Ok(Said::Yes));
            assert!(is(&answer, &Answer::Approved));
            assert_eq!(windows, [Way::Hello]);
        }
        let no_hello = |way| match way {
            Way::Hello => Err("it is not set up".to_owned()),
            _ => Ok(Said::Yes),
        };
        let (answer, windows) = shown(&request(By::Sudo), &BOTH, no_hello);
        assert!(is(&answer, &Answer::Approved));
        assert_eq!(windows, BOTH);
        // Who says no to one is not asked by the other.
        let no = |way| match way {
            Way::Password => Ok(Said::Typed("secret".into())),
            _ => Ok(Said::No),
        };
        let (answer, windows) = shown(&request(By::Polkit), &BOTH, no);
        assert!(is(&answer, &Answer::Password("secret".into())));
        assert_eq!(windows, [Way::Hello, Way::Password]);
        assert!(is(&shown(&request(By::Sudo), &BOTH, no).0, &Answer::Own));
    }

    #[test]
    fn l_fr29_why_a_program_does_not_get_the_rights_is_said() {
        let failed = Request {
            problem: "nothing checks a password".into(),
            ..request(By::Polkit)
        };
        let said = RefCell::new(String::new());
        let ask = |question: &Question| {
            assert_eq!(question.way, Way::Tell);
            said.replace(question.text.clone());
            Ok(Said::No)
        };
        let answer = decide(&failed, &BOTH, "Ubuntu", UiLanguage::English, &ask);
        assert!(is(&answer, &Answer::Refused));
        let said = said.into_inner();
        assert!(said.contains("gparted") && said.contains("nothing checks a password"));
    }

    #[test]
    fn l_fr29_the_consent_is_for_ones_own_user_alone_and_not_after_a_wrong_password() {
        let root = Request {
            user: "root".into(),
            is_own: false,
            ..request(By::Polkit)
        };
        let again = Request {
            was_wrong: true,
            ..request(By::Polkit)
        };
        for request in [root, again] {
            let (_, windows) = shown(&request, &BOTH, |_| Ok(Said::Typed(String::new())));
            assert_eq!(windows, [Way::Password]);
        }
    }

    #[test]
    fn l_fr29_a_window_says_who_asks_for_what_and_no_text_of_the_guests_hides_it() {
        let asked = Request {
            command: format!("a\nb\u{202e}c{}", "x".repeat(300)),
            ..request(By::Polkit)
        };
        for language in LANGUAGES {
            let text = text(&asked, Way::Password, "Ubuntu 26.04", language);
            for part in [
                "Ubuntu 26.04",
                "/usr/sbin/gparted",
                "ana",
                "a\u{fffd}b\u{fffd}c",
                "…",
            ] {
                assert!(text.contains(part), "{language:?} lacks {part}: {text}");
            }
            assert!(!text.contains(['{', '}']), "{text}");
            assert!(not_asked(language, "because").contains("because"));
        }
    }

    const LANGUAGES: [UiLanguage; 14] = [
        UiLanguage::English,
        UiLanguage::Korean,
        UiLanguage::Japanese,
        UiLanguage::ChineseSimplified,
        UiLanguage::ChineseTraditional,
        UiLanguage::Spanish,
        UiLanguage::French,
        UiLanguage::German,
        UiLanguage::PortugueseBrazil,
        UiLanguage::Russian,
        UiLanguage::Italian,
        UiLanguage::Vietnamese,
        UiLanguage::Indonesian,
        UiLanguage::Turkish,
    ];
}
