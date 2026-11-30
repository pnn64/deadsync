use deadlib_audio_decode_wav::{AdpcmReader, Error, Reader, ReaderOptions};
use std::cell::Cell;
use std::io::{self, BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::rc::Rc;

fn chunk(id: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
    if bytes.len() & 1 != 0 {
        out.push(0);
    }
    out
}

fn format() -> Vec<u8> {
    chunk(
        b"fmt ",
        &[1, 0, 1, 0, 0x80, 0xbb, 0, 0, 0, 0x77, 1, 0, 2, 0, 16, 0],
    )
}

fn data(samples: &[i16]) -> Vec<u8> {
    chunk(
        b"data",
        &samples
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    )
}

fn riff(body: &[u8]) -> Vec<u8> {
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32 + 4).to_le_bytes());
    out.extend(b"WAVE");
    out.extend(body);
    out
}

fn flat(samples: &[i16]) -> Vec<u8> {
    riff(&[format(), data(samples)].concat())
}

#[test]
fn flat_packets_borrow_input_leave_scratch_untouched_and_consume_callback_errors() {
    let bytes = flat(&[100, -200, 300, -400]);
    let mut reader = Reader::new(Cursor::new(bytes.as_slice())).unwrap();
    let mut scratch = vec![9, 8, 7];
    let storage = (scratch.as_ptr(), scratch.capacity());
    let result = reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet.as_ptr(), bytes[44..].as_ptr());
            assert_eq!(packet, &[100, 0, 56, 255]);
            Err::<(), _>("consumer rejected the packet")
        })
        .unwrap();
    assert_eq!(result, Err("consumer rejected the packet"));
    assert_eq!(reader.position(), 2);
    reader
        .read_frames_with(usize::MAX, &mut scratch, |packet| {
            assert_eq!(packet.as_ptr(), bytes[48..].as_ptr());
            assert_eq!(packet, &[44, 1, 112, 254]);
        })
        .unwrap();
    assert_eq!(reader.position(), 4);
    assert_eq!(
        reader
            .read_frames_with(1, &mut scratch, |packet| packet.len())
            .unwrap(),
        0
    );
    reader.seek_frame(1).unwrap();
    assert_eq!(
        reader
            .read_frames_with(0, &mut scratch, |packet| packet.len())
            .unwrap(),
        0
    );
    assert_eq!(reader.position(), 1);
    assert_eq!(scratch, [9, 8, 7]);
    assert_eq!((scratch.as_ptr(), scratch.capacity()), storage);
}

struct Counted {
    inner: Cursor<Vec<u8>>,
    reads: Rc<Cell<usize>>,
}

impl Read for Counted {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        self.inner.read(out)
    }
}

impl Seek for Counted {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.inner.seek(from)
    }
}

#[test]
fn opening_final_data_retains_buffered_audio() {
    let bytes = flat(&[100, -200, 300, -400]);
    let capacity = bytes.len();
    let reads = Rc::new(Cell::new(0));
    let source = Counted {
        inner: Cursor::new(bytes),
        reads: reads.clone(),
    };
    let mut reader = Reader::new(BufReader::with_capacity(capacity, source)).unwrap();
    let opening_reads = reads.get();
    let mut scratch = Vec::new();
    reader
        .read_frames_with(4, &mut scratch, |packet| {
            assert_eq!(packet, &[100, 0, 56, 255, 44, 1, 112, 254]);
        })
        .unwrap();
    assert_eq!(reads.get(), opening_reads);
    assert_eq!(scratch.capacity(), 0);
}

#[test]
fn short_input_buffer_uses_reusable_scratch_for_a_complete_packet() {
    let bytes = flat(&[100, -200, 300, -400]);
    let source = BufReader::with_capacity(3, Cursor::new(bytes.as_slice()));
    let mut reader = Reader::new(source).unwrap();
    let mut scratch = Vec::with_capacity(16);
    scratch.extend([9, 8]);
    let storage = scratch.as_ptr();
    reader
        .read_frames_with(3, &mut scratch, |packet| {
            assert_eq!(packet.as_ptr(), storage);
            assert_eq!(packet, &[100, 0, 56, 255, 44, 1]);
        })
        .unwrap();
    assert_eq!(reader.position(), 3);
    assert_eq!(scratch, [100, 0, 56, 255, 44, 1]);
    assert_eq!(scratch.as_ptr(), storage);
}

#[derive(Default)]
struct Faults {
    interrupt_fill: Cell<bool>,
    interrupt_read: Cell<bool>,
    fail_fill: Cell<bool>,
}

struct ShortInput {
    inner: Cursor<Vec<u8>>,
    faults: Rc<Faults>,
}

impl Read for ShortInput {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.faults.interrupt_read.replace(false) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let length = out.len().min(1);
        self.inner.read(&mut out[..length])
    }
}

impl BufRead for ShortInput {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.faults.interrupt_fill.replace(false) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.faults.fail_fill.replace(false) {
            return Err(io::Error::other("buffer failure"));
        }
        let bytes = self.inner.fill_buf()?;
        Ok(&bytes[..bytes.len().min(1)])
    }

    fn consume(&mut self, bytes: usize) {
        self.inner.consume(bytes);
    }
}

impl Seek for ShortInput {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.inner.seek(from)
    }
}

#[test]
fn interruptions_retry_but_incomplete_packets_never_call_the_consumer() {
    let mut bytes = flat(&[100, -200, 300, -400]);
    bytes.truncate(50);
    let faults = Rc::new(Faults::default());
    let source = ShortInput {
        inner: Cursor::new(bytes),
        faults: faults.clone(),
    };
    let mut reader = Reader::with_options(
        source,
        ReaderOptions {
            allow_truncated_final_data: true,
            ..ReaderOptions::default()
        },
    )
    .unwrap();
    faults.interrupt_fill.set(true);
    faults.interrupt_read.set(true);
    let mut scratch = Vec::new();
    reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet, &[100, 0, 56, 255])
        })
        .unwrap();
    assert!(!faults.interrupt_fill.get());
    assert!(!faults.interrupt_read.get());
    let called = Cell::new(false);
    assert!(matches!(
        reader.read_frames_with(2, &mut scratch, |_| called.set(true)),
        Err(Error::Truncated)
    ));
    assert!(!called.get());
    assert_eq!(reader.position(), 2);
    assert!(matches!(
        reader.read_frames_with(0, &mut scratch, |_| called.set(true)),
        Err(Error::Invalid(_))
    ));
    assert!(!called.get());
    reader.seek_frame(0).unwrap();
    reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet, &[100, 0, 56, 255])
        })
        .unwrap();
    faults.fail_fill.set(true);
    assert!(matches!(
        reader.read_frames_with(1, &mut scratch, |_| called.set(true)),
        Err(Error::Io(_))
    ));
    assert!(!called.get());
    assert!(matches!(
        reader.read_frames_with(1, &mut scratch, |_| called.set(true)),
        Err(Error::Invalid(_))
    ));
    reader.seek_frame(2).unwrap();
    reader
        .read_frames_with(1, &mut scratch, |packet| assert_eq!(packet, &[44, 1]))
        .unwrap();
}

#[test]
fn segmented_audio_uses_scratch_and_seeks_restore_held_frames() {
    let list = [
        b"wavl".to_vec(),
        data(&[100]),
        chunk(b"slnt", &2u32.to_le_bytes()),
        data(&[-200]),
    ]
    .concat();
    let bytes = riff(
        &[
            format(),
            chunk(b"fact", &4u32.to_le_bytes()),
            chunk(b"LIST", &list),
        ]
        .concat(),
    );
    let mut reader = Reader::new(Cursor::new(bytes.as_slice())).unwrap();
    let mut scratch = Vec::with_capacity(16);
    let storage = scratch.as_ptr();
    reader
        .read_frames_with(4, &mut scratch, |packet| {
            assert_eq!(packet.as_ptr(), storage);
            assert_eq!(packet, &[100, 0, 100, 0, 100, 0, 56, 255]);
        })
        .unwrap();
    reader.seek_frame(1).unwrap();
    reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet, &[100, 0, 100, 0])
        })
        .unwrap();
    assert_eq!(reader.position(), 3);
}

#[test]
fn nonfinal_data_and_metadata_inventory_keep_their_seek_behavior() {
    for chunks in [
        vec![format(), data(&[100, -200]), chunk(b"JUNK", &[1, 2, 3])],
        vec![data(&[100, -200]), format(), chunk(b"JUNK", &[1, 2, 3])],
    ] {
        let bytes = riff(&chunks.concat());
        let mut reader = Reader::new(Cursor::new(bytes.as_slice())).unwrap();
        let metadata = *reader.chunks().iter().find(|c| c.id == *b"JUNK").unwrap();
        let mut payload = [0; 3];
        assert_eq!(reader.read_metadata(metadata, &mut payload).unwrap(), 3);
        assert_eq!(payload, [1, 2, 3]);
        let mut scratch = Vec::new();
        reader
            .read_frames_with(2, &mut scratch, |packet| {
                assert_eq!(packet, &[100, 0, 56, 255])
            })
            .unwrap();
        assert_eq!(reader.position(), 2);
    }
}

#[test]
fn replacing_buffer_preserves_unread_audio_frame_position_and_metadata() {
    let bytes = riff(
        &[
            format(),
            chunk(b"JUNK", &[1, 2, 3]),
            data(&[100, -200, 300, -400, 500]),
        ]
        .concat(),
    );
    let mut prefixed = vec![0x5a; 19];
    prefixed.extend(bytes);
    let mut source = Cursor::new(prefixed);
    source.set_position(19);
    let mut reader = Reader::new(BufReader::with_capacity(128, source)).unwrap();
    let metadata = *reader.chunks().iter().find(|c| c.id == *b"JUNK").unwrap();
    let mut scratch = Vec::new();
    reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet, &[100, 0, 56, 255])
        })
        .unwrap();
    // The source has read ahead; an equal capacity must still preserve the
    // current byte position rather than resume at the underlying file cursor.
    let mut reader = reader.with_buffer_capacity(128).unwrap();
    assert_eq!(reader.position(), 2);
    assert_eq!(reader.frames().unwrap(), 5);
    assert!(reader.chunks().contains(&metadata));
    reader
        .read_frames_with(1, &mut scratch, |packet| assert_eq!(packet, &[44, 1]))
        .unwrap();
    let mut payload = [0; 3];
    assert_eq!(reader.read_metadata(metadata, &mut payload).unwrap(), 3);
    assert_eq!(payload, [1, 2, 3]);
    let mut reader = reader.with_buffer_capacity(7).unwrap();
    assert_eq!(reader.position(), 3);
    reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet, &[112, 254, 244, 1])
        })
        .unwrap();
    reader.seek_frame(1).unwrap();
    let mut reader = reader.with_buffer_capacity(4).unwrap();
    reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet, &[56, 255, 44, 1])
        })
        .unwrap();
    assert_eq!(reader.position(), 3);
}

#[test]
fn replacing_buffer_preserves_failed_state_until_a_frame_seek() {
    let mut bytes = flat(&[100, -200, 300, -400]);
    bytes.truncate(50);
    let mut reader = Reader::with_options(
        BufReader::with_capacity(8, Cursor::new(bytes)),
        ReaderOptions {
            allow_truncated_final_data: true,
            ..ReaderOptions::default()
        },
    )
    .unwrap();
    let mut scratch = Vec::new();
    reader.read_frames_with(2, &mut scratch, |_| ()).unwrap();
    let called = Cell::new(false);
    assert!(matches!(
        reader.read_frames_with(2, &mut scratch, |_| called.set(true)),
        Err(Error::Truncated)
    ));
    let mut reader = reader.with_buffer_capacity(5).unwrap();
    assert_eq!(reader.position(), 2);
    assert!(matches!(
        reader.read_frames_with(0, &mut scratch, |_| called.set(true)),
        Err(Error::Invalid(_))
    ));
    assert!(!called.get());
    reader.seek_frame(0).unwrap();
    reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet, &[100, 0, 56, 255])
        })
        .unwrap();
}

#[test]
fn successful_metadata_read_does_not_recover_failed_audio() {
    let mut bytes = riff(
        &[
            format(),
            chunk(b"JUNK", &[1, 2, 3]),
            data(&[100, -200, 300, -400]),
        ]
        .concat(),
    );
    bytes.truncate(bytes.len() - 2);
    let mut reader = Reader::with_options(
        BufReader::with_capacity(8, Cursor::new(bytes)),
        ReaderOptions {
            allow_truncated_final_data: true,
            ..ReaderOptions::default()
        },
    )
    .unwrap();
    let metadata = *reader.chunks().iter().find(|c| c.id == *b"JUNK").unwrap();
    let mut scratch = Vec::new();
    reader.read_frames_with(2, &mut scratch, |_| ()).unwrap();
    let called = Cell::new(false);
    assert!(matches!(
        reader.read_frames_with(2, &mut scratch, |_| called.set(true)),
        Err(Error::Truncated)
    ));
    let mut payload = [0; 3];
    assert_eq!(reader.read_metadata(metadata, &mut payload).unwrap(), 3);
    assert_eq!(payload, [1, 2, 3]);
    assert_eq!(reader.position(), 2);
    assert!(matches!(
        reader.read_frames_with(0, &mut scratch, |_| called.set(true)),
        Err(Error::Invalid(_))
    ));
    assert!(!called.get());
    reader.seek_frame(0).unwrap();
    reader
        .read_frames_with(2, &mut scratch, |packet| {
            assert_eq!(packet, &[100, 0, 56, 255])
        })
        .unwrap();
}

#[test]
fn encoded_inventory_keeps_native_frame_apis_unsupported_before_codec_wrapping() {
    // A header-only mono IMA block contains the single predictor sample 12345.
    let format = [
        17, 0, 1, 0, 0x40, 0x1f, 0, 0, 0, 0x7d, 0, 0, 4, 0, 4, 0, 2, 0, 1, 0,
    ];
    let encoded = data(&[12_345, 0]);
    for segmented in [false, true] {
        let audio = if segmented {
            chunk(b"LIST", &[b"wavl".as_slice(), &encoded].concat())
        } else {
            encoded.clone()
        };
        let bytes = riff(
            &[
                chunk(b"fmt ", &format),
                chunk(b"fact", &1u32.to_le_bytes()),
                audio,
            ]
            .concat(),
        );
        let mut reader = Reader::new(Cursor::new(bytes.as_slice())).unwrap();
        assert!(matches!(
            reader.frames(),
            Err(Error::Unsupported("encoded audio requires its own decoder"))
        ));
        assert!(matches!(
            reader.seek_frame(0),
            Err(Error::Unsupported("encoded audio requires its own decoder"))
        ));
        assert!(matches!(
            reader.read_frames(&mut [0; 2]),
            Err(Error::Unsupported("encoded audio requires its own decoder"))
        ));
        let called = Cell::new(false);
        assert!(matches!(
            reader.read_frames_with(0, &mut Vec::new(), |_| called.set(true)),
            Err(Error::Unsupported("encoded audio requires its own decoder"))
        ));
        assert!(!called.get());
        let mut decoded = AdpcmReader::from_reader(reader).unwrap();
        assert_eq!(decoded.frames(), 1);
        let mut sample = [0];
        assert_eq!(decoded.read_i16(&mut sample).unwrap(), 1);
        assert_eq!(sample, [12_345]);
        decoded.seek_frame(0).unwrap();
        assert_eq!(decoded.read_i16(&mut sample).unwrap(), 1);
        assert_eq!(sample, [12_345]);
    }
}
