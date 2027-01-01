//! DSG's service, which `dsg` starts: `dsg-hostd --state <folder> --tell <place>`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

use dsg_host_core::{service, starting};

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let ["--state", state, "--tell", place] = words[..] else {
        eprintln!("dsg-hostd: this is started by dsg");
        return ExitCode::FAILURE;
    };
    let own = match std::env::current_exe() {
        Ok(own) => own,
        Err(why) => {
            starting::tell(
                place,
                Err(&format!("DSG's service cannot find itself: {why}")),
            );
            return ExitCode::FAILURE;
        }
    };
    let folder = own.parent().map(PathBuf::from).unwrap_or_default();
    match service::run(state.as_ref(), &folder, |how| starting::tell(place, how)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("dsg-hostd: {why}");
            ExitCode::FAILURE
        }
    }
}
