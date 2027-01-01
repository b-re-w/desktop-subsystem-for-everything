//! What is asked of the host's user when a program of a distribution wants root's rights (`AskRoot`), and what
//! they said (`RootTold`).

/// Who asks for the rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Sudo,
    Polkit,
}

/// A request, as the host's user is shown it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub by: By,
    /// Whose password the distribution takes, and whether that is the user whose apps the host opens.
    pub user: String,
    pub is_own: bool,
    /// The password before this one was wrong.
    pub was_wrong: bool,
    /// The program's file, and what is to be run or done.
    pub program: String,
    pub command: String,
    /// Why it cannot be allowed, which the user is told. Empty when they are asked.
    pub problem: String,
}

/// No part may end another.
const BETWEEN: char = '\0';
/// The most letters of a part.
const LONGEST: usize = 400;

impl Request {
    pub fn text(&self) -> String {
        let by = match self.by {
            By::Sudo => "sudo",
            By::Polkit => "polkit",
        };
        let yes = |is: bool| if is { "1" } else { "0" };
        // Nobody reads more of it in a window.
        let own = [&self.user, &self.program, &self.command, &self.problem].map(|part| {
            let part = part.chars().take(LONGEST);
            part.map(|c| if c == BETWEEN { ' ' } else { c })
                .collect::<String>()
        });
        let [user, program, command, problem] = &own;
        [
            by,
            yes(self.is_own),
            yes(self.was_wrong),
            user,
            program,
            command,
            problem,
        ]
        .join(&BETWEEN.to_string())
    }

    pub fn read(text: &str) -> Option<Request> {
        let parts: Vec<&str> = text.split(BETWEEN).collect();
        let [by, is_own, was_wrong, user, program, command, problem] = parts[..] else {
            return None;
        };
        Some(Request {
            by: match by {
                "sudo" => By::Sudo,
                "polkit" => By::Polkit,
                _ => return None,
            },
            user: user.to_owned(),
            is_own: is_own == "1",
            was_wrong: was_wrong == "1",
            program: program.to_owned(),
            command: command.to_owned(),
            problem: problem.to_owned(),
        })
    }
}

/// What the host's user said. Why nobody could be asked is the error beside it.
#[derive(PartialEq, Eq)]
pub enum Answer {
    Approved,
    Refused,
    /// The distribution is to ask in its own way: no consent counts in place of its password.
    Own,
    Password(String),
}

impl Answer {
    pub fn text(&self) -> String {
        match self {
            Answer::Approved => "y".to_owned(),
            Answer::Refused => "n".to_owned(),
            Answer::Own => "o".to_owned(),
            Answer::Password(password) => format!("p{password}"),
        }
    }

    pub fn read(text: &str) -> Result<Answer, String> {
        match text.split_at_checked(1) {
            Some(("y", "")) => Ok(Answer::Approved),
            Some(("n", "")) => Ok(Answer::Refused),
            Some(("o", "")) => Ok(Answer::Own),
            Some(("p", password)) => Ok(Answer::Password(password.to_owned())),
            _ => Err("the host's answer is not one".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr29_a_request_reaches_the_host_as_it_was_and_no_part_ends_another() {
        let asked = Request {
            by: By::Polkit,
            user: "ana".into(),
            is_own: true,
            was_wrong: false,
            program: "/usr/sbin/gparted".into(),
            command: "/usr/sbin/gparted a\0root".into(),
            problem: String::new(),
        };
        let read = Request::read(&asked.text()).unwrap();
        assert_eq!(read.command, "/usr/sbin/gparted a root");
        assert_eq!((read.user, read.is_own), ("ana".to_owned(), true));
        assert_eq!(Request::read("sudo"), None);
        assert!(Answer::read("p").is_ok_and(|it| it == Answer::Password(String::new())));
        assert!(
            Answer::read("pé").is_ok() && Answer::read("").is_err() && Answer::read("yes").is_err()
        );
    }
}
