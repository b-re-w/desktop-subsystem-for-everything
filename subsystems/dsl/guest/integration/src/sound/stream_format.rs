//! The format an app asks a stream to have: a sample specification, or for a newer client a list
//! of formats described by properties.

use std::ffi::CString;

use pulseaudio::protocol::{
    ChannelMap, ChannelPosition, FormatEncoding, FormatInfo, SampleFormat, SampleSpec,
};

const FORMATS: [(&str, SampleFormat); 13] = [
    ("u8", SampleFormat::U8),
    ("aLaw", SampleFormat::Alaw),
    ("uLaw", SampleFormat::Ulaw),
    ("s16le", SampleFormat::S16Le),
    ("s16be", SampleFormat::S16Be),
    ("float32le", SampleFormat::Float32Le),
    ("float32be", SampleFormat::Float32Be),
    ("s32le", SampleFormat::S32Le),
    ("s32be", SampleFormat::S32Be),
    ("s24le", SampleFormat::S24Le),
    ("s24be", SampleFormat::S24Be),
    ("s24-32le", SampleFormat::S24In32Le),
    ("s24-32be", SampleFormat::S24In32Be),
];

const POSITIONS: [(&str, ChannelPosition); 14] = [
    ("mono", ChannelPosition::Mono),
    ("front-left", ChannelPosition::FrontLeft),
    ("front-right", ChannelPosition::FrontRight),
    ("front-center", ChannelPosition::FrontCenter),
    ("rear-center", ChannelPosition::RearCenter),
    ("rear-left", ChannelPosition::RearLeft),
    ("rear-right", ChannelPosition::RearRight),
    ("lfe", ChannelPosition::Lfe),
    ("front-left-of-center", ChannelPosition::FrontLeftOfCenter),
    ("front-right-of-center", ChannelPosition::FrontRightOfCenter),
    ("side-left", ChannelPosition::SideLeft),
    ("side-right", ChannelPosition::SideRight),
    ("aux0", ChannelPosition::Aux0),
    ("aux1", ChannelPosition::Aux1),
];

/// The speakers `channels` channels are for when the app does not say.
pub fn usual_map(channels: u8) -> ChannelMap {
    use ChannelPosition as P;
    match channels {
        1 => ChannelMap::mono(),
        2 => ChannelMap::stereo(),
        _ => {
            let order = [
                P::FrontLeft,
                P::FrontRight,
                P::FrontCenter,
                P::Lfe,
                P::RearLeft,
                P::RearRight,
                P::SideLeft,
                P::SideRight,
            ];
            // Four are the corners of a room.
            let skipped = if channels == 4 { 2..4 } else { 0..0 };
            let named = order
                .into_iter()
                .enumerate()
                .filter(|(at, _)| !skipped.contains(at))
                .map(|(_, position)| position);
            ChannelMap::new(
                named
                    .chain(std::iter::repeat(P::Aux0))
                    .take(usize::from(channels)),
            )
        }
    }
}

fn property(format: &FormatInfo, name: &str) -> Option<String> {
    let name = CString::new(name).ok()?;
    let text = std::str::from_utf8(format.props.get_bytes(name)?).ok()?;
    // Values are JSON: a text has quotes, a number has none.
    Some(text.trim_end_matches('\0').trim_matches('"').to_owned())
}

/// What a stream with one of `formats` is. `None` when none is plain samples: a stream that is
/// already compressed goes to a device that reads it, which the host's sound is not.
pub fn from_formats(formats: &[FormatInfo]) -> Option<(SampleSpec, ChannelMap)> {
    let format = formats
        .iter()
        .find(|format| matches!(format.encoding, FormatEncoding::Pcm | FormatEncoding::Any))?;
    let named = property(format, "format.sample_format");
    let sample = named.and_then(|name| {
        let mut known = FORMATS.iter();
        known.find(|(known, _)| *known == name).map(|(_, f)| *f)
    });
    let number = |name| property(format, name).and_then(|text| text.parse::<u32>().ok());
    let channels = number("format.channels").map_or(2, |count| count.clamp(1, 32) as u8);
    let map = property(format, "format.channel_map").and_then(|text| {
        let positions: Option<Vec<ChannelPosition>> = text
            .split(',')
            .map(|name| {
                let mut known = POSITIONS.iter();
                known.find(|(known, _)| *known == name).map(|(_, p)| *p)
            })
            .collect();
        positions.filter(|positions| positions.len() == usize::from(channels))
    });
    Some((
        SampleSpec {
            format: sample.unwrap_or(SampleFormat::S16Le),
            channels,
            sample_rate: number("format.rate").unwrap_or(super::convert::HOST_RATE),
        },
        map.map_or_else(|| usual_map(channels), ChannelMap::new),
    ))
}

/// The description of a stream's format, for a client that asked with one.
pub fn describe(spec: &SampleSpec) -> FormatInfo {
    let mut info = FormatInfo::new(FormatEncoding::Pcm);
    let name = FORMATS
        .iter()
        .find(|(_, format)| *format == spec.format)
        .map_or("s16le", |(name, _)| name);
    for (key, value) in [
        (c"format.sample_format", format!("\"{name}\"")),
        (c"format.rate", spec.sample_rate.to_string()),
        (c"format.channels", spec.channels.to_string()),
    ] {
        let value = CString::new(value).expect("no NUL in these");
        info.props.set_bytes(key, value.as_bytes_with_nul());
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr5_a_format_described_by_properties_is_read() {
        let spec = SampleSpec {
            format: SampleFormat::Float32Le,
            channels: 2,
            sample_rate: 44_100,
        };
        let mut described = describe(&spec);
        assert_eq!(
            from_formats(&[described.clone()]),
            Some((spec, ChannelMap::stereo()))
        );
        described
            .props
            .set_bytes(c"format.channel_map", b"\"front-left,lfe\"\0");
        let (_, map) = from_formats(&[described]).unwrap();
        assert_eq!(
            map,
            ChannelMap::new([ChannelPosition::FrontLeft, ChannelPosition::Lfe])
        );
        let film = FormatInfo::new(FormatEncoding::Ac3Iec61937);
        assert_eq!(from_formats(&[film]), None);
    }

    #[test]
    fn lfr5_channels_without_names_have_their_usual_speakers() {
        use ChannelPosition as P;
        assert_eq!(usual_map(1), ChannelMap::mono());
        assert_eq!(
            usual_map(4),
            ChannelMap::new([P::FrontLeft, P::FrontRight, P::RearLeft, P::RearRight])
        );
        assert_eq!(usual_map(6).num_channels(), 6);
        assert_eq!(usual_map(12).num_channels(), 12);
    }
}
