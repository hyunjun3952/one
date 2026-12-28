use super::*;

#[test]
fn a_file_that_gives_no_frame_rate_is_taken_as_thirty() {
    assert_eq!(standard_rate(0.0, 0.0), Rate { num: 30, den: 1 });
    assert_eq!(standard_rate(29.97, 0.0), Rate { num: 30000, den: 1001 });
}

/// 60 fps in whole milliseconds averages 62.5 over the first pictures.
#[test]
fn an_odd_average_gives_way_to_the_usual_rate_of_the_steps() {
    assert_eq!(standard_rate(62.5, 60.0), Rate { num: 60, den: 1 });
    assert_eq!(standard_rate(24.4, 23.976), Rate { num: 24000, den: 1001 });
    // Steps far from the average, or of no usual rate, say nothing.
    assert_eq!(standard_rate(17.0, 60.0), Rate { num: 17, den: 1 });
    assert_eq!(standard_rate(29.0, 90000.0), Rate { num: 29, den: 1 });
}
