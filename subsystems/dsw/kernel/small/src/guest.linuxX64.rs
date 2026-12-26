//! The guest: one memory, a kernel of a few lines that every app's compartment has at the same
//! addresses, and an app that calls it in a loop.

use dsx_memory::{Access, Pool};
use dsx_syscall::compartment::{Compartment, Faults, Range, State, EXIT_SHUTDOWN};
use dsx_syscall::x86_64::{
    fixed_pages, leads_to, page_entry, table_entry, ENTRY_PAGE, PAGE, RING0_BASE, RING0_TABLE,
    TOP_TABLE,
};
use std::io::Result;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};

// Where things are in the guest's memory. The kernel reaches all of it at `RING0_BASE`.
const DATA: u64 = 0x5000;
const SEGMENTS: u64 = 0x6000;
const GATES: u64 = 0x7000;
const PROCESSORS: u64 = 0x1_0000;
const STACKS: u64 = 0x4_0000;
const APPS: u64 = 0x10_0000;
const APP_LEN: u64 = 16 * PAGE;
/// Where a processor's page has what the processor needs to take a fault: the task, and at the page's
/// end the stack.
const TASK: u64 = 0x100;
pub const MOST_APPS: u64 = 32;
/// How much memory the guest has.
pub const LEN: u64 = APPS + MOST_APPS * APP_LEN;

// The kernel's shared data, from `DATA`.
const LOCK: u64 = 0;
const COUNT: u64 = 8;
const WRONG: u64 = 16;
const WRONG_CARRIED: u64 = 24;
const CELLS: u64 = 64;
const COPY: u64 = 192;
const DONE: u64 = 512;
const WAITED: u64 = 1024;
const CELL_COUNT: u64 = 16;

/// What lets a page be written, in an entry of a table.
const WRITABLE: u64 = 1 << 1;

// An app's area: its tables, its code, its data and its stack.
const CODE_PAGE: u64 = 4;
const DATA_PAGE: u64 = 5;
const STACK_PAGE: u64 = 6;
/// Where an app has its code, its data and its stack.
const USER: u64 = 0x40_0000;

/// What a call asks the kernel for.
#[derive(Clone, Copy)]
#[repr(u64)]
pub enum Call {
    /// Takes the lock and changes the shared data in steps.
    Update = 1,
    /// Leaves the compartment.
    Leave = 2,
    /// Writes to a port.
    Port = 5,
}

// A processor's own data, from GS: the kernel's stack, the caller's stack, the app's number, and
// where the shared data is.
std::arch::global_asm!(
    ".globl dsw_small_kernel",
    ".globl dsw_small_kernel_end",
    ".globl dsw_small_faults",
    ".globl dsw_small_app",
    ".globl dsw_small_app_end",
    ".globl dsw_small_first",
    ".globl dsw_small_first_end",
    ".balign 16",
    "dsw_small_kernel:",
    "swapgs",
    "mov gs:[8], rsp",
    "mov rsp, gs:[0]",
    "push rcx",
    "push r11",
    "mov r8, gs:[16]",
    "mov rdi, gs:[24]",
    "cmp eax, {update}",
    "je 2f",
    "cmp eax, {leave}",
    "je 3f",
    "cmp eax, {port_call}",
    "jne 9f",
    "out {port}, al",
    "jmp 9f",
    "3:",
    "hlt",
    "jmp 9f",
    // The lock, and how long it took.
    "2:",
    "rdtsc",
    "shl rdx, 32",
    "or rax, rdx",
    "mov r10, rax",
    "7:",
    "xor eax, eax",
    "lock cmpxchg qword ptr [rdi + {lock}], r8",
    "je 8f",
    "pause",
    "jmp 7b",
    "8:",
    "rdtsc",
    "shl rdx, 32",
    "or rax, rdx",
    "sub rax, r10",
    "cmp rax, [rdi + r8 * 8 + {waited}]",
    "jbe 2f",
    "mov [rdi + r8 * 8 + {waited}], rax",
    "2:",
    "mov r9, [rdi + {count}]",
    "inc r9",
    // Each cell grows by its own number. Done twice or not at all, it is wrong from then on.
    "xor edx, edx",
    "3:",
    "lea rax, [rdx + 1]",
    "add [rdi + rdx * 8 + {cells}], rax",
    "mov ecx, 40",
    "4:",
    "dec ecx",
    "jnz 4b",
    "inc rdx",
    "cmp rdx, {cell_count}",
    "jne 3b",
    // Half of them are copied through registers that a run does not leave in the shared page.
    "movdqu xmm0, [rdi + {cells}]",
    "movdqu xmm1, [rdi + {cells} + 16]",
    "movdqu xmm2, [rdi + {cells} + 32]",
    "movdqu xmm3, [rdi + {cells} + 48]",
    "mov ecx, 200",
    "5:",
    "dec ecx",
    "jnz 5b",
    "movdqu [rdi + {copy}], xmm0",
    "movdqu [rdi + {copy} + 16], xmm1",
    "movdqu [rdi + {copy} + 32], xmm2",
    "movdqu [rdi + {copy} + 48], xmm3",
    // The kernel looks at its data itself before it lets go of the lock.
    "xor edx, edx",
    "6:",
    "lea rax, [rdx + 1]",
    "imul rax, r9",
    "cmp rax, [rdi + rdx * 8 + {cells}]",
    "je 7f",
    "inc qword ptr [rdi + {wrong}]",
    "7:",
    "cmp rdx, 8",
    "jae 8f",
    "mov rax, [rdi + rdx * 8 + {cells}]",
    "cmp rax, [rdi + rdx * 8 + {copy}]",
    "je 8f",
    "inc qword ptr [rdi + {wrong_carried}]",
    "8:",
    "inc rdx",
    "cmp rdx, {cell_count}",
    "jne 6b",
    "mov [rdi + {count}], r9",
    "inc qword ptr [rdi + r8 * 8 + {done}]",
    "mov qword ptr [rdi + {lock}], 0",
    "9:",
    "pop r11",
    "pop rcx",
    "mov rsp, gs:[8]",
    "swapgs",
    "sysretq",
    // A fault comes in at the stub of its number, eight bytes for each, on a stack of its own. The
    // address the stub's call leaves there says which one it was.
    ".balign 16",
    "dsw_small_faults:",
    ".rept 32",
    ".balign 8",
    "call 2f",
    ".endr",
    ".balign 8",
    "2:",
    "out {port}, al",
    "hlt",
    "jmp 2b",
    "dsw_small_kernel_end:",
    // The app: `[rbx]` counts its calls, `[rbx + 8]` says which call it makes, and after
    // `[rbx + 16]` of them it leaves the compartment once.
    ".balign 16",
    "dsw_small_app:",
    "2:",
    "mov ebx, {user_data}",
    "mov r12, [rbx + 16]",
    "3:",
    "mov eax, [rbx + 8]",
    "syscall",
    "inc qword ptr [rbx]",
    "dec r12",
    "jnz 3b",
    "mov eax, {leave}",
    "syscall",
    "jmp 2b",
    "dsw_small_app_end:",
    // The least that shows that an app's code runs, and a read of the kernel's data, which it is
    // refused.
    ".balign 16",
    "dsw_small_first:",
    "mov eax, 0x51",
    "out {port}, al",
    "movabs rcx, {kernel_data}",
    "mov rax, [rcx]",
    "ud2",
    "dsw_small_first_end:",
    update = const Call::Update as u64,
    leave = const Call::Leave as u64,
    port_call = const Call::Port as u64,
    port = const 0xF4u64,
    kernel_data = const (RING0_BASE + DATA) as i64,
    lock = const LOCK,
    count = const COUNT,
    wrong = const WRONG,
    wrong_carried = const WRONG_CARRIED,
    cells = const CELLS,
    copy = const COPY,
    done = const DONE,
    waited = const WAITED,
    cell_count = const CELL_COUNT,
    user_data = const USER + PAGE,
);

extern "C" {
    static dsw_small_kernel: u8;
    static dsw_small_kernel_end: u8;
    static dsw_small_faults: u8;
    static dsw_small_app: u8;
    static dsw_small_app_end: u8;
    static dsw_small_first: u8;
    static dsw_small_first_end: u8;
}

/// What the kernel found wrong with its own data.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Wrong {
    /// Cells that a step was done to twice or not at all.
    pub cells: u64,
    /// Words of the copy that went through registers and arrived as something else.
    pub carried: u64,
}

pub struct Guest {
    memory: Pool,
}

impl Guest {
    /// The guest as another process has it that was given a handle of its memory
    /// ([`Guest::handle`]).
    ///
    /// # Safety
    ///
    /// `handle` is this process's own, and nothing else uses or closes it.
    pub unsafe fn open(handle: usize) -> Result<Self> {
        Ok(Self {
            // SAFETY: the caller's contract.
            memory: unsafe { Pool::open(handle, LEN)? },
        })
    }

    /// This process's handle of the guest's memory.
    pub fn handle(&self) -> usize {
        self.memory.handle()
    }

    /// A compartment in which this process runs the app `app`, ready to begin.
    ///
    /// # Safety
    ///
    /// The guest stays for as long as the compartment or a copy of its processor is used.
    pub unsafe fn compartment(&self, app: u64) -> Result<Compartment> {
        // SAFETY: the caller's contract; the guest's memory is all of one mapping.
        let compartment = unsafe { Compartment::new(self.memory.address(0), LEN)? };
        compartment.start(START, tables(app), processor(app), faults(app))?;
        Ok(compartment)
    }

    /// Where this process has the app's own code.
    pub fn own(&self, app: u64) -> Result<Range> {
        // SAFETY: a page of the guest's memory that only the app's code runs in.
        unsafe { Range::new(self.memory.address(area(app) + CODE_PAGE * PAGE), PAGE) }
    }

    pub fn new() -> Result<Self> {
        let guest = Self {
            memory: Pool::create(LEN)?,
        };
        let fixed = fixed_pages();
        let tables = &fixed[TOP_TABLE as usize..ENTRY_PAGE as usize];
        guest.put(TOP_TABLE, tables);
        // The core's ring 0 only reads through its one entry. This kernel writes its data there.
        guest.word(RING0_TABLE).fetch_or(WRITABLE, SeqCst);
        // SAFETY: both labels are of the code above, in this order.
        guest.put(ENTRY_PAGE, unsafe {
            between(&raw const dsw_small_kernel, &raw const dsw_small_kernel_end)
        });
        // No segment, ring 0's code and data, and ring 3's data and code, where `syscall` and
        // `sysretq` say they are.
        let segments = [
            0,
            0x00AF_9B00_0000_FFFF,
            0x00CF_9300_0000_FFFF,
            0x00CF_F300_0000_FFFF,
            0x00AF_FB00_0000_FFFF,
        ];
        for (index, segment) in (0u64..).zip(segments) {
            guest.word(SEGMENTS + index * 8).store(segment, SeqCst);
        }
        for number in 0..32 {
            let to = stubs() + number * 8;
            // Ring 0's code, the task's first extra stack, and an interrupt gate that is there.
            let low =
                (to & 0xFFFF) | (8 << 16) | (1 << 32) | (0x8E << 40) | ((to >> 16 & 0xFFFF) << 48);
            guest.word(GATES + number * 16).store(low, SeqCst);
            guest.word(GATES + number * 16 + 8).store(to >> 32, SeqCst);
        }
        Ok(guest)
    }

    fn put(&self, at: u64, bytes: &[u8]) {
        assert!(at + bytes.len() as u64 <= LEN);
        // SAFETY: inside the guest's memory, whose pages nothing runs on yet.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.memory.address(at), bytes.len())
        }
    }

    fn word(&self, at: u64) -> &AtomicU64 {
        assert!(at % 8 == 0 && at < LEN);
        // SAFETY: an aligned word of the guest's memory, which lives as long as this value.
        unsafe { &*self.memory.address(at).cast() }
    }

    fn data(&self, at: u64) -> &AtomicU64 {
        self.word(DATA + at)
    }

    /// Makes the app `app` anew: it makes `call` and leaves the compartment after `calls` of them,
    /// or never when that is 0.
    pub fn make(&self, app: u64, call: Call, calls: u64) {
        assert!(app < MOST_APPS);
        let at = area(app);
        self.put(at, &vec![0; (7 * PAGE) as usize]);
        let entry = |table: u64, index: u64, value: u64| {
            self.word(at + table * PAGE + index * 8)
                .store(value, SeqCst);
        };
        // Its own tables lead to the kernel's one table for the kernel's addresses.
        let kernel = self.word(TOP_TABLE + 511 * 8).load(SeqCst);
        assert_eq!(kernel & !(PAGE - 1), RING0_TABLE);
        entry(0, 511, kernel);
        entry(0, 0, table_entry(at + PAGE));
        entry(1, 0, table_entry(at + 2 * PAGE));
        entry(2, USER >> 21, table_entry(at + 3 * PAGE));
        entry(
            3,
            0,
            page_entry(at + CODE_PAGE * PAGE, Access::READ_EXECUTE),
        );
        entry(3, 1, page_entry(at + DATA_PAGE * PAGE, Access::READ_WRITE));
        entry(3, 2, page_entry(at + STACK_PAGE * PAGE, Access::READ_WRITE));
        // SAFETY: both labels are of the code above, in this order.
        self.put(at + CODE_PAGE * PAGE, unsafe {
            between(&raw const dsw_small_app, &raw const dsw_small_app_end)
        });
        entry(DATA_PAGE, 1, call as u64);
        entry(DATA_PAGE, 2, calls);

        let own = PROCESSORS + app * PAGE;
        for (index, value) in [
            RING0_BASE + STACKS + (app + 1) * PAGE,
            0,
            app + 1,
            RING0_BASE + DATA,
        ]
        .into_iter()
        .enumerate()
        {
            self.word(own + index as u64 * 8).store(value, SeqCst);
        }
        // The task: its first extra stack, and no map of ports.
        self.put(own + TASK, &[0; 104]);
        self.put(own + TASK + 36, &(RING0_BASE + own + PAGE).to_le_bytes());
        self.put(own + TASK + 102, &104u16.to_le_bytes());
    }

    /// Puts the smallest code in the app's place: it writes to a port and then reads the
    /// kernel's data.
    pub fn put_first(&self, app: u64) {
        // SAFETY: both labels are of the code above, in this order.
        self.put(area(app) + CODE_PAGE * PAGE, unsafe {
            between(&raw const dsw_small_first, &raw const dsw_small_first_end)
        });
    }

    /// The number of the fault whose stub wrote to the port, and where the processor pushed the
    /// address of the instruction. `None` when it was no fault.
    pub fn fault(&self, state: &State) -> Option<(u64, u64)> {
        let rip = state.regs.rip;
        if !(stubs() + 32 * 8..RING0_BASE + ENTRY_PAGE + PAGE).contains(&rip) {
            return None;
        }
        let from = self.peek(state.regs.rsp.checked_sub(RING0_BASE)?)?;
        let number = from.checked_sub(stubs())? / 8;
        let has_code = matches!(number, 8 | 10..=14 | 17 | 21 | 29 | 30);
        Some((number, state.regs.rsp + 8 + u64::from(has_code) * 8))
    }

    /// The word at `at`, if this process reaches it.
    fn peek(&self, at: u64) -> Option<u64> {
        if at.checked_add(8)? > LEN {
            return None;
        }
        let mut word = 0u64;
        let into = libc::iovec {
            iov_base: (&raw mut word).cast(),
            iov_len: 8,
        };
        let from = libc::iovec {
            iov_base: self.memory.address(at).cast(),
            iov_len: 8,
        };
        // SAFETY: room for the word; the host refuses an address that may not be read.
        let read = unsafe { libc::process_vm_readv(libc::getpid(), &into, 1, &from, 1, 0) };
        (read == 8).then_some(word)
    }

    /// How the tables at `tables` lead to `address`: what each level says, and where it is.
    fn walk(&self, tables: u64, address: u64) -> (String, Option<u64>) {
        let (mut table, mut says) = (leads_to(tables), String::new());
        for shift in [39, 30, 21, 12] {
            let at = table + (address >> shift & 511) * 8;
            let Some(entry) = self.peek(at) else {
                return (says + &format!("{at:#x} cannot be read"), None);
            };
            says += &format!("[{at:#x}]={entry:#x} ");
            if entry & 1 == 0 {
                return (says + "not there", None);
            }
            if shift == 12 || entry & (1 << 7) != 0 {
                let inside = (1u64 << shift) - 1;
                let to = (leads_to(entry) & !inside) | (address & inside);
                return (says + &format!("-> {to:#x}"), Some(to));
            }
            table = leads_to(entry);
        }
        unreachable!("the last level always ends the walk")
    }

    /// All that is known of a run that ended as it should not have.
    pub fn explain(&self, state: &State, exit_reason: u32) -> String {
        let mut says = format!(
            "exit reason {exit_reason}\n{:x?}\n{:x?}\nevents {:x?}\n",
            state.regs, state.sregs, state.events
        );
        if exit_reason == EXIT_SHUTDOWN {
            says += "after a shutdown an AMD processor's registers are those of a reset\n";
        }
        let mut places = vec![
            ("rip", state.regs.rip),
            ("rsp", state.regs.rsp),
            ("cr2", state.sregs.cr2),
            ("the gates", state.sregs.idt.base),
            ("the task", state.sregs.tr.base),
        ];
        if let Some((number, frame)) = self.fault(state) {
            let word = |index: u64| self.peek(frame + index * 8 - RING0_BASE).unwrap_or(0);
            let code = self.peek(frame - 8 - RING0_BASE).unwrap_or(0);
            says += &format!(
                "fault {number}, code {code:#x} if it has one, at {:#x} in {:#x}, flags {:#x}, \
                 stack {:#x}\n",
                word(0),
                word(1),
                word(2),
                word(3)
            );
            places.push(("the instruction that faulted", word(0)));
            places.push(("its stack", word(3)));
        }
        for (name, address) in places {
            let (walk, to) = self.walk(state.sregs.cr3, address);
            says += &format!("{name} {address:#x}: {walk}");
            if let Some(words) = to.and_then(|to| Some([self.peek(to)?, self.peek(to + 8)?])) {
                says += &format!(", bytes {:02x?}", words.map(u64::to_le_bytes).concat());
            }
            says.push('\n');
        }
        says
    }

    /// How many updates the kernel finished for the app.
    pub fn done(&self, app: u64) -> u64 {
        self.data(DONE + (app + 1) * 8).load(SeqCst)
    }

    /// The longest wait for the lock that the app had, in ticks, since it was asked before.
    pub fn waited(&self, app: u64) -> u64 {
        self.data(WAITED + (app + 1) * 8).swap(0, SeqCst)
    }

    /// Which app holds the kernel's lock.
    pub fn holder(&self) -> Option<u64> {
        self.data(LOCK).load(SeqCst).checked_sub(1)
    }

    pub fn wrong(&self) -> Wrong {
        Wrong {
            cells: self.data(WRONG).load(SeqCst),
            carried: self.data(WRONG_CARRIED).load(SeqCst),
        }
    }

    /// Takes the lock as the kernel's code does and compares its data with what every finished
    /// update adds up to. An error says what is wrong.
    pub fn check(&self) -> std::result::Result<(), String> {
        const MINE: u64 = 1000;
        let until = Instant::now() + Duration::from_secs(5);
        while (self.data(LOCK))
            .compare_exchange(0, MINE, SeqCst, SeqCst)
            .is_err()
        {
            if Instant::now() > until {
                return Err(format!("the lock is still held by {:?}", self.holder()));
            }
            std::thread::yield_now();
        }
        let count = self.data(COUNT).load(SeqCst);
        let finished: u64 = (0..MOST_APPS).map(|app| self.done(app)).sum();
        let cells = (0..CELL_COUNT).all(|index| {
            self.data(CELLS + index * 8).load(SeqCst) == count.wrapping_mul(index + 1)
        });
        self.data(LOCK).store(0, SeqCst);
        match (cells, finished == count) {
            (true, true) => Ok(()),
            (false, _) => Err(format!("the cells do not fit {count} updates")),
            (_, false) => Err(format!("{finished} updates finished, {count} counted")),
        }
    }
}

/// The kernel's address of the first fault's stub.
fn stubs() -> u64 {
    // SAFETY: both labels are of one piece of code.
    let inside = unsafe { (&raw const dsw_small_faults).offset_from(&raw const dsw_small_kernel) };
    RING0_BASE + ENTRY_PAGE + inside as u64
}

/// Where the processor that runs the app finds what it needs to tell of a fault.
fn faults(app: u64) -> Faults {
    Faults {
        segments: RING0_BASE + SEGMENTS,
        gates: RING0_BASE + GATES,
        task: processor(app) + TASK,
    }
}

fn area(app: u64) -> u64 {
    APPS + app * APP_LEN
}

/// The app's page tables.
fn tables(app: u64) -> u64 {
    area(app)
}

/// The kernel's address of the data of the processor that runs the app.
pub fn processor(app: u64) -> u64 {
    RING0_BASE + PROCESSORS + app * PAGE
}

/// Where an app's code begins, and the end of its stack.
const START: (u64, u64) = (USER, USER + 3 * PAGE);

/// # Safety
///
/// Both are of one piece of code, `end` behind `begin`.
unsafe fn between(begin: *const u8, end: *const u8) -> &'static [u8] {
    // SAFETY: the caller's contract; the program's code is never written.
    unsafe { std::slice::from_raw_parts(begin, end.offset_from(begin) as usize) }
}
