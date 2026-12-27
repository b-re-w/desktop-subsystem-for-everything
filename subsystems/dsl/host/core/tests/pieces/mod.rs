//! A distribution whose system comes from its publisher a piece at a time.

use super::*;
use dsl_host_core::disk_use;
use dsl_host_core::kernel::SYSTEM_FILE;
use dsl_host_core::system_pieces::{list_name, List};
use dsx_files::pieces::Pieces;

/// A new state with the distribution from its publisher's server, installed as `how` says.
fn fetched(name: &str, how: Option<&str>) -> Shell {
    let programs = given("DSL_TEST_PROGRAMS");
    let id = std::env::var("DSL_TEST_DISTRIBUTION").expect("DSL_TEST_DISTRIBUTION is not set");
    let state = std::env::var_os("DSL_TEST_STATE")
        .map_or_else(|| env!("CARGO_TARGET_TMPDIR").into(), PathBuf::from)
        .join(name);
    let _ = std::fs::remove_dir_all(&state);
    let mut install = program(&programs, "dsl");
    if let Some(how) = how {
        install.env("DSL_SYSTEM_IN_PIECES", how);
    }
    let installed = install
        .arg("--state")
        .arg(&state)
        .args(["install", &id])
        .status()
        .unwrap();
    assert!(installed.success());
    Shell {
        programs,
        state,
        id,
    }
}

/// The time from the command that installs it to the end of its first program, and that of the install
/// alone.
fn first_use(name: &str, how: Option<&str>) -> (Shell, Duration, Duration) {
    let begin = Instant::now();
    let shell = fetched(name, how);
    let installed = begin.elapsed();
    shell.must(&["true"]);
    (shell, begin.elapsed(), installed)
}

fn taken(shell: &Shell) -> u64 {
    disk_use::taken(&layout::distribution(&shell.state, &shell.id)).unwrap() >> 20
}

/// The list is given without what a first start reads. This finds that out, and leaves it in the list, as
/// a release has it. Then a first use of it is compared with one of the whole image, both from the
/// publisher's server.
#[test]
#[ignore = "needs DSL's kernel and the list of a distribution's pieces"]
fn x_fr36_a_distribution_in_pieces_is_first_used_no_later_than_a_whole_one() {
    let shell = fetched("pieces-0", Some("record"));
    shell.must(&["true"]);
    shell.power_off();
    let path = shell.programs.join(list_name(&shell.id));
    let mut list = List::read(&std::fs::read(&path).unwrap()).unwrap();
    let system = layout::system(&shell.state, &shell.id).join(SYSTEM_FILE);
    let here = Pieces::open(&system, &list.sums.sum()).unwrap().here();
    list.first = (0..list.sums.count())
        .filter(|&piece| here.has(piece))
        .collect();
    std::fs::write(&path, list.bytes()).unwrap();
    println!(
        "a first start reads {} of {} pieces",
        list.first.len(),
        list.sums.count()
    );
    let state = shell.state.clone();
    drop(shell);
    std::fs::remove_dir_all(state).unwrap();

    let (whole, whole_took, whole_installed) = first_use("pieces-whole", None);
    println!(
        "whole: {whole_took:?}, of it the install {whole_installed:?}; {} MiB",
        taken(&whole)
    );
    let release = whole.must(&["cat", "/etc/os-release"]);
    let packages = whole.must(&["dpkg-query", "--show"]);
    let state = whole.state.clone();
    drop(whole);
    std::fs::remove_dir_all(state).unwrap();

    let (shell, took, installed) = first_use("pieces-1", Some("1"));
    println!(
        "in pieces: {took:?}, of it the install {installed:?}; {} MiB",
        taken(&shell)
    );
    assert_eq!(shell.must(&["cat", "/etc/os-release"]), release);
    assert_eq!(shell.must(&["dpkg-query", "--show"]), packages);
    // A program that no start reads comes now, and is there the next time, also after a new start.
    let mut times = Vec::new();
    for turn in 0..3 {
        if turn == 2 {
            shell.power_off();
            shell.must(&["true"]);
        }
        let begin = Instant::now();
        let done = shell.feed(
            &["sh"],
            "python3 -c 'import json; print(json.dumps([6, 7]))'",
        );
        assert_eq!(String::from_utf8_lossy(&done.stdout).trim(), "[6, 7]");
        times.push(begin.elapsed());
    }
    println!("python3 took {times:?}; {} MiB", taken(&shell));
    let state = shell.state.clone();
    drop(shell);
    std::fs::remove_dir_all(state).unwrap();
    assert!(took <= whole_took, "{took:?} after {whole_took:?}");
}
