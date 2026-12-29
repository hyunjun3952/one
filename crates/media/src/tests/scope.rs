use super::*;

#[test]
fn a_grey_picture_is_one_line_and_one_dot() {
    let mut f = crate::compose::blank(64, 32, false).unwrap();
    f.data_mut(0).fill(128);
    let wave = waveform(&f);
    let lit: Vec<usize> = (0..WAVE.1).filter(|y| wave[y * WAVE.0] > 0).collect();
    assert_eq!(lit, vec![WAVE.1 - 1 - 64]);
    let vector = vectorscope(&f);
    assert_eq!(vector.iter().filter(|&&v| v > 0).count(), 1);
    assert!(vector[(VECTOR - 1 - 64) * VECTOR + 64] > 200);
}
