use super::{Error, State, WebSocket, key::Masks};
use std::io::{self, Write};

pub(super) struct Writer {
    masks: Masks,
    bytes: Vec<u8>,
    sent: usize,
    reply: [u8; 125],
    opcode: u8,
    len: usize,
    pub auto_flush: bool,
}

impl Writer {
    pub fn new() -> Self {
        Self {
            masks: Masks::new(),
            bytes: Vec::new(),
            sent: 0,
            reply: [0; 125],
            opcode: 0,
            len: 0,
            auto_flush: false,
        }
    }
    pub fn schedule(&mut self, opcode: u8, payload: &[u8]) {
        self.reply[..payload.len()].copy_from_slice(payload);
        self.len = payload.len();
        self.opcode = opcode;
        self.auto_flush = true;
    }

    fn enqueue(&mut self, op: u8, data: &[u8]) -> io::Result<()> {
        // Bound retained queue space when a busy nonblocking stream can
        // transmit only a prefix on every flush.
        if self.sent != 0 && self.bytes.capacity() - self.bytes.len() < data.len() + 14 {
            self.bytes.copy_within(self.sent.., 0);
            self.bytes.truncate(self.bytes.len() - self.sent);
            self.sent = 0;
        }
        frame(&mut self.bytes, op, data, self.masks.next()?);
        Ok(())
    }

    fn flush(&mut self, stream: &mut impl Write) -> io::Result<()> {
        if self.opcode != 0 {
            frame(
                &mut self.bytes,
                self.opcode,
                &self.reply[..self.len],
                self.masks.next()?,
            );
            self.opcode = 0;
        }
        // A short write followed by WouldBlock leaves only the unsent suffix
        // pending. Do not mask or send the prefix a second time on retry.
        while self.sent < self.bytes.len() {
            let n = stream.write(&self.bytes[self.sent..])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "Connection reset while sending",
                ));
            }
            self.sent += n;
        }
        self.sent = 0;
        self.bytes.clear();
        stream.flush()?;
        self.auto_flush = false;
        Ok(())
    }
}

fn frame(bytes: &mut Vec<u8>, op: u8, data: &[u8], mask: [u8; 4]) {
    bytes.reserve(14 + data.len());
    bytes.push(128 | op);
    match data.len() {
        n @ 0..=125 => bytes.push(128 | n as u8),
        n @ 126..=65535 => {
            bytes.push(254);
            bytes.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            bytes.push(255);
            bytes.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    bytes.extend_from_slice(&mask);
    let offset = bytes.len();
    // Fuse the copy and mask. The data slice cannot alias the writer.
    let output = &mut bytes.spare_capacity_mut()[..data.len()];
    let (src, tail) = data.as_chunks::<4>();
    let (dst, rest) = output.as_chunks_mut::<4>();
    let key = u32::from_ne_bytes(mask);
    for (out, block) in dst.iter_mut().zip(src) {
        *out = (u32::from_ne_bytes(*block) ^ key)
            .to_ne_bytes()
            .map(std::mem::MaybeUninit::new);
    }
    for (i, (out, &b)) in rest.iter_mut().zip(tail).enumerate() {
        out.write(b ^ mask[i & 3]);
    }
    // SAFETY: both slices have data.len() elements. The block loop and the
    // tail loop initialized all of the reserved bytes without reallocating.
    unsafe {
        bytes.set_len(offset + data.len());
    }
}

impl<S: Write> WebSocket<S> {
    fn send(&mut self, op: u8, data: &[u8]) -> Result<(), Error> {
        match self.state {
            State::Ended => return Err(Error::AlreadyClosed),
            State::Open => {}
            _ => return Err(Error::Protocol("Sending after closing is not allowed")),
        }
        self.tx.enqueue(op, data)?;
        self.flush()
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), Error> {
        self.send(1, text.as_bytes())
    }

    pub fn ping(&mut self) -> Result<(), Error> {
        self.send(9, &[])
    }

    pub fn flush(&mut self) -> Result<(), Error> {
        match self.tx.flush(&mut self.stream) {
            Err(e)
                if self.state == State::ReceivedClose
                    && e.kind() == io::ErrorKind::ConnectionReset =>
            {
                Err(Error::ConnectionClosed)
            }
            result => Ok(result?),
        }
    }

    pub fn close(&mut self) -> Result<(), Error> {
        if self.state == State::Open {
            self.tx.enqueue(8, &[])?;
            self.state = State::SentClose;
        }
        self.flush()
    }
}
