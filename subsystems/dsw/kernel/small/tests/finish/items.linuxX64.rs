//! The tests.

use crate::apps::{busy, goes_first, other_than_kernel, processors, stays_on, App};
use dsw_small_kernel::guest::{processor, Call, Guest, Wrong, LEN};
use dsx_process::first_to_go::{go_late, FirstToGo, Going};
use dsx_process::group::Group;
use dsx_process::priority::Level;
use dsx_syscall::compartment::{Compartment, End};
use std::io::{Error, ErrorKind, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The app that is ended or stopped, and two that go on.
const VICTIM: u64 = 0;
const OTHER: u64 = 1;
const THIRD: u64 = 2;

type Test = (&'static str, bool, fn());

const TESTS: [Test; 8] = [
    (
        "xfr33_a_call_ends_in_the_compartment",
        false,
        a_call_ends_in_the_compartment,
    ),
    (
        "xfr33_an_app_does_not_read_the_kernels_memory",
        false,
        an_app_does_not_read_the_kernels_memory,
    ),
    (
        "xfr33_the_kernels_work_of_an_ended_app_is_finished",
        false,
        ended,
    ),
    (
        "xfr33_the_work_of_two_apps_that_ended_at_once_is_finished",
        false,
        ended_at_once,
    ),
    (
        "xfr33_a_stopped_app_has_no_other_wait_for_its_lock",
        false,
        stopped,
    ),
    (
        "xfr33_the_others_go_on_when_the_process_beside_ended_too",
        false,
        ended_with_the_one_beside,
    ),
    (
        "xfr33_an_app_behind_all_others_comes_forward_to_let_go_of_a_lock",
        true,
        behind,
    ),
    (
        "xfr33_nothing_is_lost_when_the_host_has_no_memory_left",
        true,
        no_memory,
    ),
];

pub fn main() {
    other_than_kernel();
    let picked = std::env::args()
        .skip(1)
        .find(|argument| !argument.starts_with('-'));
    let mut ran = 0;
    for (name, needs_group, test) in TESTS {
        let runs = match &picked {
            Some(picked) => name.contains(picked.as_str()),
            None => !needs_group,
        };
        if !runs {
            println!("{name}: not run");
            continue;
        }
        println!("{name}");
        let begun = Instant::now();
        test();
        println!("{name}: ok, {:.1} s", begun.elapsed().as_secs_f64());
        ran += 1;
    }
    assert!(ran > 0, "no test has {picked:?} in its name");
}

fn rounds() -> u32 {
    std::env::var("DSW_TEST_ROUNDS").map_or(200, |rounds| rounds.parse().expect("a number"))
}

fn group() -> PathBuf {
    std::env::var_os("DSW_TEST_GROUP")
        .expect("DSW_TEST_GROUP names a control group of this user's")
        .into()
}

/// Says in this thread's name where the test is, which asks the host for no memory. Whoever finds the
/// test standing reads it there. The host keeps the first 15 letters.
fn at(round: u32, what: &str) {
    let mut name = [0u8; 16];
    // It is cut off where the name is full.
    let _ = write!(&mut name[..15], "{round} {what}");
    // SAFETY: a text that ends in a zero byte.
    unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr()) };
}

/// Waits until something is heard of any child, and says of which. Whoever waits for that one hears it
/// again.
fn heard_of() -> u32 {
    // SAFETY: room for what the host says, of which zero is a valid value.
    unsafe {
        let mut says: libc::siginfo_t = std::mem::zeroed();
        let what = libc::WEXITED | libc::WSTOPPED | libc::WNOWAIT | libc::__WALL;
        while libc::waitid(libc::P_ALL, 0, &mut says, what) != 0 {
            let error = Error::last_os_error();
            assert_eq!(error.kind(), ErrorKind::Interrupted, "{error}");
        }
        says.si_pid() as u32
    }
}

/// Numbers that look random and are the same in every run.
struct Random(u64);

impl Random {
    fn new() -> Self {
        Self(20_261_227)
    }

    /// Lets a random time go by, less than what one update takes many times over. It does not sleep,
    /// since a sleep would end at moments of the host's timer.
    fn spend(&mut self) {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let until = Instant::now() + Duration::from_nanos(self.0 % 300_000);
        while Instant::now() < until {
            std::hint::spin_loop();
        }
    }
}

/// Where apps were when they ended or stopped.
#[derive(Default)]
struct Met {
    in_kernel: u32,
    with_lock: u32,
    times: Vec<Duration>,
}

impl Met {
    fn note(&mut self, guest: &Guest, app: &App) {
        self.in_kernel += u32::from(app.in_kernel());
        self.with_lock += u32::from(guest.holder() == Some(app.number));
    }

    /// Says what was met. A test that never met the lock held says nothing of what it is for.
    fn say(mut self, times: u32) {
        self.times.sort();
        println!(
            "  {times} times: {} in the kernel, {} with its lock; finishing took {:?} in the middle \
             and {:?} at most",
            self.in_kernel,
            self.with_lock,
            self.times.get(self.times.len() / 2).unwrap_or(&Duration::ZERO),
            self.times.last().unwrap_or(&Duration::ZERO)
        );
        assert!(self.with_lock > 0, "no app was met with the lock held");
    }
}

fn runs(compartment: &Compartment) -> End {
    loop {
        match compartment.processor().run() {
            End::Signal => {}
            end => return end,
        }
    }
}

fn a_call_ends_in_the_compartment() {
    let guest = Guest::new().unwrap();
    // A call that writes to a port shows where it is.
    guest.make(VICTIM, Call::Port, 1);
    // SAFETY: the guest outlives it.
    let compartment = unsafe { guest.compartment(VICTIM) }.unwrap();
    let processor = compartment.processor();
    let known = || guest.explain(&processor.state(), processor.exit_reason());
    assert_eq!(runs(&compartment), End::Port, "{}", known());
    assert!(processor.state().in_kernel(), "{}", known());
    assert_eq!(guest.fault(&processor.state()), None, "{}", known());
    assert_eq!(runs(&compartment), End::Halted, "{}", known());

    // The compartment is left once, by the call behind these.
    const CALLS: u64 = 1000;
    guest.make(VICTIM, Call::Update, CALLS);
    // SAFETY: as above.
    let compartment = unsafe { guest.compartment(VICTIM) }.unwrap();
    let processor = compartment.processor();
    let known = || guest.explain(&processor.state(), processor.exit_reason());
    assert_eq!(runs(&compartment), End::Halted, "{}", known());
    assert_eq!(guest.done(VICTIM), CALLS);
    assert_eq!(guest.wrong(), Wrong::default());
    guest.check().unwrap();
}

fn an_app_does_not_read_the_kernels_memory() {
    const PAGE_FAULT: u64 = 14;
    let guest = Guest::new().unwrap();
    guest.make(VICTIM, Call::Update, 0);
    guest.put_first(VICTIM);
    // SAFETY: the guest outlives it.
    let compartment = unsafe { guest.compartment(VICTIM) }.unwrap();
    let processor = compartment.processor();
    // The app may write to ports in this test alone, to show that its code runs.
    let mut state = processor.state();
    state.regs.rflags |= 3 << 12;
    processor.begin_with(&state);
    let known = || guest.explain(&processor.state(), processor.exit_reason());
    assert_eq!(runs(&compartment), End::Port, "{}", known());
    assert!(!processor.state().in_kernel(), "{}", known());
    assert_eq!(runs(&compartment), End::Port, "{}", known());
    let fault = guest.fault(&processor.state()).map(|(number, _)| number);
    assert_eq!(fault, Some(PAGE_FAULT), "{}", known());
}

fn ended() {
    let guest = Guest::new().unwrap();
    let (mut random, mut met) = (Random::new(), Met::default());
    let mut other = App::start(&guest, OTHER, None);
    let mut stood = false;
    for round in 0..rounds() {
        let mut app = App::start(&guest, VICTIM, None);
        app.wait_on(&guest);
        random.spend();
        app.kill();
        met.note(&guest, &app);
        if guest.holder() == Some(VICTIM) && !stood {
            stood = true;
            // Without the rest of the work the others would wait for ever.
            let before = guest.done(OTHER);
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(guest.done(OTHER), before, "the lock holds nobody up");
        }
        if app.in_kernel() {
            let begun = Instant::now();
            app.beside.go_on().unwrap();
            app.finished(&guest);
            met.times.push(begun.elapsed());
        }
        assert_ne!(guest.holder(), Some(VICTIM), "the lock was left");
        guest
            .check()
            .unwrap_or_else(|why| panic!("round {round}: {why}"));
        other.wait_on(&guest);
    }
    met.say(rounds());
    assert_eq!(guest.wrong(), Wrong::default());
}

fn ended_at_once() {
    let guest = Guest::new().unwrap();
    let (mut random, mut met) = (Random::new(), Met::default());
    let mut third = App::start(&guest, THIRD, None);
    for round in 0..rounds() {
        let mut apps = [VICTIM, OTHER].map(|number| App::start(&guest, number, None));
        for app in &mut apps {
            app.wait_on(&guest);
        }
        random.spend();
        for app in &apps {
            app.signal(libc::SIGKILL);
        }
        for app in &mut apps {
            app.kill();
            met.note(&guest, app);
        }
        // One of them may wait for the lock that the other holds, so both go on before either is
        // waited for.
        let begun = Instant::now();
        let going: Vec<&App> = apps.iter().filter(|app| app.in_kernel()).collect();
        for app in &going {
            app.beside.go_on().unwrap();
        }
        for app in &going {
            app.finished(&guest);
        }
        met.times.push(begun.elapsed());
        guest
            .check()
            .unwrap_or_else(|why| panic!("round {round}: {why}"));
        third.wait_on(&guest);
    }
    met.say(2 * rounds());
    assert_eq!(guest.wrong(), Wrong::default());
}

fn stopped() {
    let guest = Guest::new().unwrap();
    let (mut random, mut met) = (Random::new(), Met::default());
    let mut other = App::start(&guest, OTHER, None);
    let mut app = App::start(&guest, VICTIM, None);
    app.wait_on(&guest);
    for round in 0..rounds() {
        random.spend();
        app.signal(libc::SIGSTOP);
        app.wait_stopped();
        met.note(&guest, &app);
        if app.in_kernel() {
            let begun = Instant::now();
            app.beside.go_on().unwrap();
            app.finished(&guest);
            met.times.push(begun.elapsed());
        }
        guest
            .check()
            .unwrap_or_else(|why| panic!("round {round}: {why}"));
        let own = guest.done(VICTIM);
        other.wait_on(&guest);
        assert_eq!(guest.done(VICTIM), own, "the stopped app went on");
        app.signal(libc::SIGCONT);
        app.wait_past(&guest, own);
    }
    met.say(rounds());
    assert_eq!(guest.wrong(), Wrong::default());
}

/// Nobody has the memory of the app's compartment any more. The kernel's process goes on in one of its
/// own, without the registers that KVM keeps to itself, so what the kernel carried in them is lost.
/// That number is said and not judged: this is the way left when somebody ended both.
fn ended_with_the_one_beside() {
    let guest = Guest::new().unwrap();
    let (mut random, mut met) = (Random::new(), Met::default());
    let mut other = App::start(&guest, OTHER, None);
    for round in 0..rounds() {
        let mut app = App::start(&guest, VICTIM, None);
        app.wait_on(&guest);
        random.spend();
        app.kill();
        met.note(&guest, &app);
        app.beside.end();
        // What the processor left stays, also when nobody has the memory of its compartment.
        let state = app.beside.processor().state();
        if state.in_kernel() {
            let begun = Instant::now();
            // SAFETY: the guest outlives it.
            let compartment = unsafe { guest.compartment(VICTIM) }.unwrap();
            let kernels = processor(VICTIM);
            // Which of the two GS holds says which one the other is. The app's own is of no use to
            // anybody any more.
            let other_gs = match state.sregs.gs.base == kernels {
                true => 0,
                false => kernels,
            };
            let own = guest.own(VICTIM).unwrap();
            let end = compartment.take_over(&state, other_gs, own).unwrap();
            let processor = compartment.processor();
            let known = guest.explain(&processor.state(), processor.exit_reason());
            assert_eq!(end, End::Missing, "{known}");
            met.times.push(begun.elapsed());
        }
        guest
            .check()
            .unwrap_or_else(|why| panic!("round {round}: {why}"));
        other.wait_on(&guest);
    }
    met.say(rounds());
    let Wrong { cells, carried } = guest.wrong();
    println!("  words lost in registers that only the app's compartment had: {carried}");
    assert_eq!(cells, 0);
}

/// Every processor is busy, and an app that has next to nothing of them takes the same lock as another.
///
/// Each processor has a busy program of its own that stays there, in a group of its own as the programs
/// of a desktop have, and the two apps stay on two of them. Where the host may move them, it puts the app
/// that is behind on a processor alone for seconds, and then it is not behind at all.
fn behind() {
    /// How often a kernel's clock interrupts a processor.
    const TICK: Duration = Duration::from_micros(15_600);
    const LOOK: Duration = Duration::from_secs(4);
    let guest = Guest::new().unwrap();
    let above = group();
    let name = |what: &str| format!("{what}-{}", std::process::id());
    let low = Group::new(&above, &name("low")).unwrap();
    let usual = Group::new(&above, &name("usual")).unwrap();
    let mut app = App::start(&guest, VICTIM, Some(low.folder()));
    let mut other = App::start(&guest, OTHER, None);
    low.take(app.process.id()).unwrap();
    usual.take(other.process.id()).unwrap();
    // SAFETY: the guest outlives it.
    let ticks = unsafe { guest.compartment(THIRD) }
        .unwrap()
        .ticks_per_ms()
        .unwrap();
    let processors = processors();
    assert!(processors.len() > 1, "the two apps need a processor each");
    let mut busy: Vec<_> = (processors.iter())
        .map(|&processor| {
            let group = Group::new(&above, &name(&format!("busy-{processor}"))).unwrap();
            let process = busy();
            stays_on(&process, processor);
            group.take(process.id()).unwrap();
            (process, group)
        })
        .collect();
    stays_on(&app.process, processors[0]);
    stays_on(&other.process, processors[1]);
    println!(
        "  {} processors, each with a busy program of the usual priority",
        processors.len()
    );

    let mut look = |level: Level, comes_forward: bool| {
        low.weight().give(level).unwrap();
        app.wait_on(&guest);
        other.wait_on(&guest);
        guest.waited(OTHER);
        let before = [guest.done(VICTIM), guest.done(OTHER)];
        let until = Instant::now() + LOOK;
        while Instant::now() < until {
            std::thread::sleep(TICK);
            if comes_forward {
                low.weight().give(Level::Usual).unwrap();
                app.beside
                    .interrupt(&app.process, app.process.id())
                    .unwrap();
            }
        }
        let waited = guest.waited(OTHER) as f64 / ticks as f64;
        let updates = guest.done(VICTIM) - before[0];
        println!(
            "  at {level:?}, {}: {updates} updates of the app, {} of the other, whose longest wait for the \
             lock was {waited:.1} ms",
            match comes_forward {
                true => "forward at every tick",
                false => "where it is",
            },
            guest.done(OTHER) - before[1],
        );
        assert!(guest.done(OTHER) > before[1], "the other app stood still");
        (waited, updates)
    };
    let mut middle = |level: Level, comes_forward: bool| {
        let looks = [(); 5].map(|_| look(level, comes_forward));
        let mut waits = looks.map(|(waited, _)| waited);
        waits.sort_by(f64::total_cmp);
        let mut updates = looks.map(|(_, updates)| updates);
        updates.sort();
        (waits[waits.len() / 2], updates[updates.len() / 2])
    };
    let (at_usual, usually) = middle(Level::Usual, false);
    let (at_lowest, behind) = middle(Level::Lowest, false);
    let (forward, _) = middle(Level::Lowest, true);
    println!(
        "  in the middle: {at_usual:.1} ms, {at_lowest:.1} ms behind, {forward:.1} ms forward"
    );
    for (process, _) in &mut busy {
        process.kill().unwrap();
        process.wait().unwrap();
    }
    guest.check().unwrap();
    assert_eq!(guest.wrong(), Wrong::default());
    assert!(
        behind < usually / 2,
        "the app was not behind, so this says nothing of coming forward: {behind} updates, and \
         {usually} at the usual priority"
    );
    assert!(
        forward < at_lowest,
        "coming forward does not shorten the wait: {forward:.1} ms, and {at_lowest:.1} ms without it"
    );
    // Both have to go before their groups can.
    app.kill();
    other.kill();
}

/// An app takes memory until the host has none left. The host ends the process that says it goes first,
/// and while that one is held the kernel's process ends the app with nothing lost.
fn no_memory() {
    let guest = Guest::new().unwrap();
    // All of it is there, so that what follows asks for none.
    guest.check().unwrap();
    println!("  the guest has {} KiB", LEN >> 10);
    let own = group().join("main");
    let said = go_late().expect("to go as late as the host allows");
    println!("  {said} thousandths of the host's memory are said of the apps");
    let (mut random, mut met) = (Random::new(), Met::default());
    let mut other = App::start(&guest, OTHER, None);
    let mut child = goes_first();
    let mut first = FirstToGo::new(&child, &own).expect("a process that goes first");
    const ROUNDS: u32 = 20;
    for round in 0..ROUNDS {
        at(round, "app starts");
        let mut app = App::start(&guest, VICTIM, None);
        app.wait_on(&guest);
        at(round, "memory goes");
        app.grow();
        // It would wait for ever if the host had chosen another one.
        assert_eq!(
            heard_of(),
            child.id(),
            "round {round}: the host ended or stopped another process than the one that is to go \
             first; the app is {} and its score {}",
            app.process.id(),
            app.score()
        );
        assert_eq!(first.wait().unwrap(), Going::NoMemory, "round {round}");
        random.spend();

        // From here on nothing asks for memory until the app's is given back.
        let begun = Instant::now();
        at(round, "app ends");
        app.kill();
        met.note(&guest, &app);
        if app.in_kernel() {
            at(round, "work goes on");
            app.beside.go_on().unwrap();
            app.finished(&guest);
        }
        at(round, "app goes");
        drop(app);
        met.times.push(begun.elapsed());

        // The next one is there before this one goes.
        at(round, "next to go");
        let mut next = goes_first();
        std::mem::swap(&mut next, &mut child);
        let following = FirstToGo::new(&child, &own).expect("the next process that goes first");
        std::mem::replace(&mut first, following).let_go().unwrap();
        at(round, "last one goes");
        let status = next.wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");

        guest
            .check()
            .unwrap_or_else(|why| panic!("round {round}: {why}"));
        at(round, "other goes on");
        other.wait_on(&guest);
        assert_eq!(guest.wrong(), Wrong::default(), "round {round}");
    }
    met.say(ROUNDS);
    // It says so too when something else ends it.
    child.kill().unwrap();
    assert_eq!(first.wait().unwrap(), Going::Otherwise);
    first.let_go().unwrap();
    child.wait().unwrap();
}
