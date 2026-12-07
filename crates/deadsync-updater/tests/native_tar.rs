use deadlib_archive::tar::Reader;
use std::io::{self, Read};
use tar::{Builder, EntryType, Header};

fn append(builder: &mut Builder<Vec<u8>>, mut h: Header, path: &str, data: &[u8]) {
    h.set_size(data.len() as u64);
    h.set_mode(0o755);
    h.set_cksum();
    builder.append_data(&mut h, path, data).unwrap();
}

fn archive_fixture() -> Vec<u8> {
    let mut archive = Builder::new(Vec::new());
    append(&mut archive, Header::new_old(), "package/old.txt", b"old");
    append(&mut archive, Header::new_gnu(), "package/gnu.txt", b"gnu");
    append(
        &mut archive,
        Header::new_ustar(),
        &format!("package/{}/ustar.txt", "nested".repeat(16)),
        b"ustar",
    );
    append(
        &mut archive,
        Header::new_gnu(),
        &format!("package/{}/{}.txt", "long".repeat(16), "name".repeat(20)),
        b"long name",
    );
    archive
        .append_pax_extensions([
            ("path", "package/Unicode-音楽.txt".as_bytes()),
            ("size", &b"7"[..]),
        ])
        .unwrap();
    append(
        &mut archive,
        Header::new_ustar(),
        "placeholder",
        b"pax data",
    );
    let mut dir = Header::new_gnu();
    dir.set_entry_type(EntryType::Directory);
    append(&mut archive, dir, "package/empty/", b"");
    archive.into_inner().unwrap()
}

#[derive(Debug, PartialEq, Eq)]
struct Meta {
    name: Vec<u8>,
    size: u64,
    kind: String,
    mode: Option<u32>,
    payload: Option<Vec<u8>>,
}
type Diagnostic = (io::ErrorKind, String);
fn diagnostic(e: io::Error) -> Diagnostic {
    (e.kind(), e.to_string())
}

fn reference(bytes: &[u8], read_body: bool) -> (Vec<Meta>, Option<Diagnostic>) {
    let mut archive = tar::Archive::new(bytes);
    let mut entries = Vec::new();
    let result = (|| -> io::Result<()> {
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry.path_bytes().into_owned();
            let kind = entry.header().entry_type();
            let mode = entry.header().mode().ok();
            let size = entry.size();
            let payload = if read_body && kind.is_file() {
                let mut data = Vec::new();
                entry.read_to_end(&mut data)?;
                Some(data)
            } else {
                None
            };
            entries.push(Meta {
                name: path,
                size,
                kind: format!("{kind:?}"),
                mode,
                payload,
            });
        }
        Ok(())
    })();
    (entries, result.err().map(diagnostic))
}
fn native(bytes: &[u8], read_body: bool) -> (Vec<Meta>, Option<Diagnostic>) {
    let mut reader = Reader::new(bytes);
    let mut entries = Vec::new();
    let result = (|| -> io::Result<()> {
        while let Some(entry) = reader.next_entry()? {
            let meta = entry.data();
            let payload = if read_body && meta.kind.is_file() {
                let mut data = Vec::new();
                reader
                    .by_ref()
                    .take(meta.stored_size)
                    .read_to_end(&mut data)?;
                Some(data)
            } else {
                None
            };
            entries.push(Meta {
                name: entry.path_bytes().to_vec(),
                size: meta.size,
                kind: format!("{:?}", meta.kind),
                mode: meta.mode(),
                payload,
            });
        }
        Ok(())
    })();
    (entries, result.err().map(diagnostic))
}

#[test]
fn metadata_and_payloads_match_legacy_archive_formats() {
    let bytes = archive_fixture();
    assert_eq!(native(&bytes, true), reference(&bytes, true));
    let expected = reference(&bytes, true);
    assert!(expected.1.is_none());
    assert_eq!(expected.0.len(), 6);
    // Replay all regular file ranges after a metadata-only scan.
    let mut reader = Reader::new(bytes.as_slice());
    let mut index = Vec::new();
    while let Some(entry) = reader.next_entry().unwrap() {
        index.push(entry.into_parts().unwrap());
    }
    let end = reader.position();
    let mut replay = Reader::new(bytes.as_slice());
    for ((_, meta), expected) in index.iter().zip(&expected.0) {
        replay.skip_to(meta.offset).unwrap();
        if let Some(expected) = &expected.payload {
            let mut data = Vec::new();
            assert_eq!(
                replay.copy_payload(meta.stored_size, &mut data).unwrap(),
                meta.stored_size
            );
            assert_eq!(&data, expected);
        }
    }
    replay.skip_to(end).unwrap();
    assert_eq!(replay.position(), end);
}

#[test]
fn every_truncation_and_header_checksum_error_matches_reference() {
    let bytes = archive_fixture();
    for n in 0..bytes.len() {
        assert_eq!(
            native(&bytes[..n], false),
            reference(&bytes[..n], false),
            "length={n}"
        );
    }
    let mut bad_checksum = bytes.clone();
    bad_checksum[1] ^= 1;
    assert_eq!(
        native(&bad_checksum, false),
        reference(&bad_checksum, false)
    );
}

#[test]
fn sparse_metadata_is_validated_but_not_a_regular_payload() {
    let mut builder = Builder::new(Vec::new());
    let mut header = Header::new_gnu();
    header.set_path("package/sparse.dat").unwrap();
    header.set_entry_type(EntryType::GNUSparse);
    header.set_size(512);
    header.set_mode(0o644);
    let gnu = header.as_gnu_mut().unwrap();
    gnu.sparse[0].set_offset(512);
    gnu.sparse[0].set_length(512);
    gnu.set_real_size(1024);
    header.set_cksum();
    builder.append(&header, &[42u8; 512][..]).unwrap();
    let bytes = builder.into_inner().unwrap();
    assert_eq!(native(&bytes, false), reference(&bytes, false));
    let mut reader = Reader::new(bytes.as_slice());
    let data = reader.next_entry().unwrap().unwrap().data();
    assert!(!data.kind.is_file());
    assert_eq!(data.stored_size, 512);
    assert_eq!(data.size, 1024);
}

#[test]
fn extended_sparse_metadata_preserves_the_next_header_position() {
    let mut builder = Builder::new(Vec::new());
    let mut header = Header::new_gnu();
    header.set_path("package/sparse.dat").unwrap();
    header.set_entry_type(EntryType::GNUSparse);
    header.set_size(512);
    header.set_mode(0o644);
    let gnu = header.as_gnu_mut().unwrap();
    gnu.set_real_size(1024);
    gnu.set_is_extended(true);
    header.set_cksum();
    let mut extended = tar::GnuExtSparseHeader::new();
    extended.sparse[0].set_offset(512);
    extended.sparse[0].set_length(512);
    let mut body = extended.as_bytes().to_vec();
    body.extend_from_slice(&[42u8; 512]);
    builder.append(&header, body.as_slice()).unwrap();
    append(&mut builder, Header::new_gnu(), "package/next.txt", b"next");
    let bytes = builder.into_inner().unwrap();
    assert_eq!(native(&bytes, true), reference(&bytes, true));
    let mut reader = Reader::new(bytes.as_slice());
    let sparse = reader.next_entry().unwrap().unwrap().data();
    assert_eq!(sparse.offset, 1024);
    assert_eq!(sparse.stored_size, 512);
    assert_eq!(sparse.size, 1024);
    let next = reader.next_entry().unwrap().unwrap();
    assert_eq!(next.path_bytes(), b"package/next.txt");
}

#[test]
fn fragmented_stream_and_gnu_binary_size_preserve_payload_boundaries() {
    struct Fragment<'a>(&'a [u8]);
    impl Read for Fragment<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = out.len().min(19);
            self.0.read(&mut out[..n])
        }
    }

    let mut builder = Builder::new(Vec::new());
    let mut header = Header::new_gnu();
    header.set_path("package/binary-size.txt").unwrap();
    header.set_mode(0o644);
    let size = &mut header.as_gnu_mut().unwrap().size;
    *size = [0; 12];
    size[0] = 0x80;
    size[11] = 3;
    header.set_cksum();
    builder.append(&header, &b"abc"[..]).unwrap();
    let bytes = builder.into_inner().unwrap();
    assert_eq!(native(&bytes, true), reference(&bytes, true));

    let mut reader = Reader::new(Fragment(&bytes));
    let entry = reader.next_entry().unwrap().unwrap();
    let data = entry.data();
    assert_eq!(data.size, 3);
    let mut body = Vec::new();
    assert_eq!(reader.copy_payload(data.stored_size, &mut body).unwrap(), 3);
    assert_eq!(body, b"abc");
    assert!(reader.next_entry().unwrap().is_none());
}

#[test]
fn platform_path_decoding_matches_reference() {
    let mut builder = Builder::new(Vec::new());
    let mut header = Header::new_gnu();
    header.set_path("package/name.txt").unwrap();
    header.set_size(0);
    header.set_mode(0o644);
    // A non-UTF-8 filename is representable on Unix but not Windows.
    header.as_mut_bytes()[8] = 0xff;
    header.set_cksum();
    builder.append(&header, io::empty()).unwrap();
    let bytes = builder.into_inner().unwrap();
    let mut reference = tar::Archive::new(bytes.as_slice());
    let expected = reference
        .entries()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .map(|p| p.into_owned())
        .map_err(diagnostic);
    let mut reader = Reader::new(bytes.as_slice());
    let actual = reader
        .next_entry()
        .unwrap()
        .unwrap()
        .into_parts()
        .map(|(path, _)| path)
        .map_err(diagnostic);
    assert_eq!(actual, expected);
}
