//! What `dsl-run` in the guest and DSL's service on the host tell each other about one Windows
//! program: the generated messages of `run.proto` and the frame codec.

use dsx_transport::{Connection, TransportError};
use prost::Message;

/// The generated messages.
#[allow(clippy::all)]
pub mod types {
    include!(concat!(env!("OUT_DIR"), "/dsl.run.v1.rs"));
}

include!(concat!(env!("OUT_DIR"), "/schema.rs"));

pub use types::envelope::Body;
use types::{Envelope, From};

/// The name the guest reaches the service by: `/dev/host-dsl-run`.
pub const LINK: &str = "dsl-run";

/// Where a distribution's programs ask the guest's first program for a connection. That one alone
/// has the device above, and the distribution's key.
pub const SOCKET: &str = "/run/dsl/windows-programs";

/// Where a distribution has the folders of the host's `PATH` as it sees them, on one line with a
/// colon between them.
pub const PATHS: &str = "/run/dsl/windows-path";

/// The most bytes of one [`types::Input`], [`types::ConsoleInput`] or [`types::Output`].
pub const PIECE: usize = 64 << 10;

/// The exit code of a program that is there and could not be run, as shells have it.
pub const NOT_RUN: i32 = 126;

/// Encodes `body` as one frame.
pub fn encode(body: Body) -> Vec<u8> {
    Envelope { body: Some(body) }.encode_to_vec()
}

/// Decodes one frame. Malformed input is an error, never a panic.
pub fn decode(frame: &[u8]) -> Result<Body, String> {
    Envelope::decode(frame)
        .map_err(|error| error.to_string())?
        .body
        .ok_or_else(|| "a message without a body".into())
}

/// Sends `body` as one frame.
pub fn send(connection: &mut dyn Connection, body: Body) -> Result<(), TransportError> {
    connection.send(&encode(body))
}

/// The first message of a connection for the distribution whose key this is.
pub fn from(key: &[u8]) -> Body {
    Body::From(From {
        schema_hash: SCHEMA_HASH.to_vec(),
        key: key.to_vec(),
    })
}

/// Whether the guest's programs were built from this definition; why not, when they were not.
pub fn check(from: &From) -> Result<(), String> {
    if from.schema_hash == SCHEMA_HASH {
        return Ok(());
    }
    Err("the guest's first files are not of this DSL's build; install DSL again".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_carry_messages_and_garbage_is_an_error() {
        let exited = Body::Exited(types::Exited { code: 3 });
        assert_eq!(decode(&encode(exited.clone())).unwrap(), exited);
        assert!(decode(&[]).is_err());
        assert!(decode(&[0xff; 9]).is_err());
    }

    #[test]
    fn a_program_of_another_definition_is_refused() {
        let Body::From(mut from) = from(b"key") else {
            panic!("another message");
        };
        assert_eq!(check(&from), Ok(()));
        from.schema_hash.pop();
        assert!(check(&from).is_err());
    }
}
