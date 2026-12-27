//! Parts of what an address holds, all of them over one connection.
//!
//! A server far away takes as long to answer as a message takes to it and back, whatever is asked for.
//! So the parts are named to one curl, which asks for them one after the other over the connection it
//! has, and each is given on as it comes. When the connection ends in between, the rest is asked for
//! again, from the first part that did not come whole. When nobody can be reached at all the error is
//! [`io::ErrorKind::NetworkUnreachable`], and not that a server refused.

use std::io::{self, Read};
use std::ops::Range;

use dsx_files::bytes::{length_of, Bytes, Taker};

use super::{Answer, Head, Refusal, Web, What};

/// The most parts one curl is told of.
const MOST: usize = 256;

/// What an address holds, read in parts. Whoever reads it checks the content.
pub struct Remote {
    web: Web,
    url: String,
    size: u64,
}

impl Remote {
    /// What `url` holds, which is `size` bytes long.
    pub fn new(web: Web, url: impl Into<String>, size: u64) -> Remote {
        Remote {
            web,
            url: url.into(),
            size,
        }
    }

    /// Asks for `parts`, and gives `got` each as it came, with its number. How many came is counted in
    /// `came`.
    fn ask(
        &self,
        parts: &[Range<u64>],
        came: &mut usize,
        got: &mut dyn FnMut(usize, Vec<u8>) -> io::Result<()>,
    ) -> Result<(), Stopped> {
        let runs = runs(parts);
        let what = What::Parts(&runs);
        let mut answer = (self
            .web
            .ask(&self.url, &self.web.agent, &self.web.policy, &what))
        .map_err(|refusal| match refusal.is_away() {
            true => Stopped::Cut(refusal.why, true),
            false => Stopped::Refused(refusal.why),
        })?;
        for (index, run) in runs.iter().enumerate() {
            if index > 0 {
                answer.head = next_head(&mut answer)?;
            }
            if answer.head.part != Some((run.start, run.end)) {
                return Err(Stopped::Refused(format!(
                    "{}: the server gave another part than bytes {} to {}",
                    self.url, run.start, run.end
                )));
            }
            let mut at = run.start;
            while at < run.end {
                let part = &parts[*came];
                let mut bytes = vec![0; length_of(part).map_err(Stopped::Own)?];
                if let Err(why) = answer.body.read_exact(&mut bytes) {
                    return Err(cut_off(&mut answer, &why));
                }
                got(*came, bytes).map_err(Stopped::Own)?;
                at = part.end;
                *came += 1;
            }
        }
        Ok(())
    }
}

/// Why not all parts came.
enum Stopped {
    /// The connection ended, and whether as one does that is not there any more.
    Cut(String, bool),
    /// The server does not give them.
    Refused(String),
    /// Who takes them wants no more.
    Own(io::Error),
}

fn cut_off(answer: &mut Answer, why: &io::Error) -> Stopped {
    match answer.end() {
        Err(refusal) => {
            let is_away = refusal.is_away();
            Stopped::Cut(refusal.why, is_away)
        }
        Ok(()) => Stopped::Cut(format!("{}: {why}", answer.url), false),
    }
}

fn next_head(answer: &mut Answer) -> Result<Head, Stopped> {
    match Head::read(&mut answer.body) {
        Ok(Some(head)) if head.status == 206 => Ok(head),
        // What a server that is busy says may be another thing the next time.
        Ok(Some(head)) if Refusal::passes(head.status) => {
            let why = format!("{}: the server answered HTTP {}", answer.url, head.status);
            Err(Stopped::Cut(why, false))
        }
        Ok(Some(head)) => Err(Stopped::Refused(format!(
            "{}: the server answered HTTP {} to one of several parts",
            answer.url, head.status
        ))),
        Ok(None) => Err(cut_off(answer, &io::ErrorKind::UnexpectedEof.into())),
        Err(why) => Err(Stopped::Cut(format!("{}: {why}", answer.url), false)),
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

/// How many of the first of `parts` one curl is told of.
fn at_once(parts: &[Range<u64>]) -> usize {
    let mut runs = 0;
    let mut end = None;
    for (index, part) in parts.iter().enumerate() {
        if end != Some(part.start) {
            runs += 1;
            if runs > MOST {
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
        let mut done = 0;
        let mut left = self.web.policy.again;
        while done < wanted.len() {
            let rest = &wanted[done..];
            let rest = &rest[..at_once(rest)];
            let mut came = 0;
            let asked = self.ask(rest, &mut came, &mut |index, bytes| {
                got(done + index, bytes)
            });
            done += came;
            match asked {
                Ok(()) => {}
                Err(Stopped::Own(why)) => return Err(why),
                Err(Stopped::Refused(why)) => return Err(io::Error::other(why)),
                // One that came nowhere is not asked for ever.
                Err(Stopped::Cut(why, _)) if came > 0 && left > 0 => {
                    left -= 1;
                    eprintln!("{why}; going on after {done} of {} parts", wanted.len());
                }
                Err(Stopped::Cut(why, true)) => {
                    return Err(io::Error::new(io::ErrorKind::NetworkUnreachable, why))
                }
                Err(Stopped::Cut(why, false)) => return Err(io::Error::other(why)),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr36_parts_that_follow_each_other_are_asked_for_as_one() {
        let parts = [0..4, 4..8, 20..24, 8..12, 12..13];
        assert_eq!(runs(&parts), [0..8, 20..24, 8..13]);
        assert_eq!(at_once(&parts), parts.len());
        let far: Vec<_> = (0..MOST as u64 + 9)
            .map(|at| at * 10..at * 10 + 5)
            .collect();
        assert_eq!(at_once(&far), MOST);
    }
}
