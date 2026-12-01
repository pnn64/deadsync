use deadlib_audio_decode_ogg::{PageReader, SyncMode};
use std::fs::File;
use std::io::{BufReader, Seek};
use std::path::Path;

#[derive(Clone, Copy)]
pub(crate) enum Codec {
    Flac,
    Opus,
    Vorbis,
}

pub(crate) fn path_is_ogg(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("ogg") || extension.eq_ignore_ascii_case("oga")
        })
}

/// Identify the first known codec signature in the opening BOS group.
/// Codec readers retain header validation and damaged-stream recovery. An
/// inconclusive probe returns the same file at its beginning for that fallback.
pub(crate) fn probe(file: File) -> std::io::Result<(Option<Codec>, File)> {
    let mut pages = PageReader::with_mode(BufReader::new(file), SyncMode::Capture);
    let mut codec = None;
    while let Ok(Some(page)) = pages.next_page() {
        if !page.page.header().is_bos() {
            break;
        }
        let Some(packet) = page.page.fragments().next() else {
            continue;
        };
        if !packet.starts_packet || !packet.ends_packet {
            continue;
        }
        codec = if packet.data.starts_with(b"\x7fFLAC") {
            Some(Codec::Flac)
        } else if packet.data.starts_with(b"OpusHead") {
            Some(Codec::Opus)
        } else if packet.data.starts_with(b"\x01vorbis") {
            Some(Codec::Vorbis)
        } else {
            None
        };
        if codec.is_some() {
            break;
        }
    }
    let mut file = pages.into_inner().into_inner();
    file.rewind()?;
    Ok((codec, file))
}
