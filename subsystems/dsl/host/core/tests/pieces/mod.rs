//! A distribution whose system comes from its publisher a piece at a time.

use super::*;
use dsl_host_core::disk_use;
use dsl_host_core::kernel::SYSTEM_FILE;
use dsl_host_core::system_pieces::{list_name, List};
use dsx_files::features::Features;
use dsx_files::pieces::{Here, Pieces, PIECE};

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

/// What a user does first: a shell looks around, and a program of a package comes that no start reads.
fn look_and_run(shell: &Shell) {
    let done = shell.feed(&["sh"], "ls -l /usr/bin | wc -l; grep -c . /etc/passwd");
    assert!(done.status.success());
    python(shell);
}

fn python(shell: &Shell) -> Duration {
    let begin = Instant::now();
    let done = shell.feed(
        &["sh"],
        "python3 -c 'import json; print(json.dumps([6, 7]))'",
    );
    assert_eq!(String::from_utf8_lossy(&done.stdout).trim(), "[6, 7]");
    begin.elapsed()
}

fn system(shell: &Shell) -> PathBuf {
    layout::system(&shell.state, &shell.id)
}

/// The list, and the pieces that are there. Nothing brings any meanwhile: the distribution is off.
fn pieces_of(shell: &Shell) -> (List, Pieces) {
    let path = shell.programs.join(list_name(&shell.id));
    let list = List::read(&std::fs::read(path).unwrap()).unwrap();
    let pieces = Pieces::open(&system(shell).join(SYSTEM_FILE), &list.sums.sum()).unwrap();
    (list, pieces)
}

fn mib(pieces: u64) -> u64 {
    (pieces * PIECE) >> 20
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
    let (mut list, pieces) = pieces_of(&shell);
    let here = pieces.here();
    list.first = (0..list.sums.count())
        .filter(|&piece| here.has(piece))
        .collect();
    drop(pieces);
    std::fs::write(shell.programs.join(list_name(&shell.id)), list.bytes()).unwrap();
    println!(
        "a first start reads {} MiB of {} MiB",
        mib(list.first.len() as u64),
        mib(list.sums.count())
    );
    // Each piece came by itself here, so what is there now is what was read.
    look_and_run(&shell);
    shell.power_off();
    let read = pieces_of(&shell).1.here();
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
    look_and_run(&shell);
    let again = python(&shell);
    shell.power_off();
    let (list, pieces) = pieces_of(&shell);
    let came = pieces.here();
    println!(
        "a shell and python3 read {} MiB, and {} MiB came; the distribution takes {} MiB",
        mib(read.count()),
        mib(came.count()),
        taken(&shell)
    );
    let all = Features::open(list.features.clone()).unwrap();
    let all = (0..all.count()).map(|number| all.get(number).unwrap());
    let mut came_by_feature: Vec<_> = all
        .map(|one| {
            let count = |here: &Here| one.pieces.clone().filter(|&it| here.has(it)).count();
            (count(&came), count(&read), one.name)
        })
        .collect();
    came_by_feature.sort();
    for (came, read, name) in came_by_feature.iter().rev().take(20) {
        println!("  {name}: {came} pieces came, {read} were read");
    }
    // They came by themselves: only what a start needs is kept.
    let kept = pieces.kept();
    let python3 = came_by_feature
        .iter()
        .find(|one| one.2 == "python3-minimal");
    assert!(python3.is_some_and(|one| one.0 > 0), "{python3:?}");
    let first: Vec<u64> = (0..list.sums.count()).filter(|&it| kept.has(it)).collect();
    assert_eq!(first, list.first);
    drop(pieces);
    println!(
        "python3 took {again:?} the second time, {:?} after a start",
        python(&shell)
    );
    let state = shell.state.clone();
    drop(shell);
    std::fs::remove_dir_all(state).unwrap();
    assert!(took <= whole_took, "{took:?} after {whole_took:?}");
}

/// Which pieces of a package are kept, of how many.
fn kept(shell: &Shell, package: &str) -> (u64, u64) {
    let (list, pieces) = pieces_of(shell);
    let all = Features::open(list.features.clone()).unwrap();
    let mut all = (0..all.count()).map(|number| all.get(number).unwrap());
    let own = all.find(|one| one.name == package).unwrap().pieces;
    let kept = pieces.kept();
    let count = own.clone().filter(|&piece| kept.has(piece)).count();
    (count as u64, own.end - own.start)
}

/// After the test above, whose list this one needs.
#[test]
#[ignore = "needs DSL's kernel and the recorded list of a distribution's pieces"]
fn x_fr38_what_the_user_installs_is_kept_with_what_it_needs() {
    let shell = fetched("pieces-kept", Some("1"));
    shell.is_roots();
    shell.update();
    let quiet = ["-y", "-o", "Acquire::Retries=3"];
    let install = |package| {
        let command = [&["apt-get", "install"][..], &quiet, &[package]].concat();
        shell.must(&command)
    };
    // Each is there already, and is of no start: the user names one of them.
    let named = "bc";
    let nobodys = "ed";
    install(named);
    shell.power_off();
    let (is_kept, all) = kept(&shell, named);
    assert!(all > 0 && is_kept == all, "{is_kept} of {all}");
    assert_eq!(kept(&shell, nobodys).0, 0);
    let state = shell.state.clone();
    drop(shell);
    std::fs::remove_dir_all(state).unwrap();
}
