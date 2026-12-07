use deadlib_archive::zip::{ArchiveOffset, Config, ZipArchive};
use std::io::{Cursor, Read, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn compare(bytes: &[u8]) {
    let mut native = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut reference = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(native.len(), reference.len());
    assert_eq!(
        native.file_names().map(|n| n.unwrap()).collect::<Vec<_>>(),
        reference
            .file_names()
            .map(|n| n.unwrap())
            .collect::<Vec<_>>(),
    );
    native.validate_headers().unwrap();
    // Read in reverse order and then forward to exercise random access and
    // decoder scratch reuse, even after an entry is opened and dropped early.
    for i in (0..native.len()).rev().chain(0..native.len()) {
        {
            let mut a = native.by_index_raw(i).unwrap();
            let mut b = reference.by_index_raw(i).unwrap();
            let mut ax = Vec::new();
            let mut bx = Vec::new();
            a.read_to_end(&mut ax).unwrap();
            b.read_to_end(&mut bx).unwrap();
            assert_eq!(ax, bx);
        }
        let mut a = native.by_index(i).unwrap();
        let mut b = reference.by_index(i).unwrap();
        assert_eq!(a.name().unwrap(), b.name().unwrap());
        assert_eq!(a.enclosed_name(), b.enclosed_name());
        assert_eq!(a.size(), b.size());
        assert_eq!(a.compressed_size(), b.compressed_size());
        assert_eq!(a.header_start(), b.header_start());
        assert_eq!(a.crc32(), b.crc32());
        assert_eq!(a.unix_mode(), b.unix_mode());
        assert_eq!(a.is_file(), b.is_file());
        assert_eq!(a.is_dir(), b.is_dir());
        assert_eq!(a.is_symlink(), b.is_symlink());
        let mut ax = vec![0; 13.min(a.size() as usize)];
        let mut bx = vec![0; ax.len()];
        a.read_exact(&mut ax).unwrap();
        b.read_exact(&mut bx).unwrap();
        assert_eq!(ax, bx);
        a.read_to_end(&mut ax).unwrap();
        b.read_to_end(&mut bx).unwrap();
        assert_eq!(ax, bx);
    }
}

fn populate<W: Write + std::io::Seek>(zip: &mut ZipWriter<W>) {
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.add_directory("Pack/", stored).unwrap();
    zip.start_file("Pack/empty", stored).unwrap();
    zip.add_symlink("Pack/link", "empty", stored).unwrap();
    let text = b"abcdefghijklmn1234567890".repeat(13_000);
    let binary = (0..150_000u32)
        .map(|i| (i.wrapping_mul(123456789) >> 16) as u8)
        .collect::<Vec<_>>();
    for (i, level) in [1, 3, 6, 9].into_iter().enumerate() {
        let opts = stored
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(level))
            .large_file(i % 2 == 0)
            .unix_permissions(0o755);
        zip.start_file(format!("Pack/\u{03c0}-{i}.txt"), opts)
            .unwrap();
        zip.write_all(&text).unwrap();
        zip.start_file(format!("Pack/data-{i}.bin"), opts).unwrap();
        zip.write_all(&binary).unwrap();
    }
    zip.start_file("Pack/./Song/song.sm", stored).unwrap();
    zip.write_all(b"#TITLE:Song;").unwrap();
    zip.start_file("Pack/Folder/../readme.txt", stored).unwrap();
    zip.write_all(b"Read me").unwrap();
}

#[test]
fn metadata_payloads_zip64_and_comments_match_reference() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    populate(&mut writer);
    writer.set_comment("comment".repeat(9300)).unwrap();
    writer.set_raw_zip64_extensible_data_sector(Vec::new().into_boxed_slice());
    let bytes = writer.finish().unwrap().into_inner();
    compare(&bytes);
    let archive = ZipArchive::with_config(
        Config {
            archive_offset: ArchiveOffset::Known(0),
        },
        Cursor::new(&bytes),
    )
    .unwrap();
    assert_eq!(archive.len(), 13);
}

#[test]
fn streaming_data_descriptors_match_reference() {
    let mut writer = ZipWriter::new_stream(Vec::new());
    populate(&mut writer);
    let bytes = writer.finish().unwrap().into_inner();
    compare(&bytes);
}

#[test]
fn prefix_relative_offsets_and_empty_archives_match_reference() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    populate(&mut writer);
    let bytes = writer.finish().unwrap().into_inner();
    let mut embedded = vec![b'v'; 273];
    embedded.extend_from_slice(&bytes);
    compare(&embedded);
    let bytes = ZipWriter::new(Cursor::new(Vec::new()))
        .finish()
        .unwrap()
        .into_inner();
    compare(&bytes);
}

#[test]
fn embedded_zip64_with_extensible_sector_matches_reference() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    populate(&mut writer);
    writer.set_raw_zip64_extensible_data_sector(vec![b'z'; 513].into_boxed_slice());
    let bytes = writer.finish().unwrap().into_inner();
    compare(&bytes);
    let mut embedded = vec![b'v'; 273];
    embedded.extend_from_slice(&bytes);
    compare(&embedded);
}

#[test]
fn unicode_extra_names_and_crc_error_match_reference() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let raw_name = "Pack/Senorita/song.sm";
    let canonical = "Pack/Se\u{f1}orita/song.sm";
    let mut extra = vec![1];
    extra.extend_from_slice(&deadlib_compress::checksum::crc32(raw_name.as_bytes()).to_le_bytes());
    extra.extend_from_slice(canonical.as_bytes());
    let mut opts =
        zip::write::FullFileOptions::default().compression_method(CompressionMethod::Stored);
    opts.add_extra_field(0x7075, extra, true).unwrap();
    writer.start_file(raw_name, opts).unwrap();
    let payload = b"#TITLE:Independent CRC fixture;";
    writer.write_all(payload).unwrap();
    let mut bytes = writer.finish().unwrap().into_inner();
    compare(&bytes);
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    assert_eq!(archive.by_index(0).unwrap().name().unwrap(), canonical);
    let start = bytes
        .windows(payload.len())
        .position(|w| w == payload)
        .unwrap();
    bytes[start] ^= 1; // Ordinary accidental payload corruption, unchanged metadata.
    let mut native = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut reference = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut a = Vec::new();
    let mut b = Vec::new();
    let e = native.by_index(0).unwrap().read_to_end(&mut a).unwrap_err();
    let expected = reference
        .by_index(0)
        .unwrap()
        .read_to_end(&mut b)
        .unwrap_err();
    assert_eq!(e.kind(), expected.kind());
    assert_eq!(e.to_string(), expected.to_string());
    assert_eq!(a, b);
}
