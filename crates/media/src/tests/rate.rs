use super::*;

#[test]
fn a_file_that_gives_no_frame_rate_is_taken_as_thirty() {
    assert_eq!(standard_rate(0.0), Rate { num: 30, den: 1 });
    assert_eq!(standard_rate(29.97), Rate { num: 30000, den: 1001 });
}
