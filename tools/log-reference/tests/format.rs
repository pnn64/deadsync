use deadlib_log::{Logger, Record, with_file_context};
use log::Log as _;
#[path = "../../../crates/deadlib-platform/src/logging/filter.rs"]
mod filter;
use filter::PlatformFilter;
use std::{
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Captured {
    writes: Vec<Vec<u8>>,
    flushes: usize,
}
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Captured>>);
impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().writes.push(bytes.to_vec());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().flushes += 1;
        Ok(())
    }
}
impl Capture {
    fn take(&self) -> Captured {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn reference_logger(writer: Capture, path: Option<PathBuf>) -> env_logger::Logger {
    let mut builder = env_logger::builder();
    builder
        .format(move |buf, record| {
            let mut format = env_logger::fmt::ConfigurableFormat::default();
            match &path {
                Some(path) => {
                    format.suffix("").format(buf, record)?;
                    writeln!(buf, " [file: {}]", path.display())
                }
                None => format.format(buf, record),
            }
        })
        .filter_level(log::LevelFilter::Trace)
        .filter_module("calloop", log::LevelFilter::Warn)
        .filter_module("ureq_proto::util", log::LevelFilter::Off)
        .filter_module("ureq_proto", log::LevelFilter::Debug)
        .filter_module("ureq", log::LevelFilter::Debug)
        .target(env_logger::Target::Pipe(Box::new(writer)));
    builder.build()
}

const LEVELS: [(log::Level, deadlib_log::Level); 5] = [
    (log::Level::Error, deadlib_log::Level::Error),
    (log::Level::Warn, deadlib_log::Level::Warn),
    (log::Level::Info, deadlib_log::Level::Info),
    (log::Level::Debug, deadlib_log::Level::Debug),
    (log::Level::Trace, deadlib_log::Level::Trace),
];

fn body(bytes: &[u8]) -> &[u8] {
    let space = bytes.iter().position(|&b| b == b' ').unwrap();
    assert_eq!(bytes[0], b'[');
    &bytes[space..]
}

#[test]
fn native_filters_match_longest_prefix_rules_at_every_level() {
    let native = Logger::new(PlatformFilter, Capture::default());
    let reference = reference_logger(Capture::default(), None);
    for target in [
        "",
        "startup",
        "deadlib_audio",
        "calloop",
        "calloopish",
        "ureq",
        "ureq_proto",
        "ureq_proto::util",
        "ureq_proto::util::record",
        "ureq_proto::utility",
        "ureq_proto::other",
        "Ureq_proto::util",
        "unrelated",
        "?",
    ] {
        for (level, level_native) in LEVELS {
            let meta = log::Metadata::builder().target(target).level(level).build();
            assert_eq!(
                native.enabled(level_native, target),
                reference.enabled(&meta),
                "{target} {level}"
            );
        }
    }
}

#[test]
fn native_format_and_sink_match_reference_with_context_and_controls() {
    let fixtures = [
        "",
        "literal message",
        "line 1\nline 2",
        "trailing\n",
        "\n\n",
        "CRLF\r\nend",
        "tab\tform feed\x0c",
        "Se\u{f1}orita / \u{65e5}\u{672c}\u{8a9e} / \u{1f600}",
        "\x1b[32mgreen\x1b[0m and plain",
        "non-printing \0\x07\x0b\x7f controls",
        "color \x1b[1;34mblue\x1b[m\nnext",
        "plain unicode \u{80}\u{9b}\u{feff}",
    ];
    for path in [None, Some(PathBuf::from("Songs/Se\u{f1}orita/track.ogg"))] {
        let original = Capture::default();
        let current = Capture::default();
        let reference = reference_logger(original.clone(), path.clone());
        let native = Logger::new(PlatformFilter, current.clone());
        let emit = |logger: &dyn log::Log, target, level, text: &str| {
            logger.log(
                &log::Record::builder()
                    .target(target)
                    .level(level)
                    .args(format_args!("{text}"))
                    .build(),
            );
        };
        let emit_native = |target, level_native, text: &str| {
            native.log(Record::new(level_native, target, format_args!("{text}")));
        };
        for target in ["", "startup", "deadlib_audio_decode"] {
            for (level, level_native) in LEVELS {
                for text in fixtures {
                    emit(&reference, target, level, text);
                    if let Some(path) = &path {
                        with_file_context(path, || emit_native(target, level_native, text));
                    } else {
                        emit_native(target, level_native, text);
                    }
                }
            }
        }
        // A deterministic mixture of ordinary text, whitespace,
        // Unicode, colors, and nonprinting characters.
        let tokens = [
            "plain",
            "\n",
            "\r\n",
            "\t",
            "\u{03c0}",
            "\u{1f600}",
            "\x1b[31mred\x1b[0m",
            "\x1b[34mblue\x1b[m",
            "\0",
            "\x07",
            "\x7f",
        ];
        let mut rng = 0x1234_5678u32;
        for _ in 0..128 {
            let mut text = String::new();
            for _ in 0..12 {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                text.push_str(tokens[(rng as usize) % tokens.len()]);
            }
            emit(&reference, "startup", log::Level::Info, &text);
            if let Some(path) = &path {
                with_file_context(path, || {
                    emit_native("startup", deadlib_log::Level::Info, &text)
                });
            } else {
                emit_native("startup", deadlib_log::Level::Info, &text);
            }
        }
        // Explicit flush is a no-op: each emitted record was flushed.
        reference.flush();
        native.flush();
        let old = original.take();
        let new = current.take();
        assert_eq!(old.writes.len(), new.writes.len());
        assert_eq!(old.flushes, new.flushes);
        assert_eq!(new.flushes, new.writes.len());
        for (a, b) in old.writes.iter().zip(&new.writes) {
            assert_eq!(
                body(a),
                body(b),
                "reference={:?}, native={:?}",
                String::from_utf8_lossy(a),
                String::from_utf8_lossy(b)
            );
        }
    }
}
