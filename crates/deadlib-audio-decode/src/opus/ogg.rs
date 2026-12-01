use deadlib_audio_decode_ogg::{Error, Limits, PacketCapture, PageHeader, PageReader, SyncMode};
use std::fs::File;
use std::io::BufReader;
use std::ops::ControlFlow;

pub(super) struct Packet<T = Vec<u8>> {
    pub data: T,
    pub serial: u32,
    pub granule: u64,
    pub last_in_page: bool,
    pub last_in_stream: bool,
    pub page_is_eos: bool,
}

type Pages = PageReader<BufReader<File>>;

pub(super) enum SeekStart {
    Beginning,
    Page,
}

pub(super) struct PacketReader {
    pages: Pages,
    capture: Option<(u32, PacketCapture)>,
    pending_page: bool,
    completed_in_page: usize,
}

impl PacketReader {
    pub fn new(file: File) -> Self {
        Self {
            pages: PageReader::with_mode(BufReader::new(file), SyncMode::Capture),
            capture: None,
            pending_page: false,
            completed_in_page: 0,
        }
    }

    pub fn into_file(self) -> File {
        self.pages.into_inner().into_inner()
    }

    pub fn read_packet(&mut self) -> Result<Option<Packet>, Error> {
        self.read_packet_reusing(Vec::new())
    }

    pub fn read_packet_reusing(&mut self, mut storage: Vec<u8>) -> Result<Option<Packet>, Error> {
        self.next_packet(|data| {
            storage.clear();
            storage.extend_from_slice(data);
            std::mem::take(&mut storage)
        })
    }

    pub fn read_packet_info(&mut self) -> Result<Option<Packet<()>>, Error> {
        self.next_packet(|_| ())
    }

    pub fn read_packet_duration(&mut self) -> Result<Option<Packet<Option<u64>>>, Error> {
        self.next_packet(packet_duration)
    }

    /// Called immediately after the first audio packet. Count only metadata
    /// from its already verified page; packets remain queued in capture order.
    pub fn initial_granule_origin<T>(
        &self,
        packet: &Packet<T>,
        first_duration: Option<u64>,
    ) -> u64 {
        let Some(mut frames) = first_duration else {
            return 0;
        };
        let Some(page) = self.pages.current_page() else {
            return 0;
        };
        if packet.granule == u64::MAX {
            return 0;
        }
        for fragment in page
            .page
            .fragments()
            .filter(|fragment| fragment.ends_packet)
            .skip(self.completed_in_page)
        {
            // A malformed later TOC must still fail when that packet is
            // decoded, after any valid prefix. Its origin is not provable.
            let Some(duration) = packet_duration(fragment.data) else {
                return 0;
            };
            frames += duration;
        }
        // RFC 7845 section 4.5: an initial EOS can trim below the packet
        // span, but a larger granule still establishes a positive origin.
        packet.granule.saturating_sub(frames)
    }

    /// Complete packets still available on the verified current page, without
    /// advancing capture or reading the file. Continued pages are excluded:
    /// capture may have discarded an unavailable leading packet fragment.
    pub fn buffered_page_frames(&self, serial: u32) -> Option<u64> {
        if !self.pending_page {
            return Some(0);
        }
        let page = self.pages.current_page()?;
        let header = page.page.header();
        // EOS can trim several packets; their TOC durations are not an audible
        // frame budget. Leave those seeks to the existing preroll path.
        if header.serial != serial || header.is_eos() || header.is_continued() {
            return None;
        }
        page.page
            .fragments()
            .filter(|fragment| fragment.ends_packet)
            .skip(self.completed_in_page)
            .try_fold(0_u64, |frames, fragment| {
                frames.checked_add(packet_duration(fragment.data)?)
            })
    }

    fn next_packet<T>(
        &mut self,
        mut data: impl FnMut(&[u8]) -> T,
    ) -> Result<Option<Packet<T>>, Error> {
        let mut skipped_bos = false;
        loop {
            // A nil EOS has no packet callback. Stop at the selected stream's
            // page completion before looking at another logical stream.
            if self
                .capture
                .as_ref()
                .is_some_and(|(_, capture)| capture.is_ended())
            {
                return Ok(None);
            }
            if !self.pending_page {
                self.completed_in_page = 0;
            }
            let page = if self.pending_page {
                self.pages.current_page()
            } else {
                self.pages.next_page()?
            };
            let Some(page) = page else { return Ok(None) };
            let header = page.page.header();

            if self.capture.is_none() {
                if header.is_bos() {
                    let opus_head = page.page.fragments().next().is_some_and(|packet| {
                        packet.starts_packet && packet.data.starts_with(super::OPUS_HEAD_MAGIC)
                    });
                    if !opus_head {
                        skipped_bos = true;
                        continue;
                    }
                } else if skipped_bos {
                    // Identification packets belong to the initial BOS group;
                    // an OpusHead-shaped later data packet cannot select it.
                    return Ok(None);
                }
                // Retain the existing first-page header-validation path for a
                // source whose first physical page lacks BOS.
            }
            let (serial, capture) = self.capture.get_or_insert_with(|| {
                (
                    header.serial,
                    PacketCapture::new(header.serial, Limits::default()),
                )
            });
            if header.serial != *serial {
                continue;
            }

            let mut packet = None;
            self.pending_page = !capture.push_page_until(page.page, page.offset, |current| {
                self.completed_in_page += 1;
                packet = Some(Packet {
                    data: data(current.data),
                    serial: header.serial,
                    granule: header.granule_position,
                    last_in_page: current.info.granule_position.is_some(),
                    last_in_stream: current.info.last_in_stream,
                    page_is_eos: header.is_eos(),
                });
                ControlFlow::Break(())
            })?;
            if packet.is_some() {
                return Ok(packet);
            }
        }
    }

    pub fn seek_granule(&mut self, serial: u32, target: u64) -> Result<SeekStart, Error> {
        self.pending_page = false;
        self.completed_in_page = 0;
        let Some(offset) = self.find_start(serial, target)? else {
            self.pages.seek(0)?;
            self.capture = None;
            return Ok(SeekStart::Beginning);
        };
        self.pages.seek(offset)?;
        self.capture = Some((serial, PacketCapture::new(serial, Limits::default())));
        Ok(SeekStart::Page)
    }

    fn find_start(&mut self, serial: u32, target: u64) -> Result<Option<u64>, Error> {
        self.pages.seek(0)?;
        let Some(mut begin) = next_boundary(&mut self.pages, serial)? else {
            return Ok(None);
        };
        if target == 0 {
            return Ok(None);
        }

        let file_size = self.pages.get_ref().get_ref().metadata()?.len();
        self.pages.seek(file_size.saturating_sub(200 * 1024))?;
        let mut end = loop {
            let Some(page) = next_boundary(&mut self.pages, serial)? else {
                return Ok(None);
            };
            if page.header.granule_position == target && !page.header.is_eos() {
                return Ok(Some(page.offset));
            }
            if page.header.granule_position > target || page.header.is_eos() {
                break page;
            }
        };

        // Preserve the established Opus pre-roll page selection. A target
        // bracketed by adjacent pages uses the later page. If scanning from a
        // midpoint skips directly to a known boundary, use the previous page
        // with a completed packet instead. An EOS granule may trim the final
        // packet, so it cannot establish that page's starting clock. Decode
        // from the preceding non-EOS boundary, or the stream beginning.
        loop {
            if end.header.sequence.wrapping_sub(begin.header.sequence) <= 1 {
                if end.header.is_eos() {
                    return Ok((begin.header.granule_position != 0).then_some(begin.offset));
                }
                return Ok(Some(end.offset));
            }
            let middle = begin.cursor.midpoint(end.cursor);
            self.pages.seek(middle)?;
            let Some(page) = next_boundary(&mut self.pages, serial)? else {
                return Ok(None);
            };
            if page.header.sequence == begin.header.sequence
                || page.header.sequence == end.header.sequence
            {
                self.pages.seek(begin.cursor)?;
                let mut offset = (begin.header.granule_position != 0).then_some(begin.offset);
                while let Some(page) = next_boundary(&mut self.pages, serial)? {
                    let header = page.header;
                    if header.granule_position == u64::MAX {
                        continue;
                    }
                    if header.granule_position >= target || header.is_eos() {
                        return Ok(offset);
                    }
                    offset = (header.granule_position != 0).then_some(page.offset);
                }
                return Ok(None);
            }
            if page.header.granule_position >= target || page.header.is_eos() {
                end = page;
            } else {
                begin = page;
            }
        }
    }
}

pub(super) fn packet_duration(data: &[u8]) -> Option<u64> {
    if data.is_empty() {
        // Preserve the existing ignored empty-packet behavior.
        Some(0)
    } else {
        super::opus_packet::samples(data, super::OPUS_DECODE_RATE_HZ as i32)
            .ok()
            .map(|frames| frames as u64)
    }
}

struct Boundary {
    cursor: u64,
    offset: u64,
    header: PageHeader,
}

fn next_boundary(pages: &mut Pages, serial: u32) -> Result<Option<Boundary>, Error> {
    let mut continuation = None;
    loop {
        let cursor = pages.position();
        let Some(page) = pages.next_page()? else {
            return Ok(None);
        };
        let header = page.page.header();
        if header.serial != serial {
            continue;
        }
        let completed = page.page.completed_packets();
        let continued = usize::from(header.is_continued());
        let pending = usize::from(page.page.lacing().last() == Some(&255));
        if let Some((cursor, offset)) = continuation {
            if completed != 0 {
                return Ok(Some(Boundary {
                    cursor,
                    offset,
                    header,
                }));
            }
        } else if completed > continued {
            return Ok(Some(Boundary {
                cursor,
                offset: page.offset,
                header,
            }));
        } else if completed + pending > continued {
            continuation = Some((cursor, page.offset));
        }
    }
}
