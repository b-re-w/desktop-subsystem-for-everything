//! Every disk of the host as a distribution sees it, when its user turned that on (`host-disks`).
//!
//! The distribution has each in its `/dev` with its partitions, the disk that the host runs from too, and
//! nothing of any can be written. The host tells which disks there are and how each is divided without any
//! rights. What a disk holds only an administrator may read, so the user is asked as the first program reads
//! any of it, once for all the disks there are. Until they answered only that program waits. When they refused,
//! a read fails at once and nobody is asked again, until the distribution starts anew or this is turned off
//! and on.
//!
//! A disk that the user mounts (`dsl mount`) is no longer among these, and is again once it is unmounted. The
//! host says when a disk comes or goes, and nothing looks for that in between. Of a distribution that does not
//! see the disks there is nothing here.

use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};

use dsl_base_protocol::types::{AttachDisk, DetachDisk};
use dsl_base_protocol::Body;
use dsx_files::folder::{LentDisk, SeenDisk};
use dsx_files::host_disk::{self, Held, OfHost, Watch};

use super::{folder_of, lock, rights};
use crate::kernels::Guest;
use crate::own_settings;
use crate::power::Power;

/// Opens the disks that it is given to be read, each or with why not, or says why none is.
type Ask = Box<dyn Fn(&[String]) -> Result<Vec<Result<Held, String>>, String> + Send + Sync>;

/// What became of the question for what one disk holds.
enum Answer {
    Waits,
    Given(Held),
    Refused,
}

#[derive(Default)]
struct Answers {
    /// The disks that are seen, each by its place and its name.
    disks: BTreeMap<String, String>,
    /// Of those that somebody asked for, by their places.
    given: BTreeMap<String, Answer>,
}

/// What the user lets one distribution read.
struct Consent {
    ask: Ask,
    now: Mutex<Answers>,
    changed: Condvar,
}

impl Consent {
    fn new(ask: Ask) -> Arc<Consent> {
        Arc::new(Consent {
            ask,
            now: Mutex::default(),
            changed: Condvar::new(),
        })
    }

    /// The disk at `place` is seen from now on. What the user answered of it before holds.
    fn add(&self, disk: &OfHost) {
        (lock(&self.now).disks).insert(disk.place.clone(), disk.name.clone());
    }

    /// The disk at `place` is not seen any more. Whoever waits for it hears so.
    fn remove(&self, place: &str) {
        lock(&self.now).disks.remove(place);
        self.changed.notify_all();
    }

    /// The disk at `place` is not there any more.
    fn forget(&self, place: &str) {
        self.remove(place);
        let gone = lock(&self.now).given.remove(place);
        drop(gone);
    }

    /// The disk at `place` for the kernel's process. The first who wants one has the user asked for all that
    /// nobody was asked for yet, and everybody waits for the answer, or until the disk is taken away.
    fn disk(self: &Arc<Self>, place: &str) -> io::Result<LentDisk> {
        let refused = || io::Error::from(io::ErrorKind::PermissionDenied);
        let mut now = lock(&self.now);
        loop {
            if !now.disks.contains_key(place) {
                return Err(io::ErrorKind::NotFound.into());
            }
            match now.given.get(place) {
                Some(Answer::Given(held)) => return held.lent(true),
                Some(Answer::Refused) => return Err(refused()),
                Some(Answer::Waits) => {
                    now = (self.changed.wait(now)).unwrap_or_else(PoisonError::into_inner);
                }
                None => self.begin(&mut now)?,
            }
        }
    }

    /// Asks the user, on a thread that ends with the answer: a disk may be taken away before they give one.
    fn begin(self: &Arc<Self>, now: &mut MutexGuard<'_, Answers>) -> io::Result<()> {
        let new = |(place, _): &(&String, &String)| !now.given.contains_key(*place);
        let wanted = now.disks.iter().filter(new);
        let (places, names): (Vec<String>, Vec<String>) = wanted
            .map(|(place, name)| (place.clone(), name.clone()))
            .unzip();
        let (consent, asked) = (Arc::clone(self), places.clone());
        std::thread::Builder::new()
            .name("asks for disks".into())
            .spawn(move || consent.answer(asked, (consent.ask)(&names)))?;
        let waits = places.into_iter().map(|place| (place, Answer::Waits));
        now.given.extend(waits);
        Ok(())
    }

    fn answer(&self, places: Vec<String>, came: Result<Vec<Result<Held, String>>, String>) {
        let mut came = came
            .inspect_err(|why| eprintln!("dsl-hostd: what the disks hold is not read: {why}"))
            .unwrap_or_default()
            .into_iter();
        let mut left = Vec::new();
        {
            let mut now = lock(&self.now);
            for place in places {
                let answer = match came.next() {
                    Some(Ok(held)) => Answer::Given(held),
                    Some(Err(why)) => {
                        eprintln!("dsl-hostd: {why}");
                        Answer::Refused
                    }
                    None => Answer::Refused,
                };
                // One that went away meanwhile is nobody's.
                match now.given.contains_key(&place) {
                    true => drop(now.given.insert(place, answer)),
                    false => left.push(answer),
                }
            }
        }
        self.changed.notify_all();
    }
}

/// A disk that a distribution sees.
struct SeenOne {
    of: OfHost,
    /// What it is called in the guest's `/dev`.
    name: String,
}

/// What a distribution sees of the disks.
struct Sees {
    consent: Arc<Consent>,
    disks: Vec<SeenOne>,
    /// Tells when one comes or goes.
    _watch: Option<Watch>,
}

/// What every distribution sees of them, by its kernel.
#[derive(Default)]
pub(super) struct Seen(Mutex<BTreeMap<String, Sees>>);

impl Seen {
    /// What the disks are called that the distribution of `kernel` sees.
    pub(super) fn names(&self, kernel: &str) -> Vec<String> {
        let now = lock(&self.0);
        let disks = now.get(kernel).map(|sees| &sees.disks);
        let names = disks.into_iter().flatten().map(|one| one.name.clone());
        names.collect()
    }

    /// The disks to take away and those to add, so that `kernel` sees `wanted`. One that is divided anew is
    /// taken away and comes again.
    fn change(&self, kernel: &str, wanted: &[OfHost]) -> (Vec<(String, String)>, Vec<OfHost>) {
        let now = lock(&self.0);
        let has = now.get(kernel).map_or(&[][..], |sees| &sees.disks);
        let goes = has.iter().filter(|one| !wanted.contains(&one.of));
        let goes = goes.map(|one| (one.name.clone(), one.of.place.clone()));
        let comes = (wanted.iter()).filter(|disk| !has.iter().any(|one| one.of == **disk));
        (goes.collect(), comes.cloned().collect())
    }
}

/// Has the distribution `id` see the disks that there are now, on a thread of its own: whoever calls this waits
/// for nothing, and the guest may take its time. `told` is set until it looks.
fn look_soon(power: Weak<Power>, id: String, told: Arc<AtomicBool>) {
    let looks = std::thread::Builder::new().name("host disks".into());
    let clears = Arc::clone(&told);
    let looks = looks.spawn(move || {
        clears.store(false, Ordering::Release);
        let done = power.upgrade().map(|power| power.look_at_disks(&id));
        if let Some(Err(why)) = done {
            eprintln!("dsl-hostd: {id}: {why}");
        }
    });
    if let Err(why) = looks {
        told.store(false, Ordering::Release);
        eprintln!("dsl-hostd: the host's disks are not looked at: {why}");
    }
}

impl Power {
    /// The distribution `id` is up. When it is to see the disks it does soon after that.
    pub fn disks_for(self: &Arc<Self>, id: &str) {
        let kernel = crate::systems::kernel_of(id);
        if own_settings::now(&self.state, kernel).host_disks == Some(true) {
            look_soon(Arc::downgrade(self), kernel.to_owned(), Arc::default());
        }
    }

    /// Has the distribution `id` see the disks that it is to see now: after it started, its setting changed, or
    /// a disk came or went. Nothing happens while it is off.
    pub fn look_at_disks(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _alone = lock(&self.disks.changing);
        self.look_again(crate::systems::kernel_of(id))
    }

    /// As [`Power::look_at_disks`], by who changes the disks now.
    pub(super) fn look_again(self: &Arc<Self>, kernel: &str) -> Result<(), String> {
        let Some(guest) = self.kernels.of(kernel).filter(|guest| guest.answers()) else {
            return Ok(());
        };
        let is_on = own_settings::now(&self.state, kernel).host_disks == Some(true);
        if !is_on {
            return self.see_no_disks(&guest);
        }
        self.begin_to_see(kernel)?;
        let all = host_disk::all().map_err(|why| format!("the disks are not known: {why}"))?;
        let places: Vec<&String> = all.iter().map(|disk| &disk.place).collect();
        let taken: Vec<String> = lock(&self.disks.now)
            .iter()
            .map(|one| one.disk.clone())
            .collect();
        let wanted: Vec<OfHost> = (all.iter().filter(|disk| !taken.contains(&disk.name)))
            .cloned()
            .collect();
        let (goes, comes) = self.disks.seen.change(kernel, &wanted);
        let mut failed = Vec::new();
        for (name, place) in goes {
            failed.extend(
                self.see_no_more(&guest, &name, !places.contains(&&place))
                    .err(),
            );
        }
        for disk in comes {
            failed.extend(self.see(&guest, disk).err());
        }
        if !guest.answers() {
            self.sees_nothing(kernel);
        }
        match failed.is_empty() {
            true => Ok(()),
            false => Err(failed.join("\n")),
        }
    }

    /// Hears of the disks that come and go from now on, if it did not yet.
    fn begin_to_see(self: &Arc<Self>, kernel: &str) -> Result<(), String> {
        let mut now = lock(&self.disks.seen.0);
        if now.contains_key(kernel) {
            return Ok(());
        }
        let (power, id) = (Arc::downgrade(self), kernel.to_owned());
        // One disk and its partitions are told one after another, and are looked at together.
        let told = Arc::new(AtomicBool::new(false));
        let tell = move || {
            if !told.swap(true, Ordering::AcqRel) {
                look_soon(power.clone(), id.clone(), Arc::clone(&told));
            }
        };
        // Before the disks are looked at, so that none is missed.
        let watch = host_disk::watch(tell)
            .inspect_err(|why| eprintln!("dsl-hostd: {kernel}: new disks are not seen: {why}"))
            .ok();
        let state = self.state.clone();
        let sees = Sees {
            consent: Consent::new(Box::new(move |names| rights::read(&state, names))),
            disks: Vec::new(),
            _watch: watch,
        };
        now.insert(kernel.to_owned(), sees);
        Ok(())
    }

    fn see(&self, guest: &Arc<Guest>, disk: OfHost) -> Result<(), String> {
        let kernel = guest.kernel.as_str();
        let name = self.disks.free_name(kernel)?;
        let gone = || "the distribution stops".to_owned();
        let consent = {
            let now = lock(&self.disks.seen.0);
            Arc::clone(&now.get(kernel).ok_or_else(gone)?.consent)
        };
        let said = |why: String| format!("{}: {why}", disk.name);
        let content = {
            let (consent, place) = (Arc::clone(&consent), disk.place.clone());
            move || consent.disk(&place)
        };
        let seen = SeenDisk::of(&disk.about, content).map_err(|why| said(why.to_string()))?;
        let (held, folder) = (guest.held().ok_or_else(gone)?, folder_of(&name));
        consent.add(&disk);
        let done = held.see_disk(&folder, seen).and_then(|()| {
            let done = self.ask_disk(guest, |request| {
                Body::AttachDisk(AttachDisk {
                    request,
                    disk: name.clone(),
                    folder: folder.clone(),
                    only_read: true,
                    bare: true,
                    ..AttachDisk::default()
                })
            });
            match done?.failure.as_str() {
                "" => Ok(()),
                why => Err(why.to_owned()),
            }
        });
        if let Err(why) = done {
            consent.remove(&disk.place);
            held.take_disk(&folder);
            return Err(said(why));
        }
        if let Some(sees) = lock(&self.disks.seen.0).get_mut(kernel) {
            sees.disks.push(SeenOne { of: disk, name });
        }
        Ok(())
    }

    /// Takes the disk `name` away, also from a program that has it open: nothing of it could be written.
    fn see_no_more(&self, guest: &Arc<Guest>, name: &str, is_gone: bool) -> Result<(), String> {
        let found = {
            let mut now = lock(&self.disks.seen.0);
            now.get_mut(&guest.kernel).and_then(|sees| {
                let at = sees.disks.iter().position(|one| one.name == name)?;
                Some((Arc::clone(&sees.consent), sees.disks.remove(at)))
            })
        };
        let Some((consent, one)) = found else {
            return Ok(());
        };
        // Whoever waits for the user's answer goes on first: the guest's kernel waits for them.
        match is_gone {
            true => consent.forget(&one.of.place),
            false => consent.remove(&one.of.place),
        }
        let done = self.ask_disk(guest, |request| {
            Body::DetachDisk(DetachDisk {
                request,
                disk: name.to_owned(),
                names: Vec::new(),
            })
        });
        if let Some(held) = guest.held() {
            held.take_disk(&folder_of(name));
        }
        match done {
            // Its kernel went meanwhile, and the disk with it.
            Err(_) => Ok(()),
            Ok(done) if done.failure.is_empty() => Ok(()),
            Ok(done) => Err(format!("{}: {}", one.of.name, done.failure)),
        }
    }

    fn see_no_disks(&self, guest: &Arc<Guest>) -> Result<(), String> {
        let names = self.disks.seen.names(&guest.kernel);
        let failed = names
            .iter()
            .filter_map(|name| self.see_no_more(guest, name, true).err());
        let failed: Vec<String> = failed.collect();
        self.sees_nothing(&guest.kernel);
        match failed.is_empty() {
            true => Ok(()),
            false => Err(failed.join("\n")),
        }
    }

    /// The disk that the user calls `disk` is about to be a distribution's own: nobody sees it meanwhile.
    pub(super) fn hide_disk(&self, disk: &str) -> Result<(), String> {
        let seen: Vec<(String, String)> = {
            let now = lock(&self.disks.seen.0);
            let all = now
                .iter()
                .flat_map(|(kernel, sees)| sees.disks.iter().map(move |one| (kernel, one)));
            all.filter(|(_, one)| one.of.name == disk)
                .map(|(kernel, one)| (kernel.clone(), one.name.clone()))
                .collect()
        };
        for (kernel, name) in seen {
            if let Some(guest) = self.kernels.of(&kernel) {
                self.see_no_more(&guest, &name, false)?;
            }
        }
        Ok(())
    }

    /// Has every distribution that sees disks see those that there are now.
    pub(super) fn look_everywhere(self: &Arc<Self>) {
        let kernels: Vec<String> = lock(&self.disks.seen.0).keys().cloned().collect();
        for kernel in kernels {
            if let Err(why) = self.look_again(&kernel) {
                eprintln!("dsl-hostd: {kernel}: {why}");
            }
        }
    }

    /// The distribution of `kernel` sees no disks any more, or is gone.
    pub(super) fn sees_nothing(&self, kernel: &str) {
        let gone = lock(&self.disks.seen.0).remove(kernel);
        // The watch ends with this, once what it tells now is told, for which the lock is free.
        if let Some(Sees { consent, disks, .. }) = &gone {
            disks.iter().for_each(|one| consent.forget(&one.of.place));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_files::disk_table::{About, Layout};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Duration;

    fn disk(number: u32, size: u64) -> OfHost {
        OfHost {
            name: format!("disk{number}"),
            place: format!("place{number}"),
            about: About {
                size,
                sector: 512,
                layout: Layout::None,
            },
        }
    }

    type Answered = Result<Vec<Result<Held, String>>, String>;

    /// A user who is told what is asked, and answers what the test says.
    fn user() -> (Arc<Consent>, Receiver<Vec<String>>, Sender<Answered>) {
        let ((asks, asked), (answers, answer)) = (channel(), channel());
        let (asks, answer) = (Mutex::new(asks), Mutex::new(answer));
        let consent = Consent::new(Box::new(move |names| {
            lock(&asks).send(names.to_vec()).unwrap();
            lock(&answer).recv().unwrap()
        }));
        (consent, asked, answers)
    }

    const SOON: Duration = Duration::from_secs(20);

    #[test]
    fn l_fr16_a_user_is_asked_once_for_every_disk_and_a_refusal_holds() {
        let (consent, asked, answers) = user();
        (0..2).for_each(|number| consent.add(&disk(number, 1 << 20)));
        let reads = |place: &'static str| {
            let consent = Arc::clone(&consent);
            std::thread::spawn(move || consent.disk(place).map(drop).map_err(|why| why.kind()))
        };
        let all = [reads("place0"), reads("place1"), reads("place0")];
        assert_eq!(asked.recv_timeout(SOON).unwrap(), ["disk0", "disk1"]);
        answers.send(Err("no".into())).unwrap();
        for one in all {
            assert_eq!(one.join().unwrap(), Err(io::ErrorKind::PermissionDenied));
        }
        // However often a program tries, and also after the disk was divided anew.
        consent.remove("place0");
        consent.add(&disk(0, 1 << 20));
        for place in ["place0", "place1", "place0"] {
            assert!(consent.disk(place).is_err());
        }
        assert!(asked.try_recv().is_err());
        // A disk that came since is another one.
        consent.add(&disk(2, 1 << 20));
        let third = reads("place2");
        assert_eq!(asked.recv_timeout(SOON).unwrap(), ["disk2"]);
        answers.send(Ok(vec![Err("it went".into())])).unwrap();
        assert!(third.join().unwrap().is_err());
    }

    /// A disk is taken away while the user thinks: nobody waits for them any more.
    #[test]
    fn l_fr16_nobody_waits_for_a_disk_that_is_taken_away() {
        let (consent, asked, answers) = user();
        consent.add(&disk(0, 1 << 20));
        let waits = {
            let consent = Arc::clone(&consent);
            std::thread::spawn(move || consent.disk("place0").map(drop).map_err(|why| why.kind()))
        };
        asked.recv_timeout(SOON).unwrap();
        consent.forget("place0");
        assert_eq!(waits.join().unwrap(), Err(io::ErrorKind::NotFound));
        answers.send(Ok(Vec::new())).unwrap();
    }

    #[test]
    fn l_fr16_a_disk_that_is_divided_anew_goes_and_comes() {
        let (consent, _asked, _answers) = user();
        let seen = Seen::default();
        let one = |number, size| SeenOne {
            of: disk(number, size),
            name: format!("sd{number}"),
        };
        let sees = Sees {
            consent,
            disks: vec![one(0, 1 << 20), one(1, 1 << 20), one(2, 1 << 20)],
            _watch: None,
        };
        lock(&seen.0).insert("a".into(), sees);
        let wanted = [disk(0, 1 << 20), disk(1, 1 << 21), disk(3, 1 << 20)];
        let (goes, comes) = seen.change("a", &wanted);
        let goes: Vec<&str> = goes.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(goes, ["sd1", "sd2"]);
        assert_eq!(comes, [wanted[1].clone(), wanted[2].clone()]);
        // A distribution that sees none yet gets them all.
        assert_eq!(seen.change("b", &wanted).1.len(), 3);
        assert_eq!(seen.names("a").len(), 3);
        assert!(seen.names("b").is_empty());
    }
}
