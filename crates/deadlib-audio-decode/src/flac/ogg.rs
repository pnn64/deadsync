use super::{DecodeError, Source, copy_pcm, native};
use deadlib_audio_decode_ogg::{self as ogg, PacketCapture, PageReader};
use std::fs::File;
use std::io::BufReader;
use std::ops::ControlFlow;

pub(super) struct Reader {
    pages: PageReader<Source>,
    capture: PacketCapture,
    frames: native::FrameDecoder,
    serial: u32,
    file_size: u64,
    first_page: u64,
    search: BufReader<File>,
    pending_page: bool,
    base: Option<u64>,
    pub(super) info: native::StreamInfo,
    pub(super) total: Option<u64>,
}

impl Reader {
    pub(super) fn open(file: File, offset: u64) -> Result<Self, DecodeError> {
        let file_size = file.metadata()?.len();
        let mut search = BufReader::new(file.try_clone()?);
        let mut pages = PageReader::new(BufReader::new(file));
        pages.seek(offset)?;
        let (serial, info) = loop {
            let page = pages.next_page()?.ok_or("Ogg file has no FLAC track")?;
            let header = page.page.header();
            if !header.is_bos() {
                return Err("Ogg file has no FLAC track".into());
            }
            let packet = page.page.body();
            if packet.len() == 51
                && packet.starts_with(b"\x7fFLAC\x01")
                && &packet[9..13] == b"fLaC"
                && packet[13] & 0x7f == 0
                && packet[14..17] == [0, 0, 34]
                && page.page.completed_packets() == 1
            {
                break (header.serial, native::StreamInfo::parse(&packet[17..])?);
            }
        };
        let first_page = pages.position();
        let total = if info.total_samples != 0 {
            Some(info.total_samples)
        } else {
            let tail = first_page.max(file_size.saturating_sub(ogg::MAX_PAGE_SIZE as u64));
            let last = ogg::find_granule(&mut search, tail..file_size, serial, u64::MAX)?;
            let last = match last {
                Some(page) => Some(page),
                None if tail != first_page => {
                    ogg::find_granule(&mut search, first_page..file_size, serial, u64::MAX)?
                }
                None => None,
            };
            // Cloned file handles share a cursor. Discard any buffered input
            // before continuing to the stream's metadata and audio packets.
            pages.seek(first_page)?;
            last.map(|page| page.header.granule_position)
        };
        Ok(Self {
            pages,
            capture: PacketCapture::with_validation(
                serial,
                ogg::Limits::default(),
                ogg::ValidationOptions {
                    allow_zero_span_granules: true,
                    ..Default::default()
                },
            ),
            frames: native::FrameDecoder::new(Some(info))?,
            serial,
            file_size,
            first_page,
            search,
            pending_page: false,
            base: None,
            info,
            total,
        })
    }

    pub(super) fn duration_frames(&mut self) -> Result<u64, DecodeError> {
        let mut out = Vec::new();
        let mut end = 0;
        while let Some(start) = self.read(&mut out)? {
            end = start + (out.len() / usize::from(self.info.channels)) as u64;
        }
        Ok(end.saturating_sub(self.base.unwrap_or(0)))
    }

    fn find_page(&mut self, frame: u64) -> Result<Option<ogg::GranuleLocation>, ogg::Error> {
        ogg::find_granule(
            &mut self.search,
            self.first_page..self.file_size,
            self.serial,
            frame,
        )
    }

    pub(super) fn read(&mut self, out: &mut Vec<i16>) -> Result<Option<u64>, DecodeError> {
        self.read_from(out, None)
    }

    fn read_from(
        &mut self,
        out: &mut Vec<i16>,
        seek_target: Option<u64>,
    ) -> Result<Option<u64>, DecodeError> {
        out.clear();
        loop {
            let page = if self.pending_page {
                self.pages.current_page()
            } else if self.capture.is_ended() {
                return Ok(None);
            } else {
                self.pages.next_page()?
            };
            let Some(page) = page else {
                return Ok(None);
            };
            let mut result = None;
            self.pending_page =
                !self
                    .capture
                    .push_page_until(page.page, page.offset, |packet| {
                        if !packet.data.starts_with(b"\xff") {
                            return ControlFlow::Continue(());
                        }
                        if let Some(target) = seek_target
                            && let Ok(header) =
                                native::FrameHeader::parse(packet.data, Some(&self.info))
                            && frame_start(header, self.info) + header.block_size as u64 <= target
                        {
                            return ControlFlow::Continue(());
                        }
                        let frame = match self.frames.decode(packet.data) {
                            Ok(frame) => frame,
                            Err(
                                native::Error::Invalid(_)
                                | native::Error::Checksum(_)
                                | native::Error::Truncated,
                            ) => return ControlFlow::Continue(()),
                            Err(error) => {
                                result = Some(Err(error));
                                return ControlFlow::Break(());
                            }
                        };
                        let timestamp = frame_start(frame.header, self.info);
                        result = Some(
                            copy_pcm(self.info, frame.header, frame.pcm, out).map(|()| timestamp),
                        );
                        ControlFlow::Break(())
                    })?;
            if let Some(result) = result {
                let start = result?;
                self.base.get_or_insert(start);
                return Ok(Some(start));
            }
        }
    }

    pub(super) fn seek(&mut self, target: u64, out: &mut Vec<i16>) -> Result<(), DecodeError> {
        let target = self.base.unwrap_or(0).saturating_add(target);
        let offset = self
            .find_page(target)?
            .map_or(self.first_page, |page| page.offset);
        let channels = usize::from(self.info.channels);
        for offset in [offset, self.first_page] {
            self.pages.seek(offset)?;
            self.capture.reset();
            self.pending_page = false;
            if let Some(start) = self.read_from(out, Some(target))?
                && start <= target
            {
                crate::resample::drop_front_samples(out, (target - start) as usize * channels);
                return Ok(());
            }
            if out.is_empty() || offset == self.first_page {
                out.clear();
                return Ok(());
            }
        }
        Ok(())
    }
}

fn frame_start(header: native::FrameHeader, info: native::StreamInfo) -> u64 {
    if header.variable_block_size {
        header.number
    } else {
        header.number * u64::from(info.max_block_size)
    }
}
