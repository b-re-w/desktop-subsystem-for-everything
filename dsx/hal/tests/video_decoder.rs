//! The copy of a decoded picture out of the decoder's padded surface.

#[cfg(windows)]
use dsx_hal::video::host::{free_unused_libraries, PictureRegion, UNLOAD_CALLS};
use dsx_hal::video::{parse_probe, probe_line, Codec, PacketTimes, MAX_PENDING};
use dsx_hal::video_layout::picture_from_planes;

#[cfg(windows)]
#[path = "made/h264.rs"]
mod h264;

/// No memory for decoded pictures: these tests read the pictures the decoder hands back.
#[cfg(windows)]
fn no_picture_region() -> PictureRegion {
    Box::new(|| Err("no memory is shared for pictures in this test".into()))
}

#[test]
fn nfr1_the_video_probe_report_round_trips_the_formats_the_gpu_decodes() {
    let text = [
        probe_line(Codec::H264, &Ok(())),
        probe_line(Codec::Hevc, &Err("no decoder\nhere".into())),
        probe_line(Codec::Av1, &Ok(())),
        "garbage".to_string(),
    ]
    .join("\n");
    assert_eq!(parse_probe(&text), vec![Codec::H264, Codec::Av1]);
    assert_eq!(probe_line(Codec::Hevc, &Err("a\nb".into())), "no HEVC: a b");
}

/// A 4x2 visible picture in a surface of pitch 8 and 4 rows: luma rows are 10, 11 (then
/// padding rows), chroma row 20 starts after 4 rows.
fn surface() -> Vec<u8> {
    let pitch = 8;
    let mut data = vec![0xee; pitch * (4 + 2)];
    data[..4].copy_from_slice(&[10, 10, 10, 10]);
    data[8..12].copy_from_slice(&[11, 11, 11, 11]);
    data[32..36].copy_from_slice(&[20, 21, 20, 21]);
    data
}

#[test]
fn pr4_a_picture_is_its_visible_rows_of_both_planes() {
    let picture = picture_from_planes(5, &surface(), 8, 4, 4, 2).expect("a picture");
    assert_eq!(picture.id, 5);
    assert_eq!((picture.width, picture.height, picture.stride), (4, 2, 4));
    assert_eq!(
        picture.nv12,
        vec![10, 10, 10, 10, 11, 11, 11, 11, 20, 21, 20, 21]
    );
}

#[test]
fn pr4_an_odd_width_keeps_whole_chroma_pairs() {
    let picture = picture_from_planes(1, &surface(), 8, 4, 3, 2).expect("a picture");
    assert_eq!(picture.stride, 4);
    assert_eq!(picture.nv12.len(), 4 * 3);
}

#[test]
fn pr4_a_surface_too_short_for_its_size_gives_no_picture() {
    assert!(picture_from_planes(1, &[0; 10], 8, 4, 4, 2).is_none());
    assert!(picture_from_planes(1, &surface(), 2, 4, 4, 2).is_none());
    assert!(picture_from_planes(1, &surface(), 8, 1, 4, 2).is_none());
}

#[cfg(windows)]
#[test]
#[ignore = "needs a GPU that decodes video, which CI's computers have not"]
fn nfr2_the_decoders_let_their_device_go_with_the_last_of_them() {
    use std::sync::{Arc, Mutex};

    use dsx_hal::video::host::MediaFoundationDecoders;
    use dsx_hal::video::VideoDecoders;

    let said = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&said);
    let decoders = MediaFoundationDecoders::lazy(
        Box::new(move |line: &str| heard.lock().unwrap().push(line.to_owned())),
        Box::new(|| ()),
        no_picture_region(),
    );
    let gone = || {
        let said = said.lock().unwrap();
        let gone = said.iter().filter(|line| line.contains("were let go"));
        gone.count()
    };
    let open = || {
        let decoder = decoders.open(Codec::H264, 1280, 720);
        decoder.expect("a GPU that decodes H.264")
    };
    let (first, second) = (open(), open());
    drop(first);
    // One decoder still open: what they share stays.
    decoders.all_closed();
    assert_eq!(gone(), 0);
    drop(second);
    decoders.all_closed();
    assert_eq!(gone(), 1);
    // Nothing opened since: nothing more to let go.
    decoders.all_closed();
    assert_eq!(gone(), 1);
    // A decoder opened after that makes a new device, and lets it go in turn.
    drop(open());
    decoders.all_closed();
    assert_eq!(gone(), 2);
}

#[cfg(windows)]
#[test]
fn nfr3_the_decoder_libraries_go_with_back_to_back_calls_and_no_wait() {
    let started = std::time::Instant::now();
    let mut calls = 0;
    free_unused_libraries(|| calls += 1);
    // One call makes a library a candidate, the next frees it; no timer between them.
    assert_eq!(calls, UNLOAD_CALLS);
    assert_eq!(UNLOAD_CALLS, 2);
    assert!(started.elapsed() < std::time::Duration::from_millis(100));
}

/// Gives the host's decoder all of `stream`, and gives how many pictures were out after each packet of one, before the
/// decoder was asked for the rest. All of them come, in order, and are grey.
#[cfg(windows)]
fn out_after_each(stream: &h264::Stream) -> Vec<usize> {
    use dsx_hal::video::host::MediaFoundationDecoders;
    use dsx_hal::video::{Packet, VideoDecoders};

    let decoders =
        MediaFoundationDecoders::lazy(Box::new(|_: &str| {}), Box::new(|| {}), no_picture_region());
    let mut decoder = decoders
        .open(Codec::H264, 320, 240)
        .expect("a GPU that decodes H.264");
    let (config, frames) = stream.packets();
    let count = frames.len() as u64;
    let mut id = 0;
    let mut give = |data: Vec<u8>, codec_config: bool, timestamp_us: i64| {
        let packet = Packet {
            id,
            data: data.into(),
            codec_config,
            timestamp_us,
        };
        id += 1;
        decoder.decode(packet).expect("the decoder takes it")
    };
    let first = config.len() as u64;
    for data in config {
        assert!(
            give(data, true, 0).is_empty(),
            "parameter sets are no picture"
        );
    }
    let (mut pictures, mut out) = (Vec::new(), Vec::new());
    for (n, data) in frames.into_iter().enumerate() {
        pictures.extend(give(data, false, n as i64 * 33_333));
        out.push(pictures.len());
    }
    pictures.extend(decoder.drain().expect("the decoder drains"));
    let ids: Vec<u64> = pictures.iter().map(|p| p.id).collect();
    let expected: Vec<u64> = (first..first + count).collect();
    assert_eq!(
        ids, expected,
        "each packet gives its picture once, in order"
    );
    for picture in &pictures {
        assert_eq!((picture.width, picture.height), (320, 240));
        let luma = picture.nv12[0];
        let chroma = picture.nv12[(picture.stride * picture.height) as usize];
        assert!(
            (120..=136).contains(&luma) && (120..=136).contains(&chroma),
            "picture {} is grey (luma {luma}, chroma {chroma})",
            picture.id
        );
    }
    out
}

/// This is what the decoder's low latency is for: without it, it holds these as any others.
#[cfg(windows)]
#[test]
#[ignore = "needs a GPU that decodes video, which CI's computers have not"]
fn pr4_an_h264_stream_that_says_it_reorders_nothing_gives_each_picture_at_once() {
    let grey = h264::Stream::grey(10);
    let says = h264::Stream {
        restriction: Some((0, 1)),
        ..grey.clone()
    };
    let by_its_kind = h264::Stream {
        pic_order_cnt_type: 2,
        ..grey
    };
    for stream in [says, by_its_kind] {
        let each: Vec<usize> = (1..=10).collect();
        assert_eq!(out_after_each(&stream), each, "{stream:?}");
    }
}

/// Nothing in it says that no picture is to be shown before those that came, so the decoder may wait for one until its
/// buffer is full. The guest's codec lets in more than that ([`Codec::most_held`]).
#[cfg(windows)]
#[test]
#[ignore = "needs a GPU that decodes video, which CI's computers have not"]
fn pr4_an_h264_stream_that_says_nothing_of_its_order_is_held_by_no_more_than_its_buffer() {
    use dsx_hal::video::PICTURE_BUFFER;

    let out = out_after_each(&h264::Stream::grey(3 * PICTURE_BUFFER as u32));
    for (n, out) in out.into_iter().enumerate() {
        let held = n + 1 - out;
        assert!(
            held <= PICTURE_BUFFER,
            "{held} are held after {} packets",
            n + 1
        );
    }
}

#[test]
fn pr4_the_guest_lets_in_as_many_packets_as_a_decoder_may_hold() {
    let header = include_str!("../include/dsx_video_held.h");
    for (codec, name) in [
        (Codec::H264, "H264"),
        (Codec::Hevc, "Hevc"),
        (Codec::Vp9, "Vp9"),
        (Codec::Av1, "Av1"),
    ] {
        let line = format!("kMostHeld{name} = {};", codec.most_held());
        assert!(header.contains(&line), "{line}");
    }
}

#[test]
fn pr4_a_packet_goes_to_the_decoder_with_its_presentation_time() {
    let mut times = PacketTimes::default();
    // In the order they are decoded: the last of them is presented between the others.
    assert_eq!(times.add(7, 0), 0);
    assert_eq!(times.add(8, 66_666), 666_660);
    assert_eq!(times.add(9, 33_333), 333_330);
    assert_eq!(times.take(0), Some(7));
    assert_eq!(times.take(333_330), Some(9));
    assert_eq!(times.take(666_660), Some(8));
    assert_eq!(times.take(666_660), None, "a packet gives one picture");
}

#[test]
fn pr4_packets_with_the_same_presentation_time_are_told_apart() {
    let mut times = PacketTimes::default();
    let given: Vec<i64> = (0..30).map(|id| times.add(id, 0)).collect();
    for (id, time) in given.into_iter().enumerate() {
        assert_eq!(times.take(time), Some(id as u64));
    }
    // Times at the ends of what an app can give stay apart too.
    for edge in [i64::MIN, i64::MAX] {
        let (a, b) = (times.add(100, edge), times.add(101, edge));
        assert_eq!((times.take(a), times.take(b)), (Some(100), Some(101)));
    }
}

#[test]
fn pr4_packets_that_gave_no_picture_do_not_pile_up() {
    let mut times = PacketTimes::default();
    let first = times.add(0, 0);
    for id in 1..=MAX_PENDING as u64 {
        times.add(id, id as i64 * 33_333);
    }
    assert_eq!(times.take(first), None, "the oldest made room");
    times.clear();
    assert_eq!(times.take(333_330), None, "a flush forgets them");
}

/// The access units of an HEVC stream that starts each with an access unit delimiter.
#[cfg(windows)]
fn hevc_access_units(stream: &[u8]) -> Vec<Vec<u8>> {
    const DELIMITER: u8 = 35;
    let starts: Vec<usize> = (0..stream.len().saturating_sub(4))
        .filter(|&at| stream[at..].starts_with(&[0, 0, 0, 1]) && stream[at + 4] >> 1 == DELIMITER)
        .collect();
    starts
        .iter()
        .enumerate()
        .map(|(n, &at)| stream[at..starts.get(n + 1).copied().unwrap_or(stream.len())].to_vec())
        .collect()
}

/// 24 grey pictures of 320x240, each 8 lighter than the one shown before it (from 32), with 4
/// B pictures between two others, so they are decoded in another order than they are shown.
#[cfg(windows)]
const B_FRAMES: &[u8] = include_bytes!("data/hevc_b_frames.hevc");

/// When each packet of [`B_FRAMES`] is shown, in pictures from the start.
#[cfg(windows)]
const B_FRAMES_SHOWN: [u64; 24] = [
    0, 5, 3, 1, 2, 4, 10, 8, 6, 7, 9, 15, 13, 11, 12, 14, 20, 18, 16, 17, 19, 23, 22, 21,
];

#[cfg(windows)]
#[test]
#[ignore = "needs a GPU that decodes video, which CI's computers have not"]
fn pr4_an_hevc_stream_with_b_frames_gives_each_packet_its_own_picture() {
    use dsx_hal::video::host::MediaFoundationDecoders;
    use dsx_hal::video::{Packet, VideoDecoders};

    let decoders =
        MediaFoundationDecoders::lazy(Box::new(|_: &str| {}), Box::new(|| {}), no_picture_region());
    let mut decoder = decoders
        .open(Codec::Hevc, 320, 240)
        .expect("a GPU that decodes HEVC");
    let packets = hevc_access_units(B_FRAMES);
    assert_eq!(packets.len(), B_FRAMES_SHOWN.len());
    // Twice, with a flush between: a seek back to the start gives the same times again.
    for round in 0..2u64 {
        let first = round * 100;
        let mut pictures = Vec::new();
        for (n, data) in packets.iter().enumerate() {
            pictures.extend(
                decoder
                    .decode(Packet {
                        id: first + n as u64,
                        data: data.clone().into(),
                        codec_config: false,
                        timestamp_us: B_FRAMES_SHOWN[n] as i64 * 33_333,
                    })
                    .expect("the decoder takes each picture"),
            );
        }
        pictures.extend(decoder.drain().expect("the decoder drains"));
        decoder.flush();
        let shown: Vec<u64> = pictures
            .iter()
            .map(|picture| B_FRAMES_SHOWN[(picture.id - first) as usize])
            .collect();
        assert_eq!(shown, (0..24).collect::<Vec<u64>>(), "in order, none lost");
        for (picture, shown) in pictures.iter().zip(shown) {
            let luma = i64::from(picture.nv12[0]);
            assert!(
                (luma - (32 + 8 * shown as i64)).abs() <= 3,
                "the picture shown at {shown} is another one (luma {luma})"
            );
        }
    }
}
