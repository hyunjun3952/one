use super::*;

#[test]
fn a_font_is_found_by_name_even_after_the_project_moved() {
    let dir = std::env::temp_dir().join(format!("one-fonts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("A.otf"), b"x").unwrap();
    std::fs::write(dir.join("notes.txt"), b"x").unwrap();
    let dirs = [dir.join("missing"), dir.clone()];
    assert_eq!(resolve(&dirs, "A.otf"), Some(dir.join("A.otf")));
    assert_eq!(resolve(&dirs, "C:/other/pc/A.otf"), Some(dir.join("A.otf")));
    assert_eq!(resolve(&dirs, r"C:\other\pc\A.otf"), Some(dir.join("A.otf")));
    assert_eq!(resolve(&dirs, "B.otf"), None);
    assert_eq!(resolve(&dirs, ""), None);
    assert_eq!(names(&dirs), ["A.otf"]);
    std::fs::remove_dir_all(dir).unwrap();
}
