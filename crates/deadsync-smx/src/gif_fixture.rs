//! Indexed GIFs for the pad and controller tests.
use deadlib_image_gif::{Block, Frame, Gif, GraphicControl, Header, encode as encode_gif};

pub fn encode(
    size: (u32, u32),
    frames: impl IntoIterator<Item = (Vec<[u8; 3]>, Vec<u8>, u32)>,
) -> Vec<u8> {
    let (w, h) = (size.0 as u16, size.1 as u16);
    let mut gif = Gif::new(Header::new(w, h));
    for (mut colors, indices, ms) in frames {
        colors.resize(colors.len().next_power_of_two().max(2), [0; 3]);
        let mut frame = Frame::new(w, h, indices);
        frame.local_palette = Some(colors);
        frame.control = Some(GraphicControl {
            delay: (ms / 10) as u16,
            ..Default::default()
        });
        gif.blocks.push(Block::Frame(frame));
    }
    encode_gif(&gif, &Default::default()).unwrap()
}
