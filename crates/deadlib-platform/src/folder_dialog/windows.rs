use super::DialogError;
use crate::windows_shell_path::{ComTaskAllocator, ShellPath};
use std::{
    ffi::c_void,
    io,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoInitializeEx, CoUninitialize,
        },
        UI::Shell::{
            FILEOPENDIALOGOPTIONS, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
            FileOpenDialog, SIGDN, SIGDN_FILESYSPATH,
        },
    },
    core::{GUID, HRESULT, PCWSTR, PWSTR},
};

const IID_IFILE_OPEN_DIALOG: GUID = GUID::from_u128(0xd57c7288_d4ad_4768_be02_9d969532d960);
const CANCELLED: HRESULT = (0x8007_0000 | ERROR_CANCELLED) as HRESULT;

// COM interface vtable prefixes, in SDK declaration order. The uncalled
// methods occupy one pointer slot each; the used methods retain their exact
// system ABI on both 32-bit and 64-bit Windows.
#[repr(C)]
struct IUnknownVtable {
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct FileOpenDialogVtable {
    unknown: IUnknownVtable,
    show: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    _file_types_and_events: [usize; 5],
    set_options: unsafe extern "system" fn(*mut c_void, FILEOPENDIALOGOPTIONS) -> HRESULT,
    get_options: unsafe extern "system" fn(*mut c_void, *mut FILEOPENDIALOGOPTIONS) -> HRESULT,
    _folder_and_file_name: [usize; 6],
    set_title: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
    _button_and_file_name_label: [usize; 2],
    get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
struct ShellItemVtable {
    unknown: IUnknownVtable,
    _bind_to_handler: usize,
    _get_parent: usize,
    get_display_name: unsafe extern "system" fn(*mut c_void, SIGDN, *mut PWSTR) -> HRESULT,
}

// Owns one interface reference returned by a successful COM call.
struct ComPtr(*mut c_void);

impl ComPtr {
    // SAFETY: a non-null pointer must be an owned COM interface reference.
    unsafe fn from_raw(ptr: *mut c_void) -> Result<Self, DialogError> {
        if ptr.is_null() {
            return Err(DialogError::new("COM returned no interface"));
        }
        Ok(Self(ptr))
    }

    // SAFETY: V must match this interface's vtable or a prefix of it.
    unsafe fn vtable<V>(&self) -> &V {
        unsafe { &**self.0.cast::<*const V>() }
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        // SAFETY: every COM interface starts with IUnknown, and this wrapper
        // owns one reference which is released exactly once.
        unsafe { (self.vtable::<IUnknownVtable>().release)(self.0) };
    }
}

fn check_hresult(hr: HRESULT) -> Result<(), DialogError> {
    if hr >= 0 {
        return Ok(());
    }
    // HRESULT_FROM_WIN32 errors carry the original Win32 error in the low word.
    let code = if hr as u32 & 0xffff_0000 == 0x8007_0000 {
        hr & 0xffff
    } else {
        hr
    };
    Err(DialogError::new(format_args!(
        "{} (HRESULT 0x{:08X})",
        io::Error::from_raw_os_error(code),
        hr as u32
    )))
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only after successful initialization on this thread,
        // and dropped after all of this dialog's COM interfaces.
        unsafe { CoUninitialize() };
    }
}

pub(super) fn pick_folder(title: &str) -> Result<Option<PathBuf>, DialogError> {
    // SAFETY: the caller owns this thread; a changed apartment mode is returned
    // as an error. Both S_OK and S_FALSE require a matching CoUninitialize.
    check_hresult(unsafe {
        CoInitializeEx(
            null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    })?;
    let _apartment = Apartment;
    let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();

    // SAFETY: COM is initialized, the dialog is used only on this thread, and
    // the title buffer remains valid throughout SetTitle. All returned COM
    // interfaces are owned wrappers and are released before the apartment.
    unsafe {
        let mut raw = null_mut();
        check_hresult(CoCreateInstance(
            &FileOpenDialog,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IFILE_OPEN_DIALOG,
            &mut raw,
        ))?;
        let dialog = ComPtr::from_raw(raw)?;
        let vtable = dialog.vtable::<FileOpenDialogVtable>();
        let mut options = 0;
        check_hresult((vtable.get_options)(dialog.0, &mut options))?;
        check_hresult((vtable.set_options)(
            dialog.0,
            options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST,
        ))?;
        check_hresult((vtable.set_title)(dialog.0, title.as_ptr()))?;
        let hr = (vtable.show)(dialog.0, null_mut());
        if hr == CANCELLED {
            return Ok(None);
        }
        check_hresult(hr)?;
        let mut raw = null_mut();
        check_hresult((vtable.get_result)(dialog.0, &mut raw))?;
        let item = ComPtr::from_raw(raw)?;
        let allocator = ComTaskAllocator::new().map_err(DialogError::new)?;
        // GetDisplayName transfers a NUL-terminated COM-allocated path.
        let mut path = null_mut();
        let hr = (item.vtable::<ShellItemVtable>().get_display_name)(
            item.0,
            SIGDN_FILESYSPATH,
            &mut path,
        );
        if hr < 0 {
            allocator.free(path);
            check_hresult(hr)?;
        }
        let path = ShellPath::from_raw(path, &allocator);
        path.into_path_buf()
            .map(Some)
            .ok_or_else(|| DialogError::new("Folder dialog returned no filesystem path"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::{Win32::UI::Shell::SHCreateItemFromParsingName, w};

    #[test]
    fn native_com_vtables_work_without_showing_a_dialog() {
        // Exercise the real interface slots on the host without opening UI.
        unsafe {
            check_hresult(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32)).unwrap();
            let _apartment = Apartment;
            let mut raw = null_mut();
            check_hresult(CoCreateInstance(
                &FileOpenDialog,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IFILE_OPEN_DIALOG,
                &mut raw,
            ))
            .unwrap();
            let dialog = ComPtr::from_raw(raw).unwrap();
            let vtable = dialog.vtable::<FileOpenDialogVtable>();
            let mut options = 0;
            check_hresult((vtable.get_options)(dialog.0, &mut options)).unwrap();
            let expected = options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
            check_hresult((vtable.set_options)(dialog.0, expected)).unwrap();
            check_hresult((vtable.get_options)(dialog.0, &mut options)).unwrap();
            assert_eq!(options, expected);
            check_hresult((vtable.set_title)(dialog.0, w!("Choose folder"))).unwrap();
            // Before a selection has been confirmed, GetResult must fail.
            let mut raw = null_mut();
            let hr = (vtable.get_result)(dialog.0, &mut raw);
            assert!(hr < 0);
            assert!(raw.is_null());

            let directory = std::env::current_dir().unwrap();
            let wide: Vec<u16> = directory.as_os_str().encode_wide().chain(Some(0)).collect();
            let iid_shell_item = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
            let mut raw = null_mut();
            check_hresult(SHCreateItemFromParsingName(
                wide.as_ptr(),
                null_mut(),
                &iid_shell_item,
                &mut raw,
            ))
            .unwrap();
            let item = ComPtr::from_raw(raw).unwrap();
            let allocator = ComTaskAllocator::new().unwrap();
            let mut path = null_mut();
            check_hresult((item.vtable::<ShellItemVtable>().get_display_name)(
                item.0,
                SIGDN_FILESYSPATH,
                &mut path,
            ))
            .unwrap();
            let path = ShellPath::from_raw(path, &allocator)
                .into_path_buf()
                .unwrap();
            assert_eq!(
                path.canonicalize().unwrap(),
                directory.canonicalize().unwrap()
            );
        }
    }
}
