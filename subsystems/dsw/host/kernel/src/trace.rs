//! Which functions the kernel goes into, by the names its maker gives them, and what they return: for whoever
//! looks for the one that went another way than it should. Only addresses are compared, and no code is read.

use std::collections::HashMap;

use dsw_nt::space;
use dsw_nt::start::Ready;
use dsw_nt::symbols::names;
use dsx_memory::Pool;
use dsx_syscall::bare::Standing;

/// A function that has not returned yet.
struct Frame {
    /// The top of the stack as it began, and where it returns to.
    stack: u64,
    back: u64,
}

pub struct Trace<'a> {
    memory: &'a Pool,
    names: HashMap<u64, String>,
    /// How many functions inside each other are told of. What those call is gone through without a look.
    depth: usize,
    frames: Vec<Frame>,
    pub steps: u64,
}

impl<'a> Trace<'a> {
    pub fn new(ready: &Ready, symbols: &[u8], memory: &'a Pool, depth: usize) -> Self {
        let kernel = ready.linked.libraries.first();
        let places = kernel.map(|kernel| {
            let all = names(symbols, &kernel.sections).into_iter();
            all.map(|(place, name)| (kernel.base + u64::from(place), name))
        });
        Self {
            memory,
            names: places.into_iter().flatten().collect(),
            depth,
            frames: Vec::new(),
            steps: 0,
        }
    }

    /// The code goes on at `at`. `standing` is asked for only where something is told.
    pub fn step(&mut self, at: u64, standing: &dyn Fn() -> Option<Standing>) {
        self.steps += 1;
        if self.frames.last().is_some_and(|last| last.back == at) {
            let Some(now) = standing() else {
                return;
            };
            if self
                .frames
                .last()
                .is_some_and(|last| last.stack < now.stack)
            {
                self.frames.pop();
                println!("{}= {:#x}", "  ".repeat(self.frames.len() + 1), now.result);
            }
        }
        let Some(name) = self.names.get(&at) else {
            return;
        };
        let Some(now) = standing() else {
            return;
        };
        // One that went on to another function without coming back leaves its place to it.
        while (self.frames.last()).is_some_and(|last| last.stack <= now.stack) {
            self.frames.pop();
        }
        // Only here: some names are of places inside a function, which never return by themselves.
        if self.frames.len() >= self.depth {
            return;
        }
        let [a, b, c, d] = now.given;
        println!(
            "{}{name}({a:#x}, {b:#x}, {c:#x}, {d:#x})",
            "  ".repeat(self.frames.len())
        );
        let back = space::read(self.memory, now.tables, now.stack);
        self.frames.push(Frame {
            stack: now.stack,
            back: back.unwrap_or(0),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr1_a_place_inside_a_function_does_not_keep_others_from_being_told() {
        let memory = Pool::create(16 << 20).unwrap();
        let names = [(1, "Outer"), (2, "Inner"), (3, "InnerAgain"), (4, "Next")];
        let mut trace = Trace {
            memory: &memory,
            names: names.map(|(at, name)| (at, name.to_owned())).into(),
            depth: 3,
            frames: Vec::new(),
            steps: 0,
        };
        // The third has kept a register of its own by then, so it is no function that took the place of the
        // second. The last comes when both are over.
        for (at, stack) in [(1, 0x100), (2, 0xF0), (3, 0xE0), (4, 0xF0)] {
            let standing = Standing {
                at,
                stack,
                ..Standing::default()
            };
            trace.step(at, &|| Some(standing));
        }
        let stacks: Vec<u64> = trace.frames.iter().map(|frame| frame.stack).collect();
        assert_eq!(stacks, [0x100, 0xF0]);
        assert_eq!(trace.steps, 4);
    }
}
