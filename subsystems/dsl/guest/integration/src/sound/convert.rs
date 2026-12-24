//! Between an app's samples and the host's: its sample format, its speakers and its rate on one
//! side, 48 kHz 16-bit samples for the speakers of the host's device on the other.

use pulseaudio::protocol::{ChannelMap, ChannelPosition, SampleFormat, SampleSpec};

/// The one rate the host takes and gives.
pub const HOST_RATE: u32 = 48_000;

/// The bits of the host's speaker masks, with the position each stands for.
const SPEAKERS: [(u32, ChannelPosition); 8] = [
    (0x1, ChannelPosition::FrontLeft),
    (0x2, ChannelPosition::FrontRight),
    (0x4, ChannelPosition::FrontCenter),
    (0x8, ChannelPosition::Lfe),
    (0x10, ChannelPosition::RearLeft),
    (0x20, ChannelPosition::RearRight),
    (0x200, ChannelPosition::SideLeft),
    (0x400, ChannelPosition::SideRight),
];

/// The positions of the host's speakers `mask`, in the order their samples go.
pub fn positions(mask: u32) -> Vec<ChannelPosition> {
    SPEAKERS
        .iter()
        .filter(|(bit, _)| mask & bit != 0)
        .map(|(_, position)| *position)
        .collect()
}

pub fn channel_map(mask: u32) -> ChannelMap {
    ChannelMap::new(positions(mask))
}

/// Bytes of one frame, or `None` for a format no sound can be in.
pub fn frame_bytes(spec: &SampleSpec) -> Option<usize> {
    let sample = match spec.format {
        SampleFormat::Invalid => return None,
        SampleFormat::U8 | SampleFormat::Alaw | SampleFormat::Ulaw => 1,
        SampleFormat::S16Le | SampleFormat::S16Be => 2,
        SampleFormat::S24Le | SampleFormat::S24Be => 3,
        _ => 4,
    };
    let known = spec.channels > 0
        && spec.channels <= 32
        && (1_000..=HOST_RATE * 16).contains(&spec.sample_rate);
    known.then_some(sample * usize::from(spec.channels))
}

/// The byte a silent sample is made of.
pub fn silence(format: SampleFormat) -> u8 {
    match format {
        SampleFormat::U8 => 0x80,
        SampleFormat::Alaw => 0xd5,
        SampleFormat::Ulaw => 0xff,
        _ => 0,
    }
}

fn alaw(byte: u8) -> f32 {
    let byte = byte ^ 0x55;
    let exponent = (byte >> 4) & 7;
    let mantissa = i32::from(byte & 0xf) << 4;
    let level = match exponent {
        0 => mantissa + 8,
        _ => (mantissa + 0x108) << (exponent - 1),
    };
    (if byte & 0x80 != 0 { level } else { -level }) as f32 / 32768.0
}

fn ulaw(byte: u8) -> f32 {
    let byte = !byte;
    let level = (((i32::from(byte & 0xf) << 3) + 0x84) << ((byte >> 4) & 7)) - 0x84;
    (if byte & 0x80 != 0 { -level } else { level }) as f32 / 32768.0
}

/// Reads samples of `format` from `bytes`, which are whole samples, as numbers from -1 to 1.
pub fn decode(format: SampleFormat, bytes: &[u8], samples: &mut Vec<f32>) {
    fn each<const N: usize>(bytes: &[u8], samples: &mut Vec<f32>, read: fn([u8; N]) -> f32) {
        samples.extend(
            bytes
                .chunks_exact(N)
                .map(|sample| read(sample.try_into().expect("chunks of this size"))),
        );
    }
    const S24: f32 = 8_388_608.0;
    const S32: f32 = 2_147_483_648.0;
    match format {
        SampleFormat::U8 => each::<1>(bytes, samples, |b| (f32::from(b[0]) - 128.0) / 128.0),
        SampleFormat::Alaw => each::<1>(bytes, samples, |b| alaw(b[0])),
        SampleFormat::Ulaw => each::<1>(bytes, samples, |b| ulaw(b[0])),
        SampleFormat::S16Le => each(bytes, samples, |b| {
            f32::from(i16::from_le_bytes(b)) / 32768.0
        }),
        SampleFormat::S16Be => each(bytes, samples, |b| {
            f32::from(i16::from_be_bytes(b)) / 32768.0
        }),
        SampleFormat::Float32Le => each(bytes, samples, f32::from_le_bytes),
        SampleFormat::Float32Be => each(bytes, samples, f32::from_be_bytes),
        SampleFormat::S32Le => each(bytes, samples, |b| i32::from_le_bytes(b) as f32 / S32),
        SampleFormat::S32Be => each(bytes, samples, |b| i32::from_be_bytes(b) as f32 / S32),
        SampleFormat::S24Le => each::<3>(bytes, samples, |b| {
            (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / S24
        }),
        SampleFormat::S24Be => each::<3>(bytes, samples, |b| {
            (i32::from_be_bytes([b[0], b[1], b[2], 0]) >> 8) as f32 / S24
        }),
        SampleFormat::S24In32Le => each(bytes, samples, |b| {
            ((i32::from_le_bytes(b) << 8) >> 8) as f32 / S24
        }),
        SampleFormat::S24In32Be => each(bytes, samples, |b| {
            ((i32::from_be_bytes(b) << 8) >> 8) as f32 / S24
        }),
        SampleFormat::Invalid => {}
    }
}

/// Writes `samples` in `format`. A sample out of range is as loud as the format goes.
pub fn encode(format: SampleFormat, samples: &[f32], bytes: &mut Vec<u8>) {
    let s16 = |sample: f32| (sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
    let s24 = |sample: f32| (sample * 8_388_608.0).clamp(-8_388_608.0, 8_388_607.0) as i32;
    let s32 = |sample: f32| (f64::from(sample) * 2_147_483_648.0) as i32;
    for &sample in samples {
        match format {
            SampleFormat::U8 => {
                bytes.push((sample * 128.0 + 128.0).round().clamp(0.0, 255.0) as u8)
            }
            // The nearest of the 256 levels each of these has.
            SampleFormat::Alaw => bytes.push(nearest(sample, alaw)),
            SampleFormat::Ulaw => bytes.push(nearest(sample, ulaw)),
            SampleFormat::S16Le => bytes.extend(s16(sample).to_le_bytes()),
            SampleFormat::S16Be => bytes.extend(s16(sample).to_be_bytes()),
            SampleFormat::Float32Le => bytes.extend(sample.to_le_bytes()),
            SampleFormat::Float32Be => bytes.extend(sample.to_be_bytes()),
            SampleFormat::S32Le => bytes.extend(s32(sample).to_le_bytes()),
            SampleFormat::S32Be => bytes.extend(s32(sample).to_be_bytes()),
            SampleFormat::S24Le => bytes.extend(&s24(sample).to_le_bytes()[..3]),
            SampleFormat::S24Be => bytes.extend(&s24(sample).to_be_bytes()[1..]),
            SampleFormat::S24In32Le => bytes.extend(s24(sample).to_le_bytes()),
            SampleFormat::S24In32Be => bytes.extend(s24(sample).to_be_bytes()),
            SampleFormat::Invalid => {}
        }
    }
}

fn nearest(sample: f32, level: fn(u8) -> f32) -> u8 {
    (0..=255u8)
        .min_by(|a, b| {
            (level(*a) - sample)
                .abs()
                .total_cmp(&(level(*b) - sample).abs())
        })
        .unwrap_or(0)
}

/// How much of each channel of one layout goes to each of another.
#[derive(Debug, Clone, PartialEq)]
pub struct Mix {
    from: usize,
    /// For each output channel, the inputs it has and how much of each.
    to: Vec<Vec<(usize, f32)>>,
}

impl Mix {
    pub fn new(from: &[ChannelPosition], to: &[ChannelPosition]) -> Mix {
        use ChannelPosition as P;
        const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
        let mut mix = Mix {
            from: from.len(),
            to: vec![Vec::new(); to.len()],
        };
        let at = |position: P| to.iter().position(|p| *p == position);
        for (input, position) in from.iter().enumerate() {
            // The first of these places the output has.
            let places: &[&[(P, f32)]] = match position {
                P::Mono => &[&[(P::FrontLeft, 1.0), (P::FrontRight, 1.0)]],
                P::FrontCenter => &[
                    &[(P::FrontCenter, 1.0)],
                    &[(P::FrontLeft, HALF), (P::FrontRight, HALF)],
                ],
                P::RearCenter => &[
                    &[(P::RearCenter, 1.0)],
                    &[(P::RearLeft, HALF), (P::RearRight, HALF)],
                    &[(P::SideLeft, HALF), (P::SideRight, HALF)],
                    &[(P::FrontLeft, HALF), (P::FrontRight, HALF)],
                ],
                P::RearLeft => &[
                    &[(P::RearLeft, 1.0)],
                    &[(P::SideLeft, 1.0)],
                    &[(P::FrontLeft, HALF)],
                ],
                P::RearRight => &[
                    &[(P::RearRight, 1.0)],
                    &[(P::SideRight, 1.0)],
                    &[(P::FrontRight, HALF)],
                ],
                P::SideLeft => &[
                    &[(P::SideLeft, 1.0)],
                    &[(P::RearLeft, 1.0)],
                    &[(P::FrontLeft, HALF)],
                ],
                P::SideRight => &[
                    &[(P::SideRight, 1.0)],
                    &[(P::RearRight, 1.0)],
                    &[(P::FrontRight, HALF)],
                ],
                P::FrontLeft | P::FrontLeftOfCenter => &[&[(P::FrontLeft, 1.0)]],
                P::FrontRight | P::FrontRightOfCenter => &[&[(P::FrontRight, 1.0)]],
                // Without a speaker of its own the low effects are left out, as film mixes say.
                P::Lfe => &[&[(P::Lfe, 1.0)]],
                _ => &[],
            };
            let place = places
                .iter()
                .find(|place| place.iter().all(|(position, _)| at(*position).is_some()));
            if let Some(place) = place {
                for (position, level) in place.iter() {
                    let output = at(*position).expect("just found");
                    mix.to[output].push((input, *level));
                }
            } else if to == [P::Mono] {
                mix.to[0].push((input, 1.0 / from.len() as f32));
            } else if !matches!(position, P::Lfe) && !to.is_empty() {
                // A channel with no place in a room goes to the speakers in turn.
                mix.to[input % to.len().min(2)].push((input, 1.0));
            }
        }
        // Speakers that share a channel's place are not driven past what one can play.
        let loudest = mix
            .to
            .iter()
            .map(|inputs| inputs.iter().map(|(_, level)| level).sum::<f32>())
            .fold(1.0, f32::max);
        for (_, level) in mix.to.iter_mut().flatten() {
            *level /= loudest;
        }
        mix
    }

    /// Mixes whole frames of `input`, each channel at its `gains` (1 where there is none).
    pub fn run(&self, input: &[f32], gains: &[f32], output: &mut Vec<f32>) {
        for frame in input.chunks_exact(self.from) {
            for inputs in &self.to {
                output.push(
                    inputs
                        .iter()
                        .map(|(channel, level)| {
                            frame[*channel] * level * gains.get(*channel).copied().unwrap_or(1.0)
                        })
                        .sum(),
                );
            }
        }
    }
}

/// How many input frames each output frame is made of, at an equal or higher output rate.
const TAPS: usize = 32;

/// The most positions between two input frames the filter is worked out for.
const MAX_PHASES: u32 = 512;

/// Changes the rate of interleaved sound, a piece at a time, with a windowed sinc filter.
pub struct Resampler {
    channels: usize,
    from: u32,
    to: u32,
    taps: usize,
    phases: u32,
    /// `phases` filters of `taps` levels.
    filter: Vec<f32>,
    /// The input frames an output frame still needs.
    history: Vec<f32>,
    /// Where the next output frame is, in `1 / to` input frames after the first in `history`.
    at: u64,
}

impl Resampler {
    pub fn new(channels: usize, from: u32, to: u32) -> Resampler {
        fn gcd(a: u32, b: u32) -> u32 {
            if b == 0 {
                a
            } else {
                gcd(b, a % b)
            }
        }
        let common = gcd(from, to).max(1);
        let (from, to) = (from / common, to / common);
        // Towards a lower rate the filter also takes out what that rate cannot carry.
        let cut = (f64::from(to) / f64::from(from)).min(1.0);
        let taps = if from == to {
            1
        } else {
            ((TAPS as f64 / cut).ceil() as usize).next_multiple_of(2)
        };
        let phases = to.min(MAX_PHASES);
        let mut filter = Vec::new();
        if from != to {
            filter.reserve(phases as usize * taps);
            for phase in 0..phases {
                let offset = f64::from(phase) / f64::from(phases);
                let start = filter.len();
                for tap in 0..taps {
                    let x = tap as f64 - (taps / 2 - 1) as f64 - offset;
                    let angle = std::f64::consts::PI * x;
                    let sinc = if x == 0.0 {
                        cut
                    } else {
                        (angle * cut).sin() / angle
                    };
                    let turn = 2.0 * angle / taps as f64;
                    let window = if x.abs() * 2.0 > taps as f64 {
                        0.0
                    } else {
                        0.42 + 0.5 * turn.cos() + 0.08 * (2.0 * turn).cos()
                    };
                    filter.push((sinc * window) as f32);
                }
                // A steady level stays exactly as it is.
                let sum: f32 = filter[start..].iter().sum();
                filter[start..].iter_mut().for_each(|level| *level /= sum);
            }
        }
        Resampler {
            channels,
            from,
            to,
            taps,
            phases,
            filter,
            history: vec![0.0; (taps / 2).saturating_sub(1) * channels],
            at: 0,
        }
    }

    /// The input frames that give at least `frames` more output frames.
    pub fn input_for(&self, frames: usize) -> usize {
        if frames == 0 {
            return 0;
        }
        let last = self.at + (frames as u64 - 1) * u64::from(self.from);
        let needed = (last / u64::from(self.to)) as usize + self.taps;
        needed.saturating_sub(self.history.len() / self.channels)
    }

    /// Takes whole frames of `input` and adds what they give to `output`.
    pub fn run(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if self.from == self.to {
            output.extend_from_slice(input);
            return;
        }
        self.history.extend_from_slice(input);
        let frames = self.history.len() / self.channels;
        let to = u64::from(self.to);
        loop {
            let first = (self.at / to) as usize;
            if first + self.taps > frames {
                break;
            }
            let phase = (self.at % to * u64::from(self.phases) / to) as usize;
            let levels = &self.filter[phase * self.taps..][..self.taps];
            for channel in 0..self.channels {
                let inputs = self.history[first * self.channels + channel..]
                    .iter()
                    .step_by(self.channels);
                output.push(inputs.zip(levels).map(|(a, b)| a * b).sum());
            }
            self.at += u64::from(self.from);
        }
        let done = ((self.at / to) as usize).min(frames);
        self.history.drain(..done * self.channels);
        self.at -= done as u64 * to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChannelPosition as P;

    #[test]
    fn lfr5_every_sample_format_is_read_and_written() {
        let levels = [0.0f32, 0.5, -0.5, -1.0];
        for format in [
            SampleFormat::U8,
            SampleFormat::Alaw,
            SampleFormat::Ulaw,
            SampleFormat::S16Le,
            SampleFormat::S16Be,
            SampleFormat::Float32Le,
            SampleFormat::Float32Be,
            SampleFormat::S32Le,
            SampleFormat::S32Be,
            SampleFormat::S24Le,
            SampleFormat::S24Be,
            SampleFormat::S24In32Le,
            SampleFormat::S24In32Be,
        ] {
            let spec = SampleSpec {
                format,
                channels: 1,
                sample_rate: 48_000,
            };
            let mut bytes = Vec::new();
            encode(format, &levels, &mut bytes);
            assert_eq!(bytes.len(), frame_bytes(&spec).unwrap() * levels.len());
            let mut read = Vec::new();
            decode(format, &bytes, &mut read);
            for (level, read) in levels.iter().zip(&read) {
                assert!((level - read).abs() < 0.03, "{format:?}: {level} {read}");
            }
            let mut quiet = Vec::new();
            decode(
                format,
                &vec![silence(format); frame_bytes(&spec).unwrap()],
                &mut quiet,
            );
            assert!(quiet[0].abs() < 0.001, "{format:?}: {}", quiet[0]);
        }
    }

    #[test]
    fn lfr5_an_apps_channels_play_on_the_hosts_speakers() {
        let mixed = |from: &[P], mask: u32, input: &[f32]| {
            let mut output = Vec::new();
            Mix::new(from, &positions(mask)).run(input, &[], &mut output);
            output
        };
        assert_eq!(mixed(&[P::Mono], 0x3, &[0.5]), [0.5, 0.5]);
        assert_eq!(
            mixed(&[P::FrontLeft, P::FrontRight], 0x3f, &[0.1, 0.2]),
            [0.1, 0.2, 0.0, 0.0, 0.0, 0.0]
        );
        // 5.1 on two speakers is never louder than they go.
        let all = positions(0x3f);
        let down = mixed(&all, 0x3, &[1.0; 6]);
        assert!((down[0] - 1.0).abs() < 1e-6 && (down[1] - 1.0).abs() < 1e-6);
        // Rear speakers play on the sides where the room has those.
        let sides = Mix::new(&[P::RearLeft], &[P::FrontLeft, P::FrontRight, P::SideLeft]);
        assert_eq!(sides.to[2], [(0, 1.0)]);
    }

    #[test]
    fn lfr5_another_rate_keeps_its_length_and_its_level() {
        for rate in [8_000, 44_100, 96_000, 192_000] {
            let mut resampler = Resampler::new(2, rate, HOST_RATE);
            let mut output = Vec::new();
            for _ in 0..100 {
                resampler.run(&vec![0.5; rate as usize / 100 * 2], &mut output);
            }
            let frames = output.len() / 2;
            assert!(frames.abs_diff(48_000) < 200, "{rate}: {frames}");
            assert!(output[2_000..].iter().all(|s| (s - 0.5).abs() < 1e-3));
        }
    }

    #[test]
    fn lfr5_the_frames_asked_for_give_the_frames_wanted() {
        for rate in [44_100, 48_000, 96_000] {
            let mut resampler = Resampler::new(1, rate, HOST_RATE);
            for _ in 0..20 {
                let mut output = Vec::new();
                let input = vec![0.0; resampler.input_for(480)];
                resampler.run(&input, &mut output);
                assert!(output.len().abs_diff(480) <= 1, "{rate}: {}", output.len());
            }
        }
    }

    #[test]
    fn lfr5_a_tone_past_the_hosts_rate_is_taken_out() {
        let mut resampler = Resampler::new(1, 192_000, HOST_RATE);
        let tone: Vec<f32> = (0..19_200)
            .map(|i| (i as f32 * std::f32::consts::TAU * 40_000.0 / 192_000.0).sin())
            .collect();
        let mut output = Vec::new();
        resampler.run(&tone, &mut output);
        assert!(output[200..].iter().all(|sample| sample.abs() < 0.01));
    }
}
