//! Parts of what an address holds, over as few connections as the server allows.
//!
//! A server far away takes as long to answer as a message takes to it and back, whatever is asked for.
//! So many parts are asked for in one question, whose answer has them one after the other, and one curl
//! has several such questions over the connection it has. The next question goes over that connection too, where the
//! host's library keeps it, until who reads says that nobody does for a while. Each part is given on as it comes.
//!
//! A server that gives one part in an answer and no more, as the one behind GitHub's releases does, is asked for each
//! part by itself. One after the other each would take the whole way there and back, so they are asked for over a few
//! connections beside each other ([`LINES`]). Parts that follow each other in the file are one in any case.
//!
//! An address may only send on to where the content is. That one is asked next time, until it refuses or is not
//! reached: it may be signed for an hour or so. Then the first address is asked again.
//!
//! When the connection ends in between, the rest is asked for again, from the first part that did not come whole. When
//! nobody can be reached at all the error is [`io::ErrorKind::NetworkUnreachable`], and not that a server refused.

use std::io::{self, BufRead, Read};
use std::ops::Range;
use std::panic::resume_unwind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;

use dsx_files::bytes::{length_of, Bytes, Taker};

use super::{part_of, Address, Answer, Connections, Head, Policy, Refusal, Web, What};

/// The most stretches in one question. A server that takes several takes at least so many: Apache's limit is
/// 200, and the head of a question may be some 8 KB.
const TOGETHER: usize = 128;
/// The most questions one curl is told of.
const QUESTIONS: usize = 64;
/// The most connections to one server beside each other. Browsers open six to a server that takes one question at a
/// time on each, so servers are made for as many from one user. A server that takes many parts in one question needs
/// none beside the first.
const LINES: usize = 6;
/// How many parts a connection may be ahead of the one that is given on. They are held in memory until then.
const AHEAD: usize = 16;
/// The longest line before a part of an answer.
const LONGEST_LINE: u64 = 4096;

/// What an address holds, read in parts. Whoever reads it checks the content.
pub struct Remote {
    web: Web,
    first: Address,
    size: u64,
    /// Where the first address sends on to, until that one refuses.
    sent_on: Mutex<Option<Address>>,
    /// The server gives one part in an answer and no more. Learned anew after a rest, as another one may answer then.
    gives_one: AtomicBool,
    /// How many connections are in use.
    lines: Mutex<usize>,
}

/// Connections that somebody uses.
struct Lines<'a> {
    of: &'a Mutex<usize>,
    count: usize,
}

impl Drop for Lines<'_> {
    fn drop(&mut self) {
        *self.of.lock().unwrap_or_else(PoisonError::into_inner) -= self.count;
    }
}

impl Remote {
    /// What `url` holds, which is `size` bytes long.
    pub fn new(mut web: Web, url: impl Into<String>, size: u64) -> Remote {
        web.kept = Some(Connections::default());
        Remote {
            web,
            first: Address::of(&url.into()),
            size,
            sent_on: Mutex::default(),
            gives_one: AtomicBool::new(false),
            lines: Mutex::default(),
        }
    }

    fn sent_on(&self) -> MutexGuard<'_, Option<Address>> {
        self.sent_on.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `at` answers, so it is asked next time.
    fn remember(&self, at: &Address) {
        if *at != self.first {
            *self.sent_on() = Some(at.clone());
        }
    }

    /// `at` refuses. Another that somebody else was sent on to meanwhile stays.
    fn forget(&self, at: &Address) {
        self.sent_on().take_if(|there| there == at);
    }

    /// As many connections as are free, up to `most`. There is always one, so nobody waits for another.
    fn lines(&self, most: usize) -> Lines<'_> {
        let of = &self.lines;
        let mut used = of.lock().unwrap_or_else(PoisonError::into_inner);
        let count = most.min(LINES.saturating_sub(*used)).max(1);
        *used += count;
        Lines { of, count }
    }

    /// Asks for `parts`, `together` stretches in one question, and gives `got` each as it came, with its
    /// number. How many came is counted in `came`, and `at` is who is asked, and then who answered.
    fn ask(
        &self,
        at: &mut Address,
        parts: &[Range<u64>],
        together: usize,
        came: &mut usize,
        got: &mut dyn FnMut(usize, Vec<u8>) -> io::Result<()>,
    ) -> Result<(), Stopped> {
        let runs = runs(parts);
        let groups: Vec<_> = runs.chunks(together).collect();
        let what = What::Parts(&groups);
        let policy = Policy {
            // The first address knows better than one that is busy or gone.
            again: match *at == self.first {
                true => self.web.policy.again,
                false => 0,
            },
            ..self.web.policy
        };
        let asked = self.web.ask(at, &self.web.agent, &policy, &what);
        let mut answer = asked.map_err(|refusal| {
            let mut status = None;
            if let Some((said, by)) = &refusal.answered {
                status = Some(*said);
                *at = by.clone();
            }
            match refusal.is_away() {
                true => Stopped::Cut(refusal.why, true),
                false => Stopped::refused(refusal.why, status),
            }
        })?;
        *at = answer.at.clone();
        self.remember(at);
        for (index, group) in groups.iter().enumerate() {
            if index > 0 {
                answer.head = next_head(&mut answer)?;
            }
            let between = match group.len() {
                1 => None,
                _ => Some(answer.head.boundary.take().ok_or_else(|| {
                    let why = "the server does not give several parts in one answer";
                    Stopped::Refused {
                        why: format!("{}: {why}", at.name),
                        gives_one: true,
                    }
                })?),
            };
            for run in *group {
                let part = match &between {
                    Some(between) => next_part(&mut answer, between)?,
                    None => answer.head.part,
                };
                if part != Some((run.start, run.end)) {
                    let why = format!(
                        "{}: the server gave another part than bytes {} to {}",
                        at.name, run.start, run.end
                    );
                    return Err(Stopped::refused(why, None));
                }
                let mut from = run.start;
                while from < run.end {
                    let part = &parts[*came];
                    let mut bytes = vec![0; length_of(part).map_err(Stopped::Own)?];
                    if let Err(why) = answer.body.read_exact(&mut bytes) {
                        return Err(cut_off(&mut answer, &why));
                    }
                    got(*came, bytes).map_err(Stopped::Own)?;
                    from = part.end;
                    *came += 1;
                }
            }
            if let Some(between) = &between {
                let end = format!("--{between}--");
                if !line(&mut answer)?.is_empty() || line(&mut answer)? != end {
                    return Err(no_part(&answer));
                }
            }
        }
        answer.finish();
        Ok(())
    }

    /// Asks for `parts` over one connection, `together` stretches in one question, until all came. How many did is
    /// counted in `done`.
    fn over_one(
        &self,
        parts: &[Range<u64>],
        together: usize,
        done: &mut usize,
        got: Taker<'_>,
    ) -> Result<(), Stopped> {
        let mut left = self.web.policy.again;
        let mut from_first = false;
        while *done < parts.len() {
            let rest = &parts[*done..];
            let rest = &rest[..at_once(rest, together * QUESTIONS)];
            let known = match from_first {
                true => None,
                false => self.sent_on().clone(),
            };
            let was_known = known.is_some();
            let mut at = known.unwrap_or_else(|| self.first.clone());
            let (before, mut came) = (*done, 0);
            let asked = self.ask(&mut at, rest, together, &mut came, &mut |index, bytes| {
                got(before + index, bytes)
            });
            *done += came;
            from_first = false;
            match asked {
                Ok(()) => {}
                Err(Stopped::Own(why)) => return Err(Stopped::Own(why)),
                Err(Stopped::Refused { why, gives_one })
                    if gives_one && together > 1 && runs(rest).len() > 1 =>
                {
                    // It refuses the question and not the content.
                    self.remember(&at);
                    return Err(Stopped::Refused { why, gives_one });
                }
                // The address it was sent on to is over. One that is new and gives nothing is no better the next time.
                Err(Stopped::Refused { why, gives_one }) => {
                    self.forget(&at);
                    if !was_known && came == 0 {
                        return Err(Stopped::Refused { why, gives_one });
                    }
                    from_first = true;
                }
                Err(Stopped::Cut(why, _)) if came > 0 && left > 0 => {
                    left -= 1;
                    eprintln!("{why}; going on after {} of {} parts", *done, parts.len());
                }
                Err(Stopped::Cut(why, is_away)) => {
                    self.forget(&at);
                    // One that came nowhere is not asked for ever.
                    if !was_known || came > 0 {
                        return Err(Stopped::Cut(why, is_away));
                    }
                    from_first = true;
                }
            }
        }
        Ok(())
    }

    /// Asks for each stretch of `parts` by itself, over some connections beside each other, and gives them on in
    /// their order. The connections take turns, so all of them are about as far.
    fn side_by_side(&self, parts: &[Range<u64>], got: Taker<'_>) -> Result<(), Stopped> {
        let lines = self.lines(runs(parts).len());
        if lines.count == 1 {
            return self.over_one(parts, 1, &mut 0, got);
        }
        let mut lists = vec![Vec::new(); lines.count];
        let mut whose = Vec::with_capacity(parts.len());
        let (mut line, mut end) = (0, None);
        for part in parts {
            if end.is_some_and(|end| end != part.start) {
                line = (line + 1) % lines.count;
            }
            end = Some(part.end);
            lists[line].push(part.clone());
            whose.push(line);
        }
        thread::scope(|scope| {
            let mut workers = Vec::new();
            for list in &lists {
                let (give, take) = sync_channel(AHEAD);
                let work = move || {
                    self.over_one(list, 1, &mut 0, &mut |_, bytes| {
                        // Nobody takes it once another part did not come.
                        let given = give.send(bytes);
                        given.map_err(|_| io::ErrorKind::BrokenPipe.into())
                    })
                };
                let worker = thread::Builder::new().spawn_scoped(scope, work);
                workers.push((take, worker.map_err(Stopped::Own)?));
            }
            for (index, line) in whose.into_iter().enumerate() {
                let Ok(bytes) = workers[line].0.recv() else {
                    let ended = workers.swap_remove(line).1.join();
                    let ended = ended.unwrap_or_else(|panic| resume_unwind(panic));
                    return Err(ended
                        .err()
                        .unwrap_or_else(|| Stopped::Own(io::ErrorKind::UnexpectedEof.into())));
                };
                got(index, bytes).map_err(Stopped::Own)?;
            }
            Ok(())
        })
    }
}

/// Why not all parts came.
enum Stopped {
    /// The connection ended, and whether as one does that is not there any more.
    Cut(String, bool),
    /// The server does not give them, and whether it would give one by itself.
    Refused { why: String, gives_one: bool },
    /// Who takes them wants no more.
    Own(io::Error),
}

impl Stopped {
    /// A server that answered with `status`, if it is that which says no.
    fn refused(why: String, status: Option<u16>) -> Stopped {
        Stopped::Refused {
            why,
            // All of the file, or that it cannot do what was asked.
            gives_one: matches!(status, Some(200 | 501)),
        }
    }
}

impl From<Stopped> for io::Error {
    fn from(stopped: Stopped) -> io::Error {
        match stopped {
            Stopped::Own(why) => why,
            Stopped::Cut(why, true) => io::Error::new(io::ErrorKind::NetworkUnreachable, why),
            Stopped::Cut(why, false) | Stopped::Refused { why, .. } => io::Error::other(why),
        }
    }
}

fn cut_off(answer: &mut Answer, why: &io::Error) -> Stopped {
    match answer.end() {
        Err(refusal) => {
            let is_away = refusal.is_away();
            Stopped::Cut(refusal.why, is_away)
        }
        Ok(()) => Stopped::Cut(format!("{}: {why}", answer.at.name), false),
    }
}

/// Reads what stands before a part of an answer that has several, and says which it is.
fn next_part(answer: &mut Answer, between: &str) -> Result<Option<(u64, u64)>, Stopped> {
    if !line(answer)?.is_empty() || line(answer)?.strip_prefix("--") != Some(between) {
        return Err(no_part(answer));
    }
    let mut part = None;
    loop {
        let field = line(answer)?;
        match field.split_once(':') {
            Some((name, value)) if name.eq_ignore_ascii_case("content-range") => {
                part = part_of(value.trim());
            }
            None if field.is_empty() => return Ok(part),
            _ => {}
        }
    }
}

fn no_part(answer: &Answer) -> Stopped {
    let why = "the server's answer has no part where one should begin or end";
    Stopped::refused(format!("{}: {why}", answer.at.name), None)
}

/// The next line of an answer, without its end.
fn line(answer: &mut Answer) -> Result<String, Stopped> {
    let mut line = Vec::new();
    let read = (&mut answer.body)
        .take(LONGEST_LINE)
        .read_until(b'\n', &mut line);
    match read {
        Ok(_) if line.ends_with(b"\n") => Ok(String::from_utf8_lossy(&line).trim_end().to_owned()),
        Ok(read) if read as u64 == LONGEST_LINE => Err(no_part(answer)),
        Ok(_) => Err(cut_off(answer, &io::ErrorKind::UnexpectedEof.into())),
        Err(why) => Err(cut_off(answer, &why)),
    }
}

fn next_head(answer: &mut Answer) -> Result<Head, Stopped> {
    match Head::read(&mut answer.body) {
        Ok(Some(head)) if head.status == 206 => Ok(head),
        // What a server that is busy says may be another thing the next time.
        Ok(Some(head)) if Refusal::passes(head.status) => {
            let why = format!(
                "{}: the server answered HTTP {}",
                answer.at.name, head.status
            );
            Err(Stopped::Cut(why, false))
        }
        Ok(Some(head)) => {
            let status = head.status;
            let why = "to one of several parts";
            let why = format!(
                "{}: the server answered HTTP {status} {why}",
                answer.at.name
            );
            Err(Stopped::refused(why, Some(status)))
        }
        Ok(None) => Err(cut_off(answer, &io::ErrorKind::UnexpectedEof.into())),
        Err(why) => Err(Stopped::Cut(format!("{}: {why}", answer.at.name), false)),
    }
}

/// The stretches to ask for: parts that follow each other are one.
fn runs(parts: &[Range<u64>]) -> Vec<Range<u64>> {
    let mut runs: Vec<Range<u64>> = Vec::new();
    for part in parts {
        match runs.last_mut() {
            Some(last) if last.end == part.start => last.end = part.end,
            _ => runs.push(part.clone()),
        }
    }
    runs
}

/// How many of the first of `parts` are `most` stretches.
fn at_once(parts: &[Range<u64>], most: usize) -> usize {
    let mut runs = 0;
    let mut end = None;
    for (index, part) in parts.iter().enumerate() {
        if end != Some(part.start) {
            runs += 1;
            if runs > most {
                return index;
            }
        }
        end = Some(part.end);
    }
    parts.len()
}

impl Bytes for Remote {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        if into.is_empty() {
            return Ok(());
        }
        let end = at.checked_add(into.len() as u64);
        let part = at..end.ok_or(io::ErrorKind::UnexpectedEof)?;
        self.read_each(&[part], &mut |_, bytes| {
            into.copy_from_slice(&bytes);
            Ok(())
        })
    }

    fn read_each(&self, wanted: &[Range<u64>], got: Taker<'_>) -> io::Result<()> {
        if wanted.iter().any(|part| part.end > self.size) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if wanted.iter().any(Range::is_empty) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let is_one = runs(wanted).len() < 2;
        let mut done = 0;
        if is_one || !self.gives_one.load(Ordering::Relaxed) {
            let _line = self.lines(1);
            match self.over_one(wanted, TOGETHER, &mut done, got) {
                Err(Stopped::Refused { gives_one, .. }) if !is_one => {
                    // One that refuses for another reason may take several the next time.
                    self.gives_one.fetch_or(gives_one, Ordering::Relaxed);
                }
                ended => return Ok(ended?),
            }
        }
        let rest = &wanted[done..];
        Ok(self.side_by_side(rest, &mut |index, bytes| got(done + index, bytes))?)
    }

    fn rest(&self) {
        self.gives_one.store(false, Ordering::Relaxed);
        if let Some(kept) = &self.web.kept {
            kept.rest();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr36_parts_that_follow_each_other_are_asked_for_as_one() {
        let parts = [0..4, 4..8, 20..24, 8..12, 12..13];
        assert_eq!(runs(&parts), [0..8, 20..24, 8..13]);
        assert_eq!(at_once(&parts, 3), parts.len());
        let far: Vec<_> = (0..29).map(|at| at * 10..at * 10 + 5).collect();
        assert_eq!(at_once(&far, 20), 20);
    }
}
