//! The start: the files of an installed system become a kernel that is ready to run, and it runs.

use crate::acpi;
use crate::disk::{self, current, Disk, Own};
use crate::drivers::{self, Driver};
#[cfg(target_arch = "x86_64")]
use crate::firmware;
use crate::handed::{hand, Faults, Given, Letters, TESTSIGNING};
use crate::hive::Hive;
#[cfg(target_arch = "x86_64")]
use crate::input::{self, Input};
#[cfg(target_arch = "x86_64")]
use crate::later::{Later, WORKERS};
#[cfg(target_arch = "x86_64")]
use crate::link::{self, Link};
use crate::linked::{link, link_with, Files, Linked, Place as Came, Program};
use crate::processor::{self, Area};
use crate::release::Release;
#[cfg(target_arch = "x86_64")]
use crate::screen::{self, Screen};
use crate::space::{Holds, Space, Stretch, KERNEL, SHARED_WITH_PROGRAMS};
use crate::symbols::Symbols;
#[cfg(target_arch = "x86_64")]
use crate::unit::{self, Unit};
use crate::Result;
use dsx_memory::{Access, Pool, PAGE};
use dsx_syscall::bare::Start;
#[cfg(target_arch = "x86_64")]
use dsx_syscall::bare::{Bare, Controller, Counts, Fault, Left, SeenTo, Standing, Stopper};
use dsx_syscall::x86_64::{Reg, Value};
use std::collections::BTreeMap;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_arch = "x86_64")]
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
#[cfg(target_arch = "x86_64")]
use std::time::{SystemTime, UNIX_EPOCH};

/// The kernel's file.
pub const KERNEL_FILE: &str = "ntoskrnl.exe";
/// The settings of the system, which the start reads.
const SYSTEM: &str = "system";

/// The port that our own page writes to once the function that was called returns. A kernel that runs
/// by itself never returns, and what it writes to any port goes nowhere.
const RETURNED: u16 = 0xF4;
/// `out 0xF4, al`, and `hlt` for good.
const RETURN_PAGE: [u8; 5] = [0xE6, RETURNED as u8, 0xF4, 0xEB, 0xFD];

/// A kernel in the guest's memory, and how its processor enters it.
pub struct Ready {
    pub linked: Linked,
    pub start: Start,
    /// What the start put into memory, in the order of its places.
    pub taken: Vec<Stretch>,
    /// The files of drivers that the settings have begin with the kernel and that are not there.
    pub missing: Vec<String>,
    /// The files of those that are there and are not started, and why.
    pub refused: Vec<(String, String)>,
    /// What it took, by what was done.
    pub spent: Vec<(&'static str, Duration)>,
}

fn needed(files: &dyn Files, name: &str) -> Result<Vec<u8>> {
    (files.file(name)).ok_or_else(|| format!("the installed system has no {name}"))
}

/// The lists of faults. The settings may name the one of computers.
fn faults(settings: &Hive<'_>, files: &dyn Files) -> Result<Faults> {
    let errata = settings.key(&format!(r"{}\Control\Errata", current(settings)?));
    let named = errata.and_then(|errata| errata.text("InfName"));
    let named = named.unwrap_or_else(|| "errata.inf".to_owned());
    Ok(Faults {
        computers: needed(files, &named.to_ascii_lowercase())?,
        drivers: needed(files, "drvmain.sdb")?,
        more_drivers: files.file("drvpatch.sdb").unwrap_or_default(),
    })
}

/// The tables of letters that the settings name.
fn letters(settings: &Hive<'_>, files: &dyn Files) -> Result<Letters> {
    let pages = settings.key(&format!(r"{}\Control\Nls\CodePage", current(settings)?));
    let pages = pages.ok_or("the settings name no tables of letters")?;
    let table = |which: &str| {
        let number = pages.text(which);
        let name = number.and_then(|number| pages.text(&number));
        let name = name.ok_or_else(|| format!("the settings name no table of letters {which}"))?;
        needed(files, &name.to_ascii_lowercase())
    };
    Ok(Letters {
        ansi: table("ACP")?,
        oem: table("OEMCP")?,
        cases: needed(files, "l_intl.nls")?,
    })
}

/// Makes the kernel of the system in `files` ready in `memory`, which is new. `symbols` is the file of
/// symbols that belongs to the kernel.
///
/// The computer has so many `processors`, which a run has to have as well ([`run_on`]). With `own` it starts from that disk. The drivers there are signed for a test, and the system is told to take such ones.
pub fn prepare(
    memory: &Pool,
    files: &dyn Files,
    symbols: &[u8],
    options: &str,
    own: Option<Own<'_>>,
    processors: u8,
) -> Result<Ready> {
    let begun = Instant::now();
    let said = |name: &str, why: String| format!("{name}: {why}");
    files.release()?;
    let mut options = options.to_owned();
    // The guest changes its settings, so those on its disk are the ones that hold.
    let settings = match own.map(|own| own.disk.settings()) {
        None => needed(files, SYSTEM)?,
        Some(Some(settings)) => settings.map_err(|why| said("the settings on the disk", why))?,
        Some(None) => {
            let settings = disk::for_a_start(&needed(files, SYSTEM)?, disk::OnDisk::default());
            settings.map_err(|why| said(SYSTEM, why))?
        }
    };
    if own.is_some() && !options.split(' ').any(|word| word == TESTSIGNING) {
        options = format!("{options} {TESTSIGNING}").trim().to_owned();
    }
    let hive = Hive::read(&settings).map_err(|why| said(SYSTEM, why))?;
    let letters = letters(&hive, files)?;
    let found = Found {
        settings: &settings,
        letters: &letters,
        faults: &faults(&hive, files)?,
        drivers: &drivers::first(&hive, &current(&hive)?, own.map(|_| disk::FILE_SYSTEM)),
        disk: own.map(|own| own.disk),
        processors,
    };
    let drivers = own.map_or(&[][..], |own| own.drivers);
    let read = begun.elapsed();
    let files = WithOwn { files, drivers };
    let mut ready = make_ready(memory, &files, symbols, found, &options)?;
    ready.spent.insert(0, ("reading the settings", read));
    Ok(ready)
}

/// The files of the system and our own drivers, which are no files of its.
struct WithOwn<'a> {
    files: &'a dyn Files,
    drivers: &'a [(&'a str, &'a [u8])],
}

impl Files for WithOwn<'_> {
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.files.file(name)
    }

    fn release(&self) -> Result<Release> {
        self.files.release()
    }

    fn folder(&self, name: &str) -> &'static str {
        self.files.folder(name)
    }

    fn program(&self, name: &str) -> Result<Option<Program>> {
        self.files.program(name)
    }

    fn driver(&self, path: &str) -> Result<Option<Program>> {
        match self.drivers.iter().find(|(own, _)| *own == path) {
            // One that this program was built without.
            Some((_, [])) => Ok(None),
            // It is a part of this very program, so nobody has to say whose it is.
            Some((_, driver)) => Ok(Some(Program {
                bytes: driver.to_vec(),
                is_checked: true,
            })),
            None => self.files.driver(path),
        }
    }
}

/// What [`prepare`] finds in the settings and by them.
#[derive(Clone, Copy)]
pub struct Found<'a> {
    pub settings: &'a [u8],
    pub letters: &'a Letters,
    pub faults: &'a Faults,
    /// Those that begin with the kernel, in their order.
    pub drivers: &'a [Driver],
    pub disk: Option<&'a dyn Disk>,
    pub processors: u8,
}

/// As [`prepare`], with what that finds.
pub fn make_ready(
    memory: &Pool,
    files: &dyn Files,
    symbols: &[u8],
    found: Found<'_>,
    options: &str,
) -> Result<Ready> {
    let begun = Instant::now();
    let mut space = Space::new(memory)?;
    let paths: Vec<&str> = found.drivers.iter().map(|one| &*one.path).collect();
    let linked = link_with(&mut space, KERNEL_FILE, &paths, files)?;
    let put = begun.elapsed();
    let mut missing = Vec::new();
    let mut refused = Vec::new();
    let mut there = Vec::new();
    for (driver, index) in found.drivers.iter().zip(&linked.drivers) {
        match index {
            Came::At(index) => there.push((driver, *index)),
            Came::Refused(why) if driver.is_critical => {
                return Err(format!(
                    "{why}, and the installed system is not to start without it"
                ))
            }
            Came::Refused(why) => refused.push((driver.path.clone(), why.clone())),
            Came::Missing if driver.is_critical => {
                return Err(format!(
                    "the installed system has no {}, and is not to start without it",
                    driver.path
                ))
            }
            Came::Missing => missing.push(driver.path.clone()),
        }
    }
    let kernel = &linked.libraries[0];
    let symbols = Symbols::read(symbols).map_err(|why| format!("the kernel's symbols: {why}"))?;
    let wanted = kernel.symbols.as_ref();
    if wanted.is_none_or(|wanted| wanted.id != symbols.id) {
        let name = wanted.map_or("one that it does not name", |wanted| &wanted.name);
        return Err(format!(
            "the file of symbols is not this kernel's: it was made with {name}"
        ));
    }
    let tables = acpi::put(
        &mut space,
        found.processors,
        found.disk.map(|disk| disk.id()),
    )?;
    // The processor's own things come first: what the kernel is handed tells of all memory.
    let mut start = processor::start(&mut space, &Area::of(&symbols)?, kernel.entry)?;
    let shared = space.take(PAGE, PAGE, Holds::Data)?;
    space.map(SHARED_WITH_PROGRAMS, shared, PAGE, Access::READ_WRITE)?;
    space.lowest()?;
    let given = Given {
        linked: &linked,
        settings: found.settings,
        letters: found.letters,
        faults: found.faults,
        drivers: &there,
        tables,
        options,
        processor: &start,
        disk: found.disk,
    };
    let handed = hand(&mut space, &symbols, &given)?;
    processor::enter(&mut start, handed.block, handed.stack);
    processor::keeps(&mut start, handed.processor);
    let taken = space.taken().to_vec();
    Ok(Ready {
        linked,
        start,
        taken,
        missing,
        refused,
        spent: vec![
            (
                "reading, checking and putting its programs into memory",
                put,
            ),
            ("the rest", begun.elapsed() - put),
        ],
    })
}

/// Makes one function that the library `library` gives as `name` ready to be called with `arguments`, four
/// at most: the first proof that the files stand in memory as they are to.
pub fn function(
    memory: &Pool,
    files: &dyn Files,
    library: &str,
    name: &str,
    arguments: &[u64],
) -> Result<Ready> {
    const REGISTERS: [Reg; 4] = [Reg::Rcx, Reg::Rdx, Reg::R8, Reg::R9];
    if arguments.len() > REGISTERS.len() {
        return Err("a function is called with four arguments at most".to_owned());
    }
    let mut space = Space::new(memory)?;
    let linked = link(&mut space, library, files)?;
    let entry = linked.libraries[0].export(name);
    let entry = entry.ok_or_else(|| format!("{library} gives no {name} of its own"))?;
    let page = space.give(&RETURN_PAGE, Holds::Data)?;
    let at = page - KERNEL;
    let len = RETURN_PAGE.len() as u64;
    space.map(page, at, len, Access::READ_EXECUTE)?;
    const STACK: u64 = 4 * PAGE;
    let stack = space.take(STACK, PAGE, Holds::Stack)?;
    let end = KERNEL + stack + STACK;
    space.map(end - STACK, stack, STACK, Access::READ_WRITE)?;
    let mut start = processor::start(&mut space, &Area::PLAIN, entry)?;
    processor::enter(&mut start, 0, end);
    // Where a function returns to.
    space.put(stack + STACK - processor::LEFT, &page.to_le_bytes())?;
    for (reg, argument) in REGISTERS.into_iter().zip(arguments) {
        start.registers.retain(|(known, _)| *known != reg);
        start.registers.push((reg, Value::Word(*argument)));
    }
    let taken = space.taken().to_vec();
    Ok(Ready {
        linked,
        start,
        taken,
        missing: Vec::new(),
        refused: Vec::new(),
        spent: Vec::new(),
    })
}

/// How a run of the kernel's code ended.
#[cfg(target_arch = "x86_64")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The function returned this.
    Returned(u64),
    /// It cannot go on: why, and where the processor stands.
    Stopped(String, Standing),
}

/// What the kernel asked its processor for that no processor of the host's has, once each.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Asked {
    pub read: Vec<u32>,
    pub written: Vec<u32>,
    /// The ports it used, of which no device is at any, and how often.
    pub ports: BTreeMap<u16, u64>,
    /// What it asked the disk for, and what of that and of what it told the screen was wrong, the first few.
    pub disk: disk::Counts,
    pub wrong: Vec<String>,
}

/// Where a stretch of code ends, and who hears of what is touched in it, with the code's own address for it.
#[cfg(target_arch = "x86_64")]
pub type Within<'a> = (u64, &'a mut dyn FnMut(&Touch, u64));

/// Whoever looks into a run of the kernel's code.
#[cfg(target_arch = "x86_64")]
pub struct Watch<'a> {
    /// Gets what stops the run, before it begins. `None` on a host that has no way for it.
    pub begins: &'a mut dyn FnMut(Option<Stopper>),
    /// The faults that the code makes are kept ([`Ran::faults`]). Each then ends the run, and a system makes some thousands
    /// in a second, so this is only for whoever looks for why it stops.
    pub faults: bool,
    /// Hears how the run stands whenever it was stopped so, and says whether it goes on.
    pub stands: &'a mut dyn FnMut(&Ran) -> bool,
    /// Hears where the code goes on after every instruction, with how to learn how it stands. It takes many
    /// times as long.
    pub steps: Option<Steps<'a>>,
    /// The address of the function that `steps` hears from on, once the code goes into it. Until then it runs
    /// as fast as ever.
    pub from: Option<u64>,
    /// How many times the code goes into it before that.
    pub before: u32,
    /// Hears of everything that the code reads and writes from `from` on, instead of `steps`, until it goes to an
    /// instruction that is not before the address here: it returned, or called something.
    pub within: Option<Within<'a>>,
    /// The stretches of memory that are looked at, and who hears of every touch of their pages. Not together
    /// with `from`.
    pub looks: Option<Looks<'a>>,
    /// The addresses of functions that the code is told of as it goes into them, whichever program it does so for, and who
    /// hears how it stands there and says whether it goes on.
    pub heard: Option<Heard<'a>>,
}

#[cfg(target_arch = "x86_64")]
impl Watch<'_> {
    /// Whether the host has to end the run for something that the code does by itself.
    fn is_close(&self) -> bool {
        self.faults
            || self.steps.is_some()
            || self.from.is_some()
            || self.looks.is_some()
            || self.heard.is_some()
    }
}

/// Addresses of functions, and who hears of whoever goes into one.
#[cfg(target_arch = "x86_64")]
pub type Heard<'a> = (Vec<u64>, &'a mut dyn FnMut(&Standing) -> bool);

/// Stretches of memory, each its first byte and its length, and who hears of every touch of their pages.
#[cfg(target_arch = "x86_64")]
pub type Looks<'a> = (Vec<(u64, u64)>, &'a mut dyn FnMut(&Touch));

/// A touch of memory that is looked at.
#[cfg(target_arch = "x86_64")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touch {
    /// The byte of memory, and the word that it was in before.
    pub at: u64,
    pub had: u64,
    pub write: bool,
    /// The instruction that did it.
    pub from: u64,
}

#[cfg(target_arch = "x86_64")]
pub type Steps<'a> = &'a mut dyn FnMut(u64, &dyn Fn() -> Option<Standing>);

/// A fault, with how the processor stood as it was made.
#[cfg(target_arch = "x86_64")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Met {
    pub fault: Fault,
    pub standing: Standing,
    /// The words of the stack from its top on, as far as there are any.
    pub stack: Vec<u64>,
}

/// How many faults are kept: the first ones, of which the others may have come, and the last ones.
#[cfg(target_arch = "x86_64")]
const FIRST: usize = 8;
#[cfg(target_arch = "x86_64")]
const LAST: usize = 24;
/// How many words of the stack are looked at for where the code came from.
#[cfg(target_arch = "x86_64")]
const WORDS: u64 = 512;

/// The words of the stack that `standing` has in `memory`.
#[cfg(target_arch = "x86_64")]
pub fn stack(memory: &Pool, standing: &Standing) -> Vec<u64> {
    let places = (0..WORDS).map(|index| standing.stack.wrapping_add(index * 8));
    places
        .map_while(|at| crate::space::read(memory, standing.tables, at))
        .collect()
}

/// Where the time of a run went, for whoever wants it to be shorter.
#[cfg(target_arch = "x86_64")]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spent {
    /// How long the processors ran, all together.
    pub ran: Option<Duration>,
    /// What the host's hypervisor saw to without them leaving.
    pub seen_to: Vec<SeenTo>,
    /// How often they left to ask what they are, by what they asked for, and how often for a register that the hypervisor
    /// does not know, by its number.
    pub leaves: BTreeMap<u32, u64>,
    pub registers: BTreeMap<u32, u64>,
    /// How long they waited for the disk in all, and how long after the beginning they no longer had to.
    pub stood: Duration,
    pub heard_after: Option<Duration>,
}

/// A run of the kernel's code.
#[cfg(target_arch = "x86_64")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub ended: Ended,
    pub asked: Asked,
    /// The first faults it made and the last ones, where they were watched for.
    pub faults: Vec<Met>,
    pub counts: Counts,
    pub controller: Option<Controller>,
    /// How often something else ran in the stretch that everything is told of ([`Watch::within`]), before an
    /// instruction of it was done.
    pub interrupted: u32,
    /// How the unit for the interrupts of devices stands ([`Unit::tells`]).
    pub unit: Vec<String>,
    /// Only of a run that is over.
    pub spent: Spent,
}

/// An address that leads to `at` for a processor that stands so, where the host does not tell it: one near what the
/// registers have, or the one at which the start put it. `None` for what neither leads to.
#[cfg(target_arch = "x86_64")]
fn address_of(memory: &Pool, standing: &Standing, at: u64) -> Option<u64> {
    let leads = |address: u64| {
        let page = (address & !(PAGE - 1)) | (at % PAGE);
        let found = crate::space::leads_from(memory, standing.tables, page);
        (found == Some(at)).then_some(page)
    };
    let registers = [standing.stack, standing.result].into_iter();
    let registers = registers.chain(standing.given).chain(standing.kept);
    let near = registers.flat_map(|it| [it, it.wrapping_sub(PAGE), it.wrapping_add(PAGE)]);
    near.chain([KERNEL + at]).find_map(leads)
}

/// How often one instruction of a stretch may be interrupted before it is done, until nobody looks any more.
#[cfg(target_arch = "x86_64")]
const AGAIN: u32 = 1000;

/// How long an instruction can be.
#[cfg(target_arch = "x86_64")]
const LONGEST: u64 = 15;

/// Where the code is for the stretch that everything is told of ([`Watch::within`]).
#[cfg(target_arch = "x86_64")]
enum Place {
    Outside,
    /// It is about to do the instruction at `stands`, or in the middle of it, and touched this.
    Inside {
        stands: u64,
        touched: Vec<(Touch, u64)>,
        /// How often it was sent to a gate from there.
        sent: u32,
    },
    /// It handles an interrupt or a fault, or does what the stretch called, and comes back to the instruction there.
    Away {
        stands: u64,
        sent: u32,
    },
}

#[cfg(target_arch = "x86_64")]
impl Place {
    fn inside(stands: u64, sent: u32) -> Place {
        Place::Inside {
            stands,
            touched: Vec::new(),
            sent,
        }
    }

    /// How often the code was sent away from `at`, when that is where it comes back to.
    fn away_from(&self, at: u64) -> Option<u32> {
        match self {
            Place::Away { stands, sent } if *stands == at => Some(*sent),
            _ => None,
        }
    }
}

/// What the instruction at `stands` touched itself, of all that was `touched` until it was done. Where the host tells no
/// addresses, the tables on the way look like anything else that is touched.
#[cfg(target_arch = "x86_64")]
fn its_own(
    memory: &Pool,
    tables: u64,
    are_told: bool,
    stands: u64,
    mut touched: Vec<(Touch, u64)>,
) -> Vec<(Touch, u64)> {
    if !are_told {
        let ways = touched.iter().map(|(_, address)| *address).chain([stands]);
        let ways = ways.flat_map(|it| crate::space::tables_to(memory, tables, it));
        let ways: Vec<u64> = ways.collect();
        touched.retain(|(touch, _)| !ways.contains(&(touch.at - touch.at % PAGE)));
    }
    touched
}

/// Ends the way to the guest's programs with the run.
#[cfg(target_arch = "x86_64")]
struct Over<'a>(Option<&'a Link>);

#[cfg(target_arch = "x86_64")]
impl Drop for Over<'_> {
    fn drop(&mut self) {
        if let Some(link) = self.0 {
            link.over();
        }
    }
}

/// Runs the kernel in a compartment of this process, with `memory` as its memory, until it stops. With
/// `watch` its last faults are kept, on a host that has a way for that.
#[cfg(target_arch = "x86_64")]
pub fn run(memory: &Pool, start: &Start, watch: Option<Watch<'_>>) -> Result<Ran> {
    run_from(memory, start, watch, None, None, None, None)
}

/// As [`run`], with the disk that the kernel starts from, the screen that it shows its picture on, the user's keyboard and
/// mouse, and the way between its programs and the host.
#[cfg(target_arch = "x86_64")]
pub fn run_from(
    memory: &Pool,
    start: &Start,
    watch: Option<Watch<'_>>,
    disk: Option<&dyn Disk>,
    screen: Option<&dyn Screen>,
    input: Option<&Input>,
    link: Option<&Link>,
) -> Result<Ran> {
    let has = Has {
        disk,
        screen,
        input,
        link,
    };
    run_on(1, memory, start, watch, has)
}

/// What the computer has beside its processors and its memory.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy, Default)]
pub struct Has<'a> {
    pub disk: Option<&'a dyn Disk>,
    pub screen: Option<&'a dyn Screen>,
    pub input: Option<&'a Input>,
    pub link: Option<&'a Link>,
}

#[cfg(target_arch = "x86_64")]
impl Spent {
    fn asks(&mut self, leaves: &BTreeMap<u32, u64>) {
        for (leaf, count) in leaves {
            *self.leaves.entry(*leaf).or_default() += count;
        }
    }
}

/// What came of something that a processor left for.
#[cfg(target_arch = "x86_64")]
enum Went {
    /// It was seen to, and the processor goes on.
    Done,
    /// It is a register that no processor has.
    Refused,
    /// The computer ends with it, and why.
    Ends(String),
    /// It is nothing that a device answers.
    Else(Left),
}

/// What answers the processors for the devices, one processor or several at the same time.
#[cfg(target_arch = "x86_64")]
struct Answers<'a> {
    memory: &'a Pool,
    has: Has<'a>,
    later: Option<&'a Later<'a>>,
    asked: Mutex<Asked>,
    spent: Mutex<Spent>,
}

#[cfg(target_arch = "x86_64")]
impl Answers<'_> {
    fn spent(&self) -> MutexGuard<'_, Spent> {
        self.spent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sees_to(&self, bare: &mut Bare<'_>, left: Left) -> std::io::Result<Went> {
        /// How many of the things that went wrong with the disk, the screen and the input are kept.
        const KEPT: usize = 8;
        let (memory, has) = (self.memory, &self.has);
        let (answer, why) = match left {
            Left::PortRead {
                port: firmware::TIME,
                ..
            } => {
                let standing = bare.standing()?;
                let since = SystemTime::now().duration_since(UNIX_EPOCH);
                let time = firmware::time(since.unwrap_or_default());
                let [into, ..] = standing.given;
                let done = crate::space::write(memory, standing.tables, into, &time);
                (u32::from(done.is_none()), None)
            }
            Left::PortRead {
                port: firmware::END,
                ..
            } => {
                let [kind, ..] = bare.standing()?.given;
                return Ok(Went::Ends(firmware::end(kind).to_owned()));
            }
            Left::PortRead { port, .. } => {
                let (disk, screen) = (
                    has.disk.filter(|_| port == disk::PORT),
                    has.screen.filter(|_| port == screen::PORT),
                );
                let (input, link) = (
                    has.input.filter(|_| port == input::PORT),
                    has.link.filter(|_| port == link::PORT),
                );
                let stands = || bare.standing().map(|stands| (stands.tables, stands.given));
                if let Some(disk) = disk {
                    let (tables, given) = stands()?;
                    let begun = Instant::now();
                    // The others go on with theirs meanwhile.
                    let mut counts = disk::Counts::default();
                    let done = disk::answer(disk, memory, tables, given, self.later, &mut counts);
                    self.spent().stood += begun.elapsed();
                    self.asked().disk.add(counts);
                    done
                } else if let Some(screen) = screen {
                    let (tables, given) = stands()?;
                    screen::answer(screen, memory, tables, given)
                } else if let Some(input) = input {
                    let (tables, given) = stands()?;
                    input::answer(input, memory, tables, given)
                } else if let Some(link) = link {
                    let (tables, given) = stands()?;
                    link::answer(link, memory, tables, given)
                } else {
                    // No device is at any port, which reads as all ones.
                    *self.asked().ports.entry(port).or_default() += 1;
                    bare.give(u64::MAX)?;
                    return Ok(Went::Done);
                }
            }
            Left::PortWrite { port, .. } if port != RETURNED => {
                *self.asked().ports.entry(port).or_default() += 1;
                return Ok(Went::Done);
            }
            Left::RegisterRead { number } => {
                *self.spent().registers.entry(number).or_default() += 1;
                if let Some(value) = processor::register(number) {
                    bare.give(value)?;
                    return Ok(Went::Done);
                }
                note(&mut self.asked().read, number);
                return Ok(Went::Refused);
            }
            Left::RegisterWrite { number, .. } => {
                *self.spent().registers.entry(number).or_default() += 1;
                if processor::register(number).is_some() {
                    return Ok(Went::Done);
                }
                note(&mut self.asked().written, number);
                return Ok(Went::Refused);
            }
            left => return Ok(Went::Else(left)),
        };
        if let Some(why) = why {
            let mut asked = self.asked();
            if asked.wrong.len() < KEPT {
                asked.wrong.push(why);
            }
        }
        bare.give(answer.into())?;
        Ok(Went::Done)
    }
}

#[cfg(target_arch = "x86_64")]
fn note(list: &mut Vec<u32>, number: u32) {
    if !list.contains(&number) {
        list.push(number);
    }
}

/// The run of all processors. It is over when this goes, and then each of them leaves.
#[cfg(target_arch = "x86_64")]
struct Together {
    is_over: AtomicBool,
    /// Why a processor behind the first ended it, and how that one stood.
    ended: Mutex<Option<(String, Standing)>>,
    stopper: Option<Stopper>,
    /// Why those behind the first left, together.
    counts: Mutex<Counts>,
}

#[cfg(target_arch = "x86_64")]
impl Together {
    /// Keeps why a processor behind the first left, which is not run any more.
    fn gone(&self, bare: &Bare<'_>, answers: &Answers<'_>) {
        self.counts().add(&bare.counts());
        answers.spent().asks(bare.leaves());
    }

    fn counts(&self) -> MutexGuard<'_, Counts> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ended(&self) -> MutexGuard<'_, Option<(String, Standing)>> {
        self.ended.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stop(&self) {
        // Nothing goes on with a compartment that cannot be stopped: it has one processor.
        if let Some(Err(why)) = self.stopper.as_ref().map(Stopper::stop) {
            eprintln!("the guest's processors are not stopped: {why}");
        }
    }

    /// Runs one processor behind the first until all end.
    fn runs(&self, mut bare: Bare<'_>, number: usize, answers: &Answers<'_>) {
        let why = loop {
            if self.is_over.load(Ordering::SeqCst) {
                self.gone(&bare, answers);
                return;
            }
            let came = bare.run();
            match came.and_then(|left| answers.sees_to(&mut bare, left)) {
                Ok(Went::Done) => {}
                Ok(Went::Refused) => {
                    if let Err(why) = bare.refuse() {
                        break why.to_string();
                    }
                }
                Ok(Went::Ends(why)) => break why,
                // Somebody asked how the run stands, or it is over.
                Ok(Went::Else(Left::Interrupted)) => {}
                Ok(Went::Else(Left::Missing { at, write })) => break nothing_at(at, write),
                Ok(Went::Else(Left::Broken(why))) => break format!("processor {number}: {why}"),
                Ok(Went::Else(left)) => break format!("processor {number}: {left:?}"),
                Err(why) => break format!("processor {number}: {why}"),
            }
        };
        let standing = bare.standing().unwrap_or_default();
        self.ended().get_or_insert((why, standing));
        self.gone(&bare, answers);
        self.stop();
    }
}

#[cfg(target_arch = "x86_64")]
fn nothing_at(at: u64, write: bool) -> String {
    let what = if write { "wrote to" } else { "read" };
    format!("it {what} {at:#x}, where the computer has nothing")
}

/// Ends the run of the others when the first processor's does, however that ends.
#[cfg(target_arch = "x86_64")]
struct Last<'a>(&'a Together, Option<&'a Later<'a>>);

#[cfg(target_arch = "x86_64")]
impl Drop for Last<'_> {
    fn drop(&mut self) {
        self.0.is_over.store(true, Ordering::SeqCst);
        self.1.into_iter().for_each(Later::over);
        self.0.stop();
    }
}

/// As [`run_from`], on a computer with so many `processors`. Those behind the first begin when the guest's system has them
/// begin. A run that is looked into closely has only the first, and so the guest is to have been told ([`prepare`]).
#[cfg(target_arch = "x86_64")]
pub fn run_on(
    processors: u8,
    memory: &Pool,
    start: &Start,
    mut watch: Option<Watch<'_>>,
    has: Has<'_>,
) -> Result<Ran> {
    let failed = |why: std::io::Error| format!("the kernel's compartment: {why}");
    let unit = Arc::new(Unit::default());
    let later = has.disk.map(|disk| {
        let unit = Arc::clone(&unit);
        Later::new(disk, memory, Box::new(move || unit.raise(link::LINE)))
    });
    let later = later.as_ref();
    let made = match watch.as_ref().filter(|watch| watch.is_close()) {
        Some(_) if processors != 1 => {
            return Err("a run is looked into with one processor alone".to_owned())
        }
        Some(watch) => {
            match Bare::watching(memory, watch.steps.is_some() && watch.from.is_none()) {
                Err(why) if why.kind() == std::io::ErrorKind::Unsupported => Bare::new(memory),
                made => made,
            }
        }
        // It goes as fast as it can.
        None => Bare::first_of(memory, processors.into()),
    };
    let mut bare = made.map_err(failed)?;
    bare.start(start).map_err(failed)?;
    let raiser = bare.raiser();
    unit.begins(Box::new(move |interrupt| raiser.raise(interrupt)));
    let registers = Arc::clone(&unit);
    let registers = move |place, value| {
        let lets = registers.lets(link::LINE, place, value);
        let tells = |is| {
            if let Some(later) = later.filter(|_| lets == Some(is)) {
                later.is_heard(is);
            }
        };
        tells(false);
        let answer = registers.register(place, value);
        tells(true);
        answer
    };
    (bare.answers(unit::AT, Box::new(registers))).map_err(failed)?;
    if let Some(input) = has.input {
        let unit = Arc::clone(&unit);
        input.begins(Box::new(move || unit.raise(input::LINE)));
    }
    if let Some(link) = has.link {
        let unit = Arc::clone(&unit);
        link.begins(Box::new(move || unit.raise(link::LINE)));
    }
    // However the run ends, whoever waits for a program of the guest's hears that there is none any more.
    let _over = Over(has.link);
    if let Some(watch) = &mut watch {
        if let Some((stretches, _)) = &watch.looks {
            bare.look_at(stretches).map_err(failed)?;
        }
        // Whoever goes into the function touches its page. The kernel's code is as far from its address as the
        // start put it.
        if let Some(place) = watch.from.and_then(|from| from.checked_sub(KERNEL)) {
            bare.look_at(&[(place, 1)]).map_err(failed)?;
        }
        let heard = watch.heard.iter().flat_map(|(heard, _)| heard);
        for place in heard.filter_map(|at| at.checked_sub(KERNEL)) {
            bare.look_at(&[(place, 1)]).map_err(failed)?;
        }
        (watch.begins)(bare.stopper().ok());
    }
    let answers = Answers {
        memory,
        has,
        later,
        asked: Mutex::default(),
        spent: Mutex::default(),
    };
    let mut faults: Vec<Met> = Vec::new();
    let interrupted = std::cell::Cell::new(0);
    let asked = || {
        let mut asked = answers.asked().clone();
        if let Some((counts, wrong)) = later.map(Later::told) {
            asked.disk.add(counts);
            asked.wrong.extend(wrong);
        }
        asked
    };
    let ran = |bare: &Bare<'_>, ended, faults: &[Met]| Ran {
        ended,
        asked: asked(),
        faults: faults.to_vec(),
        counts: bare.counts(),
        controller: bare.controller(),
        interrupted: interrupted.get(),
        unit: unit.tells(),
        spent: Spent::default(),
    };
    let is_watched = watch.as_ref().is_some_and(Watch::is_close);
    let mut place = Place::Outside;
    // Whether the host tells addresses.
    let mut are_told = false;
    let gates = start.gates.base..=start.gates.base + u64::from(start.gates.limit);
    let meet = |bare: &Bare<'_>, faults: &mut Vec<Met>, fault: Fault| -> Result<()> {
        if faults.len() == FIRST + LAST {
            // Page faults are ordinary and many, so one of them goes before any other.
            const PAGE_FAULT: u8 = 14;
            let mut later = faults[FIRST..].iter();
            let ordinary = later.position(|met| met.fault.vector == PAGE_FAULT);
            faults.remove(FIRST + ordinary.unwrap_or(0));
        }
        let standing = bare.standing().map_err(failed)?;
        let stack = stack(memory, &standing);
        faults.push(Met {
            fault,
            standing,
            stack,
        });
        Ok(())
    };
    // A register that there is not is a fault as well, which is made here and so not told of.
    let refused = |bare: &Bare<'_>, faults: &mut Vec<Met>| -> Result<()> {
        const PROTECTION: u8 = 13;
        if !is_watched {
            return Ok(());
        }
        let fault = Fault {
            vector: PROTECTION,
            code: 0,
            address: 0,
            at: bare.standing().map_err(failed)?.at,
        };
        meet(bare, faults, fault)
    };
    let others = bare.others().map_err(failed)?;
    let together = Together {
        is_over: AtomicBool::new(false),
        ended: Mutex::new(None),
        stopper: bare.stopper().ok(),
        counts: Mutex::default(),
    };
    let (together, answers) = (&together, &answers);
    let ran: Result<Ran> = std::thread::scope(|threads| {
        // Before any thread, so that one that cannot begin ends those that did.
        let _last = Last(together, later);
        for later in later.into_iter().flat_map(|one| [one; WORKERS]) {
            let thread = std::thread::Builder::new().name("dsw-disk".to_owned());
            let works = thread.spawn_scoped(threads, move || later.works());
            works.map_err(failed)?;
        }
        for (number, one) in (1..).zip(others) {
            let thread = std::thread::Builder::new().name(format!("dsw-processor-{number}"));
            let runs = thread.spawn_scoped(threads, move || together.runs(one, number, answers));
            runs.map_err(failed)?;
        }
        let why = loop {
            let left = bare.run().map_err(failed)?;
            let left = match answers.sees_to(&mut bare, left).map_err(failed)? {
                Went::Done => continue,
                Went::Refused => {
                    refused(&bare, &mut faults)?;
                    bare.refuse().map_err(failed)?;
                    continue;
                }
                Went::Ends(why) => break why,
                Went::Else(left) => left,
            };
            match left {
                Left::PortWrite { port: RETURNED, .. } => {
                    let result = bare.standing().map_err(failed)?.result;
                    return Ok(ran(&bare, Ended::Returned(result), &faults));
                }
                Left::Interrupted => {
                    if let Some((why, standing)) = together.ended().take() {
                        return Ok(ran(&bare, Ended::Stopped(why, standing), &faults));
                    }
                    let Some(watch) = &mut watch else {
                        continue;
                    };
                    let standing = bare.standing().map_err(failed)?;
                    let why = "it was asked to".to_owned();
                    let so_far = ran(&bare, Ended::Stopped(why, standing), &faults);
                    if !(watch.stands)(&so_far) {
                        return Ok(so_far);
                    }
                }
                Left::Fault(fault) => {
                    meet(&bare, &mut faults, fault)?;
                }
                Left::Step { at } if matches!(place, Place::Inside { .. }) => {
                    let Place::Inside {
                        stands, touched, ..
                    } = std::mem::replace(&mut place, Place::Outside)
                    else {
                        continue;
                    };
                    let tables = bare.standing().map_err(failed)?.tables;
                    let touched = its_own(memory, tables, are_told, stands, touched);
                    let within = watch.as_mut().and_then(|watch| {
                        let from = watch.from?;
                        let (end, tells) = watch.within.as_mut()?;
                        touched
                            .iter()
                            .for_each(|(touch, address)| tells(touch, *address));
                        (from..*end).contains(&at).then_some(())
                    });
                    if within.is_some() {
                        place = Place::inside(at, 0);
                    } else {
                        // It returned, or called something. What a call left on the stack is right behind its instruction.
                        bare.look_at_all(false).map_err(failed)?;
                        let end = watch.as_ref().and_then(|watch| watch.within.as_ref());
                        let end = end.map_or(0, |(end, _)| *end);
                        let left = touched.last().filter(|(touch, _)| touch.write);
                        let back = left.and_then(|(touch, _)| {
                            let mut word = [0; 8];
                            memory.read(touch.at, &mut word).ok()?;
                            let word = u64::from_le_bytes(word);
                            (stands + 1..=stands + LONGEST)
                                .contains(&word)
                                .then_some(word)
                        });
                        if let Some(back) = back.filter(|back| *back < end) {
                            let tables = bare.standing().map_err(failed)?.tables;
                            if let Some(at) = crate::space::leads_from(memory, tables, back) {
                                bare.look_at(&[(at, 1)]).map_err(failed)?;
                                place = Place::Away {
                                    stands: back,
                                    sent: 0,
                                };
                            }
                        }
                    }
                }
                Left::Step { at } => {
                    let steps = watch.as_mut().and_then(|watch| watch.steps.as_mut());
                    if let Some(steps) = steps {
                        steps(at, &|| bare.standing().ok());
                    }
                }
                Left::Touch {
                    at,
                    write,
                    from,
                    runs,
                    address,
                } if matches!(place, Place::Inside { .. }) => {
                    let Place::Inside {
                        stands,
                        touched,
                        sent,
                    } = &mut place
                    else {
                        continue;
                    };
                    let standing = bare.standing().map_err(failed)?;
                    let tables = standing.tables;
                    let leads = |address: u64| crate::space::leads_from(memory, tables, address);
                    are_told |= address.is_some();
                    let address = address.or_else(|| address_of(memory, &standing, at));
                    // Whoever is interrupted reads its gate first. Its handler may be in the page of the instruction, and
                    // is not seen to begin then. An instruction that reads a gate itself looks the same and would be
                    // sent away for ever: after so many times in a row it is taken for one.
                    const MOST: u32 = 64;
                    let is_gate = address.is_some_and(|address| gates.contains(&address));
                    let is_sent = is_gate && *sent < MOST;
                    if *sent >= AGAIN {
                        // Its interrupts come faster than one instruction is looked at. The code goes on by itself.
                        bare.look_at_all(false).map_err(failed)?;
                        place = Place::Outside;
                        continue;
                    }
                    if is_sent || runs && from != *stands {
                        // Nothing said that the instruction is done, so an interrupt or a fault came before that. What it
                        // did so far is done again when the handler is ready. But where the host does an instruction in
                        // the processor's place, such as one that asks for an interrupt, the interrupt comes right behind
                        // it and nothing is said: then the code comes back to the next one.
                        let mut back = *stands;
                        let mut sent = *sent + 1;
                        let stretch = watch.as_mut().and_then(|watch| {
                            let (end, tells) = watch.within.as_mut()?;
                            Some((watch.from?..*end, tells))
                        });
                        if let Some((stretch, tells)) = stretch {
                            // On the way to the gate it stands there still. In the handler that is on its stack, under
                            // the fault's code where there is one.
                            let on_stack = [0, 8].map(|at| standing.stack.wrapping_add(at));
                            let on_stack =
                                on_stack.map(|at| crate::space::read(memory, tables, at));
                            let found = match is_sent {
                                true => [Some(from), None],
                                false => on_stack,
                            };
                            let mut found = found.into_iter().flatten();
                            if let Some(next) =
                                found.find(|at| stretch.contains(at) && at != stands)
                            {
                                its_own(memory, tables, are_told, *stands, std::mem::take(touched))
                                    .iter()
                                    .for_each(|(touch, address)| tells(touch, *address));
                                (back, sent) = (next, 1);
                            }
                        }
                        let stands = back;
                        interrupted.set(interrupted.get() + 1);
                        bare.look_at_all(false).map_err(failed)?;
                        place = Place::Outside;
                        if let Some(at) = leads(stands) {
                            bare.look_at(&[(at, 1)]).map_err(failed)?;
                            place = Place::Away { stands, sent };
                        }
                        continue;
                    }
                    // Else it is one of the tables that lead there.
                    if let Some(address) = address.filter(|it| !runs && leads(*it) == Some(at)) {
                        let mut had = [0; 8];
                        memory.read(at - at % 8, &mut had).map_err(failed)?;
                        let had = u64::from_le_bytes(had);
                        let touch = Touch {
                            at,
                            had,
                            write,
                            from,
                        };
                        touched.push((touch, address));
                    }
                }
                Left::Touch {
                    from, runs: true, ..
                } if place.away_from(from).is_some() => {
                    bare.look_at_all(true).map_err(failed)?;
                    place = Place::inside(from, place.away_from(from).unwrap_or(0));
                }
                Left::Touch { from, .. }
                    if watch
                        .as_ref()
                        .is_some_and(|it| it.from == Some(from) && it.before > 0) =>
                {
                    if let Some(watch) = &mut watch {
                        watch.before -= 1;
                    }
                }
                Left::Touch { from, .. }
                    if watch.as_ref().is_some_and(|it| it.from == Some(from)) =>
                {
                    if watch.as_ref().is_some_and(|it| it.within.is_some()) {
                        bare.look_at_all(true).map_err(failed)?;
                        place = Place::inside(from, 0);
                        continue;
                    }
                    bare.tell_steps().map_err(failed)?;
                    let steps = watch.as_mut().and_then(|watch| watch.steps.as_mut());
                    if let Some(steps) = steps {
                        steps(from, &|| bare.standing().ok());
                    }
                }
                Left::Touch {
                    from, runs: true, ..
                } if (watch.as_ref())
                    .and_then(|it| it.heard.as_ref())
                    .is_some_and(|(heard, _)| heard.contains(&from)) =>
                {
                    let standing = bare.standing().map_err(failed)?;
                    let heard = watch.as_mut().and_then(|watch| watch.heard.as_mut());
                    if heard.is_some_and(|(_, hears)| !hears(&standing)) {
                        let why = "it was asked to".to_owned();
                        return Ok(ran(&bare, Ended::Stopped(why, standing), &faults));
                    }
                }
                Left::Touch {
                    at, write, from, ..
                } => {
                    let mut had = [0; 8];
                    memory.read(at - at % 8, &mut had).map_err(failed)?;
                    let looks = watch.as_mut().and_then(|watch| watch.looks.as_mut());
                    if let Some((_, touched)) = looks {
                        let had = u64::from_le_bytes(had);
                        touched(&Touch {
                            at,
                            had,
                            write,
                            from,
                        });
                    }
                }
                Left::Halted => break "it stopped its processor".to_owned(),
                Left::Missing { at, write } => break nothing_at(at, write),
                Left::Broken(why) => break why,
                // What a device answers does not come here.
                Left::PortRead { .. }
                | Left::PortWrite { .. }
                | Left::RegisterRead { .. }
                | Left::RegisterWrite { .. } => {}
            }
        };
        let standing = bare.standing().map_err(failed)?;
        Ok(ran(&bare, Ended::Stopped(why, standing), &faults))
    });
    // Everybody else is done only now.
    ran.map(|mut ran| {
        ran.asked = asked();
        ran.counts.add(&together.counts());
        ran.spent = std::mem::take(&mut *answers.spent());
        ran.spent.asks(bare.leaves());
        if let Some(stopper) = &together.stopper {
            (ran.spent.ran, ran.spent.seen_to) = (stopper.ran(), stopper.seen_to());
        }
        ran.spent.heard_after = later.and_then(Later::heard_after);
        ran
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::{u32_at, u64_at, wide};
    use crate::disk::testing::Counted;
    use crate::drivers::List;
    use crate::testing::program::Program;
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    use crate::testing::program::{Gives, CODE};
    use crate::testing::system::{kernel, structures, BASE};
    use crate::testing::Files;

    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    #[test]
    #[ignore = "needs a hypervisor of the host's"]
    fn w_fr1_a_kernel_that_goes_on_is_stopped_from_outside_and_says_where_it_stands() {
        let memory = Pool::create(16 << 20).unwrap();
        // `jmp` to itself, for ever.
        let on = Program {
            base: 0x1_8000_0000,
            code: vec![0xEB, 0xFE],
            exports: vec![("On", Gives::At(CODE))],
            ..Program::default()
        };
        let files = Files([("hal.dll", on.file())].into());
        let ready = function(&memory, &files, "hal.dll", "On", &[]).unwrap();
        let entry = ready.linked.libraries[0].export("On").unwrap();
        let stops = std::cell::RefCell::new(None);
        let mut heard = 0;
        std::thread::scope(|threads| {
            let ran = run(
                &memory,
                &ready.start,
                Some(Watch {
                    faults: true,
                    begins: &mut |stopper| {
                        let stopper = stopper.unwrap();
                        stops.replace(Some(stopper.clone()));
                        threads.spawn(move || stopper.stop().unwrap());
                    },
                    stands: &mut |_| {
                        heard += 1;
                        if heard == 1 {
                            let stopper: Stopper = stops.take().unwrap();
                            stopper.stop().unwrap();
                        }
                        heard == 1
                    },
                    steps: None,
                    from: None,
                    before: 0,
                    within: None,
                    looks: None,
                    heard: None,
                }),
            );
            let Ended::Stopped(_, standing) = ran.unwrap().ended else {
                panic!("it returned");
            };
            assert_eq!(standing.at, entry);
        });
        assert_eq!(heard, 2);
    }

    fn letters_of_ours() -> Letters {
        Letters {
            ansi: vec![1; 16],
            oem: vec![2; 16],
            cases: vec![3; 5000],
        }
    }

    /// What says that it is settings, and how long they are.
    fn settings() -> Vec<u8> {
        let mut settings = b"regf and more".to_vec();
        settings.resize(40, 0);
        settings.extend(0x3000u32.to_le_bytes());
        settings
    }

    /// One that the kernel has already as a library, one of its own, and one whose file is not there.
    fn drivers_of_ours() -> Vec<Driver> {
        let driver = |service: &str, file: &str, list| Driver {
            service: service.to_owned(),
            path: format!(r"System32\drivers\{file}"),
            list,
            is_critical: false,
        };
        vec![
            driver("Known", "HAL.dll", List::Boot),
            driver("Own", "Own.sys", List::Core),
            driver("None", "None.sys", List::Boot),
        ]
    }

    fn ready(memory: &Pool, code: Vec<u8>) -> Ready {
        let (files, letters) = (kernel(code), letters_of_ours());
        let faults = Faults {
            computers: b"computers".to_vec(),
            drivers: b"drivers".to_vec(),
            more_drivers: Vec::new(),
        };
        let found = Found {
            settings: &settings(),
            letters: &letters,
            faults: &faults,
            drivers: &drivers_of_ours(),
            disk: Some(&Counted::new(1 << 20)),
            processors: 1,
        };
        make_ready(memory, &files, &structures(), found, "WORDS").unwrap()
    }

    fn register(start: &Start, wanted: Reg) -> u64 {
        let found = start.registers.iter().rev().find(|(reg, _)| *reg == wanted);
        match found.unwrap().1 {
            Value::Word(word) => word,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn w_fr1_the_kernel_is_handed_its_memory_its_libraries_and_its_settings() {
        let memory = Pool::create(64 << 20).unwrap();
        let ready = ready(&memory, vec![0xF4]);
        // Everything that the start gives is at the same distance from its place in memory.
        let read = |address: u64, len: usize| {
            let at = address
                .checked_sub(KERNEL)
                .expect("an address of the kernel's");
            let mut bytes = vec![0; len];
            memory.commit(at, len as u64).unwrap();
            memory.read(at, &mut bytes).unwrap();
            bytes
        };
        let word = |address: u64| u64_at(&read(address, 8), 0).unwrap();
        let number = |address: u64| u32_at(&read(address, 4), 0).unwrap();
        // The parts of a list, which goes round both ways.
        let parts = |head: u64| {
            let (mut all, mut at) = (Vec::new(), head);
            loop {
                let next = word(at);
                assert_eq!(word(next + 8), at);
                if next == head {
                    return all;
                }
                all.push(next);
                at = next;
            }
        };
        let block = register(&ready.start, Reg::Rcx);
        assert_eq!((number(block), number(block + 8)), (10, 192));
        // The one that was looked at, and not whatever a kernel asks for.
        assert_eq!(number(block + 12), 2);
        assert_eq!(register(&ready.start, Reg::Rsp) + 0x28, word(block + 64));
        assert_eq!(
            read(word(block + 80), number(block + 72) as usize),
            settings()
        );
        assert_eq!(read(word(block + 120), 6), b"WORDS\0");
        // The lists of faults, as they are in their files.
        for (place, file) in [(48, &b"computers"[..]), (64, b"drivers")] {
            let at = word(block + 144) + place;
            assert_eq!(number(at + 8) as usize, file.len());
            assert_eq!(read(word(at), file.len()), file);
        }
        // The settings are among the hives that are attached, by the name of their file and with nothing changed.
        let hives = parts(word(block + 144) + 32);
        assert_eq!(hives.len(), 1);
        assert_eq!(wide(&read(word(hives[0] + 0x10), 12)), "SYSTEM");
        assert_eq!(wide(&read(word(hives[0] + 0x38), 16)), "MACHINE\\");
        assert_eq!(wide(&read(word(hives[0] + 0x30), 12)), "SYSTEM");
        assert_eq!(word(hives[0] + 0x20), word(block + 80));
        // It is the system's own.
        assert_eq!(word(hives[0] + 0x18), 1);
        for (place, count) in [(0x68, 0x70), (0x78, 0x80)] {
            // One for each 512 bytes of what the file says is its length.
            assert_eq!(word(hives[0] + count), 24);
            assert_eq!(word(word(hives[0] + place)), 0);
        }
        assert_eq!(read(word(word(block + 128) + 16), 2), [3, 3]);
        // The disk, by the names it had before any driver, by the sum of its first sector and by its own number.
        let disks = parts(word(block + 136));
        assert_eq!(disks.len(), 1);
        let name = b"multi(0)disk(0)rdisk(0)\0";
        assert_eq!(read(word(disks[0] + 24), name.len()), name);
        // All of that sector is zero.
        assert_eq!((number(disks[0] + 32), number(disks[0] + 36)), (0, 0x10001));
        assert_eq!(read(disks[0] + 40, 16), b"a disk of tests!");
        // The drivers, each in its list, with its name in the settings and its place among the libraries.
        let text = |at: u64| {
            let len = usize::from(number(at) as u16);
            wide(&read(word(at + 8), len))
        };
        for (head, service, file) in [(48, "Known", "hal.dll"), (176, "Own", "Own.sys")] {
            let found = parts(block + head);
            assert_eq!(found.len(), 1);
            let settings = r"\Registry\Machine\System\CurrentControlSet\Services\";
            assert_eq!(text(found[0] + 32), format!("{settings}{service}"));
            assert!(text(found[0] + 16).starts_with(r"System32\drivers\"));
            assert_eq!(text(word(found[0] + 48) + 88), file);
        }
        assert_eq!(ready.missing, [r"System32\drivers\None.sys"]);
        // Below the computer is the part with the ACPI tables, which says where their list is in memory.
        let computer = word(block + 168);
        let part = word(computer + 8);
        assert_eq!((word(part), word(part + 24)), (computer, 12 << 32 | 3));
        assert_eq!(read(word(part + 24 + 32), 10), b"ACPI BIOS\0");
        let told = word(part + 64);
        assert_eq!(number(part + 24 + 24), 28 + number(told + 12));
        assert_eq!(read(KERNEL + word(told + 28), 4), b"XSDT");
        assert_eq!(word(told + 36), 3);

        // What is kept of the first processor, by which GS begins as well.
        let processor = register(&ready.start, Reg::GsBase);
        assert_eq!(word(block + 152), processor + 384);
        assert_eq!(
            (word(processor + 24), word(processor + 32)),
            (processor, processor + 384)
        );
        assert_eq!(word(processor), ready.start.segments.base);
        let gates = ready.start.gates.base;
        assert_eq!(word(gates + 4208), processor);
        // The end of a stack of its own.
        let idle = word(gates + 4216);
        assert_ne!(idle, word(block + 64));
        assert_eq!(word(ready.start.task.1.base + 4), idle);
        // The release that the kernel says it is.
        assert_eq!(number(word(block + 144) + 24), 0x0A00_0010);
        // What the maker's public header says of large stacks.
        assert_eq!(number(word(block + 144) + 20), 0x12000);
        assert_eq!(read(idle - 8, 8), [0; 8]);
        let symbols = Symbols::read(&structures()).unwrap();
        let names = crate::handed::empty(&symbols, &|at| Some(word(at)), block);
        assert_eq!(names, ["Process"]);

        let libraries = parts(block + 16);
        assert_eq!(libraries.len(), 4);
        for (entry, library) in libraries.iter().zip(&ready.linked.libraries) {
            assert_eq!(word(entry + 48), library.base);
            assert_eq!(word(entry + 56), library.entry);
            let len = u32_at(&read(entry + 88, 4), 0).unwrap() & 0xFFFF;
            let name = wide(&read(word(entry + 96), len as usize));
            assert!(library.path.ends_with(&format!(r"\{name}")), "{name}");
            assert_eq!(number(entry + 104) == 0x0400_0000, library.is_asked_for);
            // What a core driver asks for is told apart, behind the kernel's own part of the entry.
            let is_of_core = library.name == "shared.sys";
            assert_eq!(number(entry + 0x11C), u32::from(is_of_core), "{name}");
        }
        // All of memory once, and each part as what it is.
        let mut at = 0;
        // The page below each stack is no other's: the kernel takes it away.
        let mut below = vec![word(block + 64), idle];
        for end in &mut below {
            *end = (*end - KERNEL) / PAGE - 7;
        }
        for entry in parts(block + 32) {
            assert_eq!(word(entry + 24), at);
            let kind = number(entry + 16) as usize - 1;
            if Holds::ALL[kind] == Holds::SystemCode {
                assert!(ready.linked.libraries.iter().any(|one| {
                    let first = (one.base - KERNEL) / PAGE;
                    (at..at + word(entry + 32)).contains(&first)
                }));
            }
            let end = at + word(entry + 32);
            if Holds::ALL[kind] == Holds::Stack {
                below.retain(|page| !(at..end).contains(page));
            }
            at = end;
        }
        assert_eq!(at, memory.len() / PAGE);
        assert_eq!(below, []);
    }

    #[test]
    fn w_fr1_a_system_without_its_lists_of_faults_is_not_started_and_the_file_is_named() {
        let mut settings = crate::settings::Settings::default();
        settings.key("Select").number("Current", 1);
        let named = |settings: &crate::settings::Settings, files: Files| {
            let file = settings.file("SYSTEM");
            faults(&Hive::read(&file).unwrap(), &files)
        };
        let both = || Files([("errata.inf", vec![1]), ("drvmain.sdb", vec![2])].into());
        let found = named(&settings, both()).unwrap();
        assert_eq!((found.computers, found.drivers), (vec![1], vec![2]));
        // What an update brings is not in every system.
        assert!(found.more_drivers.is_empty());
        let mut updated = both();
        updated.0.insert("drvpatch.sdb", vec![3]);
        assert_eq!(named(&settings, updated).unwrap().more_drivers, [3]);
        for name in ["errata.inf", "drvmain.sdb"] {
            let mut files = both();
            files.0.remove(name);
            let why = named(&settings, files).unwrap_err();
            assert!(why.contains(name), "{why}");
        }
        // The settings may name another one.
        let errata = settings.key(r"ControlSet001\Control\Errata");
        errata.text("InfName", "Other.inf");
        let why = named(&settings, both()).unwrap_err();
        assert!(why.contains("other.inf"), "{why}");
    }

    #[test]
    fn w_fr1_symbols_of_another_kernel_are_refused() {
        let memory = Pool::create(64 << 20).unwrap();
        let mut files = kernel(vec![0xF4]);
        let other = Program {
            base: BASE,
            code: vec![0xF4],
            symbols: Some([8; 16]),
            ..Program::default()
        };
        files.0.insert(KERNEL_FILE, other.file());
        let found = Found {
            settings: b"",
            letters: &letters_of_ours(),
            faults: &Faults::default(),
            drivers: &[],
            disk: None,
            processors: 1,
        };
        let made = make_ready(&memory, &files, &structures(), found, "");
        assert!(made.err().unwrap().contains("own.pdb"));
    }

    /// Code of our own that runs where the kernel's does. It is put into a program file and linked, so it
    /// finds everything by its own place or by what the file lists.
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    mod runs {
        use super::*;
        #[cfg(windows)]
        use crate::testing::program::DATA;
        use crate::testing::system::{starts, together};
        use dsx_syscall::x86_64::Segment;

        std::arch::global_asm!(
            ".globl dsw_nt_calls",
            ".globl dsw_nt_calls_end",
            ".globl dsw_nt_program",
            ".globl dsw_nt_program_end",
            // The kernel of a disk's test, with a page at rcx: requests of 32 bytes each from its beginning on, a word at
            // 0x200 that the interrupt sets, and room at 0x300 for what is told of those that are done.
            ".globl dsw_nt_later",
            ".globl dsw_nt_later_end",
            ".globl dsw_nt_later_heard",
            ".balign 16",
            "dsw_nt_later:",
            "mov r12, rcx",
            // The line of the messages comes as the interrupt 0x41, and the processor's own controller is on.
            "movabs r13, 0xFFFFF800FEC00000",
            "mov dword ptr [r13], 0x32",
            "mov dword ptr [r13 + 0x10], 0x41",
            "movabs r14, 0xFFFFF800FEE00000",
            "mov dword ptr [r14 + 0xF0], 0x1FF",
            // Two reads, for which it does not wait.
            "mov r9, r12",
            "call 60f",
            "cmp eax, 2",
            "jne 9f",
            "lea r9, [r12 + 32]",
            "call 60f",
            "cmp eax, 2",
            "jne 9f",
            // What the test's disk waits for before it reads anything.
            "mov ecx, 3",
            "in al, 0xE6",
            "xor ebx, ebx",
            "3:",
            "cli",
            "cmp dword ptr [r12 + 0x200], 0",
            "jne 4f",
            "sti",
            "hlt",
            "jmp 3b",
            "4:",
            "mov dword ptr [r12 + 0x200], 0",
            "mov ecx, 7",
            "mov r8d, 64",
            "mov r9d, ebx",
            "shl r9d, 4",
            "lea r9, [r9 + r12 + 0x300]",
            "in eax, 0xE6",
            "cmp eax, 2",
            "ja 9f",
            "add ebx, eax",
            "cmp ebx, 2",
            "jb 3b",
            // The line is still from here on, and the third read is done when it is asked for.
            "mov dword ptr [r13 + 0x10], 0x10041",
            "lea r9, [r12 + 64]",
            "call 60f",
            "9:",
            "add eax, 100",
            "out 0xF4, al",
            "2:",
            "hlt",
            "jmp 2b",
            "60:",
            "mov ecx, 5",
            "xor edx, edx",
            "mov r8d, 32",
            "in eax, 0xE6",
            "ret",
            "dsw_nt_later_heard:",
            "mov dword ptr [r12 + 0x200], 1",
            "mov dword ptr [r14 + 0xB0], 0",
            "iretq",
            "dsw_nt_later_end:",
            // The kernel of the second test: it takes calls and page faults itself, and goes to a program
            // at rcx whose stack ends at rdx.
            ".balign 16",
            "dsw_nt_calls:",
            "lea r12, [rip + dsw_nt_calls]",
            "add r12, 0x1000",
            "mov r13, rcx",
            "mov r14, rdx",
            // The state segment's stack for whoever comes from a program.
            "sgdt [rsp + 8]",
            "mov rbx, [rsp + 10]",
            "add rbx, 0x100",
            "mov [rbx + 4], rsp",
            // Its own gates, with one for page faults.
            "lea rax, [rip + 5f]",
            "lea rdi, [r12 + 0x200]",
            "mov [rdi + 14 * 16], ax",
            "mov word ptr [rdi + 14 * 16 + 2], 0x10",
            "mov word ptr [rdi + 14 * 16 + 4], 0x8E00",
            "shr rax, 16",
            "mov [rdi + 14 * 16 + 6], ax",
            "shr rax, 16",
            "mov [rdi + 14 * 16 + 8], eax",
            "mov word ptr [rsp + 8], 0xFFF",
            "mov [rsp + 10], rdi",
            "lidt [rsp + 8]",
            // Where calls go: the segments, the address, and the flags that are off. That there are calls at all is
            // the loader's to turn on, as the system's kernel has it.
            "mov ecx, 0xC0000081",
            "xor eax, eax",
            "mov edx, 0x230010",
            "wrmsr",
            "lea rax, [rip + 4f]",
            "mov rdx, rax",
            "shr rdx, 32",
            "mov ecx, 0xC0000082",
            "wrmsr",
            "mov ecx, 0xC0000084",
            "mov eax, 0x4700",
            "xor edx, edx",
            "wrmsr",
            "xor r15d, r15d",
            // To the program.
            "push 0x2B",
            "push r14",
            "push 2",
            "push 0x33",
            "push r13",
            "iretq",
            // A call. The stack stays the program's, which is mapped for the kernel too.
            "4:",
            "add r15, rax",
            "sysretq",
            // A page fault: its code, and where it was from.
            "5:",
            "mov rax, cr2",
            "cmp rax, r12",
            "jne 6f",
            "mov rax, [rsp]",
            "shl rax, 16",
            "add rax, r15",
            "mov ecx, [rsp + 16]",
            "and ecx, 3",
            "shl rcx, 32",
            "or rax, rcx",
            "6:",
            "out 0xF4, al",
            "2:",
            "hlt",
            "jmp 2b",
            "dsw_nt_calls_end:",
            // A program: three calls, and then it reads what is the kernel's.
            ".balign 16",
            "dsw_nt_program:",
            "mov eax, 5",
            "syscall",
            "mov eax, 6",
            "syscall",
            "mov eax, 7",
            "syscall",
            "mov rax, [r12]",
            "ud2",
            "dsw_nt_program_end:",
        );

        extern "C" {
            static dsw_nt_later: u8;
            static dsw_nt_later_end: u8;
            static dsw_nt_later_heard: u8;
            static dsw_nt_calls: u8;
            static dsw_nt_calls_end: u8;
            static dsw_nt_program: u8;
            static dsw_nt_program_end: u8;
        }

        /// The code between two labels.
        ///
        /// # Safety
        ///
        /// Both are of the code above, `end` behind `begin`.
        unsafe fn between(begin: *const u8, end: *const u8) -> Vec<u8> {
            // SAFETY: the caller's contract; the program's code is never written.
            unsafe { std::slice::from_raw_parts(begin, end.offset_from(begin) as usize) }.to_vec()
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_a_kernel_out_of_a_program_file_starts_and_finds_what_it_is_handed() {
            let memory = Pool::create(64 << 20).unwrap();
            let ready = ready(&memory, starts());
            let Ran { ended, asked, .. } = run(&memory, &ready.start, None).unwrap();
            assert_eq!(ended, Ended::Returned(100));
            // It reads one port, where no device is.
            let ports = Asked {
                ports: [(0x71, 1)].into(),
                ..Asked::default()
            };
            assert_eq!(asked, ports);
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn x_fr15_processors_begin_take_interrupts_from_each_other_and_stop_together() {
            use std::sync::mpsc::{channel, RecvTimeoutError};
            for count in [1u8, 2, 4] {
                let memory = Pool::create(64 << 20).unwrap();
                let ready = ready(&memory, together());
                let (done, waits) = channel::<()>();
                let mut waits = Some(waits);
                let ran = std::thread::scope(|threads| {
                    let watch = Watch {
                        faults: false,
                        // One that waits for another that never comes would do so for ever.
                        begins: &mut |stopper| {
                            let (stopper, waits) = (stopper.unwrap(), waits.take().unwrap());
                            threads.spawn(move || {
                                // It hears at once when the run is over.
                                let most = std::time::Duration::from_secs(20);
                                if waits.recv_timeout(most) == Err(RecvTimeoutError::Timeout) {
                                    stopper.stop().unwrap();
                                }
                            });
                        },
                        stands: &mut |_| false,
                        steps: None,
                        from: None,
                        before: 0,
                        within: None,
                        looks: None,
                        heard: None,
                    };
                    let has = Has::default();
                    let ran = run_on(count, &memory, &ready.start, Some(watch), has);
                    drop(done);
                    ran.unwrap()
                });
                let all = (1u64 << count) - 1;
                let expected = all << 32 | u64::from(count);
                assert_eq!(ran.ended, Ended::Returned(expected), "{count}: {ran:#x?}");
            }
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_one_function_of_a_file_is_called_and_returns() {
            let memory = Pool::create(64 << 20).unwrap();
            let files = kernel(vec![0xF4]);
            let ready = function(&memory, &files, "hal.dll", "Twice", &[21]).unwrap();
            let ended = run(&memory, &ready.start, None).unwrap().ended;
            assert_eq!(ended, Ended::Returned(42));
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_every_touch_of_what_is_looked_at_is_told_and_happens() {
            let memory = Pool::create(64 << 20).unwrap();
            // `mov rax, [rcx]`, `mov [rcx], rdx`, `add rax, [rcx]`, `ret`.
            let code = vec![0x48, 0x8B, 0x01, 0x48, 0x89, 0x11, 0x48, 0x03, 0x01, 0xC3];
            let own = Program {
                base: 0x1_8000_0000,
                code,
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            // The first library is at the first place for one, and its data is empty.
            let first = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
            let library = &first.linked.libraries[0];
            let data = library.base + u64::from(DATA) + 0x800;
            drop(first);
            let memory = Pool::create(64 << 20).unwrap();
            let ready = function(&memory, &files, "hal.dll", "Own", &[data, 40]).unwrap();
            let mut told = Vec::new();
            let watch = Watch {
                faults: true,
                begins: &mut |_| {},
                stands: &mut |_| true,
                steps: None,
                from: None,
                before: 0,
                within: None,
                looks: Some((vec![(data - KERNEL, 8)], &mut |touch| {
                    told.push((touch.had, touch.write))
                })),
                heard: None,
            };
            let ended = run(&memory, &ready.start, Some(watch)).unwrap().ended;
            assert_eq!(ended, Ended::Returned(40));
            assert_eq!(told, [(0, false), (0, true), (40, false)]);
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_the_processors_clocks_are_said_to_be_as_steady_as_the_hosts() {
            // `push rbx`, `mov eax, ecx`, `cpuid`, `shl rdx, 32`, `or rax, rdx`, `pop rbx`, `ret`.
            let own = Program {
                base: 0x1_8000_0000,
                code: vec![
                    0x53, 0x89, 0xC8, 0x0F, 0xA2, 0x48, 0xC1, 0xE2, 0x20, 0x48, 0x09, 0xD0, 0x5B,
                    0xC3,
                ],
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            let ask = |leaf: u64| {
                let memory = Pool::create(64 << 20).unwrap();
                let ready = function(&memory, &files, "hal.dll", "Own", &[leaf]).unwrap();
                match run(&memory, &ready.start, None).unwrap().ended {
                    Ended::Returned(words) => words,
                    other => panic!("{other:?}"),
                }
            };
            // The timer goes on while the processor waits.
            assert_ne!(ask(6) & 1 << 2, 0);
            // The counter runs evenly when the host's does.
            // SAFETY: every processor of 64 bits has the instruction.
            #[allow(unused_unsafe)]
            let host = unsafe { std::arch::x86_64::__cpuid(0x8000_0007) }.edx;
            assert_eq!(ask(0x8000_0007) >> 32 & 1 << 8, u64::from(host & 1 << 8));
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_code_that_lets_interrupts_in_goes_on_when_every_instruction_is_told() {
            let memory = Pool::create(64 << 20).unwrap();
            // `sti`, `nop`, `cli`, `mov eax, 7`, `ret`.
            let own = Program {
                base: 0x1_8000_0000,
                code: vec![0xFB, 0x90, 0xFA, 0xB8, 7, 0, 0, 0, 0xC3],
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            let ready = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
            let entry = ready.linked.libraries[0].export("Own").unwrap();
            let mut told = Vec::new();
            use std::sync::mpsc::{channel, RecvTimeoutError};
            let (done, waits) = channel::<()>();
            let mut waits = Some(waits);
            let ran = std::thread::scope(|threads| {
                let watch = Watch {
                    faults: true,
                    // One that stays where it is would do so for ever.
                    begins: &mut |stopper| {
                        let (stopper, waits) = (stopper.unwrap(), waits.take().unwrap());
                        threads.spawn(move || {
                            // It hears at once when the run is over.
                            let most = std::time::Duration::from_secs(5);
                            if waits.recv_timeout(most) == Err(RecvTimeoutError::Timeout) {
                                stopper.stop().unwrap();
                            }
                        });
                    },
                    stands: &mut |_| false,
                    steps: Some(&mut |at, _| told.push(at.wrapping_sub(entry))),
                    from: None,
                    before: 0,
                    within: None,
                    looks: None,
                    heard: None,
                };
                let ran = run(&memory, &ready.start, Some(watch)).unwrap();
                drop(done);
                ran
            });
            assert_eq!(ran.ended, Ended::Returned(7));
            assert_eq!(told[..4], [1, 2, 3, 8]);
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_instructions_are_told_from_a_function_on() {
            let memory = Pool::create(64 << 20).unwrap();
            // `nop`, `nop`, `call` to the byte 16, `ret`; and there `mov eax, 7`, `ret`.
            let mut code = vec![0x90, 0x90, 0xE8, 9, 0, 0, 0, 0xC3];
            code.resize(16, 0xCC);
            code.extend([0xB8, 7, 0, 0, 0, 0xC3]);
            let own = Program {
                base: 0x1_8000_0000,
                code,
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            let ready = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
            let entry = ready.linked.libraries[0].export("Own").unwrap();
            let mut told = Vec::new();
            let watch = Watch {
                faults: true,
                begins: &mut |_| {},
                stands: &mut |_| true,
                steps: Some(&mut |at, _| told.push(at.wrapping_sub(entry))),
                from: Some(entry + 16),
                before: 0,
                within: None,
                looks: None,
                heard: None,
            };
            let ended = run(&memory, &ready.start, Some(watch)).unwrap().ended;
            assert_eq!(ended, Ended::Returned(7));
            assert_eq!(told[..4], [16, 21, 7, told[3]]);
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_all_that_a_stretch_of_code_touches_is_told() {
            let memory = Pool::create(64 << 20).unwrap();
            let [low, high] = (DATA - CODE - 7).to_le_bytes()[..2] else {
                unreachable!()
            };
            // `mov rax, [the data]`, `push rax`, `pop rcx`, `nop`; and behind the stretch `mov eax, 7`, `ret`.
            let mut code = vec![0x48, 0x8B, 0x05, low, high, 0, 0, 0x50, 0x59, 0x90];
            code.extend([0xB8, 7, 0, 0, 0, 0xC3]);
            let own = Program {
                base: 0x1_8000_0000,
                code,
                data: vec![(0, 0x1234u64.to_le_bytes().to_vec())],
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            let ready = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
            let library = &ready.linked.libraries[0];
            let (entry, data) = (
                library.export("Own").unwrap(),
                library.base + u64::from(DATA),
            );
            let mut told = Vec::new();
            let mut touched = |touch: &Touch, address: u64| {
                told.push((touch.from - entry, address, touch.write, touch.had));
            };
            let watch = Watch {
                faults: true,
                begins: &mut |_| {},
                stands: &mut |_| true,
                steps: None,
                from: Some(entry),
                before: 0,
                within: Some((entry + 10, &mut touched)),
                looks: None,
                heard: None,
            };
            let ended = run(&memory, &ready.start, Some(watch)).unwrap().ended;
            assert_eq!(ended, Ended::Returned(7));
            let stack = told[1].1;
            // What was on the stack before nobody says.
            assert_eq!(told[0], (0, data, false, 0x1234));
            assert_eq!((told[1].0, told[1].2), (7, true));
            assert_eq!(told[2..], [(8, stack, false, 0x1234)]);
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_a_stretch_of_code_goes_on_behind_what_it_calls() {
            let memory = Pool::create(64 << 20).unwrap();
            // The stretch: `call` to the byte 16, `push rax`, `pop rcx`. Then `ret`; and at 16 `mov eax, 7`,
            // `push rdx`, `pop rdx`, `ret`.
            let mut code = vec![0xE8, 11, 0, 0, 0, 0x50, 0x59, 0xC3];
            code.resize(16, 0xCC);
            code.extend([0xB8, 7, 0, 0, 0, 0x52, 0x5A, 0xC3]);
            let own = Program {
                base: 0x1_8000_0000,
                code,
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            let ready = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
            let entry = ready.linked.libraries[0].export("Own").unwrap();
            let mut told = Vec::new();
            let mut touched = |touch: &Touch, address: u64| {
                told.push((touch.from - entry, address, touch.write));
            };
            let watch = Watch {
                faults: true,
                begins: &mut |_| {},
                stands: &mut |_| true,
                steps: None,
                from: Some(entry),
                before: 0,
                within: Some((entry + 7, &mut touched)),
                looks: None,
                heard: None,
            };
            let ended = run(&memory, &ready.start, Some(watch)).unwrap().ended;
            assert_eq!(ended, Ended::Returned(7));
            let stack = told[0].1;
            assert_eq!(
                told,
                [(0, stack, true), (5, stack, true), (6, stack, false)]
            );
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_whoever_goes_into_a_function_is_heard_of_and_may_be_the_last() {
            // `mov ecx, 5`, `call` to the byte 32, `mov ecx, 6`, the same again, `ret`; and at 32 `mov eax, ecx`, `ret`.
            let mut code = vec![0xB9, 5, 0, 0, 0, 0xE8, 22, 0, 0, 0];
            code.extend([0xB9, 6, 0, 0, 0, 0xE8, 12, 0, 0, 0, 0xC3]);
            code.resize(32, 0xCC);
            code.extend([0x89, 0xC8, 0xC3]);
            let own = Program {
                base: 0x1_8000_0000,
                code,
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            for (most, expected) in [(u64::MAX, vec![5, 6]), (5, vec![5])] {
                // Memory is new at each start.
                let memory = Pool::create(64 << 20).unwrap();
                let ready = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
                let entry = ready.linked.libraries[0].export("Own").unwrap();
                let mut told = Vec::new();
                let mut hears = |standing: &Standing| {
                    assert_eq!(standing.at, entry + 32);
                    told.push(standing.given[0] & 0xFFFF_FFFF);
                    standing.given[0] & 0xFFFF_FFFF != most
                };
                let watch = Watch {
                    faults: true,
                    begins: &mut |_| {},
                    stands: &mut |_| true,
                    steps: None,
                    from: None,
                    before: 0,
                    within: None,
                    looks: None,
                    heard: Some((vec![entry + 32], &mut hears)),
                };
                let ended = run(&memory, &ready.start, Some(watch)).unwrap().ended;
                assert_eq!(matches!(ended, Ended::Returned(6)), most == u64::MAX);
                assert_eq!(told, expected);
            }
        }

        /// The interrupt of the next test's code.
        #[cfg(windows)]
        const VECTOR: u8 = 0x40;

        /// Runs a stretch of four instructions. With the first the processor interrupts itself by its interrupt
        /// controller, whose page is at rcx, and `arms` has that do more before. What it ended with, which is how often the handler ran, how
        /// often the stretch was interrupted, and what was told where that is not what it touches, once each.
        #[cfg(windows)]
        fn interrupted(arms: &[[u8; 10]]) -> (Ended, u32, Option<String>) {
            use std::sync::mpsc::{channel, RecvTimeoutError};
            const HANDLER: u32 = 64;
            let memory = Pool::create(64 << 20).unwrap();
            // `xor r8d, r8d`, `mov r9, rcx`. The controller is turned on: `mov dword ptr [rcx + 0xF0], 0x1FF`.
            let mut code = vec![0x45, 0x31, 0xC0, 0x49, 0x89, 0xC9];
            code.extend([0xC7, 0x81, 0xF0, 0, 0, 0, 0xFF, 1, 0, 0]);
            code.extend(arms.concat());
            // `sti`.
            code.push(0xFB);
            let begin = code.len();
            // The stretch: `mov dword ptr [rcx + 0x300], ...`, `mov rcx, [the data]`, `push rcx`, `pop rdx`. Then `cli`,
            // `mov eax, r8d`, `ret`. An interrupt from before could come at once or behind the first instruction, as
            // the processor likes.
            code.extend([0xC7, 0x81, 0, 3, 0, 0, VECTOR, 0x40, 4, 0]);
            code.extend([0x48, 0x8B, 0x0D]);
            code.extend((DATA + 0x100 - CODE - begin as u32 - 17).to_le_bytes());
            code.extend([0x51, 0x5A, 0xFA, 0x44, 0x89, 0xC0, 0xC3]);
            // The handler: `inc r8d`, `mov dword ptr [r9 + 0xB0], 0`, `iretq`. It is in another page, as a kernel's is:
            // AMD's processors seem to tell nothing of an `iretq` that ends the telling of instructions, and so would go on in
            // the page that they had for it.
            let mut handler = vec![0xCC; HANDLER as usize];
            handler.extend([0x41, 0xFF, 0xC0, 0x41, 0xC7, 0x81, 0xB0, 0, 0, 0]);
            handler.extend([0, 0, 0, 0, 0x48, 0xCF]);
            let handler = Program {
                base: 0x1_8000_0000,
                code: handler,
                exports: vec![("Handler", Gives::At(CODE + HANDLER))],
                ..Program::default()
            };
            let own = Program {
                base: 0x1_8000_0000,
                code,
                data: vec![(0x100, 0x1234u64.to_le_bytes().to_vec())],
                imports: vec![("handler.dll", vec!["Handler"])],
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file()), ("handler.dll", handler.file())].into());
            let mut ready = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
            let library = &ready.linked.libraries[0];
            let data = library.base + u64::from(DATA) + 0x100;
            let entry = library.export("Own").unwrap();
            let handler = ready.linked.libraries[1].export("Handler").unwrap();
            let tables = register(&ready.start, Reg::Cr3);
            let write = |at: u64, bytes: &[u8]| {
                crate::space::write(&memory, tables, at, bytes).unwrap();
            };
            let low = handler & 0xFFFF | 0x10 << 16 | 0x8E00 << 32 | (handler >> 16 & 0xFFFF) << 48;
            let gate = [low, handler >> 32].map(u64::to_le_bytes).concat();
            write(ready.start.gates.base + u64::from(VECTOR) * 16, &gate);
            // A page of the stack that nothing uses leads to the controller: the last table, by the way on which
            // the tables lead to themselves.
            let page = (register(&ready.start, Reg::Rsp) & !(PAGE - 1)) - 2 * PAGE;
            let place = 0xFFFF << 48 | 0x1ED << 39 | (page & 0xFFFF_FFFF_F000) >> 9;
            write(place, &(0xFEE0_0000u64 | 0x13).to_le_bytes());
            ready.start.registers.push((Reg::Rcx, Value::Word(page)));

            let begins_at = entry + begin as u64;
            let mut told = Vec::new();
            let mut touched = |touch: &Touch, address: u64| {
                told.push((touch.from - begins_at, address, touch.write));
            };
            let (done, waits) = channel::<()>();
            let mut waits = Some(waits);
            let ran = std::thread::scope(|threads| {
                let watch = Watch {
                    faults: true,
                    // One that is interrupted again and again would go on for ever.
                    begins: &mut |stopper| {
                        let (stopper, waits) = (stopper.unwrap(), waits.take().unwrap());
                        threads.spawn(move || {
                            // It hears at once when the run is over.
                            let most = std::time::Duration::from_secs(5);
                            if waits.recv_timeout(most) == Err(RecvTimeoutError::Timeout) {
                                stopper.stop().unwrap();
                            }
                        });
                    },
                    stands: &mut |_| false,
                    steps: None,
                    from: Some(begins_at),
                    before: 0,
                    within: Some((begins_at + 19, &mut touched)),
                    looks: None,
                    heard: None,
                };
                let ran = run(&memory, &ready.start, Some(watch)).unwrap();
                drop(done);
                ran
            });
            let stack = told.get(1).map_or(0, |(_, address, _)| *address);
            let all = [(10, data, false), (17, stack, true), (18, stack, false)];
            let other = (told != all).then(|| format!("{told:#x?} and not {all:#x?}"));
            (ran.ended, ran.interrupted, other)
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_an_interrupt_does_not_end_a_stretch_of_code_and_is_not_told() {
            assert_eq!(interrupted(&[]), (Ended::Returned(1), 1, None));
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_a_timer_that_goes_on_does_not_keep_a_stretch_of_code_from_its_end() {
            // Its timer counts down from here at each turn of its clock, and begins anew each time: some milliseconds, as
            // the system's own. The code's time stands still while it is looked at, but going into it and out of it
            // counts, and a tenth of this was too short for that where the host is a virtual machine itself.
            let [a, b, c, d] = 1_000_000u32.to_le_bytes();
            let (ended, times, other) = interrupted(&[
                [0xC7, 0x81, 0xE0, 3, 0, 0, 0xB, 0, 0, 0],
                [0xC7, 0x81, 0x20, 3, 0, 0, VECTOR, 0, 2, 0],
                [0xC7, 0x81, 0x80, 3, 0, 0, a, b, c, d],
            ]);
            // It came to its end, and all that it touches was told once, with nothing of the handler's.
            assert!(matches!(ended, Ended::Returned(1..)), "{ended:?}");
            assert_eq!(other, None, "after {times} interrupts");
            assert!(times > 0);
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_instructions_are_told_from_the_second_time_on() {
            let memory = Pool::create(64 << 20).unwrap();
            // Two times `call` to the byte 16, and `ret`; and there `mov eax, 7`, `ret`.
            let mut code = vec![0xE8, 11, 0, 0, 0, 0xE8, 6, 0, 0, 0, 0xC3];
            code.resize(16, 0xCC);
            code.extend([0xB8, 7, 0, 0, 0, 0xC3]);
            let own = Program {
                base: 0x1_8000_0000,
                code,
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            let ready = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
            let entry = ready.linked.libraries[0].export("Own").unwrap();
            let mut told = Vec::new();
            let watch = Watch {
                faults: true,
                begins: &mut |_| {},
                stands: &mut |_| true,
                steps: Some(&mut |at, _| told.push(at.wrapping_sub(entry))),
                from: Some(entry + 16),
                before: 1,
                within: None,
                looks: None,
                heard: None,
            };
            let ended = run(&memory, &ready.start, Some(watch)).unwrap().ended;
            assert_eq!(ended, Ended::Returned(7));
            assert_eq!(told[..3], [16, 21, 10]);
        }

        #[cfg(windows)]
        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr1_every_instruction_is_told_to_whoever_asks_for_it() {
            let memory = Pool::create(64 << 20).unwrap();
            let files = kernel(vec![0xF4]);
            let ready = function(&memory, &files, "hal.dll", "Twice", &[21]).unwrap();
            let mut told = Vec::new();
            let watch = Watch {
                faults: true,
                begins: &mut |_| {},
                stands: &mut |_| true,
                steps: Some(&mut |at, standing| told.push((at, standing().unwrap().result))),
                from: None,
                before: 0,
                within: None,
                looks: None,
                heard: None,
            };
            let ended = run(&memory, &ready.start, Some(watch)).unwrap().ended;
            assert_eq!(ended, Ended::Returned(42));
            // After the first instruction the code stands at the second one, with its result.
            let entry = ready.linked.libraries[0].export("Twice").unwrap();
            assert_eq!(told[0], (entry + 4, 42));
            assert_eq!(told[1].1, 42);
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn x_fr33_calls_and_faults_of_a_program_go_to_the_kernels_own_code_in_the_compartment() {
            const PROGRAM: u64 = 0x40_0000;
            let memory = Pool::create(64 << 20).unwrap();
            // SAFETY: the labels of one piece of code each.
            let (code, program) = unsafe {
                (
                    between(&raw const dsw_nt_calls, &raw const dsw_nt_calls_end),
                    between(&raw const dsw_nt_program, &raw const dsw_nt_program_end),
                )
            };
            let mut space = Space::new(&memory).unwrap();
            let linked = link(&mut space, KERNEL_FILE, &kernel(code)).unwrap();
            let stack = space.give(&[0; 4 * PAGE as usize], Holds::Stack).unwrap();
            let at = space.take(2 * PAGE, PAGE, Holds::Data).unwrap();
            space.put(at, &program).unwrap();
            let maps = [(0, Access::READ_EXECUTE), (PAGE, Access::READ_WRITE)];
            for (from, access) in maps {
                (space.map_for_programs(PROGRAM + from, at + from, PAGE, access)).unwrap();
            }
            let mut start =
                processor::start(&mut space, &Area::PLAIN, linked.libraries[0].entry).unwrap();
            processor::enter(&mut start, PROGRAM, stack + 4 * PAGE);
            start
                .registers
                .push((Reg::Rdx, Value::Word(PROGRAM + 2 * PAGE)));
            let Ran { ended, asked, .. } = run(&memory, &start, None).unwrap();
            // The calls' sum; a read of a page that is there, by a program; and from ring 3. No call left
            // the compartment on the way, or its end would be here.
            let expected = 3 << 32 | 5 << 16 | (5 + 6 + 7);
            assert_eq!(
                (ended, asked),
                (Ended::Returned(expected), Asked::default())
            );
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr8_the_disk_is_read_into_the_memory_that_its_driver_names() {
            const LEN: u64 = 3 * PAGE;
            // `in eax, port`, `ret`, as the driver has it.
            let own = Program {
                base: 0x1_8000_0000,
                code: vec![0xE5, disk::PORT as u8, 0xC3],
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            let disk = Counted::new(1 << 20);
            let asks = |what: u64, at: u64, len: u64| {
                // Memory is new at each start.
                let memory = Pool::create(64 << 20).unwrap();
                let mut ready =
                    function(&memory, &files, "hal.dll", "Own", &[what, at, len]).unwrap();
                // The stack has room below what is used of it, which is not on the edge of a page.
                let into = register(&ready.start, Reg::Rsp) - LEN - PAGE - 8;
                ready.start.registers.push((Reg::R9, Value::Word(into)));
                let ran =
                    run_from(&memory, &ready.start, None, Some(&disk), None, None, None).unwrap();
                let tables = register(&ready.start, Reg::Cr3);
                let read = |at: u64| crate::space::read(&memory, tables, into + at).unwrap();
                (ran.ended, ran.asked, read(0), read(len.saturating_sub(8)))
            };
            let (ended, asked, first, last) = asks(1, 5 * 512, LEN);
            let read = disk::Counts {
                reads: 1,
                bytes: LEN,
                last: [(5 * 512, LEN, false)].into(),
                ..disk::Counts::default()
            };
            assert_eq!(
                (ended, asked.disk, asked.wrong),
                (Ended::Returned(0), read, Vec::new())
            );
            assert_eq!(first, 0x0505_0505_0505_0505);
            assert_eq!(last, 0x1C1C_1C1C_1C1C_1C1C);
            let (ended, _, len, _) = asks(0, 0, 24);
            assert_eq!((ended, len), (Ended::Returned(0), 1 << 20));
            // What is written comes out of the guest's memory, whatever is there, and is read again.
            let (ended, asked, there, _) = asks(2, 8 * 512, LEN);
            assert_eq!((ended, asked.disk.written), (Ended::Returned(0), LEN));
            let (ended, _, first, _) = asks(1, 8 * 512, LEN);
            assert_eq!((ended, first), (Ended::Returned(0), there));
            for what in [3, 4] {
                assert_eq!(asks(what, 8 * 512, 4096).0, Ended::Returned(0));
            }
            assert_eq!(asks(1, 8 * 512, 512).2, 0);
            // Behind its end there is nothing, and the driver hears it.
            let (ended, asked, ..) = asks(1, 1 << 20, 512);
            assert_eq!((ended, asked.wrong.len()), (Ended::Returned(1), 1));
        }

        /// A disk that reads only once the guest went on, and then only when two reads are there at the same time.
        struct Waits {
            disk: Counted,
            goes_on: Mutex<bool>,
            changed: std::sync::Condvar,
            both: std::sync::Barrier,
        }

        impl Disk for Waits {
            fn len(&self) -> u64 {
                self.disk.len()
            }

            fn id(&self) -> [u8; 16] {
                self.disk.id()
            }

            fn read(&self, at: u64, into: &mut [u8]) -> std::io::Result<()> {
                /// The first byte that is read without waiting.
                const ALONE: u64 = 1 << 19;
                if at < ALONE {
                    let most = Duration::from_secs(20);
                    let held = self.goes_on.lock().unwrap();
                    let waited = self.changed.wait_timeout_while(held, most, |goes| !*goes);
                    if waited.unwrap().1.timed_out() {
                        return Err(std::io::ErrorKind::TimedOut.into());
                    }
                    self.both.wait();
                }
                self.disk.read(at, into)
            }

            fn write(&self, at: u64, bytes: &[u8]) -> std::io::Result<()> {
                self.disk.write(at, bytes)
            }

            fn keep(&self) -> std::io::Result<()> {
                *self.goes_on.lock().unwrap() = true;
                self.changed.notify_all();
                Ok(())
            }

            fn forget(&self, at: u64, len: u64) -> std::io::Result<()> {
                self.disk.forget(at, len)
            }
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr8_the_guest_goes_on_while_two_reads_are_done_and_hears_of_their_end() {
            const CONTROLLER: u64 = dsx_syscall::bare::LOCAL_APIC;
            // SAFETY: the labels of one piece of code.
            let (code, heard) = unsafe {
                let begin = &raw const dsw_nt_later;
                let code = between(begin, &raw const dsw_nt_later_end);
                (code, between(begin, &raw const dsw_nt_later_heard).len())
            };
            let memory = Pool::create(64 << 20).unwrap();
            let mut space = Space::new(&memory).unwrap();
            let linked = link(&mut space, KERNEL_FILE, &kernel(code)).unwrap();
            let entry = linked.libraries[0].entry;
            for device in [CONTROLLER, unit::AT] {
                (space.map(KERNEL + device, device, PAGE, Access::READ_WRITE)).unwrap();
            }
            let stack = space.give(&[0; 4 * PAGE as usize], Holds::Stack).unwrap();
            let page = space.take(3 * PAGE, PAGE, Holds::Data).unwrap();
            space
                .map(KERNEL + page, page, 3 * PAGE, Access::READ_WRITE)
                .unwrap();
            // Each where on the disk, how long, where to, and what it is known by. The first goes over the end of a page.
            let into = [PAGE + 512 * 7, 2 * PAGE + 512, 2 * PAGE + 1024];
            let asked = [
                (3 * 512, 1024, 0x11),
                (9 * 512, 512, 0x22),
                (1 << 19, 512, 0x33),
            ];
            let asked = asked.into_iter().zip(into);
            let asked =
                asked.flat_map(|((at, len, tag), into)| [at, len, KERNEL + page + into, tag]);
            let asked: Vec<u8> = asked.flat_map(u64::to_le_bytes).collect();
            space.put(page, &asked).unwrap();
            let mut start = processor::start(&mut space, &Area::PLAIN, entry).unwrap();
            processor::enter(&mut start, KERNEL + page, stack + 4 * PAGE);
            let handler = entry + heard as u64;
            let low = handler & 0xFFFF | 0x10 << 16 | 0x8E00 << 32 | (handler >> 16 & 0xFFFF) << 48;
            let gate = [low, handler >> 32].map(u64::to_le_bytes).concat();
            let tables = register(&start, Reg::Cr3);
            crate::space::write(&memory, tables, start.gates.base + 0x41 * 16, &gate).unwrap();

            let disk = Waits {
                disk: Counted::new(1 << 20),
                goes_on: Mutex::new(false),
                changed: std::sync::Condvar::new(),
                both: std::sync::Barrier::new(2),
            };
            let ran = run_from(&memory, &start, None, Some(&disk), None, None, None).unwrap();
            assert_eq!(ran.ended, Ended::Returned(100), "{ran:#x?}");
            let counts = ran.asked.disk;
            assert_eq!((counts.reads, counts.bytes, counts.kept), (3, 2048, 1));
            assert_eq!((counts.later, counts.at_once), (2, 2));
            // It let the interrupt come, and waited for the third.
            assert!(ran.spent.heard_after.is_some() && !ran.spent.stood.is_zero());
            assert!(ran.spent.ran.is_some());
            let byte = |at: u64| {
                let mut byte = [0];
                memory.read(page + at, &mut byte).unwrap();
                byte[0]
            };
            assert_eq!((byte(into[0]), byte(into[0] + 512)), (3, 4));
            assert_eq!((byte(into[1]), byte(into[2])), (9, 0));
            let mut told = [[0; 8]; 4];
            for (index, word) in told.iter_mut().enumerate() {
                memory.read(page + 0x300 + index as u64 * 8, word).unwrap();
            }
            let mut told = told.map(u64::from_le_bytes);
            // Whichever was done first.
            told.sort();
            assert_eq!(told, [0, 0, 0x11, 0x22]);
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn w_fr6_a_processor_that_waits_goes_on_when_a_key_is_pressed() {
            const VECTOR: u8 = 0x81;
            const CONTROLLER: u64 = KERNEL + dsx_syscall::bare::LOCAL_APIC;
            const UNIT: u64 = KERNEL + unit::AT;
            const HANDLER: usize = 160;
            let mut code = Vec::new();
            // The unit, as a kernel uses it: `mov rax, UNIT`, `mov dword ptr [rax], 1`, `mov ebx, [rax + 0x10]`.
            code.extend([0x48, 0xB8]);
            code.extend(UNIT.to_le_bytes());
            code.extend([0xC7, 0x00, 1, 0, 0, 0, 0x8B, 0x58, 0x10]);
            // The entry of the line is the number of the interrupt: `mov dword ptr [rax], register`, `mov edx, VECTOR`,
            // `mov [rax + 0x10], edx`.
            code.extend([0xC7, 0x00, 0x10 + 2 * input::LINE as u8, 0, 0, 0]);
            code.extend([0xBA, VECTOR, 0, 0, 0, 0x89, 0x50, 0x10]);
            // `mov rax, CONTROLLER`, `mov dword ptr [rax + 0xF0], 0x1FF`: it is on.
            code.extend([0x48, 0xB8]);
            code.extend(CONTROLLER.to_le_bytes());
            code.extend([0xC7, 0x80, 0xF0, 0, 0, 0, 0xFF, 1, 0, 0]);
            // `xor ecx, ecx`, `mov edx, VECTOR`, `in eax, port`: it hears that one.
            code.extend([0x31, 0xC9, 0xBA, VECTOR, 0, 0, 0, 0xE5, input::PORT as u8]);
            // `mov ecx, 2`, `xor edx, edx`, `xor r8d, r8d`, `in eax, port`: a step, which has the host press a key.
            code.extend([0xB9, 2, 0, 0, 0, 0x31, 0xD2, 0x45, 0x31, 0xC0]);
            code.extend([0xE5, input::PORT as u8]);
            // `xor eax, eax`, then `sti`, `hlt` and `cli` until something came: `test eax, eax`, `jz`.
            code.extend([0x31, 0xC0, 0xFB, 0xF4, 0xFA, 0x85, 0xC0, 0x74, 0xF9]);
            // `out 0xF4, al`, `hlt`.
            code.extend([0xE6, RETURNED as u8, 0xF4]);
            assert!(code.len() <= HANDLER);
            code.resize(HANDLER, 0xCC);
            // `mov eax, ebx`, `iretq`: what the unit said of its lines.
            code.extend([0x89, 0xD8, 0x48, 0xCF]);

            let memory = Pool::create(64 << 20).unwrap();
            let mut space = Space::new(&memory).unwrap();
            let linked = link(&mut space, KERNEL_FILE, &kernel(code)).unwrap();
            let entry = linked.libraries[0].entry;
            let at = dsx_syscall::bare::LOCAL_APIC;
            (space.map(CONTROLLER, at, PAGE, Access::READ_WRITE)).unwrap();
            (space.map(UNIT, unit::AT, PAGE, Access::READ_WRITE)).unwrap();
            let stack = space.give(&[0; 4 * PAGE as usize], Holds::Stack).unwrap();
            let mut start = processor::start(&mut space, &Area::PLAIN, entry).unwrap();
            processor::enter(&mut start, 0, stack + 4 * PAGE);
            let handler = entry + HANDLER as u64;
            let low = handler & 0xFFFF | 0x10 << 16 | 0x8E00 << 32 | (handler >> 16 & 0xFFFF) << 48;
            let gate = [low, handler >> 32].map(u64::to_le_bytes).concat();
            let at = start.gates.base + u64::from(VECTOR) * 16;
            let tables = register(&start, Reg::Cr3);
            crate::space::write(&memory, tables, at, &gate).unwrap();

            // Another thread presses it, while the processor waits or before.
            let (says, hears) = std::sync::mpsc::channel();
            let over = says.clone();
            let input = Input::new(move |_| says.send(true).unwrap());
            let ran = std::thread::scope(|threads| {
                let input = &input;
                threads.spawn(move || {
                    // A run that ends before that, as where the host has no hypervisor, leaves nothing to press.
                    if hears.recv().unwrap() {
                        assert!(input.key(30, true));
                    }
                });
                let ran = run_from(&memory, &start, None, None, None, Some(input), None);
                // Nobody waits any more where the key was pressed.
                let _ = over.send(false);
                ran
            });
            let ran = ran.unwrap();
            assert_eq!(
                (ran.ended, ran.asked),
                (Ended::Returned(0x0017_0020), Asked::default())
            );
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn x_nfr7_a_fault_that_comes_again_after_its_handler_goes_to_the_handler_again() {
            const HANDLER: usize = 16;
            // `xor eax, eax`, `mov rdx, [0x10]`, `ret`.
            let mut code = vec![0x31, 0xC0, 0x48, 0x8B, 0x14, 0x25, 0x10, 0, 0, 0, 0xC3];
            code.resize(HANDLER, 0xCC);
            // `inc eax`, `cmp eax, 3`, `jb` over what goes on behind the instruction that made the fault:
            // `add qword ptr [rsp + 8], 8`. Then `add rsp, 8` for the fault's code, and `iretq`.
            code.extend([0xFF, 0xC0, 0x83, 0xF8, 3, 0x72, 6]);
            code.extend([0x48, 0x83, 0x44, 0x24, 8, 8]);
            code.extend([0x48, 0x83, 0xC4, 8, 0x48, 0xCF]);
            let own = Program {
                base: 0x1_8000_0000,
                code,
                exports: vec![("Own", Gives::At(CODE))],
                ..Program::default()
            };
            let files = Files([("hal.dll", own.file())].into());
            let memory = Pool::create(64 << 20).unwrap();
            let ready = function(&memory, &files, "hal.dll", "Own", &[]).unwrap();
            let entry = ready.linked.libraries[0].export("Own").unwrap();
            // The gate of page faults, for the kernel's code.
            let handler = entry + HANDLER as u64;
            let low = handler & 0xFFFF | 0x10 << 16 | 0x8E00 << 32 | (handler >> 16 & 0xFFFF) << 48;
            let gate = [low, handler >> 32].map(u64::to_le_bytes).concat();
            let at = ready.start.gates.base + 14 * 16;
            let tables = register(&ready.start, Reg::Cr3);
            crate::space::write(&memory, tables, at, &gate).unwrap();
            let watch = Watch {
                faults: true,
                begins: &mut |_| {},
                stands: &mut |_| true,
                steps: None,
                from: None,
                before: 0,
                within: None,
                looks: None,
                heard: None,
            };
            let ran = run(&memory, &ready.start, Some(watch)).unwrap();
            assert_eq!(ran.ended, Ended::Returned(3));
            if cfg!(windows) {
                let faults: Vec<_> = ran.faults.iter().map(|met| met.fault.address).collect();
                assert_eq!(faults, [0x10; 3]);
            }
        }

        #[test]
        #[ignore = "needs a hypervisor of the host's"]
        fn x_nfr7_a_kernel_that_goes_wrong_ends_with_the_reason_and_where_it_stood() {
            let memory = Pool::create(64 << 20).unwrap();
            // `ud2`, before the kernel has any gate.
            let ready = ready(&memory, vec![0x0F, 0x0B]);
            let ran = run(
                &memory,
                &ready.start,
                Some(Watch {
                    faults: true,
                    begins: &mut |_| {},
                    stands: &mut |_| true,
                    steps: None,
                    from: None,
                    before: 0,
                    within: None,
                    looks: None,
                    heard: None,
                }),
            )
            .unwrap();
            assert!(matches!(ran.ended, Ended::Stopped(..)), "{ran:?}");
            // The first of its faults is the one that the others came of.
            if cfg!(windows) {
                let first = &ran.faults[0].fault;
                assert_eq!(
                    (first.vector, first.at),
                    (6, ready.linked.libraries[0].entry)
                );
            }
            let code = ready
                .start
                .registers
                .iter()
                .find(|(reg, _)| *reg == Reg::Cs);
            let kernels = Segment {
                selector: 0x10,
                attributes: 0xA09B,
            };
            assert_eq!(code.unwrap().1, Value::Segment(kernels));
        }
    }
}
