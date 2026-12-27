//! When a computer without a connection may have one again.

use dsx_files::folder::Reconnects;
use dsx_hal::connection::Follow;

/// For who waits to ask a server again: called with whether the host has a connection now, and each time the host
/// says that it is another. `user` is the user's identifier on the host.
pub fn reconnects(user: &str) -> Reconnects {
    let user = user.to_owned();
    Box::new(move |tell| {
        let follow = Follow::new(&user, move |connection| tell(connection.is_some()))?;
        Ok(Box::new(follow))
    })
}
