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

/// Stepping back holds 256 MB of pictures, which nobody asks for again once it plays on.
#[test]
fn only_a_few_buffers_wait_to_be_used_again() {
    let (mut kept, size) = (None, (1026, 514));
    let pictures: Vec<_> = (0..50)
        .map(|_| Pool::picture(&mut kept, Pixel::NV12, size).unwrap())
        .collect();
    let pool = kept.as_ref().unwrap().0.clone();
    let idle = || pool.idle.lock().unwrap().len();
    assert_eq!(idle(), 0);
    drop(pictures);
    assert_eq!(idle(), pool.most_idle());
    // One that outlives its pool is still good, and frees itself.
    let mut last = Pool::picture(&mut kept, Pixel::NV12, size).unwrap();
    let gone = Arc::downgrade(&pool);
    drop((pool, kept));
    assert!(gone.upgrade().is_none());
    last.data_mut(1).fill(3);
}

#[test]
fn a_pc_with_less_memory_keeps_less_but_never_next_to_nothing() {
    let (most, gigabytes) = (256 << 20, [4, 8, 16, 64]);
    // Of 16 GB some 15.9 are told, less where the graphics take a part.
    let kept = gigabytes.map(|n| portion(most, (n << 30) - (200 << 20)) >> 20);
    assert_eq!(kept, [96, 133, 256, 256]);
    assert_eq!(portion(most, usize::MAX), most);
    assert!(installed() > 1 << 30, "{}", installed());
}
