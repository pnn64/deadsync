//! Isolated FileChooser. No desktop service or graphical session is needed.
use super::{response, signal};
use dbus::{
    Message,
    arg::{PropMap, prop_cast},
    blocking::Connection,
};
use std::io::Write;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/request/legacy";

pub fn serve() {
    let bus = Connection::new_session().unwrap();
    bus.request_name(PORTAL, false, true, true).unwrap();
    let channel = bus.channel();
    println!("ready");
    std::io::stdout().flush().unwrap();
    loop {
        while let Some(call) = channel.pop_message() {
            if call.msg_type() != dbus::MessageType::MethodCall {
                continue;
            }
            assert_eq!(&*call.path().unwrap(), "/org/freedesktop/portal/desktop");
            assert_eq!(
                &*call.interface().unwrap(),
                "org.freedesktop.portal.FileChooser"
            );
            assert_eq!(&*call.member().unwrap(), "OpenFile");
            let (parent, title, options): (String, String, PropMap) = call.read3().unwrap();
            assert!(parent.is_empty());
            assert_eq!(options.len(), 3);
            assert_eq!(prop_cast::<bool>(&options, "directory"), Some(&true));
            assert_eq!(prop_cast::<bool>(&options, "multiple"), Some(&false));
            let token = prop_cast::<String>(&options, "handle_token").unwrap();
            let parts: Vec<_> = token.split('_').collect();
            assert_eq!(parts.len(), 3);
            assert_eq!(parts[0], "deadlib");
            assert!(parts[1].parse::<u32>().is_ok());
            assert!(parts[2].parse::<u64>().is_ok());
            let reply = call.method_return().append1(dbus::Path::new(PATH).unwrap());
            let send = |msg: Message| {
                channel.send(msg).unwrap();
            };
            match title.as_str() {
                "error" => send(call.error(
                    &"org.freedesktop.portal.Error.Failed".into(),
                    c"chooser failed",
                )),
                "bad-path" => send(call.method_return().append1(PATH)),
                "no-path" => send(call.method_return()),
                "exit" => {
                    send(reply);
                    bus.release_name(PORTAL).unwrap();
                    bus.request_name(PORTAL, false, true, true).unwrap();
                }
                _ => {
                    if title == "early" {
                        send(
                            Message::new_signal(
                                "/request/unrelated",
                                "org.freedesktop.portal.Request",
                                "Response",
                            )
                            .unwrap()
                            .append1(1u32),
                        );
                    }
                    let mut msg = match title.as_str() {
                        "cancel" => response(1, None),
                        "failed" => response(2, None),
                        "malformed" => signal().append1("bad"),
                        "multiple" => {
                            response(0, Some(vec!["file:///a".into(), "file:///b".into()]))
                        }
                        "remote" => response(0, Some(vec!["file://remote/a".into()])),
                        "raw" => response(0, Some(vec!["file:///tmp/%ff%0A".into()])),
                        _ => response(0, Some(vec!["file:///tmp/Profile%20A".into()])),
                    };
                    if title == "unicast" {
                        msg.set_destination(call.sender());
                    }
                    if title == "early" {
                        send(msg);
                        send(reply);
                    } else {
                        send(reply);
                        send(msg);
                    }
                }
            }
            channel.flush();
        }
        if channel.read_write(None).is_err() {
            return;
        }
    }
}
