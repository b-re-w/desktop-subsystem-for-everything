//! The guest's screen as it looks, in memory that the window manager reads where it is. It is there only while a program is
//! open in the guest: nobody looks at the screen otherwise.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use dsw_nt::screen::POINT;
use dsx_guest_windows::types::LentBuffer;
use dsx_memory::{Lent, Pool, PAGE};

use crate::panes::{Place, SCREEN};

#[derive(Default)]
struct State {
    /// The picture, line after line.
    memory: Option<Pool>,
    /// What came of a picture that is not whole yet, and of those that are.
    coming: Option<Place>,
    new: Option<Place>,
    /// Counted up whenever somebody else waits.
    waits: u64,
}

pub struct Glass {
    size: (u32, u32),
    state: Mutex<State>,
    changed: Condvar,
}

fn with(all: Option<Place>, one: Place) -> Option<Place> {
    let all = all.unwrap_or(one);
    Some([
        all[0].min(one[0]),
        all[1].min(one[1]),
        all[2].max(one[2]),
        all[3].max(one[3]),
    ])
}

impl Glass {
    pub fn new(size: (u32, u32)) -> Glass {
        Glass {
            size,
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn len(&self) -> u64 {
        let (width, height) = self.size;
        (u64::from(width) * u64::from(height) * POINT as u64).next_multiple_of(PAGE)
    }

    /// Whether the screen is looked at from here on. What it shows comes as the guest paints it.
    pub fn is_wanted(&self, is: bool) -> Result<(), String> {
        let mut state = self.state();
        if is == state.memory.is_some() {
            return Ok(());
        }
        (state.memory, state.coming, state.new) = (None, None, None);
        if is {
            let failed = |why| format!("memory for the guest's screen: {why}");
            let memory = Pool::create(self.len()).map_err(failed)?;
            memory.commit(0, self.len()).map_err(failed)?;
            state.memory = Some(memory);
        }
        Ok(())
    }

    /// Whether the screen is looked at now.
    pub fn is_there(&self) -> bool {
        self.state().memory.is_some()
    }

    /// New points, from `left` on in the line `line`.
    pub fn points(&self, left: u32, line: u32, points: &[u8]) {
        let (width, height) = self.size;
        let count = (points.len() / POINT) as u32;
        let is_inside = line < height && left.checked_add(count).is_some_and(|end| end <= width);
        let mut state = self.state();
        let Some(memory) = state.memory.as_ref().filter(|_| is_inside) else {
            return;
        };
        let at = (u64::from(line) * u64::from(width) + u64::from(left)) * POINT as u64;
        if memory.write(at, points).is_ok() {
            let [left, top, right] = [left, line, left + count].map(|side| side as i32);
            state.coming = with(state.coming, [left, top, right, top + 1]);
        }
    }

    /// With what came until now the picture is whole.
    pub fn whole(&self) {
        let mut state = self.state();
        if let Some(came) = state.coming.take() {
            state.new = with(state.new, came);
            self.changed.notify_all();
        }
    }

    /// Has whoever waits in [`Glass::next`] for the one before go, and gives the number for waiting there.
    pub fn waits(&self) -> u64 {
        let mut state = self.state();
        state.waits += 1;
        self.changed.notify_all();
        state.waits
    }

    /// The part that is new, which is waited for. `None` once somebody else waits.
    pub fn next(&self, number: u64) -> Option<Place> {
        let mut state = self.state();
        while state.waits == number {
            if let Some(new) = state.new.take() {
                return Some(new);
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        None
    }

    /// The memory as another program takes it, and what it is. `None` while nobody wants it.
    pub fn lent(&self) -> Option<Result<(Vec<u8>, LentBuffer), String>> {
        let state = self.state();
        let memory = state.memory.as_ref()?;
        let pages: Vec<u64> = (0..self.len() / PAGE).map(|page| page * PAGE).collect();
        let lent = Lent::new(memory, 0, &pages);
        let (width, height) = self.size;
        let told = LentBuffer {
            image: SCREEN,
            length: self.len(),
            stride: width * POINT as u32,
            width,
            height,
            // The fourth byte of a point is nothing.
            fourcc: u32::from_le_bytes(*b"XR24"),
            ..LentBuffer::default()
        };
        let lent = lent.map_err(|why| format!("lending the guest's screen: {why}"));
        Some(lent.map(|lent| (lent.to_bytes(), told)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr5_the_screen_is_kept_only_while_it_is_wanted_and_says_what_is_new() {
        let glass = Glass::new((100, 50));
        let number = glass.waits();
        glass.points(3, 4, &[1; 8]);
        glass.whole();
        assert!(glass.lent().is_none() && glass.state().new.is_none());
        assert!(!glass.is_there());
        glass.is_wanted(true).unwrap();
        assert!(glass.is_there());
        glass.points(3, 4, &[1; 8]);
        glass.points(1, 9, &[2; 4]);
        // Behind the end of a line, and below the last.
        glass.points(99, 0, &[9; 8]);
        glass.points(0, 50, &[9; 4]);
        assert!(glass.state().new.is_none());
        glass.whole();
        assert_eq!(glass.next(number), Some([1, 4, 5, 10]));
        let mut there = [0; 8];
        let at = (4 * 100 + 3) * 4;
        glass
            .state()
            .memory
            .as_ref()
            .unwrap()
            .read(at, &mut there)
            .unwrap();
        assert_eq!(there, [1; 8]);
        let (_, told) = glass.lent().unwrap().unwrap();
        assert_eq!((told.stride, told.length % PAGE), (400, 0));
        // Whoever waited goes when somebody else does.
        glass.waits();
        assert_eq!(glass.next(number), None);
        glass.is_wanted(false).unwrap();
        assert!(glass.lent().is_none());
    }
}
