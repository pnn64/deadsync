use super::DialogError;
use std::{
    ffi::{CStr, OsStr, c_char},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

use crate::appkit::*;

struct Request<'a> {
    title: &'a str,
    result: Selection,
    response: isize,
}

// SAFETY: dispatch_sync_f borrows the stack request until this returns.
unsafe extern "C" fn choose(context: Id) {
    let request = unsafe { &mut *context.cast::<Request<'_>>() };
    pool(|| unsafe {
        let panel = msg!(class!(NSOpenPanel), "openPanel"; Id);
        let title = string(request.title);
        msg!(panel, "setTitle:", Id => title);
        objc_release(title);
        msg!(panel, "setCanChooseFiles:", Bool => flag(false));
        msg!(panel, "setCanChooseDirectories:", Bool => flag(true));
        msg!(panel, "setAllowsMultipleSelection:", Bool => flag(false));
        msg!(panel, "setCanCreateDirectories:", Bool => flag(true));
        request.response = msg!(panel, "runModal"; isize);
        if request.response == 1 {
            let url = msg!(panel, "URL"; Id);
            if !url.is_null() {
                let path = if msg!(url, "isFileURL"; Bool) == flag(true) {
                    msg!(url, "fileSystemRepresentation"; *const c_char)
                } else {
                    std::ptr::null()
                };
                selected_path(&mut request.result, path);
            }
        }
    });
}

type Selection = Option<Result<PathBuf, DialogError>>;

unsafe fn selected_path(result: &mut Selection, path: *const c_char) {
    // SAFETY: the caller lends exclusive access until the synchronous call
    // returns. Copy the file system bytes before the autorelease pool drains.
    *result = Some(if path.is_null() {
        Err(DialogError::new("Folder dialog returned a non-file URL"))
    } else {
        let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    });
}

pub(super) fn pick_folder(title: &str) -> Result<Option<PathBuf>, DialogError> {
    let mut request = Request {
        title,
        result: None,
        response: 0,
    };
    let context = (&raw mut request).cast();
    // Never synchronously dispatch to the queue we are running on.
    unsafe {
        if pthread_main_np() == 1 {
            choose(context);
        } else {
            dispatch_sync_f(main_queue(), context, choose);
        }
    }
    selection(request.response, request.result)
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
        unsafe { selected_path(&mut result, std::ptr::null()) };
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
        unsafe { selected_path(&mut result, bytes.as_ptr().cast()) };
        bytes.fill(0);
        let path = selection(1, result).unwrap().unwrap();
        assert_eq!(path.as_os_str().as_bytes(), b"/dir/\xff");
    }
}
