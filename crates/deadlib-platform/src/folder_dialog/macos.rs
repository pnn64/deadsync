use super::DialogError;
use std::{
    ffi::{CStr, OsStr, c_char, c_void},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

unsafe extern "C" {
    fn deadlib_pick_folder(title: *const u8, length: usize, result: *mut c_void) -> isize;
}

type Selection = Option<Result<PathBuf, DialogError>>;

#[unsafe(no_mangle)]
unsafe extern "C" fn deadlib_selected_path(result: *mut c_void, path: *const c_char) {
    // SAFETY: the caller lends exclusive access until the synchronous call
    // returns. Copy the file system bytes before the autorelease pool drains.
    let result = unsafe { &mut *result.cast::<Selection>() };
    *result = Some(if path.is_null() {
        Err(DialogError::new("Folder dialog returned a non-file URL"))
    } else {
        let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    });
}

pub(super) fn pick_folder(title: &str) -> Result<Option<PathBuf>, DialogError> {
    let mut result: Selection = None;
    // SAFETY: neither pointer escapes the synchronous main-queue operation.
    let response =
        unsafe { deadlib_pick_folder(title.as_ptr(), title.len(), (&raw mut result).cast()) };
    selection(response, result)
}

fn selection(response: isize, result: Selection) -> Result<Option<PathBuf>, DialogError> {
    match response {
        1 => result
            .ok_or_else(|| DialogError::new("Folder dialog returned no URL"))?
            .map(Some),
        0 => Ok(None),
        response => Err(DialogError::new(format!(
            "Folder dialog failed (response {response})"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_response_and_url_errors_are_distinct() {
        assert_eq!(selection(0, None).unwrap(), None);
        assert_eq!(
            selection(-9, None).unwrap_err().to_string(),
            "Folder dialog failed (response -9)"
        );
        assert_eq!(
            selection(1, None).unwrap_err().to_string(),
            "Folder dialog returned no URL"
        );
        let mut result: Selection = None;
        // SAFETY: this is the non-file callback with a valid result slot.
        unsafe { deadlib_selected_path((&raw mut result).cast(), std::ptr::null()) };
        assert_eq!(
            selection(1, result).unwrap_err().to_string(),
            "Folder dialog returned a non-file URL"
        );
    }

    #[test]
    fn path_is_copied_before_the_pool_drains() {
        let mut result: Selection = None;
        let mut bytes = *b"/dir/\xff\0";
        // SAFETY: the slot and terminated byte buffer live through the callback.
        unsafe { deadlib_selected_path((&raw mut result).cast(), bytes.as_ptr().cast()) };
        bytes.fill(0);
        let path = selection(1, result).unwrap().unwrap();
        assert_eq!(path.as_os_str().as_bytes(), b"/dir/\xff");
    }
}
