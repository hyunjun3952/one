use super::*;
use anyhow::anyhow;

/// Whether the encoder takes a private option of this name. One it does not know is dropped in silence, so
/// the setting would do nothing.
fn takes_option(v: &mut encoder::video::Video, name: &str) -> bool {
    let Ok(key) = std::ffi::CString::new(name) else {
        return false;
    };
    // SAFETY: the context is ours and `av_opt_find` only reads the option tables it and its children carry.
    // It is given no out parameter and the search needs no unit or class filter.
    unsafe {
        !ff::ffi::av_opt_find(
            v.as_mut_ptr().cast(),
            key.as_ptr(),
            std::ptr::null(),
            0,
            ff::ffi::AV_OPT_SEARCH_CHILDREN,
        )
        .is_null()
    }
}

#[test]
fn the_first_encoder_that_starts_is_used_and_those_passed_over_are_said() {
    let names = ["a", "b", "c"];
    let opened = first_that_opens(&names, |n| if n == "a" { Err(anyhow!("no card")) } else { Ok(n) }).unwrap();
    assert_eq!((opened.encoder, opened.name), ("b", "b"));
    let passed = opened.earlier_failures.unwrap();
    assert!(passed.contains("a") && passed.contains("no card"), "{passed}");
    let opened = first_that_opens(&names, Ok).unwrap();
    assert_eq!(opened.name, "a");
    assert!(opened.earlier_failures.is_none());
    let e = first_that_opens(&names, |_| Err::<(), _>(anyhow!("gone")))
        .err()
        .unwrap();
    let said = format!("{e:#}");
    assert!(["a", "b", "c", "gone"].iter().all(|w| said.contains(w)), "{said}");
}

#[test]
fn h264_and_hevc_try_each_card_and_h264_ends_on_the_processor() {
    crate::init().unwrap();
    for codec in [Codec::H264, Codec::Hevc] {
        let list = encoders(codec);
        let cards = match codec {
            Codec::H264 => {
                let (cards, cpu) = list.split_at(list.len() - 2);
                assert!(cpu.iter().all(|n| on_processor(n)));
                cards
            }
            _ => list,
        };
        assert!(cards.iter().all(|n| !on_processor(n)), "{codec:?}: {cards:?}");
        assert!(cards[0].ends_with("_nvenc"), "{codec:?}: {cards:?}");
        for vendor in ["_amf", "_qsv", "_mf"] {
            assert!(cards.iter().any(|n| n.ends_with(vendor)), "{codec:?} has no {vendor}");
        }
        // Media Foundation is Windows' own: elsewhere those names just do not start.
        for name in list.iter().filter(|n| cfg!(windows) || !n.contains("_mf")) {
            assert!(
                ff::encoder::find_by_name(codec_name(name)).is_some(),
                "{name} is not in this FFmpeg build"
            );
        }
    }
}

#[test]
fn only_an_export_that_fell_to_the_processor_gets_a_note() {
    let passed = Some("h264_nvenc: no card".to_string());
    assert_eq!(processor_note("libopenh264", passed.clone()), passed);
    assert_eq!(processor_note("h264_amf", passed), None);
    assert_eq!(processor_note("libopenh264", None), None);
}

#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn the_encoder_of_each_format_on_this_pc() {
    crate::init().unwrap();
    // The machine the tests run on has an NVIDIA card.
    assert!(matches!(encoder_for(Codec::H264), Some("h264_nvenc" | "h264_mf")));
    assert!(matches!(encoder_for(Codec::Hevc), Some("hevc_nvenc" | "hevc_mf")));
    assert_eq!(encoder_for(Codec::Vp9), Some("libvpx-vp9"));
    assert_eq!(encoder_for(Codec::ProRes), Some(crate::prores_encoder()));
    assert_eq!(encoder_for(Codec::Wav), None);
}

/// The export window asks on every frame and must not wait for the trial encodes: a format with nothing to try is
/// known at once, and H.264 or HEVC once `encoder_for` found it, on whatever thread.
#[test]
fn what_is_known_of_an_encoder_is_asked_without_waiting() {
    crate::init().unwrap();
    assert_eq!(encoder_known(Codec::Vp9), Some(Some("libvpx-vp9")));
    assert_eq!(encoder_known(Codec::Wav), Some(None));
    let found = std::thread::spawn(|| encoder_for(Codec::H264)).join().unwrap();
    assert_eq!(encoder_known(Codec::H264), Some(found));
}

#[test]
fn the_processor_encoders_take_planar_pictures_and_the_cards_nv12() {
    assert_eq!(pixel("libopenh264"), Pixel::YUV420P);
    for name in ["h264_nvenc", "hevc_amf", "h264_qsv", "hevc_mf"] {
        assert_eq!(pixel(name), Pixel::NV12, "{name}");
    }
}

/// An encoder that fails has not finished: the file would lack all that was to come.
#[test]
fn an_encoder_that_fails_does_not_pass_for_one_that_is_done() {
    crate::init().unwrap();
    // One that was never opened gives an error that is neither "send more" nor "that was the last".
    let mut encoder = codec::context::Context::new().encoder();
    let failed = drain(&mut encoder, |_| Ok(())).unwrap_err();
    assert!(format!("{failed:#}").contains("the encoder failed"), "{failed:#}");
}

/// The card may only have been busy, with a recorder on all its sessions: that must not hold for the whole run.
#[test]
fn an_encoder_that_was_not_found_is_looked_for_again_and_a_found_one_is_not() {
    let slot = Search::default();
    assert_eq!(look_for(&slot, || None), None);
    assert_eq!(*slot.lock().unwrap(), Some(None), "known to be none for now");
    assert_eq!(look_for(&slot, || Some("hevc_nvenc")), Some("hevc_nvenc"));
    assert_eq!(look_for(&slot, || panic!("looked again")), Some("hevc_nvenc"));
}

#[test]
fn a_search_that_found_nothing_does_not_undo_one_that_overlapped_it() {
    let slot = Search::default();
    let late = look_for(&slot, || {
        look_for(&slot, || Some("hevc_nvenc"));
        None
    });
    assert_eq!(late, Some("hevc_nvenc"));
    assert_eq!(*slot.lock().unwrap(), Some(Some("hevc_nvenc")));
}

/// An encoder that dies with half a file written: the next one in the list writes it over. Every encoder is
/// worth a try, not only those on the processor, and a cancel or a full disk is nobody's fault but its own.
#[test]
fn an_encoder_that_dies_midway_is_retried_with_the_next_one() {
    let names = ["h264_nvenc", "h264_amf", "libopenh264"];
    let dies = || crate::export::hardware_failure(true, anyhow!("card gone").context(EncoderFailed));
    let mut tries: Vec<Vec<&str>> = Vec::new();
    let note = retry_next(&names, |left, used| {
        tries.push(left.to_vec());
        *used = Some(left[0]);
        if tries.len() < 3 { Err(dies()) } else { Ok(()) }
    })
    .unwrap()
    .unwrap();
    assert_eq!(
        tries,
        [
            vec!["h264_nvenc", "h264_amf", "libopenh264"],
            vec!["h264_amf", "libopenh264"],
            vec!["libopenh264"],
        ]
    );
    assert!(note.contains("h264_nvenc") && note.contains("h264_amf"), "{note}");

    // The last one fails too: every reason, and no further try.
    let mut count = 0;
    let failed = retry_next(&names, |left, used| {
        count += 1;
        *used = Some(left[0]);
        Err(dies())
    })
    .unwrap_err();
    let said = format!("{failed:#}");
    assert!(said.contains("card gone"), "{said}");
    assert_eq!(count, names.len());

    // Not the encoder's own fault, or no encoder had started: tried once.
    for error in [|| anyhow!(crate::export::CANCELLED), || anyhow!("disk full")] {
        let mut count = 0;
        let result = retry_next(&names, |left, used| {
            count += 1;
            *used = Some(left[0]);
            Err(error())
        });
        assert!(result.is_err());
        assert_eq!(count, 1);
    }
}

/// Every option we set by name has to be one its encoder takes: a name it does not know is dropped without a
/// word, so the setting silently does nothing.
#[test]
fn every_private_option_we_set_is_one_its_encoder_takes() {
    crate::init().unwrap();
    let mut checked = 0;
    for codec in [
        crate::Codec::H264,
        crate::Codec::Hevc,
        crate::Codec::ProRes,
        crate::Codec::Vp9,
        crate::Codec::Gif,
    ] {
        for &name in encoders(codec) {
            if ff::encoder::find_by_name(codec_name(name)).is_none() {
                continue;
            }
            for use_for in [EncoderUse::Export, EncoderUse::Proxy] {
                let rate = ff::Rational(30, 1);
                let (mut v, _) = unopened(name, (320, 240), rate.invert(), rate).unwrap();
                let options = tune(name, &mut v, use_for);
                for (key, _) in options.iter() {
                    assert!(takes_option(&mut v, key), "{name} takes no {key}");
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 0, "no encoder of this build was tuned");
}

/// A release build has no console, so every encoder tried, what it said and the one that worked go to a file.
#[test]
fn what_the_encoders_said_is_written_to_the_log() {
    crate::init().unwrap();
    let dir = std::env::temp_dir().join(format!("one-encoder-log-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("encoders.log");
    crate::log_to(Some(path.clone()));
    let rate = ff::Rational(30, 1);
    let opened = first_that_opens(&["not_an_encoder", "libopenh264"], |name| {
        encodes(name, (320, 240), rate)
    });
    crate::log_to(None);
    assert_eq!(opened.unwrap().name, "libopenh264");
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("not_an_encoder did not start"), "{written}");
    assert!(written.contains("libopenh264 started"), "{written}");
    // Nothing more is written once it is turned off.
    let _ = first_that_opens(&["not_an_encoder"], |name| encodes(name, (320, 240), rate));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
    std::fs::remove_dir_all(dir).unwrap();
}
