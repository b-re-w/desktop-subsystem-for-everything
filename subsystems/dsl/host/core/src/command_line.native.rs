//! Linux and macOS: the user's shell already read the line and gave this program its words, so
//! the guest's shell is made to read the same words again.

pub fn line(command: &[&str]) -> String {
    let words: Vec<String> = command.iter().map(|word| quoted(word)).collect();
    words.join(" ")
}

fn quoted(word: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c);
    if !word.is_empty() && word.chars().all(is_plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::line;

    #[test]
    fn l_fr6_the_guests_shell_reads_the_words_the_hosts_shell_gave() {
        assert_eq!(line(&["ls", "-l", "/tmp"]), "ls -l /tmp");
        assert_eq!(line(&["sh", "-c", "exit 7"]), "sh -c 'exit 7'");
        let words = ["printf", "%s|", "it's", "$HOME", "", "a  b", "*"];
        let said = std::process::Command::new("sh")
            .args(["-c", &line(&words)])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&said.stdout), "it's|$HOME||a  b|*|");
    }
}
