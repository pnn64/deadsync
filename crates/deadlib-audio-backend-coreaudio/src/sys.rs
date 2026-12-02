//! The CoreAudio, AudioToolbox and CoreFoundation calls this backend makes,
//! declared by hand. All of them ship with macOS.
#![allow(non_snake_case, non_upper_case_globals)]

use std::ffi::{c_char, c_void};
use std::mem::{MaybeUninit, size_of};
use std::ptr::{self, NonNull};

pub type OSStatus = i32;
pub type AudioObjectID = u32;
pub type AudioDeviceID = AudioObjectID;

pub const kAudioHardwareNoError: OSStatus = 0;
/// A call that succeeded but returned nothing usable: a short or null value.
const UNUSABLE_RESULT: OSStatus = -1;
pub const kAudioObjectSystemObject: AudioObjectID = 1;
pub const kAudioObjectPropertyScopeGlobal: u32 = 0x676c_6f62;
pub const kAudioObjectPropertyScopeOutput: u32 = 0x6f75_7470;
pub const kAudioObjectPropertyElementMain: u32 = 0;
const kAudioObjectPropertyElementWildcard: u32 = u32::MAX;
pub const kAudioHardwarePropertyDefaultOutputDevice: u32 = 0x644f_7574;
const kAudioHardwarePropertyDevices: u32 = 0x6465_7623;
pub const kAudioDevicePropertyDeviceUID: u32 = 0x7569_6420;
const kAudioObjectPropertyName: u32 = 0x6c6e_616d;
pub const kAudioDevicePropertyNominalSampleRate: u32 = 0x6e73_7274;
pub const kAudioDevicePropertyAvailableNominalSampleRates: u32 = 0x6e73_7223;
pub const kAudioDevicePropertyLatency: u32 = 0x6c74_6e63;
pub const kAudioDevicePropertySafetyOffset: u32 = 0x7361_6674;
pub const kAudioDevicePropertyStreams: u32 = 0x7374_6d23;
pub const kAudioStreamPropertyLatency: u32 = kAudioDevicePropertyLatency;
pub const kAudioDevicePropertyBufferFrameSize: u32 = 0x6673_697a;
const kAudioDevicePropertyStreamConfiguration: u32 = 0x736c_6179;

const kAudioUnitType_Output: u32 = 0x6175_6f75;
const kAudioUnitSubType_HALOutput: u32 = 0x6168_616c;
const kAudioUnitSubType_DefaultOutput: u32 = 0x6465_6620;
const kAudioUnitManufacturer_Apple: u32 = 0x6170_706c;
const kAudioOutputUnitProperty_CurrentDevice: u32 = 2000;
const kAudioUnitProperty_StreamFormat: u32 = 8;
const kAudioUnitProperty_SetRenderCallback: u32 = 23;
pub const kAudioUnitScope_Global: u32 = 0;
const kAudioUnitScope_Input: u32 = 1;
/// Element 0 of an output unit: the side facing the device.
pub const kOutputElement: u32 = 0;

pub const kAudioFormatLinearPCM: u32 = 0x6c70_636d;
pub const kAudioFormatFlagIsFloat: u32 = 1 << 0;
pub const kAudioFormatFlagIsSignedInteger: u32 = 1 << 2;
pub const kAudioFormatFlagIsPacked: u32 = 1 << 3;
pub const kAudioFormatFlagIsNonInterleaved: u32 = 1 << 5;
pub const kAudioTimeStampHostTimeValid: u32 = 1 << 1;

const kCFStringEncodingUTF8: u32 = 0x0800_0100;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AudioObjectPropertyAddress {
    pub mSelector: u32,
    pub mScope: u32,
    pub mElement: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AudioValueRange {
    pub mMinimum: f64,
    pub mMaximum: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct AudioStreamBasicDescription {
    pub mSampleRate: f64,
    pub mFormatID: u32,
    pub mFormatFlags: u32,
    pub mBytesPerPacket: u32,
    pub mFramesPerPacket: u32,
    pub mBytesPerFrame: u32,
    pub mChannelsPerFrame: u32,
    pub mBitsPerChannel: u32,
    pub mReserved: u32,
}

/// `AudioTimeStamp`, with its SMPTE time left opaque.
#[repr(C)]
pub struct AudioTimeStamp {
    pub mSampleTime: f64,
    pub mHostTime: u64,
    pub mRateScalar: f64,
    pub mWordClockTime: u64,
    pub mSMPTETime: [u8; 24],
    pub mFlags: u32,
    pub mReserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AudioBuffer {
    pub mNumberChannels: u32,
    pub mDataByteSize: u32,
    pub mData: *mut c_void,
}

/// `AudioBufferList` with its variable-length tail of one buffer.
#[repr(C)]
pub struct AudioBufferList {
    pub mNumberBuffers: u32,
    pub mBuffers: [AudioBuffer; 1],
}

#[repr(C)]
struct AudioComponentDescription {
    componentType: u32,
    componentSubType: u32,
    componentManufacturer: u32,
    componentFlags: u32,
    componentFlagsMask: u32,
}

/// `AURenderCallback`.
pub type RenderCallback = unsafe extern "C" fn(
    ref_con: *mut c_void,
    action_flags: *mut u32,
    time_stamp: *const AudioTimeStamp,
    bus: u32,
    frames: u32,
    data: *mut AudioBufferList,
) -> OSStatus;

#[repr(C)]
struct AURenderCallbackStruct {
    inputProc: Option<RenderCallback>,
    inputProcRefCon: *mut c_void,
}

/// `AudioObjectPropertyListenerProc`.
pub type PropertyListener = unsafe extern "C" fn(
    object: AudioObjectID,
    address_count: u32,
    addresses: *const AudioObjectPropertyAddress,
    client_data: *mut c_void,
) -> OSStatus;

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> OSStatus;
    fn AudioObjectGetPropertyData(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
    fn AudioObjectAddPropertyListener(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        listener: PropertyListener,
        client_data: *mut c_void,
    ) -> OSStatus;
    fn AudioObjectRemovePropertyListener(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        listener: PropertyListener,
        client_data: *mut c_void,
    ) -> OSStatus;
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(
        component: *mut c_void,
        description: *const AudioComponentDescription,
    ) -> *mut c_void;
    fn AudioComponentInstanceNew(component: *mut c_void, instance: *mut *mut c_void) -> OSStatus;
    fn AudioComponentInstanceDispose(instance: *mut c_void) -> OSStatus;
    fn AudioUnitInitialize(unit: *mut c_void) -> OSStatus;
    fn AudioUnitUninitialize(unit: *mut c_void) -> OSStatus;
    fn AudioUnitSetProperty(
        unit: *mut c_void,
        id: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> OSStatus;
    fn AudioUnitGetProperty(
        unit: *mut c_void,
        id: u32,
        scope: u32,
        element: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> OSStatus;
    fn AudioOutputUnitStart(unit: *mut c_void) -> OSStatus;
    fn AudioOutputUnitStop(unit: *mut c_void) -> OSStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringGetLength(string: *const c_void) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetCString(
        string: *const c_void,
        buffer: *mut c_char,
        size: isize,
        encoding: u32,
    ) -> u8;
    fn CFRelease(object: *const c_void);
}

/// Ok for `noErr`.
fn check(status: OSStatus) -> Result<(), OSStatus> {
    if status == kAudioHardwareNoError {
        Ok(())
    } else {
        Err(status)
    }
}

/// An `OSStatus` as text, with its four-character code when it has one.
pub fn status_text(status: OSStatus) -> String {
    let bytes = status.to_be_bytes();
    if bytes
        .iter()
        .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
    {
        format!("'{}' ({status})", String::from_utf8_lossy(&bytes))
    } else {
        status.to_string()
    }
}

const fn address(selector: u32, scope: u32, element: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: element,
    }
}

/// Plain C data, valid for any bit pattern, that properties are read into.
///
/// # Safety
///
/// Every bit pattern of the type must be a valid value.
pub unsafe trait Plain: Copy {}

// SAFETY: integers, floats, raw pointers and structs of them.
unsafe impl Plain for u32 {}
// SAFETY: as above.
unsafe impl Plain for f64 {}
// SAFETY: as above.
unsafe impl Plain for *const c_void {}
// SAFETY: as above.
unsafe impl Plain for AudioValueRange {}
// SAFETY: as above.
unsafe impl Plain for AudioStreamBasicDescription {}

/// One property value of an audio object, as the property's C type.
pub fn property<T: Plain>(object: AudioObjectID, selector: u32, scope: u32) -> Result<T, OSStatus> {
    let address = address(selector, scope, kAudioObjectPropertyElementMain);
    let mut value = MaybeUninit::<T>::zeroed();
    let mut size = size_of::<T>() as u32;
    // SAFETY: CoreAudio writes at most `size` bytes into `value`.
    check(unsafe {
        AudioObjectGetPropertyData(
            object,
            &address,
            0,
            ptr::null(),
            &mut size,
            value.as_mut_ptr().cast(),
        )
    })?;
    if (size as usize) < size_of::<T>() {
        return Err(UNUSABLE_RESULT);
    }
    // SAFETY: the value was zeroed and then fully written.
    Ok(unsafe { value.assume_init() })
}

/// A list-valued property of an audio object, as the C element type.
pub fn property_list<T: Plain>(
    object: AudioObjectID,
    selector: u32,
    scope: u32,
) -> Result<Vec<T>, OSStatus> {
    let address = address(selector, scope, kAudioObjectPropertyElementMain);
    let mut size = 0u32;
    // SAFETY: `size` is writable.
    check(unsafe { AudioObjectGetPropertyDataSize(object, &address, 0, ptr::null(), &mut size) })?;
    let mut values = Vec::<T>::with_capacity(size as usize / size_of::<T>());
    let mut written = (values.capacity() * size_of::<T>()) as u32;
    // SAFETY: CoreAudio writes at most `written` bytes into the spare capacity.
    check(unsafe {
        AudioObjectGetPropertyData(
            object,
            &address,
            0,
            ptr::null(),
            &mut written,
            values.as_mut_ptr().cast(),
        )
    })?;
    // SAFETY: the first `written / size_of::<T>()` elements are now initialized.
    unsafe { values.set_len(written as usize / size_of::<T>()) };
    Ok(values)
}

/// A `CFString` property, copied out as UTF-8.
pub fn string_property(
    object: AudioObjectID,
    selector: u32,
    scope: u32,
) -> Result<String, OSStatus> {
    let string = property::<*const c_void>(object, selector, scope)?;
    let string = NonNull::new(string.cast_mut()).ok_or(UNUSABLE_RESULT)?;
    // SAFETY: the property hands over one reference to a `CFString`.
    let text = unsafe { cf_string_text(string.as_ptr()) };
    // SAFETY: releases that reference once.
    unsafe { CFRelease(string.as_ptr()) };
    text.ok_or(UNUSABLE_RESULT)
}

/// # Safety
///
/// `string` is a live `CFString`.
unsafe fn cf_string_text(string: *const c_void) -> Option<String> {
    // SAFETY: plain queries on a live string.
    let capacity = unsafe {
        CFStringGetMaximumSizeForEncoding(CFStringGetLength(string), kCFStringEncodingUTF8)
    };
    let mut buffer = vec![0u8; usize::try_from(capacity).ok()? + 1];
    // SAFETY: the buffer holds `buffer.len()` bytes, including the terminator.
    let copied = unsafe {
        CFStringGetCString(
            string,
            buffer.as_mut_ptr().cast(),
            buffer.len() as isize,
            kCFStringEncodingUTF8,
        )
    };
    if copied == 0 {
        return None;
    }
    let len = buffer.iter().position(|&byte| byte == 0)?;
    buffer.truncate(len);
    String::from_utf8(buffer).ok()
}

pub fn default_output_device() -> Option<AudioDeviceID> {
    property(
        kAudioObjectSystemObject,
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
    )
    .ok()
}

/// The devices listed under the output scope.
pub fn output_devices() -> Result<Vec<AudioDeviceID>, OSStatus> {
    property_list(
        kAudioObjectSystemObject,
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeOutput,
    )
}

pub fn device_name(device: AudioDeviceID) -> Option<String> {
    string_property(
        device,
        kAudioObjectPropertyName,
        kAudioObjectPropertyScopeOutput,
    )
    .ok()
}

/// Whether any of the device's output streams has channels.
fn has_output_channels(device: AudioDeviceID) -> bool {
    let address = address(
        kAudioDevicePropertyStreamConfiguration,
        kAudioObjectPropertyScopeOutput,
        kAudioObjectPropertyElementWildcard,
    );
    let mut size = 0u32;
    // SAFETY: `size` is writable.
    if unsafe { AudioObjectGetPropertyDataSize(device, &address, 0, ptr::null(), &mut size) } != 0 {
        return false;
    }
    // u64 words keep the buffer list aligned.
    let mut words = vec![0u64; (size as usize).div_ceil(8).max(1)];
    let mut written = (words.len() * 8) as u32;
    // SAFETY: CoreAudio writes at most `written` bytes into `words`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            &address,
            0,
            ptr::null(),
            &mut written,
            words.as_mut_ptr().cast(),
        )
    };
    if status != kAudioHardwareNoError || (written as usize) < size_of::<u32>() {
        return false;
    }
    let list = words.as_ptr().cast::<AudioBufferList>();
    let header = std::mem::offset_of!(AudioBufferList, mBuffers);
    let available = (written as usize).saturating_sub(header) / size_of::<AudioBuffer>();
    // SAFETY: only buffers within the `written` bytes are read.
    unsafe {
        let count = (*list).mNumberBuffers as usize;
        let buffers = ptr::addr_of!((*list).mBuffers).cast::<AudioBuffer>();
        (0..count.min(available)).any(|index| (*buffers.add(index)).mNumberChannels > 0)
    }
}

/// The first device with this name that has output channels.
pub fn output_device_named(name: &str) -> Option<AudioDeviceID> {
    let devices: Vec<AudioDeviceID> = property_list(
        kAudioObjectSystemObject,
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
    )
    .ok()?;
    devices
        .into_iter()
        .find(|&device| device_name(device).as_deref() == Some(name) && has_output_channels(device))
}

/// Registers `listener` for changes of a system-object property.
///
/// # Safety
///
/// `client_data` stays valid until the listener is removed.
pub unsafe fn add_system_listener(
    selector: u32,
    listener: PropertyListener,
    client_data: *mut c_void,
) -> Result<(), OSStatus> {
    let address = address(
        selector,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain,
    );
    // SAFETY: as the caller guarantees.
    check(unsafe {
        AudioObjectAddPropertyListener(kAudioObjectSystemObject, &address, listener, client_data)
    })
}

/// Removes a listener added by [`add_system_listener`].
///
/// # Safety
///
/// The arguments match an earlier registration.
pub unsafe fn remove_system_listener(
    selector: u32,
    listener: PropertyListener,
    client_data: *mut c_void,
) -> Result<(), OSStatus> {
    let address = address(
        selector,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain,
    );
    // SAFETY: as the caller guarantees.
    check(unsafe {
        AudioObjectRemovePropertyListener(kAudioObjectSystemObject, &address, listener, client_data)
    })
}

/// State a render callback receives, freed with its unit.
struct CallbackBox {
    state: *mut c_void,
    drop: unsafe fn(*mut c_void),
}

/// # Safety
///
/// `state` came from `Box::<T>::into_raw` and is dropped once.
unsafe fn drop_box<T>(state: *mut c_void) {
    // SAFETY: as the caller guarantees.
    drop(unsafe { Box::from_raw(state.cast::<T>()) });
}

/// Releases callback state only after its audio unit was disposed successfully.
///
/// # Safety
///
/// `status` is the result of disposing the unit that owns `callback`. On success
/// the unit no longer invokes its callback.
unsafe fn reclaim_disposed_callback(callback: Option<CallbackBox>, status: OSStatus) {
    if status != kAudioHardwareNoError {
        // A failed disposal gives no assurance that the unit stopped using its
        // callback. CallbackBox owns a raw pointer and has no destructor, so
        // retaining that allocation here prevents a later callback use-after-free.
        deadlib_audio_core::warn!(
            "failed to dispose CoreAudio output unit (status={status}); retaining callback state"
        );
        return;
    }
    if let Some(callback) = callback {
        // SAFETY: successful disposal ended every use of the callback state.
        unsafe { (callback.drop)(callback.state) };
    }
}

/// An initialized output audio unit bound to one device. Dropping it stops,
/// uninitializes and disposes of the unit, then frees its callback state only
/// when disposal succeeds.
pub struct AudioUnit {
    instance: NonNull<c_void>,
    callback: Option<CallbackBox>,
}

// SAFETY: audio unit calls are thread-safe; the callback state is `Send`.
unsafe impl Send for AudioUnit {}

impl AudioUnit {
    /// An output unit for `device`: the default-output unit when `device` is
    /// the system default, so it follows default-device changes, otherwise a
    /// HAL output unit.
    pub fn for_output_device(device: AudioDeviceID) -> Result<Self, OSStatus> {
        let sub_type = if default_output_device() == Some(device) {
            kAudioUnitSubType_DefaultOutput
        } else {
            kAudioUnitSubType_HALOutput
        };
        let description = AudioComponentDescription {
            componentType: kAudioUnitType_Output,
            componentSubType: sub_type,
            componentManufacturer: kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        // SAFETY: `description` is valid; null starts the search.
        let component = unsafe { AudioComponentFindNext(ptr::null_mut(), &description) };
        if component.is_null() {
            return Err(UNUSABLE_RESULT);
        }
        let mut instance = ptr::null_mut();
        // SAFETY: `instance` is writable.
        check(unsafe { AudioComponentInstanceNew(component, &mut instance) })?;
        let mut unit = Self {
            instance: NonNull::new(instance).ok_or(UNUSABLE_RESULT)?,
            callback: None,
        };
        unit.set_property(
            kAudioOutputUnitProperty_CurrentDevice,
            kAudioUnitScope_Global,
            kOutputElement,
            &device,
        )?;
        // SAFETY: a configured, uninitialized unit.
        check(unsafe { AudioUnitInitialize(unit.instance.as_ptr()) })?;
        Ok(unit)
    }

    /// `T` must be the property's C type.
    pub fn set_property<T>(
        &mut self,
        id: u32,
        scope: u32,
        element: u32,
        value: &T,
    ) -> Result<(), OSStatus> {
        // SAFETY: `value` spans `size_of::<T>()` readable bytes.
        check(unsafe {
            AudioUnitSetProperty(
                self.instance.as_ptr(),
                id,
                scope,
                element,
                ptr::from_ref(value).cast(),
                size_of::<T>() as u32,
            )
        })
    }

    /// A property value, as the property's C type.
    pub fn property<T: Plain>(&self, id: u32, scope: u32, element: u32) -> Result<T, OSStatus> {
        let mut value = MaybeUninit::<T>::zeroed();
        let mut size = size_of::<T>() as u32;
        // SAFETY: the unit writes at most `size` bytes into `value`.
        check(unsafe {
            AudioUnitGetProperty(
                self.instance.as_ptr(),
                id,
                scope,
                element,
                value.as_mut_ptr().cast(),
                &mut size,
            )
        })?;
        // SAFETY: zeroed, then written by the unit.
        Ok(unsafe { value.assume_init() })
    }

    /// The format the unit takes from its render callback.
    pub fn stream_format(&self) -> Result<AudioStreamBasicDescription, OSStatus> {
        self.property(
            kAudioUnitProperty_StreamFormat,
            kAudioUnitScope_Input,
            kOutputElement,
        )
    }

    pub fn set_stream_format(
        &mut self,
        format: &AudioStreamBasicDescription,
    ) -> Result<(), OSStatus> {
        self.set_property(
            kAudioUnitProperty_StreamFormat,
            kAudioUnitScope_Input,
            kOutputElement,
            format,
        )
    }

    /// Installs `callback`, which receives a pointer to `state` on the audio
    /// I/O thread. The state lives until the unit is disposed.
    ///
    /// # Safety
    ///
    /// `callback` treats its reference constant as a `*mut T`.
    pub unsafe fn set_render_callback<T: Send>(
        &mut self,
        callback: RenderCallback,
        state: Box<T>,
    ) -> Result<(), OSStatus> {
        let state = Box::into_raw(state).cast::<c_void>();
        let callback = AURenderCallbackStruct {
            inputProc: Some(callback),
            inputProcRefCon: state,
        };
        if let Err(status) = self.set_property(
            kAudioUnitProperty_SetRenderCallback,
            kAudioUnitScope_Input,
            kOutputElement,
            &callback,
        ) {
            // SAFETY: the unit rejected the callback and holds no pointer.
            unsafe { drop_box::<T>(state) };
            return Err(status);
        }
        // A replaced callback's state is leaked, not freed: the I/O thread may
        // still be inside it. `CallbackBox` frees nothing when dropped.
        let _ = self.callback.replace(CallbackBox {
            state,
            drop: drop_box::<T>,
        });
        Ok(())
    }

    pub fn start(&mut self) -> Result<(), OSStatus> {
        // SAFETY: an initialized unit.
        check(unsafe { AudioOutputUnitStart(self.instance.as_ptr()) })
    }

    pub fn stop(&mut self) -> Result<(), OSStatus> {
        // SAFETY: an initialized unit.
        check(unsafe { AudioOutputUnitStop(self.instance.as_ptr()) })
    }
}

impl Drop for AudioUnit {
    fn drop(&mut self) {
        let instance = self.instance.as_ptr();
        // SAFETY: the unit is owned here and disposal is attempted once. Only
        // successful disposal permits reclaiming the callback allocation.
        unsafe {
            AudioOutputUnitStop(instance);
            AudioUnitUninitialize(instance);
            let status = AudioComponentInstanceDispose(instance);
            reclaim_disposed_callback(self.callback.take(), status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_the_sdk() {
        assert_eq!(size_of::<AudioStreamBasicDescription>(), 40);
        assert_eq!(size_of::<AudioTimeStamp>(), 64);
        assert_eq!(std::mem::offset_of!(AudioTimeStamp, mHostTime), 8);
        assert_eq!(size_of::<AudioBuffer>(), 16);
        assert_eq!(size_of::<AudioBufferList>(), 24);
        assert_eq!(size_of::<AudioComponentDescription>(), 20);
        assert_eq!(status_text(0x2177_6174), "'!wat' (561471860)");
        assert_eq!(status_text(-50), "-50");
    }

    #[test]
    fn callback_state_is_reclaimed_only_after_successful_disposal() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountDrop(Arc<AtomicUsize>);
        impl Drop for CountDrop {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        for status in [kAudioHardwareNoError, -50] {
            let drops = Arc::new(AtomicUsize::new(0));
            let state = Box::into_raw(Box::new(CountDrop(Arc::clone(&drops))));
            let callback = CallbackBox {
                state: state.cast(),
                drop: drop_box::<CountDrop>,
            };
            // SAFETY: this test-owned callback has no I/O thread; the supplied
            // status exercises the same ownership decision used after disposal.
            unsafe { reclaim_disposed_callback(Some(callback), status) };
            if status == kAudioHardwareNoError {
                assert_eq!(drops.load(Ordering::Relaxed), 1);
            } else {
                assert_eq!(drops.load(Ordering::Relaxed), 0);
                // SAFETY: failed disposal retained this allocation. No native
                // unit uses it in this test, so reclaim it after checking that.
                drop(unsafe { Box::from_raw(state) });
                assert_eq!(drops.load(Ordering::Relaxed), 1);
            }
        }
    }

    #[test]
    fn default_output_has_a_name_and_uid() {
        let Some(device) = default_output_device() else {
            return;
        };
        assert!(device_name(device).is_some_and(|name| !name.is_empty()));
        assert!(
            string_property(
                device,
                kAudioDevicePropertyDeviceUID,
                kAudioObjectPropertyScopeGlobal
            )
            .is_ok_and(|uid| !uid.is_empty())
        );
        assert!(output_devices().is_ok_and(|devices| devices.contains(&device)));
    }
}
