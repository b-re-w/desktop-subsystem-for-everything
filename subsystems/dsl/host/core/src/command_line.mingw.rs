//! Windows: a program is given its line as it was typed, and what is after `--` goes on as it is.

use windows_sys::Win32::System::Environment::GetCommandLineW;

pub fn line(_command: &[&str]) -> String {
    // SAFETY: it gives this process's own line, which ends with a zero and stays as it is.
    let line = unsafe {
        let line = GetCommandLineW();
        let length = (0..).take_while(|at| *line.add(*at) != 0).count();
        std::slice::from_raw_parts(line, length)
    };
    after_dashes(&String::from_utf16_lossy(line)).to_owned()
}

/// What follows the word `--`. A blank in quotes ends no word.
fn after_dashes(line: &str) -> &str {
    let (mut start, mut in_quotes) = (0, false);
    for (at, c) in line.char_indices() {
        match c {
            '"' => in_quotes = !in_quotes,
            ' ' | '\t' if !in_quotes => {
                if &line[start..at] == "--" {
                    return line[at..].trim();
                }
                start = at + 1;
            }
            _ => {}
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::after_dashes;

    #[test]
    fn l_fr6_the_command_goes_on_as_it_was_typed() {
        let typed = |line| after_dashes(line).to_owned();
        assert_eq!(typed("dsl shell -- uname -r"), "uname -r");
        assert_eq!(
            typed(r#""C:\a -- b\dsl.exe" --state "D:\x y" shell --  sh -c "exit 7" "#),
            r#"sh -c "exit 7""#
        );
        assert_eq!(typed("dsl shell -- ls -- $HOME"), "ls -- $HOME");
        assert_eq!(typed("dsl shell"), "");
    }
}
