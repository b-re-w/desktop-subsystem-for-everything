//! How many pictures Windows' H.264 decoder holds before it gives the first, by how low latency was asked of it and by
//! what the stream says of itself. It judges nothing: it is run by hand where a decoder holds more than it should, and
//! its lines are read.
//!
//! `cargo test -p dsx-hal --lib -- --ignored --nocapture --test-threads 1 pr4_what_the_h264_decoder_holds`

use super::*;
use windows::core::PWSTR;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVDecNumWorkerThreads, IMFAttributes, MFT_FRIENDLY_NAME_Attribute,
    MFVideoInterlace_MixedInterlaceOrProgressive, MF_MT_FRAME_RATE, MF_MT_INTERLACE_MODE,
};

#[path = "tests/made/h264.rs"]
mod h264;

use h264::Stream;

/// Where in the opening of a decoder something is done.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Never,
    First,
    BeforeInput,
    AfterInput,
    AfterOutput,
    AfterBegin,
}

/// How a decoder is opened.
#[derive(Clone, Copy)]
struct Way {
    /// When low latency is asked for as an attribute, and by the codec's API with each type.
    attribute: When,
    number: When,
    truth: When,
    /// Whether the pictures it could not decode right are asked away too, as every stream does.
    drops: bool,
    gpu: bool,
    begins: bool,
    /// The parameter sets come with the first picture, and not by themselves.
    joined: bool,
    /// The input type says a rate and how the pictures are woven, as its documentation asks for.
    all_of_type: bool,
    /// Each sample says how long it is shown.
    durations: bool,
    one_thread: bool,
}

/// As every stream's decoder is opened now.
const NOW: Way = Way {
    attribute: When::BeforeInput,
    number: When::BeforeInput,
    truth: When::Never,
    drops: true,
    gpu: true,
    begins: true,
    joined: false,
    all_of_type: false,
    durations: false,
    one_thread: false,
};

const NOT_ASKED: Way = Way {
    attribute: When::Never,
    number: When::Never,
    ..NOW
};

/// Asks for low latency as `way` does at this moment.
fn ask(decoder: &IMFTransform, way: &Way, now: When, said: &mut String) {
    let low = &CODECAPI_AVLowLatencyMode;
    let mut say = |how: &str, done: windows::core::Result<()>| {
        said.push_str(&match done {
            Ok(()) => format!(" {how} taken"),
            Err(why) => format!(" {how} refused ({:#x})", why.code().0),
        });
    };
    // SAFETY: plain Media Foundation calls with values that hold nothing to free.
    unsafe {
        if way.attribute == now {
            let done = decoder.GetAttributes();
            say("UINT32", done.and_then(|all| all.SetUINT32(low, 1)));
        }
        for (when, how, kind) in [
            (way.number, "VT_UI4", VT_UI4),
            (way.truth, "VT_BOOL", VT_BOOL),
        ] {
            if when == now {
                let api = decoder.cast::<ICodecAPI>();
                say(
                    how,
                    api.and_then(|api| api.SetValue(low, &variant_on(kind))),
                );
            }
        }
    }
}

/// Takes what the decoder has ready: the time of each picture.
fn ready(decoder: &IMFTransform) -> Result<Vec<i64>, String> {
    let mut times = Vec::new();
    loop {
        // SAFETY: plain Media Foundation calls, and one output buffer for the one stream, whose references are taken out
        // of it once.
        unsafe {
            let info = decoder
                .GetOutputStreamInfo(0)
                .map_err(|why| why.to_string())?;
            let own = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
            let sample = match own {
                true => None,
                false => {
                    let sample = MFCreateSample().map_err(|why| why.to_string())?;
                    let buffer = MFCreateMemoryBuffer(info.cbSize.max(1));
                    let buffer = buffer.map_err(|why| why.to_string())?;
                    sample.AddBuffer(&buffer).map_err(|why| why.to_string())?;
                    Some(sample)
                }
            };
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: std::mem::ManuallyDrop::new(sample),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            }];
            let mut status = 0;
            let done = decoder.ProcessOutput(0, &mut buffers, &mut status);
            let sample = std::mem::ManuallyDrop::take(&mut buffers[0].pSample);
            drop(std::mem::ManuallyDrop::take(&mut buffers[0].pEvents));
            match done {
                Ok(()) => {
                    let sample = sample.ok_or("an output without a sample")?;
                    times.push(sample.GetSampleTime().map_err(|why| why.to_string())?);
                }
                Err(why) if why.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(times),
                Err(why) if why.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    choose_output(decoder)?;
                }
                Err(why) => return Err(format!("ProcessOutput: {why}")),
            }
        }
    }
}

/// How long a picture is shown, in Media Foundation's unit.
const TIME: i64 = 333_330;

fn give(decoder: &IMFTransform, data: &[u8], time: i64, way: &Way) -> Result<(), String> {
    // SAFETY: a new sample and buffer, written within their length.
    unsafe {
        let sample = MFCreateSample().map_err(|why| why.to_string())?;
        let buffer = MFCreateMemoryBuffer(data.len() as u32).map_err(|why| why.to_string())?;
        let mut into = std::ptr::null_mut();
        let locked = buffer.Lock(&mut into, None, None);
        locked.map_err(|why| why.to_string())?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), into, data.len());
        let _ = buffer.Unlock();
        let length = buffer.SetCurrentLength(data.len() as u32);
        length.map_err(|why| why.to_string())?;
        sample.AddBuffer(&buffer).map_err(|why| why.to_string())?;
        sample.SetSampleTime(time).map_err(|why| why.to_string())?;
        if way.durations {
            sample
                .SetSampleDuration(TIME)
                .map_err(|why| why.to_string())?;
        }
        let taken = decoder.ProcessInput(0, &sample, 0);
        taken.map_err(|why| format!("ProcessInput: {why}"))
    }
}

/// One line: what came after which packet, and in which order.
fn held(platform: &Platform, way: &Way, stream: &Stream) -> Result<String, String> {
    let decoder = transform(Codec::H264)?;
    let mut said = String::new();
    ask(&decoder, way, When::First, &mut said);
    // SAFETY: plain Media Foundation calls. The platform outlives the decoder.
    unsafe {
        if way.gpu {
            let manager = platform.manager().as_raw() as usize;
            let done = decoder.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager);
            done.map_err(|why| format!("the GPU: {why}"))?;
        }
        if way.one_thread {
            let done = decoder.GetAttributes();
            let done = done.and_then(|all| all.SetUINT32(&CODECAPI_AVDecNumWorkerThreads, 1));
            done.map_err(|why| format!("one thread: {why}"))?;
        }
    }
    if way.drops {
        turn_on(&decoder, &CODECAPI_AVDecVideoDropPicWithMissingRef);
    }
    ask(&decoder, way, When::BeforeInput, &mut said);
    let input = video_type(&MFVideoFormat_H264, 320, 240)?;
    // SAFETY: plain Media Foundation calls.
    unsafe {
        if way.all_of_type {
            let woven = MFVideoInterlace_MixedInterlaceOrProgressive.0 as u32;
            let done = input.SetUINT32(&MF_MT_INTERLACE_MODE, woven);
            let done = done.and_then(|()| input.SetUINT64(&MF_MT_FRAME_RATE, (30 << 32) | 1));
            done.map_err(|why| why.to_string())?;
        }
        let taken = decoder.SetInputType(0, &input, 0);
        taken.map_err(|why| format!("SetInputType: {why}"))?;
    }
    ask(&decoder, way, When::AfterInput, &mut said);
    choose_output(&decoder)?;
    ask(&decoder, way, When::AfterOutput, &mut said);
    if way.begins {
        // SAFETY: as above.
        unsafe {
            let _ = decoder.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = decoder.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
        }
    }
    ask(&decoder, way, When::AfterBegin, &mut said);
    // SAFETY: plain Media Foundation calls. What is read back holds nothing to free.
    let reads = unsafe {
        let low = &CODECAPI_AVLowLatencyMode;
        let attribute = decoder.GetAttributes().and_then(|all| all.GetUINT32(low));
        let api = decoder
            .cast::<ICodecAPI>()
            .and_then(|api| api.GetValue(low));
        let api = api.map(|value| {
            let value = &value.Anonymous.Anonymous;
            (value.vt.0, value.Anonymous.ulVal)
        });
        let word = |code: windows::core::Error| format!("{:#x}", code.code().0);
        format!("{:?}/{:?}", attribute.map_err(word), api.map_err(word))
    };

    let (config, mut frames) = stream.packets();
    if way.joined {
        frames[0] = [config.concat(), frames[0].clone()].concat();
    } else {
        for part in &config {
            give(&decoder, part, 0, way)?;
            if !ready(&decoder)?.is_empty() {
                return Err("a picture of the parameter sets".into());
            }
        }
    }
    let (mut came, mut times) = (Vec::new(), Vec::new());
    for (frame, poc) in frames.iter().zip(&stream.order) {
        give(&decoder, frame, i64::from(*poc) * TIME / 2, way)?;
        let ready = ready(&decoder)?;
        came.push(ready.len().to_string());
        times.extend(ready);
    }
    let before = times.len();
    // SAFETY: a plain Media Foundation call.
    let drained = unsafe { decoder.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0) };
    drained.map_err(|why| format!("the drain: {why}"))?;
    times.extend(ready(&decoder)?);
    let is_in_order = times.is_sorted();
    let shown: Vec<_> = times
        .iter()
        .map(|time| (time * 2 + TIME / 2) / TIME)
        .collect();
    Ok(format!(
        "{before:2} of {} before the drain, {} in all, by packet {}, {} | set:{said} | reads {reads}",
        frames.len(),
        times.len(),
        came.join(" "),
        match is_in_order {
            true => "in order".to_owned(),
            false => format!("OUT OF ORDER {shown:?}"),
        }
    ))
}

/// The decoders that Windows lists, the one that is taken first.
fn listed() {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: the pointers live for the call. Each entry is taken out once, and the array is freed.
    unsafe {
        let kinds = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
        let kind = MFT_CATEGORY_VIDEO_DECODER;
        let done = MFTEnumEx(kind, kinds, Some(&input), None, &mut activates, &mut count);
        done.expect("Windows lists its decoders");
        for at in 0..count as usize {
            if let Some(activate) = std::ptr::replace(activates.add(at), None) {
                let all: IMFAttributes = activate.cast().expect("it has attributes");
                let (mut name, mut length) = (PWSTR::null(), 0);
                let done =
                    all.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut name, &mut length);
                if done.is_ok() {
                    println!("decoder {at}: {}", name.to_string().unwrap_or_default());
                    CoTaskMemFree(Some(name.0 as *const std::ffi::c_void));
                }
            }
        }
        if !activates.is_null() {
            CoTaskMemFree(Some(activates as *const std::ffi::c_void));
        }
    }
}

#[test]
#[ignore = "run by hand on a computer with a GPU: it says what its decoder does and judges nothing"]
fn pr4_what_the_h264_decoder_holds() {
    // SAFETY: this thread's COM, which it keeps for its life.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let platform = Platform::new().expect("a GPU with video support");
    if let Some(device) = platform.device() {
        // SAFETY: plain calls on a live device.
        let name = unsafe {
            let adapter = device
                .cast::<IDXGIDevice3>()
                .and_then(|dxgi| dxgi.GetAdapter());
            adapter.and_then(|adapter| adapter.GetDesc())
        };
        let name = name.map(|about| String::from_utf16_lossy(&about.Description));
        println!("GPU: {}", name.unwrap_or_default().trim_end_matches('\0'));
    }
    listed();
    let line = |what: &str, way: &Way, stream: &Stream| {
        let said = held(&platform, way, stream).unwrap_or_else(|why| format!("failed: {why}"));
        println!("{what:44} {said}");
    };

    println!("\n== One stream that says nothing of its order, by how the decoder was opened");
    let grey = Stream::grey(10);
    let only = |attribute, number, truth| Way {
        attribute,
        number,
        truth,
        ..NOW
    };
    let (no, before) = (When::Never, When::BeforeInput);
    for (what, way) in [
        ("as now", NOW),
        ("not asked", NOT_ASKED),
        ("the attribute alone", only(before, no, no)),
        ("VT_UI4 alone", only(no, before, no)),
        ("VT_BOOL alone", only(no, no, before)),
        ("both before the GPU", only(When::First, When::First, no)),
        (
            "both after the input type",
            only(When::AfterInput, When::AfterInput, no),
        ),
        (
            "both after the output type",
            only(When::AfterOutput, When::AfterOutput, no),
        ),
        (
            "both after the streaming began",
            only(When::AfterBegin, When::AfterBegin, no),
        ),
        (
            "without dropping pictures",
            Way {
                drops: false,
                ..NOW
            },
        ),
        ("without the GPU", Way { gpu: false, ..NOW }),
        (
            "without the GPU, not asked",
            Way {
                gpu: false,
                ..NOT_ASKED
            },
        ),
        (
            "without the words of the streaming",
            Way {
                begins: false,
                ..NOW
            },
        ),
        (
            "the parameter sets with the picture",
            Way {
                joined: true,
                ..NOW
            },
        ),
        (
            "all of the input type",
            Way {
                all_of_type: true,
                ..NOW
            },
        ),
        (
            "with durations",
            Way {
                durations: true,
                ..NOW
            },
        ),
        (
            "one thread",
            Way {
                one_thread: true,
                ..NOW
            },
        ),
    ] {
        line(what, &way, &grey);
    }

    println!("\n== By what the stream says of itself: asked as now, and not asked");
    // The pictures between two others are shown before the second of them.
    let mixed = vec![0, 4, 2, 8, 6, 12, 10, 16, 14, 18];
    let longer = Stream::grey(24);
    let baseline = Stream {
        profile_idc: 66,
        constraints: 0xc0,
        ..grey.clone()
    };
    for (what, stream) in [
        ("nothing", grey.clone()),
        ("nothing, 24 pictures", longer),
        (
            "nothing, a buffer of 7 (level 1.3)",
            Stream {
                level_idc: 13,
                ..grey.clone()
            },
        ),
        ("constrained Baseline", baseline),
        (
            "order type 2",
            Stream {
                pic_order_cnt_type: 2,
                ..grey.clone()
            },
        ),
        (
            "reorders 0, buffers 1",
            Stream {
                restriction: Some((0, 1)),
                ..grey.clone()
            },
        ),
        (
            "reorders 0, buffers 16",
            Stream {
                restriction: Some((0, 16)),
                ..grey.clone()
            },
        ),
        (
            "reorders 1, buffers 2",
            Stream {
                restriction: Some((1, 2)),
                ..grey.clone()
            },
        ),
        (
            "MIXED, nothing",
            Stream {
                order: mixed.clone(),
                ..grey.clone()
            },
        ),
        (
            "MIXED, reorders 1, buffers 2",
            Stream {
                order: mixed,
                restriction: Some((1, 2)),
                ..grey
            },
        ),
    ] {
        line(what, &NOW, &stream);
        line(&format!("{what} (not asked)"), &NOT_ASKED, &stream);
    }
}
