use super::*;

fn dir(name: &str) -> std::path::PathBuf {
    let d = crate::tests::support::data_dir(&format!("presets-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn a_saved_look_comes_back_and_the_same_name_is_replaced() {
    let d = dir("roundtrip");
    let mut p = Presets::default();
    let warm = Look {
        temperature: 0.4,
        ..Look::default()
    };
    assert!(p.put_look(" 따뜻하게 ", warm.clone()));
    assert!(p.put_look(
        "따뜻하게",
        Look {
            temperature: 0.6,
            ..warm
        }
    ));
    assert!(!p.put_look("   ", Look::default()));
    assert_eq!(p.looks.len(), 1);
    p.put_style("굵게", SubtitleStyle::default());
    p.save(&d).unwrap();
    let again = Presets::load(&d);
    assert_eq!(again, p);
    assert_eq!(again.looks[0].1.temperature, 0.6);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_damaged_file_gives_no_presets_and_stays_until_something_is_saved() {
    let d = dir("damaged");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(FILE), "{ half").unwrap();
    assert_eq!(Presets::load(&d), Presets::default());
    assert_eq!(std::fs::read_to_string(d.join(FILE)).unwrap(), "{ half");
    std::fs::remove_dir_all(d).unwrap();
}
