//! A script a package brings, run by the system's own host of scripts. It speaks of the product as
//! `Session`, which is an object the system's library makes for a script.

use std::path::Path;

use windows_sys::Win32::System::ApplicationInstallationAndServicing::INSTALLSTATE;

use crate::msi::Result;

/// What a script is told of the product.
pub struct Product<'a> {
    pub package: &'a str,
    pub costed: bool,
    pub level: &'a str,
    pub chosen: &'a [(String, INSTALLSTATE)],
    pub properties: &'a [(String, String)],
}

/// A text as the scripts' language writes it.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for letter in text.chars() {
        match letter {
            '"' => out.push_str("\"\""),
            letter if letter.is_control() || letter as u32 > 0xFFFF => {
                let mut units = [0; 2];
                for unit in letter.encode_utf16(&mut units) {
                    out.push_str(&format!("\" & ChrW({}) & \"", *unit as i16));
                }
            }
            letter => out.push(letter),
        }
    }
    out.push('"');
    out
}

/// The file the system's host runs: what goes before the script in `file`, the script, and what goes
/// after it. The result of `function` and the properties are in `answer` in the end.
pub fn whole(product: &Product, file: &Path, function: &str, answer: &Path) -> String {
    let path = |path: &Path| path.to_string_lossy().into_owned();
    let mut before = format!(
        "Dim Installer, Session\n\
         Set Installer = CreateObject(\"WindowsInstaller.Installer\")\n\
         Installer.UILevel = 2\n\
         Set Session = Installer.OpenPackage({}, 1)\n",
        quoted(product.package)
    );
    let tell = |before: &mut String| {
        for (name, value) in product.properties {
            let (name, value) = (quoted(name), quoted(value));
            before.push_str(&format!(
                "If Session.Property({name}) <> {value} Then Session.Property({name}) = {value}\n"
            ));
        }
    };
    // The library keeps some properties to itself, which is no mistake of the script's.
    before.push_str("On Error Resume Next\n");
    tell(&mut before);
    if product.costed {
        for action in ["CostInitialize", "FileCost", "CostFinalize"] {
            before.push_str(&format!("Session.DoAction {}\n", quoted(action)));
        }
        let level: u32 = product.level.parse().unwrap_or(1);
        before.push_str(&format!("Session.SetInstallLevel {level}\n"));
        for (feature, state) in product.chosen {
            let feature = quoted(feature);
            before.push_str(&format!(
                "Session.FeatureRequestState({feature}) = {state}\n"
            ));
        }
        tell(&mut before);
    }
    before.push_str("On Error Goto 0\n");

    let call = if function.is_empty() {
        String::new()
    } else {
        format!("Result = {function}()\n")
    };
    let after = format!(
        "Dim Result, Answer, View, One\n\
         {call}\
         Set Answer = CreateObject(\"Scripting.FileSystemObject\").CreateTextFile({})\n\
         If IsEmpty(Result) Then Result = 0\n\
         Answer.WriteLine CLng(Result)\n\
         Set View = Session.Database.OpenView(\"SELECT `Property`,`Value` FROM `_Property`\")\n\
         View.Execute\n\
         Do\n\
         Set One = View.Fetch\n\
         If One Is Nothing Then Exit Do\n\
         Answer.WriteLine Escape(One.StringData(1)) & \"=\" & Escape(One.StringData(2))\n\
         Loop\n\
         Answer.WriteLine \"done\"\n\
         Answer.Close\n",
        quoted(&path(answer))
    );
    let is_java = file.extension().is_some_and(|ending| ending == "js");
    let language = if is_java { "JScript" } else { "VBScript" };
    let script = path(file).replace('&', "&amp;").replace('"', "&quot;");
    // No text here holds the end of such a part, which would be written in two.
    let part = |text: &str| text.replace("]]>", "]]\" & \">");
    format!(
        "<?xml version=\"1.0\"?>\n<job>\n\
         <script language=\"VBScript\"><![CDATA[\n{}]]></script>\n\
         <script language=\"{language}\" src=\"{script}\"/>\n\
         <script language=\"VBScript\"><![CDATA[\n{}]]></script>\n\
         </job>\n",
        part(&before),
        part(&after)
    )
}

/// Writes a script so that its host reads every letter as it is.
pub fn write(file: &Path, text: &str) -> Result<()> {
    let bytes: Vec<u8> = std::iter::once(0xFEFF)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(file, bytes).map_err(|why| format!("writing {}: {why}", file.display()))
}

/// What a script answered: what it ended with, as a function of a library would have, and the
/// properties. `None` when it did not come to its end.
pub fn read(answer: &Path) -> Option<(u32, Vec<(String, String)>)> {
    parse(&std::fs::read_to_string(answer).ok()?)
}

fn parse(text: &str) -> Option<(u32, Vec<(String, String)>)> {
    let mut lines = text.lines();
    let code = match lines.next()?.trim().parse::<i32>().ok()? {
        // Nothing, and "done".
        0 | 1 => 0,
        // The user ended it.
        2 => 1602,
        // Nothing more is to do.
        5 => 259,
        _ => 1603,
    };
    let mut properties = Vec::new();
    for line in lines {
        if line == "done" {
            return Some((code, properties));
        }
        let (name, value) = line.split_once('=')?;
        properties.push((unescaped(name)?, unescaped(value)?));
    }
    None
}

/// The text of the scripts' `Escape`: `%` and two digits, or `%u` and four, for a letter.
fn unescaped(text: &str) -> Option<String> {
    let mut units = Vec::new();
    let mut parts = text.split('%');
    units.extend(parts.next()?.encode_utf16());
    for part in parts {
        let (digits, rest) = match part.strip_prefix('u') {
            Some(part) => part.split_at_checked(4)?,
            None => part.split_at_checked(2)?,
        };
        units.push(u16::from_str_radix(digits, 16).ok()?);
        units.extend(rest.encode_utf16());
    }
    Some(String::from_utf16_lossy(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_a_script_reads_a_text_as_it_is() {
        assert_eq!(quoted(r#"C:\"App""#), r#""C:\""App""""#);
        assert_eq!(quoted("a\nb"), r#""a" & ChrW(10) & "b""#);
        assert_eq!(quoted("앱"), "\"앱\"");
    }

    #[test]
    fn w_fr11_what_a_script_answers_is_read() {
        let answer = "1\nINSTALLDIR=C%3A%5CApp%5C\nNAME=%uC571\nEMPTY=\ndone\n";
        let known = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let expected = vec![
            known("INSTALLDIR", r"C:\App\"),
            known("NAME", "앱"),
            known("EMPTY", ""),
        ];
        assert_eq!(parse(answer), Some((0, expected)));
        assert_eq!(parse("3\ndone\n"), Some((1603, Vec::new())));
        assert_eq!(parse("1\nA=1\n"), None);
    }

    #[test]
    fn w_fr11_a_script_is_run_between_what_it_is_told_and_what_it_answers() {
        let product = Product {
            package: r"C:\App.msi",
            costed: true,
            level: "3",
            chosen: &[("Main".into(), 3)],
            properties: &[("A".into(), "]]>".into())],
        };
        let whole = whole(&product, Path::new(r"C:\1&2.js"), "Run", Path::new(r"C:\a"));
        assert_eq!(whole.matches("]]>").count(), 2);
        let places = [
            "OpenPackage(\"C:\\App.msi\", 1)",
            "SetInstallLevel 3",
            "language=\"JScript\" src=\"C:\\1&amp;2.js\"",
            "Result = Run()",
        ]
        .map(|part| whole.find(part).unwrap());
        assert!(places.is_sorted());
    }
}
