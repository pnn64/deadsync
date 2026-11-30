use deadlib_audio_decode_wav::{
    Container, Error, Limits, Reader, ReaderOptions, SampleFormat, Spec, Wave, WriteOptions, Writer,
};
use std::io::Cursor;

fn playback_options() -> ReaderOptions {
    ReaderOptions {
        allow_truncated_final_data: true,
        ..ReaderOptions::default()
    }
}

fn pcm16(container: Container) -> (Vec<u8>, usize) {
    let mut writer = Writer::new(
        Cursor::new(Vec::new()),
        Spec::new(SampleFormat::I16, 1, 48_000),
        WriteOptions {
            container,
            auto_rf64: false,
            ..WriteOptions::default()
        },
        &[],
    )
    .unwrap();
    writer
        .write_integers(&[100, -200, 300, -400, 500, -600])
        .unwrap();
    let bytes = writer.finish().unwrap().into_inner();
    let data = Wave::parse(&bytes).unwrap().data_offset().unwrap() as usize;
    (bytes, data)
}

fn chunk(id: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
    if bytes.len() & 1 != 0 {
        out.push(0);
    }
    out
}

fn format(bits: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(48_000u32.to_le_bytes());
    out.extend((48_000u32 * u32::from(bits / 8)).to_le_bytes());
    out.extend((bits / 8).to_le_bytes());
    out.extend(bits.to_le_bytes());
    out
}

fn riff(body: &[u8]) -> Vec<u8> {
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32 + 4).to_le_bytes());
    out.extend(b"WAVE");
    out.extend(body);
    out
}

#[test]
fn strict_constructors_reject_physically_short_audio() {
    let (mut bytes, data) = pcm16(Container::Riff);
    bytes.truncate(data + 6);
    assert!(matches!(
        Reader::new(Cursor::new(&bytes)),
        Err(Error::Truncated)
    ));
    assert!(matches!(
        Reader::with_limits(Cursor::new(&bytes), Limits::default()),
        Err(Error::Truncated)
    ));
    assert!(matches!(
        Reader::with_options(Cursor::new(&bytes), ReaderOptions::default()),
        Err(Error::Truncated)
    ));
}

#[test]
fn truncated_final_data_preserves_prefix_count_error_and_seek() {
    for container in [
        Container::Riff,
        Container::Rifx,
        Container::Rf64,
        Container::Bw64,
    ] {
        let (mut bytes, data) = pcm16(container);
        bytes.truncate(data + 6);
        // Chunk offsets are relative to the form, while physical EOF is absolute.
        let mut prefixed = vec![0xa5; 17];
        prefixed.extend(bytes);
        let mut source = Cursor::new(prefixed);
        source.set_position(17);
        let mut reader = Reader::with_options(source, playback_options()).unwrap();
        assert_eq!(reader.container(), container);
        assert_eq!(reader.frames().unwrap(), 6);
        let mut prefix = [0; 3];
        assert_eq!(reader.read_i16(&mut prefix).unwrap(), 3);
        assert_eq!(prefix, [100, -200, 300]);
        assert_eq!(reader.position(), 3);
        assert!(matches!(
            reader.read_i16(&mut prefix),
            Err(Error::Truncated)
        ));
        assert!(matches!(
            reader.read_i16(&mut prefix),
            Err(Error::Invalid(_))
        ));
        reader.seek_frame(1).unwrap();
        assert_eq!(reader.read_i16(&mut prefix[..2]).unwrap(), 2);
        assert_eq!(&prefix[..2], &[-200, 300]);
        reader.seek_frame(6).unwrap();
        assert_eq!(reader.read_i16(&mut prefix).unwrap(), 0);
        assert!(reader.seek_frame(7).is_err());
    }
}

#[test]
fn odd_final_payload_can_be_deferred_but_missing_padding_alone_cannot() {
    let body = [
        chunk(b"fmt ", &format(8)),
        chunk(b"data", &[0, 64, 128, 192, 255]),
    ]
    .concat();
    let bytes = riff(&body);
    let data = Wave::parse(&bytes).unwrap().data_offset().unwrap() as usize;
    let mut reader =
        Reader::with_options(Cursor::new(&bytes[..data + 3]), playback_options()).unwrap();
    assert_eq!(reader.frames().unwrap(), 5);
    let mut prefix = [0; 3];
    assert_eq!(reader.read_frames(&mut prefix).unwrap(), 3);
    assert_eq!(prefix, [0, 64, 128]);
    assert!(matches!(
        reader.read_frames(&mut prefix),
        Err(Error::Truncated)
    ));
    assert!(matches!(
        Reader::with_options(Cursor::new(&bytes[..bytes.len() - 1]), playback_options()),
        Err(Error::Truncated)
    ));
}

#[test]
fn playback_option_rejects_truncated_headers_metadata_and_nonfinal_data() {
    let body = [
        chunk(b"fmt ", &format(16)),
        chunk(b"data", &[1, 0, 2, 0, 3, 0]),
        chunk(b"JUNK", &[10, 20, 30, 40]),
    ]
    .concat();
    let bytes = riff(&body);
    let data = Wave::parse(&bytes).unwrap().data_offset().unwrap() as usize;
    for length in [10, 25, data - 1, data + 2, bytes.len() - 2] {
        assert!(matches!(
            Reader::with_options(Cursor::new(&bytes[..length]), playback_options()),
            Err(Error::Truncated)
        ));
    }
    // Missing audio does not relax PCM geometry or the supplied parser budget.
    let body = [chunk(b"fmt ", &format(16)), chunk(b"data", &[1, 0, 2])].concat();
    let bytes = riff(&body);
    assert!(matches!(
        Reader::with_options(Cursor::new(&bytes[..46]), playback_options()),
        Err(Error::Invalid("partial PCM frame"))
    ));
    let (bytes, _) = pcm16(Container::Riff);
    assert!(matches!(
        Reader::with_options(
            Cursor::new(&bytes),
            ReaderOptions {
                limits: Limits {
                    chunks: 1,
                    ..Limits::default()
                },
                ..playback_options()
            },
        ),
        Err(Error::Limit("chunk count"))
    ));
}

#[test]
fn playback_option_keeps_wavl_indexing_strict() {
    let list = [b"wavl".as_slice(), &chunk(b"data", &[1, 0, 2, 0, 3, 0])].concat();
    let body = [
        chunk(b"fmt ", &format(16)),
        chunk(b"fact", &3u32.to_le_bytes()),
        chunk(b"LIST", &list),
    ]
    .concat();
    let bytes = riff(&body);
    assert_eq!(
        Reader::new(Cursor::new(&bytes)).unwrap().frames().unwrap(),
        3
    );
    assert!(matches!(
        Reader::with_options(Cursor::new(&bytes[..bytes.len() - 2]), playback_options()),
        Err(Error::Truncated)
    ));
}
