//! What the kernel's process and the window manager say to each other. Each frame begins with what it is: something of the
//! guest's or for it, memory that a picture is in, or something that the user did.

use std::time::Duration;

use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::{decode, encode, guest_connect, host_accept, local_hello};
use dsx_process::link_listener::connect;
use dsx_transport::{Connection, FrameSender};
use dsx_window::input::InputEvent;
use dsx_window::input_link;

const SAID: u8 = 0;
/// Memory of the kernel's process, as `dsx_memory::Lent` writes it down. The buffer that it is of is told of next.
const LENT: u8 = 1;
const DID: u8 = 2;
const HELLO: Duration = Duration::from_secs(10);

fn framed(kind: u8, message: &[u8]) -> Vec<u8> {
    [&[kind], message].concat()
}

/// What comes to the window manager.
pub enum Came {
    Said(Body),
    Lent(Vec<u8>),
}

/// The next of it. An error when nothing more comes.
pub fn take(from: &mut dyn Connection) -> Result<Came, String> {
    let frame = from.recv(None).map_err(|why| why.to_string())?;
    match frame.split_first() {
        Some((&SAID, message)) => decode(message)
            .map(Came::Said)
            .map_err(|why| why.to_string()),
        Some((&LENT, message)) => Ok(Came::Lent(message.to_vec())),
        _ => Err("a frame that is nothing for a window manager".to_owned()),
    }
}

/// What goes from the window manager to the kernel's process. One that is gone hears nothing, and its end is heard of where
/// what it says comes.
pub struct ToKernel(Box<dyn FrameSender>);

impl ToKernel {
    pub fn say(&mut self, body: Body) {
        let _ = self.0.send(&framed(SAID, &encode(body)));
    }

    /// Tells what the user did in a window, whose number is the guest's.
    pub fn does(&mut self, event: &InputEvent) {
        if let Some(event) = input_link::encode(event) {
            let _ = self.0.send(&framed(DID, &event));
        }
    }
}

/// Connects the window manager to the kernel's process that waits at `place`.
pub fn connect_manager(place: &str) -> Result<(Box<dyn Connection>, ToKernel), String> {
    let mut kernel = connect(place).map_err(|why| format!("{place}: {why}"))?;
    let own = local_hello(concat!("dsw-wm ", env!("CARGO_PKG_VERSION")), "");
    host_accept(&mut *kernel, &own, HELLO).map_err(|why| why.to_string())?;
    let says = kernel.try_clone_sender();
    let says = says.ok_or("the connection has one end only")?;
    Ok((kernel, ToKernel(says)))
}

/// What comes from the window manager.
#[derive(Debug, PartialEq)]
pub enum FromManager {
    Said(Body),
    Did(InputEvent),
}

/// The next of it. An error when nothing more comes.
pub fn hear(from: &mut dyn Connection) -> Result<FromManager, String> {
    let frame = from.recv(None).map_err(|why| why.to_string())?;
    match frame.split_first() {
        Some((&SAID, message)) => decode(message)
            .map(FromManager::Said)
            .map_err(|why| why.to_string()),
        Some((&DID, message)) => input_link::decode(message).map(FromManager::Did),
        _ => Err("a frame that is nothing of a window manager's".to_owned()),
    }
}

/// What goes to the window manager. Whether it took it.
pub struct ToManager(Box<dyn FrameSender>);

impl ToManager {
    pub fn say(&mut self, body: Body) -> bool {
        self.0.send(&framed(SAID, &encode(body))).is_ok()
    }

    /// Says where the memory of the buffer is that is told of next.
    pub fn lend(&mut self, lent: &[u8]) -> bool {
        self.0.send(&framed(LENT, lent)).is_ok()
    }
}

/// Finds out whether what connected is the window manager of this build, and gives the way to it.
pub fn accept_manager(manager: &mut dyn Connection) -> Result<ToManager, String> {
    let own = local_hello(concat!("dsw-kernel ", env!("CARGO_PKG_VERSION")), "");
    guest_connect(manager, &own, HELLO).map_err(|why| why.to_string())?;
    let says = manager.try_clone_sender();
    says.map(ToManager)
        .ok_or_else(|| "the connection has one end only".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_guest_windows::types::WindowOrder;
    use dsx_transport::memory::connection_pair;
    use dsx_window::input::{PointerAction, PointerEvent, PointerTool};

    #[test]
    fn w_fr5_the_kernels_process_and_the_window_manager_understand_each_other() {
        let (mut kernel, mut manager) = connection_pair();
        let own = || local_hello("a test", "");
        let (to_manager, to_kernel) = std::thread::scope(|threads| {
            let other = threads.spawn(|| {
                host_accept(&mut manager, &own(), HELLO).unwrap();
                ToKernel(manager.try_clone_sender().unwrap())
            });
            (accept_manager(&mut kernel).unwrap(), other.join().unwrap())
        });
        let (mut to_manager, mut to_kernel) = (to_manager, to_kernel);
        let order = Body::WindowOrder(WindowOrder {
            window_ids: vec![2, 1],
        });
        assert!(to_manager.lend(&[1, 2, 3]));
        assert!(to_manager.say(order.clone()));
        assert!(matches!(take(&mut manager), Ok(Came::Lent(lent)) if lent == [1, 2, 3]));
        assert!(matches!(take(&mut manager), Ok(Came::Said(said)) if said == order));
        let (down, mouse) = (PointerAction::Down, PointerTool::Mouse);
        let event = InputEvent::Pointer(PointerEvent::new(7, down, mouse, (3.5, 4.0)));
        to_kernel.does(&event);
        to_kernel.say(order.clone());
        assert_eq!(hear(&mut kernel), Ok(FromManager::Did(event)));
        assert_eq!(hear(&mut kernel), Ok(FromManager::Said(order)));
    }
}
