use super::*;
use anyhow::anyhow;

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
