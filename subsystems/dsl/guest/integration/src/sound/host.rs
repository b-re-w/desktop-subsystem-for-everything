//! The connections to the host's sound: one for each stream, one that says which speakers there
//! are, and one that says which app each stream is of.

use std::time::Duration;

use dsx_protocol::control::envelope::Body;
use dsx_protocol::control::{
    AppAudio, AppAudioStream, AudioInputOpen, AudioLayoutWatch, AudioOutputCommand,
    AudioOutputControl, AudioOutputOpen, AudioPcm, AudioSampleFormat, Envelope, Role,
};
use dsx_protocol::handshake::local_hello;
use dsx_protocol::{decode, encode};
use dsx_transport::Connection;

use super::convert::HOST_RATE;

/// Frames in one piece: 10 ms.
pub const PIECE: usize = HOST_RATE as usize / 100;

/// How long the host may take to answer when a stream opens.
const OPENING: Duration = Duration::from_secs(10);

const BUILD: &str = concat!("dsl-integration ", env!("CARGO_PKG_VERSION"));

fn send(connection: &mut dyn Connection, body: Body) -> Result<(), String> {
    let frame = encode(&Envelope { body: Some(body) });
    connection.send(&frame).map_err(|why| why.to_string())
}

fn receive(connection: &mut dyn Connection, wait: Option<Duration>) -> Result<Body, String> {
    loop {
        let frame = connection.recv(wait).map_err(|why| why.to_string())?;
        if let Some(body) = decode(&frame).map_err(|why| why.to_string())?.body {
            return Ok(body);
        }
    }
}

/// The first exchange. The host asks a stream of sound for no secret.
fn greet(connection: &mut dyn Connection) -> Result<(), String> {
    send(
        connection,
        Body::Hello(local_hello(Role::GuestAudio, BUILD)),
    )?;
    match receive(connection, Some(OPENING))? {
        Body::HelloAccepted(_) => Ok(()),
        Body::HelloRejected(why) => Err(why.detail),
        _ => Err("the host did not answer the first message".into()),
    }
}

/// A stream the host plays.
pub struct Playing {
    connection: Box<dyn Connection>,
    position: u64,
    /// How long after it was sent a sound is heard.
    pub delay: Duration,
}

impl Playing {
    /// Opens a stream called `name` for the speakers `mask`, and has the host play it.
    pub fn open(
        mut connection: Box<dyn Connection>,
        name: &str,
        mask: u32,
    ) -> Result<Playing, String> {
        greet(&mut *connection)?;
        send(
            &mut *connection,
            Body::AudioOutputOpen(AudioOutputOpen {
                sample_rate: HOST_RATE,
                channel_count: mask.count_ones(),
                format: AudioSampleFormat::S16le as i32,
                frames_per_burst: PIECE as u32,
                name: name.to_owned(),
                channel_mask: mask,
            }),
        )?;
        let Body::AudioOutputReady(ready) = receive(&mut *connection, Some(OPENING))? else {
            return Err("the host did not open the stream".into());
        };
        let frames = u64::from(ready.buffered_frames) + u64::from(ready.device_frames);
        let mut playing = Playing {
            connection,
            position: 0,
            delay: Duration::from_micros(frames * 1_000_000 / u64::from(HOST_RATE)),
        };
        playing.command(AudioOutputCommand::Start)?;
        Ok(playing)
    }

    fn command(&mut self, command: AudioOutputCommand) -> Result<(), String> {
        let control = AudioOutputControl {
            command: command as i32,
        };
        send(&mut *self.connection, Body::AudioOutputControl(control))
    }

    /// Sends `frames` frames, which are 16-bit samples for each speaker.
    pub fn play(&mut self, sound: Vec<u8>, frames: usize) -> Result<(), String> {
        let position = self.position;
        self.position += frames as u64;
        let pcm = AudioPcm {
            position,
            data: sound.into(),
        };
        send(&mut *self.connection, Body::AudioPcm(pcm))
    }

    /// Drops what the host has and has not played.
    pub fn flush(&mut self) -> Result<(), String> {
        self.command(AudioOutputCommand::Flush)
    }
}

/// Opens the microphone on `connection`.
pub fn record(connection: &mut dyn Connection, name: &str) -> Result<(), String> {
    greet(connection)?;
    send(
        connection,
        Body::AudioInputOpen(AudioInputOpen {
            sample_rate: HOST_RATE,
            channel_count: 2,
            format: AudioSampleFormat::S16le as i32,
            frames_per_burst: PIECE as u32,
            name: name.to_owned(),
        }),
    )?;
    match receive(connection, Some(OPENING))? {
        Body::AudioInputOpened(opened) if opened.error.is_empty() => Ok(()),
        Body::AudioInputOpened(opened) => Err(opened.error),
        _ => Err("the host did not open the microphone".into()),
    }
}

/// The next piece the microphone recorded: two channels of 16-bit samples.
pub fn recorded(connection: &mut dyn Connection) -> Result<Vec<u8>, String> {
    loop {
        if let Body::AudioPcm(pcm) = receive(connection, None)? {
            return Ok(pcm.data.to_vec());
        }
    }
}

/// Tells `changed` the host's speakers, now and whenever they are others, until the host closes
/// the connection.
pub fn watch_speakers(
    mut connection: Box<dyn Connection>,
    changed: impl Fn(u32),
) -> Result<(), String> {
    greet(&mut *connection)?;
    send(
        &mut *connection,
        Body::AudioLayoutWatch(AudioLayoutWatch {}),
    )?;
    loop {
        if let Body::AudioOutputLayout(layout) = receive(&mut *connection, None)? {
            changed(layout.channel_mask);
        }
    }
}

/// A connection that says which app each stream is of. The messages `volume` hears are the
/// volumes the user gives an app on the host: the app, the volume, and whether it is muted.
pub fn name_apps(connection: &mut dyn Connection) -> Result<(), String> {
    greet(connection)
}

pub fn apps_frame(streams: Vec<AppAudioStream>) -> Vec<u8> {
    encode(&Envelope {
        body: Some(Body::AppAudio(AppAudio { streams })),
    })
}

/// The next volume the user gave an app on the host.
pub fn app_volume(connection: &mut dyn Connection) -> Result<(String, f32, bool), String> {
    loop {
        if let Body::SetAppVolume(change) = receive(connection, None)? {
            return Ok((change.package_name, change.volume, change.muted));
        }
    }
}
