//! How long names take in a distribution, beside how long the same kind of names take on the host.

use std::net::ToSocketAddrs;
use std::time::{Duration, Instant};

use crate::Shell;

/// How many names each side asks for.
const NAMES: usize = 12;

/// What the way through the guest may add to what the host itself takes for a name.
const MORE: Duration = Duration::from_secs(2);

/// Asks for both families of a name at once, as a program's resolver does, each over a socket of its own,
/// and says how long each answer took. The first server of the distribution's is asked.
const ASK: &str = r#"
import select, socket, struct, sys, time
server = next(line.split()[1] for line in open("/etc/resolv.conf") if line.startswith("nameserver"))
family = socket.AF_INET6 if ":" in server else socket.AF_INET
print("the server is", server, file=sys.stderr)
for name in sys.argv[1:]:
    labels = b"".join(bytes([len(it)]) + it.encode() for it in name.split("."))
    asked, begin = {}, time.monotonic()
    for number, kind in enumerate((1, 28), 1):
        one = socket.socket(family, socket.SOCK_DGRAM)
        one.connect((server, 53))
        one.send(struct.pack(">6H", number, 0x100, 1, 0, 0, 0) + labels + struct.pack(">BHH", 0, kind, 1))
        asked[one] = kind
    end = begin + 30
    while asked and time.monotonic() < end:
        for one in select.select(list(asked), [], [], max(0, end - time.monotonic()))[0]:
            answer = one.recv(4096)
            print(name, "A" if asked.pop(one) == 1 else "AAAA", time.monotonic() - begin,
                  "code", answer[3] & 15)
    for kind in asked.values():
        print(name, "A" if kind == 1 else "AAAA", 30, "no answer")
"#;

/// Names that nobody has asked for yet, so that no answer is one that was kept.
fn fresh(whose: &str) -> Vec<String> {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let name = |at| format!("{whose}-{now:x}-{at}.ubuntu.com");
    (0..NAMES).map(name).collect()
}

/// The host is asked before the guest and after it, so a time when its servers are slow shows on both
/// sides.
pub fn the_guest_waits_no_longer_for_names_than_the_host(shell: &Shell) {
    let host = |names: Vec<String>| {
        let took = names.into_iter().map(|name| {
            let begin = Instant::now();
            // Nobody has the name. What it takes to hear that is what counts. The dot ends it, so
            // no other name is asked for in its place.
            let _ = (format!("{name}."), 0).to_socket_addrs();
            let took = begin.elapsed();
            println!("the host: {name} {took:?}");
            took
        });
        took.max().unwrap()
    };
    let before = host(fresh("before"));
    let names = fresh("guest");
    let mut words = vec!["python3", "-c", ASK];
    words.extend(names.iter().map(String::as_str));
    let said = shell.must(&words);
    let after = host(fresh("after"));

    let took = said.lines().map(|line| {
        let seconds = line.split(' ').nth(2).unwrap().parse().unwrap();
        Duration::from_secs_f64(seconds)
    });
    let took: Vec<Duration> = took.collect();
    assert_eq!(took.len(), 2 * NAMES, "{said}");
    let (guest, host) = (took.into_iter().max().unwrap(), before.max(after));
    println!("the slowest name took {guest:?} in the guest and {host:?} on the host");
    assert!(
        guest <= host + MORE,
        "a name took {guest:?} in the guest and {host:?} at most on the host:\n{said}"
    );
}
