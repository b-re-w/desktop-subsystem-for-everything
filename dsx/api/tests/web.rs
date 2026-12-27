//! What an address holds, read from a small server on this computer.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dsx_api::update::download::Fetch;
use dsx_api::web::{Policy, Remote, Web};
use dsx_files::bytes::Bytes;

/// A server's answer: its status with any fields, and its body.
type Answer = (&'static str, Vec<u8>);

/// Gives each of `answers` to one request, and returns the heads of the requests it got.
fn serve(answers: Vec<Answer>) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let answered = answers.into_iter().map(|(status, body)| {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let length = if status.contains("Content-Length") {
                String::new()
            } else {
                format!("Content-Length: {}\r\n", body.len())
            };
            let head = format!("HTTP/1.1 {status}\r\n{length}Connection: close\r\n\r\n");
            // A reader that has enough goes away.
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
            String::from_utf8_lossy(&request).into_owned()
        });
        answered.collect()
    });
    (format!("http://{address}"), server)
}

fn web() -> Web {
    Web::new("DSX/1.2")
}

fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("web {name} {}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// What a passkey check reads by, over plain HTTP so that the server here can answer it.
fn document(limit: u64) -> Policy {
    Policy {
        https_only: false,
        ..Policy::document(limit)
    }
}

#[test]
fn fr14_an_image_file_is_downloaded_whole() {
    let body: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    let (base, server) = serve(vec![("200 OK", body.clone())]);
    let mut out = Vec::new();
    let written = web()
        .fetch(&format!("{base}/16.0.2/system.vhdx?x=1"), &mut out)
        .unwrap();
    assert_eq!(written, body.len() as u64);
    assert!(out == body, "the download arrived changed");
    let request = &server.join().unwrap()[0];
    assert!(request.starts_with("GET /16.0.2/system.vhdx?x=1 HTTP/1.1\r\n"));
    assert!(request.contains("User-Agent: DSX/1.2\r\n"), "{request}");
}

#[test]
fn fr43_a_server_is_told_the_browser_the_caller_names() {
    let (base, server) = serve(vec![("200 OK", b"app".to_vec())]);
    web()
        .fetch_as(&base, Some("Some Browser"), &mut Vec::new())
        .unwrap();
    let request = &server.join().unwrap()[0];
    assert!(
        request.contains("User-Agent: Some Browser\r\n"),
        "{request}"
    );
}

#[test]
fn fr14_a_missing_file_is_an_error_naming_the_status() {
    let (base, server) = serve(vec![("404 Not Found", b"no".to_vec())]);
    let mut out = Vec::new();
    let error = web()
        .fetch(&format!("{base}/nothing"), &mut out)
        .unwrap_err();
    assert!(error.contains("HTTP 404"), "{error}");
    assert!(out.is_empty(), "the page of an error is no download");
    server.join().unwrap();
}

#[test]
fn fr14_a_download_goes_where_the_server_sends_on_to() {
    let (base, server) = serve(vec![
        ("302 Found\r\nLocation: /mirror/file", b"moved".to_vec()),
        ("200 OK", b"from the mirror".to_vec()),
    ]);
    let mut out = Vec::new();
    web().fetch(&format!("{base}/file"), &mut out).unwrap();
    assert_eq!(out, b"from the mirror");
    assert!(server.join().unwrap()[1].starts_with("GET /mirror/file "));
}

#[test]
fn fr14_a_server_that_is_busy_is_asked_again() {
    let (base, server) = serve(vec![
        ("503 Service Unavailable", Vec::new()),
        ("200 OK", b"now".to_vec()),
    ]);
    let mut out = Vec::new();
    web().fetch(&base, &mut out).unwrap();
    assert_eq!(out, b"now");
    server.join().unwrap();
}

#[test]
fn fr15_a_mirror_on_a_drive_is_read_as_a_file() {
    let file = folder("mirror").join("program.json");
    std::fs::write(&file, b"{}").unwrap();
    let path = file.to_str().unwrap();
    for named in [path.to_owned(), format!("file://{path}")] {
        let mut body = Vec::new();
        web().fetch(&named, &mut body).unwrap();
        assert_eq!(body, b"{}");
    }
}

#[test]
fn fr36_a_passkey_check_does_not_follow_a_redirect() {
    let (base, server) = serve(vec![(
        "302 Found\r\nLocation: http://127.0.0.1:1/elsewhere",
        b"moved".to_vec(),
    )]);
    let address = format!("{base}/.well-known/assetlinks.json");
    let error = web()
        .get(&address, &document(1024), &mut Vec::new())
        .unwrap_err();
    assert!(error.contains("redirect"), "{error}");
    server.join().unwrap();
}

#[test]
fn fr36_a_passkey_check_stops_at_its_size_limit() {
    let (base, server) = serve(vec![("200 OK", vec![b'x'; 4096])]);
    let error = web()
        .get(&base, &document(1000), &mut Vec::new())
        .unwrap_err();
    assert!(error.contains("larger than 1000 bytes"), "{error}");
    let _ = server.join();

    let (base, server) = serve(vec![("200 OK", b"[]".to_vec())]);
    let mut body = Vec::new();
    web().get(&base, &document(1000), &mut body).unwrap();
    assert_eq!(body, b"[]");
    server.join().unwrap();
}

#[test]
fn fr36_a_passkey_check_does_not_wait_for_a_silent_site() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let policy = Policy {
        whole: Some(Duration::from_secs(1)),
        ..document(1000)
    };
    assert!(web().get(&base, &policy, &mut Vec::new()).is_err());
}

#[test]
fn fr14_a_download_that_was_cut_off_goes_on_where_it_ended() {
    let to = folder("resume").join("file");
    let _ = std::fs::remove_file(&to);
    let (base, server) = serve(vec![
        // Says ten bytes and sends four.
        ("200 OK\r\nContent-Length: 10", b"0123".to_vec()),
        ("206 Partial Content", b"456789".to_vec()),
    ]);
    let mut told = Vec::new();
    web()
        .resume(&base, &to, 10, &mut |have| told.push(have))
        .unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"0123456789");
    assert_eq!(told.last(), Some(&10));
    let requests = server.join().unwrap();
    assert!(!requests[0].contains("Range:"), "{}", requests[0]);
    assert!(
        requests[1].contains("Range: bytes=4-\r\n"),
        "{}",
        requests[1]
    );

    // One that is there is not asked for again: no server answers here any more.
    web().resume(&base, &to, 10, &mut |_| ()).unwrap();
}

#[test]
fn fr14_a_server_that_cannot_go_on_sends_all_of_it_again() {
    let to = folder("again").join("file");
    std::fs::write(&to, b"01").unwrap();
    let (base, server) = serve(vec![("200 OK", b"0123".to_vec())]);
    web().resume(&base, &to, 4, &mut |_| ()).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"0123");
    server.join().unwrap();

    // What is longer than the file is the beginning of something else, and a server that sends
    // more than was said is not listened to.
    std::fs::write(&to, b"something else").unwrap();
    let (base, server) = serve(vec![("200 OK", b"012345".to_vec())]);
    let error = web().resume(&base, &to, 4, &mut |_| ()).unwrap_err();
    assert!(error.contains("larger than 4 bytes"), "{error}");
    let _ = server.join();
}

/// Answers every request of each connection with the parts of `file` it asks for, and hangs up in the middle
/// of the answers whose numbers are in `cut`. Returns the parts asked for.
fn serve_parts(
    file: Vec<u8>,
    cut: &'static [usize],
    connections: usize,
) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut asked = Vec::new();
        for _ in 0..connections {
            let (mut stream, _) = listener.accept().unwrap();
            loop {
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                    request.push(byte[0]);
                }
                let request = String::from_utf8_lossy(&request).into_owned();
                let Some(range) = request.split("Range: bytes=").nth(1) else {
                    break;
                };
                let range = range.lines().next().unwrap().to_owned();
                let part = |range: &str| {
                    let (first, last) = range.split_once('-').unwrap();
                    let (first, last): (usize, usize) =
                        (first.parse().unwrap(), last.parse().unwrap());
                    let about = format!("Content-Range: bytes {range}/{}\r\n", file.len());
                    (about, &file[first..=last])
                };
                let (about, body) = if !range.contains(',') {
                    let (about, body) = part(&range);
                    (format!("206 Partial Content\r\n{about}"), body.to_vec())
                } else {
                    let mut body = Vec::new();
                    for one in range.split(',') {
                        let (about, bytes) = part(one);
                        body.extend(format!("\r\n--b0\r\n{about}\r\n").as_bytes());
                        body.extend(bytes);
                    }
                    body.extend(b"\r\n--b0--\r\n");
                    let kind = "Content-Type: multipart/byteranges; boundary=b0";
                    (format!("206 Partial Content\r\n{kind}\r\n"), body)
                };
                asked.push(range);
                let head = format!("HTTP/1.1 {about}Content-Length: {}\r\n\r\n", body.len());
                stream.write_all(head.as_bytes()).unwrap();
                if cut.contains(&asked.len()) {
                    stream.write_all(&body[..body.len() / 2]).unwrap();
                    break;
                }
                stream.write_all(&body).unwrap();
            }
        }
        asked
    });
    (format!("http://{address}/system"), server)
}

#[test]
fn x_fr36_parts_come_over_one_connection_and_each_as_it_comes() {
    let file: Vec<u8> = (0..300_000u32).map(|at| (at / 7 % 251) as u8).collect();
    let (url, server) = serve_parts(file.clone(), &[], 1);
    let remote = Remote::new(web(), &url, file.len() as u64);
    // The first two are one stretch of the file.
    let wanted = [0..1000, 1000..70_000, 200_000..200_001, 90_000..100_000];
    let mut got = Vec::new();
    remote
        .read_each(&wanted, &mut |index, bytes| {
            assert_eq!(index, got.len());
            got.push(bytes);
            Ok(())
        })
        .unwrap();
    for (part, bytes) in wanted.iter().zip(&got) {
        assert!(*bytes == file[part.start as usize..part.end as usize]);
    }
    // Nobody asks for what is not there.
    let past = remote.take(file.len() as u64 - 1, 2).unwrap_err();
    assert_eq!(past.kind(), std::io::ErrorKind::UnexpectedEof);
    remote.rest();
    let asked = server.join().unwrap();
    assert_eq!(asked, ["0-69999,200000-200000,90000-99999"]);
}

#[test]
fn x_fr36_one_question_after_the_other_goes_over_the_connection_that_is_there() {
    let file: Vec<u8> = (0..50_000u32).map(|at| (at / 5 % 247) as u8).collect();
    let (url, server) = serve_parts(file.clone(), &[], 2);
    let remote = Remote::new(web(), &url, file.len() as u64);
    let read = |from: usize| {
        let bytes = remote.take(from as u64, 5000).unwrap();
        assert!(bytes == file[from..from + 5000], "{from}");
    };
    // The server takes no second connection before the first ended.
    [0, 20_000, 10_000].into_iter().for_each(read);
    // It does once nobody asks for a while.
    remote.rest();
    read(30_000);
    remote.rest();
    let asked = server.join().unwrap();
    assert_eq!(
        asked,
        ["0-4999", "20000-24999", "10000-14999", "30000-34999"]
    );
}

#[test]
fn x_fr36_parts_go_on_where_the_connection_ended() {
    let file: Vec<u8> = (0..50_000u32).map(|at| (at / 3 % 249) as u8).collect();
    let (url, server) = serve_parts(file.clone(), &[1], 2);
    let remote = Remote::new(web(), &url, file.len() as u64);
    let wanted = [0..10_000, 20_000..30_000, 40_000..50_000];
    let mut count = 0;
    remote
        .read_each(&wanted, &mut |index, bytes| {
            assert_eq!(index, count, "none comes twice");
            count += 1;
            let part = &wanted[index];
            assert!(bytes == file[part.start as usize..part.end as usize]);
            Ok(())
        })
        .unwrap();
    assert_eq!(count, 3);
    remote.rest();
    let asked = server.join().unwrap();
    assert_eq!(
        asked,
        ["0-9999,20000-29999,40000-49999", "20000-29999,40000-49999"]
    );

    // One that never comes is an error, and not asked for without an end.
    let (url, server) = serve_parts(file.clone(), &[1], 1);
    let remote = Remote::new(web(), &url, file.len() as u64);
    assert!(remote.take(0, 10_000).is_err());
    remote.rest();
    server.join().unwrap();
}

#[test]
fn x_fr37_a_server_that_cannot_be_reached_is_told_from_one_that_refuses() {
    // Nobody listens there any more.
    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let why = Remote::new(web(), &url, 100).take(0, 5).unwrap_err();
    assert_eq!(why.kind(), std::io::ErrorKind::NetworkUnreachable, "{why}");
    let (url, server) = serve(vec![("404 Not Found", b"no".to_vec())]);
    let why = Remote::new(web(), &url, 100).take(0, 5).unwrap_err();
    assert_ne!(why.kind(), std::io::ErrorKind::NetworkUnreachable, "{why}");
    server.join().unwrap();
}

#[test]
fn x_fr36_a_server_that_gives_no_parts_is_told_apart() {
    let (url, server) = serve(vec![("200 OK", vec![7; 100])]);
    let why = Remote::new(web(), &url, 100).take(10, 5).unwrap_err();
    assert!(why.to_string().contains("no parts"), "{why}");
    let _ = server.join();
}

/// A server that sends on to a signed address, and gives one part in an answer there and no more, as the one of
/// GitHub's releases does. It answers on many connections at a time.
struct Releases {
    url: String,
    file: Vec<u8>,
    /// The status that a question for several parts gets.
    to_several: &'static str,
    /// It waits with the parts until so many are asked for beside each other.
    beside: usize,
    /// The signature ends with the parts of these numbers, and the connection within those.
    ends: &'static [usize],
    cut: &'static [usize],
    seen: Mutex<Seen>,
    changed: Condvar,
}

#[derive(Default)]
struct Seen {
    signature: usize,
    /// How often the first address was asked, and what for at the signed one.
    first: usize,
    asked: Vec<String>,
    refused: usize,
    parts: usize,
    waiting: usize,
    most: usize,
}

impl Releases {
    fn open(set: impl FnOnce(&mut Releases)) -> Arc<Releases> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut server = Releases {
            url: format!("http://{}/system", listener.local_addr().unwrap()),
            file: (0..200_000u32).map(|at| (at / 3 % 241) as u8).collect(),
            to_several: "501 Unsupported client range",
            beside: 1,
            ends: &[],
            cut: &[],
            seen: Mutex::default(),
            changed: Condvar::new(),
        };
        set(&mut server);
        let server = Arc::new(server);
        let own = Arc::clone(&server);
        // It ends with the program.
        thread::spawn(move || {
            for stream in listener.incoming() {
                let own = Arc::clone(&own);
                thread::spawn(move || own.answer(stream.unwrap()));
            }
        });
        server
    }

    fn remote(&self) -> Remote {
        Remote::new(web(), &self.url, self.file.len() as u64)
    }

    /// Answers one connection. Who has enough goes away.
    fn answer(&self, mut stream: std::net::TcpStream) -> Option<()> {
        loop {
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).ok()?;
                request.push(byte[0]);
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            let range = request.split("Range: bytes=").nth(1)?.lines().next()?;
            let signature = request.split("secret=").nth(1);
            let signature = signature.and_then(|rest| rest.split(' ').next()?.parse().ok());
            let (head, body, is_cut) = self.answer_to(range, signature);
            let head = format!("HTTP/1.1 {head}Content-Length: {}\r\n\r\n", body.len());
            stream.write_all(head.as_bytes()).ok()?;
            if is_cut {
                let _ = stream.write_all(&body[..body.len() / 2]);
                return None;
            }
            stream.write_all(&body).ok()?;
        }
    }

    fn answer_to(&self, range: &str, signature: Option<usize>) -> (String, Vec<u8>, bool) {
        let mut seen = self.seen.lock().unwrap();
        let Some(signature) = signature else {
            seen.first += 1;
            let to = format!(
                "302 Found\r\nLocation: /there?secret={}\r\n",
                seen.signature
            );
            return (to, Vec::new(), false);
        };
        if signature != seen.signature {
            seen.refused += 1;
            return ("403 Forbidden\r\n".into(), b"over".to_vec(), false);
        }
        seen.asked.push(range.to_owned());
        if range.contains(',') {
            let all = match self.to_several.starts_with("200") {
                true => self.file.clone(),
                false => Vec::new(),
            };
            return (format!("{}\r\n", self.to_several), all, false);
        }
        seen.parts += 1;
        let number = seen.parts;
        if self.ends.contains(&number) {
            seen.signature += 1;
        }
        seen.waiting += 1;
        seen.most = seen.most.max(seen.waiting);
        self.changed.notify_all();
        // Who asks for one after the other is answered all the same, and the test says so.
        let wait = Duration::from_secs(20);
        let (mut seen, _) = (self.changed)
            .wait_timeout_while(seen, wait, |seen| seen.most < self.beside)
            .unwrap();
        seen.waiting -= 1;
        let (first, last) = range.split_once('-').unwrap();
        let (first, last): (usize, usize) = (first.parse().unwrap(), last.parse().unwrap());
        let about = format!("Content-Range: bytes {range}/{}\r\n", self.file.len());
        let head = format!("206 Partial Content\r\n{about}");
        let body = self.file[first..=last].to_vec();
        (head, body, self.cut.contains(&number))
    }

    /// Reads `wanted`, each of which has to come once, in its order and right.
    fn check(&self, remote: &Remote, wanted: &[std::ops::Range<u64>]) {
        let mut count = 0;
        remote
            .read_each(wanted, &mut |index, bytes| {
                assert_eq!(index, count);
                count += 1;
                let part = &wanted[index];
                assert!(bytes == self.file[part.start as usize..part.end as usize]);
                Ok(())
            })
            .unwrap();
        assert_eq!(count, wanted.len());
    }
}

/// `count` stretches of the file with room between them, each of two parts that follow each other.
fn apart(count: u64) -> Vec<std::ops::Range<u64>> {
    let two = |at: u64| [at..at + 700, at + 700..at + 1000];
    (0..count).flat_map(|at| two(at * 2000)).collect()
}

#[test]
fn x_fr36_a_server_that_gives_one_part_is_asked_over_connections_beside_each_other() {
    for to_several in ["501 Unsupported client range", "200 OK"] {
        let server = Releases::open(|server| {
            server.to_several = to_several;
            server.beside = 6;
        });
        let remote = server.remote();
        server.check(&remote, &apart(40));
        server.check(&remote, &apart(9));
        remote.rest();
        let seen = server.seen.lock().unwrap();
        assert_eq!(
            seen.most, 6,
            "{to_several}: so many connections and no more"
        );
        // It refuses several once, and parts that follow each other are one.
        let several = seen.asked.iter().filter(|range| range.contains(','));
        assert_eq!(several.count(), 1, "{to_several}");
        assert_eq!(seen.parts, 40 + 9, "{to_several}");
        assert_eq!(seen.first, 1, "{to_several}: where it sends on to is known");
    }
}

#[test]
fn x_fr36_an_address_that_ended_is_asked_for_anew() {
    let server = Releases::open(|server| server.ends = &[2]);
    let remote = server.remote();
    for at in [0, 5000, 10_000, 15_000] {
        server.check(&remote, std::slice::from_ref(&(at..at + 100)));
    }
    remote.rest();
    let seen = server.seen.lock().unwrap();
    assert_eq!((seen.first, seen.refused, seen.parts), (2, 1, 4));
}

#[test]
fn x_fr36_an_address_that_ends_while_many_ask_costs_no_part() {
    let server = Releases::open(|server| {
        server.beside = 6;
        server.ends = &[9];
    });
    let remote = server.remote();
    server.check(&remote, &apart(80));
    remote.rest();
    let seen = server.seen.lock().unwrap();
    // All six were on their way to the old one, and each found the new one once.
    assert_eq!((seen.first, seen.refused, seen.parts), (1 + 6, 6, 80));
}

#[test]
fn x_fr36_a_connection_of_several_that_breaks_costs_no_part() {
    // One before anything came over it, and one after.
    for cut in [&[1], &[40]] {
        let server = Releases::open(|server| server.cut = cut);
        let remote = server.remote();
        server.check(&remote, &apart(60));
        remote.rest();
        assert_eq!(server.seen.lock().unwrap().parts, 60 + 1, "{cut:?}");
    }
}

#[test]
fn x_fr36_a_signed_address_is_in_no_message() {
    // Each signature is over at once.
    let (base, server) = serve(vec![
        ("302 Found\r\nLocation: /there?secret=1", Vec::new()),
        ("403 Forbidden", b"no".to_vec()),
    ]);
    let url = format!("{base}/system");
    let why = Remote::new(web(), &url, 100).take(0, 5).unwrap_err();
    let why = why.to_string();
    assert!(why.contains("HTTP 403") && why.contains(&url), "{why}");
    assert!(!why.contains("secret"), "{why}");
    server.join().unwrap();

    // Nobody is where it sends on to.
    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = format!("http://{}/there?secret=1", gone.local_addr().unwrap());
    drop(gone);
    let moved = format!("302 Found\r\nLocation: {to}");
    let (url, server) = serve(vec![(Box::leak(moved.into_boxed_str()), Vec::new())]);
    let why = Remote::new(web(), &url, 100).take(0, 5).unwrap_err();
    assert_eq!(why.kind(), std::io::ErrorKind::NetworkUnreachable, "{why}");
    assert!(!why.to_string().contains("secret"), "{why}");
    server.join().unwrap();
}
