//! What the guest's first process and DSG's service on the host tell each other: the generated messages
//! of `guest.proto` and the codec of a frame. The guest's side is C (`c_codec.py`).

use dsx_protocol::DecodeError;
use prost::Message;

/// The generated messages.
#[allow(clippy::all)]
pub mod types {
    include!(concat!(env!("OUT_DIR"), "/dsg.guest.v1.rs"));
}

include!(concat!(env!("OUT_DIR"), "/schema.rs"));

pub use types::envelope::Body;
use types::Envelope;

/// The name the guest reaches DSG's service by.
pub const LINK: &str = "dsg";

/// Encodes `body` as one frame.
pub fn encode(body: Body) -> Vec<u8> {
    Envelope { body: Some(body) }.encode_to_vec()
}

/// Decodes one frame. Malformed input is an error, never a panic.
pub fn decode(frame: &[u8]) -> Result<Body, DecodeError> {
    Envelope::decode(frame)
        .map_err(|error| DecodeError(error.to_string()))?
        .body
        .ok_or_else(|| DecodeError("a message without a body".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use types::OpenShell;

    /// The bytes that the guest's side is tested with as well (tests/c_codec_test.py).
    #[test]
    fn x_fr28_a_message_has_the_bytes_that_the_guests_side_reads() {
        let body = Body::OpenShell(OpenShell {
            shell: 300,
            command: vec!["ls".into(), "-l".into()],
            rows: 24,
            cols: 80,
            pty: true,
            terminal: "xterm".into(),
        });
        let frame = encode(body.clone());
        let text: String = frame.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(text, "521808ac0212026c7312022d6c1818205028013205787465726d");
        assert_eq!(decode(&frame).unwrap(), body);
        assert!(decode(&frame[..frame.len() - 1]).is_err());
        assert!(decode(&[]).is_err());
    }
}
