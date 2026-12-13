// Included only in the isolated native module for the comparison.
pub(super) fn build(title: &str) {
    std::hint::black_box(open_file(title).unwrap());
}

pub(super) fn decoder(data: &[u8]) -> impl Fn() -> super::Selection {
    unsafe extern "C" {
        fn dbus_message_demarshal(data: *const u8, len: i32, error: *mut shared::Error) -> Ptr;
    }
    let mut error = shared::Error::new();
    let raw = unsafe {
        dbus_message_demarshal(data.as_ptr(), data.len().try_into().unwrap(), &mut error)
    };
    assert!(!raw.is_null(), "{}", error.text());
    let msg = Message(raw);
    move || parse_response(&msg)
}
