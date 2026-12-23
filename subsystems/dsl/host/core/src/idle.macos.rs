//! macOS chooses itself when work that can wait is done, from how the Mac is used, its power and
//! its heat, and says so.

use block2::{Block, RcBlock};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

#[link(name = "Foundation", kind = "framework")]
extern "C" {}

/// How often macOS looks for such a moment, in seconds. No job runs more than once a day.
const EVERY: f64 = 6.0 * 60.0 * 60.0;
/// `NSQualityOfServiceBackground` and `NSBackgroundActivityResultFinished`.
const BACKGROUND: isize = 9;
const FINISHED: isize = 1;

pub fn listen(change: impl Fn(bool) + Send + Sync + 'static) -> Result<(), String> {
    let good_moment = RcBlock::new(move |done: *mut Block<dyn Fn(isize)>| {
        // It is a moment, not a time that lasts: the jobs that are due start in it.
        change(true);
        change(false);
        // SAFETY: the block macOS gives to be called once the work is done.
        unsafe { (*done).call((FINISHED,)) };
    });
    // SAFETY: the scheduler's own methods, with the types they are declared with. It is never
    // released, so it lasts as long as the process, and it copies the block.
    unsafe {
        let name: *mut AnyObject = msg_send![
            class!(NSString),
            stringWithUTF8String: c"org.thisisthepy.dsl.jobs".as_ptr()
        ];
        let scheduler: *mut AnyObject = msg_send![class!(NSBackgroundActivityScheduler), alloc];
        let scheduler: *mut AnyObject = msg_send![scheduler, initWithIdentifier: name];
        if scheduler.is_null() {
            return Err("macOS gives no scheduler".into());
        }
        let _: () = msg_send![scheduler, setRepeats: true];
        let _: () = msg_send![scheduler, setInterval: EVERY];
        let _: () = msg_send![scheduler, setQualityOfService: BACKGROUND];
        let _: () = msg_send![scheduler, scheduleWithBlock: &*good_moment];
    }
    Ok(())
}
