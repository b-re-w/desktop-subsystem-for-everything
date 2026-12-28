//! How an agent talks to the service: one message behind the other, each after its length (four bytes, the lowest first),
//! on a pipe that the agent was started with. It has no name, so nobody else finds it.

use std::io::{ErrorKind, Read, Result, Write};

/// The longest message. All that is told of a window fits many times.
pub const LONGEST: usize = 64 << 10;

/// Says `message`.
pub fn tell(into: &mut impl Write, message: &[u8]) -> Result<()> {
    if message.is_empty() || message.len() > LONGEST {
        return Err(ErrorKind::InvalidInput.into());
    }
    let len = (message.len() as u32).to_le_bytes();
    into.write_all(&[&len, message].concat())
}

/// The next message, or `None` when the other end is gone. An error for one that is too long or cut off.
pub fn hear(from: &mut impl Read) -> Result<Option<Vec<u8>>> {
    let mut len = [0; 4];
    // The first byte alone says whether there is another one.
    if from.read(&mut len[..1])? == 0 {
        return Ok(None);
    }
    from.read_exact(&mut len[1..])?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > LONGEST {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut message = vec![0; len];
    from.read_exact(&mut message)?;
    Ok(Some(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr5_messages_come_as_they_were_said_and_a_wrong_one_is_an_error() {
        let mut all = Vec::new();
        tell(&mut all, b"one").unwrap();
        tell(&mut all, &[7; LONGEST]).unwrap();
        assert!(tell(&mut all, b"").is_err());
        assert!(tell(&mut all, &[7; LONGEST + 1]).is_err());
        let mut from = &all[..];
        assert_eq!(hear(&mut from).unwrap().unwrap(), b"one");
        assert_eq!(hear(&mut from).unwrap().unwrap().len(), LONGEST);
        assert_eq!(hear(&mut from).unwrap(), None);
        for wrong in [&all[..5], &all[..2], &[0; 4], &[0xFF; 9]] {
            assert!(hear(&mut &wrong[..]).is_err(), "{wrong:?}");
        }
    }
}
