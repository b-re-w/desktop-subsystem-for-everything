//! Linux's login manager knows from each desktop whether its user is there, and says when nobody
//! is at any.

use zbus::blocking::{Connection, MessageIterator, Proxy};

const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "/org/freedesktop/login1";

pub fn listen(change: impl Fn(bool) + Send + Sync + 'static) -> Result<(), String> {
    let (manager, changes) = follow().map_err(|why| why.to_string())?;
    let run = move || {
        let mut told = None;
        let mut tell = || {
            let idle = manager.get_property::<bool>("IdleHint").ok();
            if let Some(idle) = idle.filter(|idle| told != Some(*idle)) {
                told = Some(idle);
                change(idle);
            }
        };
        tell();
        for _ in changes.flatten() {
            tell();
        }
    };
    std::thread::Builder::new()
        .name("dsl-idle".into())
        .spawn(run)
        .map(drop)
        .map_err(|why| why.to_string())
}

/// The login manager, and every change of it from now on.
fn follow() -> zbus::Result<(Proxy<'static>, MessageIterator)> {
    let system = Connection::system()?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(LOGIN)?
        .path(MANAGER)?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let changes = MessageIterator::for_match_rule(rule, &system, None)?;
    let manager = zbus::blocking::proxy::Builder::new(&system)
        .destination(LOGIN)?
        .path(MANAGER)?
        .interface("org.freedesktop.login1.Manager")?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()?;
    Ok((manager, changes))
}
