use super::*;

/// An error that comes between showing one and closing it stays to be seen.
#[test]
fn closing_an_error_leaves_one_that_came_meanwhile() {
    let errors = crate::playback::Errors::default();
    *errors.lock().unwrap() = Some("A".to_owned());
    let shown = errors.lock().unwrap().clone().unwrap();
    *errors.lock().unwrap() = Some("B".to_owned());
    dismiss(&errors, &shown);
    assert_eq!(errors.lock().unwrap().as_deref(), Some("B"));
    dismiss(&errors, "B");
    assert_eq!(*errors.lock().unwrap(), None);
}
