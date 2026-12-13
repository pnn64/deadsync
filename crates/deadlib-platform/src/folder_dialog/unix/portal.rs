//! XDG FileChooser over a private session connection. The request message
//! and the received strings are owned by libdbus, not by a property map.
#[path = "../../../../deadlib-os/src/dbus.rs"]
mod shared;

use super::{DialogError, path_from_uri};
use shared::{Bus, Iter, Message, Ptr, Str};
use std::ffi::{CStr, CString};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const NO_MESSAGE: &str = "";
const ALLOCATION_FAILED: &str = "D-Bus allocation failed";
const DISCONNECTED: &str = "Disconnected from the folder portal";
const PORTAL: &CStr = c"org.freedesktop.portal.Desktop";
const REQUEST: &CStr = c"org.freedesktop.portal.Request";
const DBUS: &CStr = c"org.freedesktop.DBus";
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" {
    fn dbus_message_get_sender(msg: Ptr) -> Str;
    fn dbus_message_copy(msg: Ptr) -> Ptr;
}

pub(super) fn portal_folder(title: &str) -> Result<Option<PathBuf>, DialogError> {
    const SESSION_BUS: i32 = 0;
    let bus = Bus::private(SESSION_BUS).map_err(DialogError)?;
    // Subscribe before OpenFile. A portal may send Response before replying
    // and older portals need not use the suggested token as their path.
    subscribe(&bus)?;
    let reply = bus
        .request(open_file(title).map_err(DialogError)?, 30_000)
        .map_err(DialogError)?;
    let handle = expect(reply.args(), b'o', 0)?.text().unwrap();
    loop {
        while let Some(message) = bus.pop() {
            if let Some(path) = message.signal_path(REQUEST, c"Response") {
                if path == handle && sender_matches(&message, PORTAL) {
                    return parse_response(&message);
                }
            } else if message.signal_path(DBUS, c"NameOwnerChanged").is_some()
                && sender_matches(&message, DBUS)
            {
                check_owner(&message)?;
            }
        }
        // User interaction has no deadline. Dropping the private connection
        // releases the subscriptions and any outstanding request.
        bus.read(-1).map_err(DialogError)?;
    }
}

fn subscribe(bus: &Bus) -> Result<(), DialogError> {
    const RESPONSE: &CStr = c"type='signal',sender='org.freedesktop.portal.Desktop',interface='org.freedesktop.portal.Request',member='Response'";
    const OWNER: &CStr = c"type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.portal.Desktop'";
    let response = Message::new_call(DBUS, c"/org/freedesktop/DBus", DBUS, c"AddMatch")
        .map_err(DialogError)?;
    // Both subscriptions use the same header. Copy it before appending
    // either body. Each call still gets its own serial, timeout and reply.
    // SAFETY: the empty message is live and a successful copy is owned.
    let owner = unsafe { dbus_message_copy(response.0) };
    if owner.is_null() {
        return Err(DialogError::new(ALLOCATION_FAILED));
    }
    for (mut msg, rule) in [(response, RESPONSE), (Message(owner), OWNER)] {
        msg.append(|args| args.string(rule)).map_err(DialogError)?;
        bus.request(msg, 5_000).map_err(DialogError)?;
    }
    Ok(())
}

fn open_file(title: &str) -> Result<Message, String> {
    let mut msg = Message::new_call(
        PORTAL,
        c"/org/freedesktop/portal/desktop",
        c"org.freedesktop.portal.FileChooser",
        c"OpenFile",
    )?;
    // "deadlib_" + decimal u32 + "_" + decimal u64 + NUL.
    let mut buffer = [0; 40];
    write!(
        &mut buffer[..],
        "deadlib_{}_{}",
        std::process::id(),
        NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)
    )
    .unwrap();
    let token = CStr::from_bytes_until_nul(&buffer).unwrap();
    // The public folder picker has already rejected interior NULs.
    let mut short = [0; 256];
    let long;
    let title = if title.len() < short.len() {
        short[..title.len()].copy_from_slice(title.as_bytes());
        CStr::from_bytes_with_nul(&short[..=title.len()]).unwrap()
    } else {
        long = CString::new(title).unwrap();
        &long
    };
    msg.append(|args| {
        args.string(c"")?;
        args.string(title)?;
        args.container(b'a', Some(c"{sv}"), |opts| {
            opts.property(c"handle_token", c"s", |v| v.string(token))?;
            opts.property(c"directory", c"b", |v| v.boolean(true))?;
            opts.property(c"multiple", c"b", |v| v.boolean(false))
        })
    })?;
    Ok(msg)
}

fn sender_matches(message: &Message, expected: &CStr) -> bool {
    // MatchRule's non-strict well-known sender check. The bus resolves
    // well-known names to unique senders for the installed match rules.
    // SAFETY: the message owns a live reference throughout the call.
    let ptr = unsafe { dbus_message_get_sender(message.0) };
    if ptr.is_null() {
        return true;
    }
    // SAFETY: the returned name is borrowed from the live message.
    let name = unsafe { CStr::from_ptr(ptr) };
    name.to_bytes().starts_with(b":") || name == expected
}

fn check_owner(message: &Message) -> Result<(), DialogError> {
    let name = expect(message.args(), b's', 0)?;
    let old = expect(name.next(), b's', 1)?;
    let new = expect(old.next(), b's', 2)?;
    let old = old.text();
    if name.text() == Some(PORTAL) && old != Some(c"") && old != new.text() {
        return Err(DialogError::new(
            "Folder portal exited while choosing a directory",
        ));
    }
    Ok(())
}

fn parse_response(message: &Message) -> Result<Option<PathBuf>, DialogError> {
    let mut status = expect(message.args(), b'u', 0)?;
    let mut code = 0u32;
    // SAFETY: the type check above establishes that the value is a u32.
    unsafe {
        shared::dbus_message_iter_get_basic(&mut status.0, (&mut code as *mut u32).cast());
    }
    let results = expect(status.next(), b'a', 1)?;
    match code {
        0 => path_from_uri(single_uri(results)?).map(Some),
        1 => Ok(None),
        code => Err(DialogError(format!(
            "Folder portal failed (response {code})"
        ))),
    }
}

fn single_uri(results: Iter<'_>) -> Result<&str, DialogError> {
    let mut entries = results.child(b'a').unwrap();
    let mut uris = None;
    // D-Bus arrays are homogeneous. Only inspect the value for the last
    // "uris" key, matching the old property map on duplicate keys.
    while let Some(mut key) = entries.child(b'e') {
        if key.kind() != b's' {
            break;
        }
        if key.text() == Some(c"uris") {
            uris = key.next().child(b'v');
        }
        entries = entries.next();
    }
    if let Some(item) = uris.and_then(|v| v.array_of(b's')) {
        if let Some(uri) = item.string()
            && item.next().kind() == 0
        {
            return Ok(uri);
        }
        return Err(DialogError::new(
            "Folder portal must return exactly one directory",
        ));
    }
    Err(DialogError::new("Folder portal returned no URI array"))
}

fn expect(mut arg: Iter<'_>, kind: u8, index: usize) -> Result<Iter<'_>, DialogError> {
    let found = arg.kind();
    if found == kind {
        Ok(arg)
    } else {
        Err(mismatch(index, kind, found))
    }
}

#[cold]
fn mismatch(index: usize, expected: u8, found: u8) -> DialogError {
    fn name(kind: u8) -> &'static str {
        match kind {
            b'v' => "Variant",
            b'a' => "Array/Dict",
            b'r' => "Struct",
            b's' => "String",
            b'e' => "Dict entry",
            b'o' => "Path",
            b'g' => "Signature",
            b'h' => "File",
            b'b' => "bool",
            b'y' => "u8",
            b'n' => "i16",
            b'i' => "i32",
            b'x' => "i64",
            b'q' => "u16",
            b'u' => "u32",
            b't' => "u64",
            b'd' => "f64",
            _ => "nothing",
        }
    }
    use std::fmt::Write as _;
    let expected = name(expected);
    let found = name(found);
    // All parsed positions have one digit. Reserve the exact error length.
    let mut message = String::with_capacity(
        "D-Bus argument type mismatch at position 0: expected , found ".len()
            + expected.len()
            + found.len(),
    );
    write!(
        message,
        "D-Bus argument type mismatch at position {index}: expected {expected}, found {found}"
    )
    .unwrap();
    DialogError(message)
}

#[cfg(test)]
pub(super) fn test_response(
    code: Option<u32>,
    uris: Option<Vec<String>>,
) -> Result<Option<PathBuf>, DialogError> {
    unsafe extern "C" {
        fn dbus_message_new_signal(path: Str, iface: Str, member: Str) -> Ptr;
    }
    // SAFETY: initialize libdbus before creating a signal with valid static names.
    let mut msg = unsafe {
        assert_ne!(shared::dbus_threads_init_default(), 0);
        let ptr = dbus_message_new_signal(
            c"/request/test".as_ptr(),
            REQUEST.as_ptr(),
            c"Response".as_ptr(),
        );
        assert!(!ptr.is_null());
        Message(ptr)
    };
    msg.append(|args| {
        let Some(code) = code else {
            return args.string(c"not a status");
        };
        // SAFETY: the iterator is open for appending and code is a u32.
        shared::check(unsafe {
            shared::dbus_message_iter_append_basic(args, b'u'.into(), (&code as *const u32).cast())
        })?;
        args.container(b'a', Some(c"{sv}"), |results| {
            if let Some(uris) = uris {
                results.property(c"uris", c"as", |v| {
                    v.container(b'a', Some(c"s"), |a| {
                        for uri in uris {
                            a.string(&CString::new(uri).unwrap())?;
                        }
                        Ok(())
                    })
                })?;
            }
            Ok(())
        })
    })
    .unwrap();
    parse_response(&msg)
}
