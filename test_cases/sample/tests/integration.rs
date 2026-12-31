//! Integration tests for the sample library.

#[test]
fn vec_len() {
    let v = vec![1, 2];
    assert_eq!(v.len(), 2);
}

#[test]
fn add_through_public_api() {
    assert_eq!(sample::add(20, 22), 42);
}
