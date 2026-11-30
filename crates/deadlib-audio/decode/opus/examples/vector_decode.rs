use deadlib_audio_decode_opus::OpusDecoder;
use std::{
    fs,
    io::{BufWriter, Write},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (rate, channels, input, output, gain) = match args.as_slice() {
        [rate, channels, input, output] => (rate, channels, input, output, 0),
        [rate, channels, input, output, gain] => {
            (rate, channels, input, output, gain.parse::<i16>()?)
        }
        _ => return Err("usage: vector_decode RATE CHANNELS INPUT.bit OUTPUT [GAIN_Q8_DB]".into()),
    };
    let rate: i32 = rate.parse()?;
    let channels: usize = channels.parse()?;
    let data = fs::read(input)?;
    let mut writer = BufWriter::new(fs::File::create(output)?);
    let mut decoder = OpusDecoder::new(rate, channels)?;
    decoder.gain_q8 = i32::from(gain);
    let max_frames = (rate as usize * 120) / 1000;
    let mut pcm = vec![0i16; max_frames * channels];
    let mut buf = Vec::with_capacity(pcm.len() * 2);
    let mut tail = &data[..];
    while !tail.is_empty() {
        let (header, remaining) = tail.split_at_checked(8).ok_or("truncated vector record")?;
        let len = u32::from_be_bytes(header[..4].try_into()?) as usize;
        let (packet, remaining) = remaining
            .split_at_checked(len)
            .ok_or("truncated vector packet")?;
        tail = remaining;
        let n = decoder.decode_s16(packet, max_frames, &mut pcm)?;
        writer.write_all(&(n as u32).to_le_bytes())?;
        writer.write_all(&decoder.final_range().to_le_bytes())?;
        buf.clear();
        buf.extend(pcm[..n * channels].iter().flat_map(|s| s.to_le_bytes()));
        writer.write_all(&buf)?;
    }
    writer.flush()?;
    Ok(())
}
