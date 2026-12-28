use super::*;

#[test]
fn a_shared_picture_is_told_apart_and_its_memory_comes_back() {
    let mut kept = None;
    let mut first = Pool::picture(&mut kept, Pixel::NV12, (64, 32)).unwrap();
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
    let next = Pool::picture(&mut kept, Pixel::NV12, (64, 32)).unwrap();
    assert_eq!(next.data(0).as_ptr(), memory);
    // Another size gets a pool of its own, and pictures of the old one stay good.
    Pool::picture(&mut kept, Pixel::NV12, (128, 32)).unwrap();
    assert_eq!(copy.data(0)[..64], [7; 64]);
}
