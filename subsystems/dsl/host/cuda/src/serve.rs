//! The calls of one thread of the guest's, done one after another by one thread here.
//!
//! A program may rely on what it did on one thread being before what another thread does after
//! it: a launch on one, and then a wait on another. Within a thread the ring keeps that order.
//! Between threads the numbers of the calls do ([`Order`]).

use crate::Program;
use dsl_cuda_calls::generate::{MORE, PART, PRINTED};
use dsl_cuda_calls::ring::{Bell, Consumer, Region, REPLY};
use dsl_cuda_calls::wire::{Malformed, Reader, Writer};
use std::io;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// How far a thread is.
struct Lane {
    region: Region,
    done: AtomicU64,
    running: AtomicU64,
}

/// The threads of a process, and the order among them.
#[derive(Default)]
pub struct Order {
    lanes: Mutex<Vec<Arc<Lane>>>,
    /// How many there are, and how many wait for another.
    count: AtomicUsize,
    waiting: AtomicUsize,
    moved: Condvar,
}

impl Order {
    fn lanes(&self) -> MutexGuard<'_, Vec<Arc<Lane>>> {
        self.lanes.lock().unwrap_or_else(|held| held.into_inner())
    }

    fn join(&self, region: Region) -> Arc<Lane> {
        let lane = Arc::new(Lane {
            region,
            done: AtomicU64::new(0),
            running: AtomicU64::new(0),
        });
        self.lanes().push(Arc::clone(&lane));
        self.count.fetch_add(1, Ordering::SeqCst);
        lane
    }

    fn leave(&self, lane: &Arc<Lane>) {
        self.lanes().retain(|other| !Arc::ptr_eq(other, lane));
        self.count.fetch_sub(1, Ordering::SeqCst);
        self.moved.notify_all();
    }

    /// Waits until every call before `ticket` that some thread wrote and did not wait for is
    /// done. A thread that did wait for its call cannot have come before without being done.
    fn before(&self, lane: &Arc<Lane>, ticket: u64) {
        lane.running.store(ticket, Ordering::SeqCst);
        self.tell();
        if self.count.load(Ordering::SeqCst) < 2 {
            return;
        }
        let owes = |other: &Arc<Lane>| {
            !Arc::ptr_eq(other, lane) && other.region.owes(ticket, &other.done, &other.running)
        };
        let mut lanes = self.lanes();
        if !lanes.iter().any(owes) {
            return;
        }
        self.waiting.fetch_add(1, Ordering::SeqCst);
        while lanes.iter().any(owes) {
            lanes = match self.moved.wait(lanes) {
                Ok(lanes) => lanes,
                Err(held) => held.into_inner(),
            };
        }
        self.waiting.fetch_sub(1, Ordering::SeqCst);
    }

    fn after(&self, lane: &Lane, ticket: u64) {
        lane.done.store(ticket, Ordering::SeqCst);
        self.tell();
    }

    fn tell(&self) {
        if self.waiting.load(Ordering::SeqCst) != 0 {
            // With the lock, so that nobody is between looking and sleeping.
            let _lanes = self.lanes();
            self.moved.notify_all();
        }
    }
}

/// What a library's calls are done by.
pub trait Library {
    /// Does call `number` with what `from` has, and writes what it gives back.
    fn run(&mut self, call: u32, from: &mut Reader<'_>, to: &mut Writer) -> Result<i32, Malformed>;
    /// Whether the driver may have printed something for the program during the call.
    fn prints(&self, _call: u32) -> bool {
        false
    }
}

/// Does the calls of the ring in `region` until its thread ends. An error is a ring that is none:
/// the guest wrote something else into the memory.
///
/// # Safety
///
/// The region stays as long as this runs.
pub fn serve(
    region: Region,
    bell: &impl Bell,
    order: &Order,
    program: &dyn Program,
    library: &mut dyn Library,
) -> io::Result<()> {
    let lane = order.join(region);
    let done = calls(region, bell, order, &lane, program, library);
    order.leave(&lane);
    done
}

fn calls(
    region: Region,
    bell: &impl Bell,
    order: &Order,
    lane: &Arc<Lane>,
    program: &dyn Program,
    library: &mut dyn Library,
) -> io::Result<()> {
    /// How much room for one call's words stays when the call is over.
    const KEPT: usize = 1 << 20;
    let malformed = |Malformed| io::Error::from(io::ErrorKind::InvalidData);
    let mut consumer = Consumer::new(region);
    let (mut arguments, mut reply) = (Vec::new(), Writer::default());
    while let Some(entry) = consumer.next(bell, &mut arguments)? {
        if entry.call == PART {
            order.after(lane, entry.ticket);
            consumer.finished(&entry, bell)?;
            continue;
        }
        if entry.call == MORE {
            let from = Reader::new(&arguments).word().map_err(malformed)? as usize;
            let from = from.saturating_add(16);
            consumer.answer(reply.bytes.get(from..).unwrap_or(&[]));
        } else if entry.call == PRINTED {
            let which = Reader::new(&arguments).word().map_err(malformed)?;
            let printed = program.take_printed(which);
            answer(&mut reply.bytes, &printed, &consumer);
        } else {
            order.before(lane, entry.ticket);
            reply.bytes.clear();
            reply.bytes.resize(16, 0);
            let result = library.run(entry.call, &mut Reader::new(&arguments), &mut reply);
            let result = result.map_err(malformed)?;
            order.after(lane, entry.ticket);
            if entry.waits != 0 {
                let len = reply.bytes.len() as u64 - 16;
                let printed = if library.prints(entry.call) {
                    program.printed()
                } else {
                    0
                };
                let said = u64::from(result as u32) | printed;
                reply.bytes[..8].copy_from_slice(&said.to_le_bytes());
                reply.bytes[8..16].copy_from_slice(&len.to_le_bytes());
                consumer.answer(&reply.bytes);
            } else if result != 0 {
                consumer.fail(result);
            }
        }
        consumer.finished(&entry, bell)?;
        arguments.clear();
        arguments.shrink_to(KEPT);
        if reply.bytes.len() <= REPLY {
            reply.bytes.shrink_to(KEPT);
        }
    }
    Ok(())
}

/// Answers with `text` alone.
fn answer(reply: &mut Vec<u8>, text: &[u8], consumer: &Consumer) {
    reply.clear();
    reply.extend_from_slice(&0u64.to_le_bytes());
    reply.extend_from_slice(&(text.len() as u64).to_le_bytes());
    reply.extend_from_slice(text);
    consumer.answer(reply);
}
