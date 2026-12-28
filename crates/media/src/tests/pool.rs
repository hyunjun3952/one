use super::*;

/// A size of its own: other tests share the pool of any they use too.
const SIZE: (u32, u32) = (102, 58);

#[test]
fn a_shared_picture_is_told_apart_and_its_memory_comes_back() {
    let mut kept = None;
    let mut first = Pool::picture(&mut kept, Pixel::NV12, SIZE).unwrap();
    first.data_mut(0).fill(7);
    assert!(is_own(&mut first));
    first.set_pts(Some(9));
    first.set_kind(ffmpeg_next::picture::Type::I);
    let mut again = share(&first).unwrap();
    // An encoder would make a keyframe of every picture its source had one for.
    assert_eq!((again.pts(), again.kind()), (None, ffmpeg_next::picture::Type::None));
    assert!(!is_own(&mut again) && !is_own(&mut first));
    assert_eq!(again.data(0).as_ptr(), first.data(0).as_ptr());
    let mut copy = Pool::copy(&mut kept, &again).unwrap();
    assert!(is_own(&mut copy) && copy.data(0)[..64] == [7; 64]);

    let memory = first.data(0).as_ptr();
    drop(first);
    assert!(is_own(&mut again), "the last one left has it alone");
    drop(again);
    // Whoever asks next for that size.
    let next = Pool::picture(&mut None, Pixel::NV12, SIZE).unwrap();
    assert_eq!(next.data(0).as_ptr(), memory);
    // Another size gets a pool of its own, and pictures of the old one stay good.
    Pool::picture(&mut kept, Pixel::NV12, (2 * SIZE.0, SIZE.1)).unwrap();
    assert_eq!(copy.data(0)[..64], [7; 64]);
}
