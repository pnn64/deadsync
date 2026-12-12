#![allow(clippy::needless_range_loop)]

use crate::controller::protocol::{LED_COLOR_SCALE, NUM_PANELS};
use crate::gifs::{self, PadSize, PanelFrame, PixelView};
use deadlib_image_io::GifFrames;

/// Animation slot on each pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightsType {
    Released = 0,
    Pressed = 1,
}

struct Frame {
    panels: Box<[PanelFrame; NUM_PANELS]>,
    duration: f32,
}

struct PanelAnimationData {
    frames: Vec<Frame>,
    loop_frame: usize,
}

// Keep the controller's original marker rule. A marker on frame zero
// leaves the slot available for the first later marker.
fn decode_gif(data: &[u8], upload: bool) -> Result<PanelAnimationData, &'static str> {
    let mut decoder = GifFrames::new(data).map_err(|_| "The GIF couldn't be read.")?;
    let (w, h) = decoder.dimensions();
    let mut frames = Vec::new();
    let mut loop_frame = 0;
    while let Ok(Some(frame)) = decoder.next_frame() {
        let size = match gifs::full_pad_size(w, h) {
            Some(PadSize::Leds25) => PadSize::Leds25,
            _ if upload => return Err("Upload GIFs must be 23x24."),
            Some(PadSize::Leds16) => PadSize::Leds16,
            None => return Err("The GIF must be 14x15 or 23x24."),
        };
        if upload && frames.len() == 32 {
            return Err("The animation has too many frames (max 32).");
        }
        let img = PixelView::new(frame.rgba, w);
        if loop_frame == 0 && gifs::is_marked(img, 0, h - 1) {
            loop_frame = frames.len();
        }
        let panels = Box::new(std::array::from_fn(|panel| {
            gifs::sample_full_pad_panel(img, panel, size)
        }));
        let duration = gifs::frame_duration(frame.control.map_or(0, |c| c.delay));
        frames.push(Frame { panels, duration });
    }
    if frames.is_empty() {
        return Err("The GIF has no frames.");
    }
    Ok(PanelAnimationData { frames, loop_frame })
}

/// Playback state for a single panel's animation.
#[derive(Clone, Default)]
struct PlaybackState {
    current_frame: usize,
    time_in_frame: f32,
    playing: bool,
}

impl PlaybackState {
    fn reset(&mut self) {
        self.current_frame = 0;
        self.time_in_frame = 0.0;
    }
}

/// Full animation state for both pads.
pub struct AnimationState {
    animations: [[Option<PanelAnimationData>; 2]; 2], // [pad][type]
    playback: [[[PlaybackState; NUM_PANELS]; 2]; 2],  // [pad][type][panel]
}

impl Default for AnimationState {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimationState {
    pub fn new() -> Self {
        Self {
            animations: Default::default(),
            playback: std::array::from_fn(|_| {
                std::array::from_fn(|_| std::array::from_fn(|_| PlaybackState::default()))
            }),
        }
    }

    /// Load a GIF animation into a slot.
    pub fn load(
        &mut self,
        gif_data: &[u8],
        pad: usize,
        lights_type: LightsType,
    ) -> Result<(), &'static str> {
        if pad > 1 {
            return Err("Invalid pad index.");
        }

        let anim = decode_gif(gif_data, false)?;
        let type_idx = lights_type as usize;
        self.animations[pad][type_idx] = Some(anim);
        // Reset playback for this slot.
        for panel in 0..NUM_PANELS {
            self.playback[pad][type_idx][panel] = PlaybackState::default();
        }

        Ok(())
    }

    /// Build a frame of light data for both pads (returns BYTES_PER_PAD_25 * 2 bytes).
    /// `input_states` is [pad0_state, pad1_state] bitmasks.
    pub fn build_frame(&mut self, input_states: [u16; 2]) -> [u8; NUM_PANELS * 25 * 3 * 2] {
        let dt = 1.0 / 30.0f32;
        let bytes_per_panel = 25 * 3;
        let bytes_per_pad = NUM_PANELS * bytes_per_panel;
        let mut light_data = [0u8; NUM_PANELS * 25 * 3 * 2];

        for pad in 0..2 {
            for panel in 0..NUM_PANELS {
                let out_offset = pad * bytes_per_pad + panel * bytes_per_panel;
                let out = &mut light_data[out_offset..out_offset + bytes_per_panel];

                // Released animation (always playing).
                if let Some(ref anim) = self.animations[pad][LightsType::Released as usize] {
                    let ps = &mut self.playback[pad][LightsType::Released as usize][panel];
                    ps.playing = true;
                    let pf = &anim.frames[ps.current_frame].panels[panel];
                    out.copy_from_slice(pf);
                }

                // Pressed animation overlay.
                let pressed = (input_states[pad] & (1 << panel)) != 0;
                if let Some(ref anim) = self.animations[pad][LightsType::Pressed as usize] {
                    let ps = &mut self.playback[pad][LightsType::Pressed as usize][panel];
                    if pressed {
                        ps.playing = true;
                        let pf = &anim.frames[ps.current_frame].panels[panel];
                        // Overlay non-black pixels.
                        for i in 0..25 {
                            let r = pf[i * 3];
                            let g = pf[i * 3 + 1];
                            let b = pf[i * 3 + 2];
                            if r != 0 || g != 0 || b != 0 {
                                out[i * 3] = r;
                                out[i * 3 + 1] = g;
                                out[i * 3 + 2] = b;
                            }
                        }
                    } else {
                        ps.playing = false;
                        ps.reset();
                    }
                }
            }

            // Advance timing.
            for type_idx in 0..2 {
                let Some(ref anim) = self.animations[pad][type_idx] else {
                    continue;
                };
                for panel in 0..NUM_PANELS {
                    let ps = &mut self.playback[pad][type_idx][panel];
                    if !ps.playing {
                        continue;
                    }
                    ps.time_in_frame += dt;
                    if ps.time_in_frame >= anim.frames[ps.current_frame].duration {
                        ps.time_in_frame -= anim.frames[ps.current_frame].duration;
                        ps.current_frame += 1;
                        if ps.current_frame >= anim.frames.len() {
                            ps.current_frame = anim.loop_frame;
                        }
                    }
                }
            }
        }

        light_data
    }
}

// ─── Firmware Upload Preparation ─────────────────────────────────────────────

/// Apply the LED color scaling factor.
pub const fn scale_color(c: u8) -> u8 {
    (c as f32 * LED_COLOR_SCALE) as u8
}

/// Prepared upload data ready to be sent to a device.
#[derive(Debug)]
pub struct UploadData {
    pub commands: Vec<UploadCommand>,
}

/// A single command in the upload sequence.
#[derive(Debug, Clone)]
pub enum UploadCommand {
    /// Data packet to send to the device.
    Packet(Vec<u8>),
    /// Delay in milliseconds before next packet.
    Delay(u16),
}

/// Prepares animation data for firmware upload (EEPROM write).
/// Only 23×24 GIFs (25-LED mode) are supported for upload.
/// Max 32 frames per animation type, max 15 colors per panel.
pub fn prepare_upload(
    gif_data: &[u8],
    pad: usize,
    lights_type: LightsType,
) -> Result<UploadData, &'static str> {
    if pad > 1 {
        return Err("Invalid pad index.");
    }

    let anim = decode_gif(gif_data, true)?;
    let first_graphic: usize = if lights_type == LightsType::Released {
        0
    } else {
        32
    };
    let type_idx = lights_type as u8;

    // Build timing data.
    let mut timing_frames = [0xFFu8; 64];
    let mut timing_delays = [0u8; 64];
    for (f, frame) in anim.frames.iter().enumerate() {
        timing_frames[f] = (first_graphic + f) as u8;
        timing_delays[f] = (frame.duration * 30.0 + 0.5).clamp(1.0, 255.0) as u8;
    }

    // Generate upload command sequence.
    // Three packets per panel, one delay per round, two passes, then timing.
    let mut commands: Vec<UploadCommand> = Vec::with_capacity(2 * 3 * (NUM_PANELS + 1) + 1);

    // Per-panel upload packets (interleaved across panels with delays).
    let mut panel_packets: [Vec<Vec<u8>>; NUM_PANELS] = std::array::from_fn(|_| Vec::new());
    for panel in 0..NUM_PANELS {
        let palette = build_palette(anim.frames.iter().map(|frame| &frame.panels[panel]))?;
        let mut graphics = [[0; 13]; 32];
        for (out, frame) in graphics.iter_mut().zip(&anim.frames) {
            *out = pack_graphic(&frame.panels[panel], &palette);
        }
        let graphics_offset = first_graphic * 13;
        create_upload_packets(
            &mut panel_packets[panel],
            graphics.as_flattened(),
            graphics_offset as u16,
            panel as u8,
            type_idx,
        );

        // Palette data (scale colors).
        let palette_offset = 64 * 13 + (type_idx as usize) * 45;
        let mut palette_bytes = [0u8; 45];
        for (i, color) in palette.iter().enumerate() {
            palette_bytes[i * 3] = (color[0] as f32 * LED_COLOR_SCALE) as u8;
            palette_bytes[i * 3 + 1] = (color[1] as f32 * LED_COLOR_SCALE) as u8;
            palette_bytes[i * 3 + 2] = (color[2] as f32 * LED_COLOR_SCALE) as u8;
        }
        create_upload_packets(
            &mut panel_packets[panel],
            &palette_bytes,
            palette_offset as u16,
            panel as u8,
            type_idx,
        );
    }

    // Interleave packets across panels with EEPROM write delays.
    loop {
        let mut added_any = false;
        let mut max_size: u16 = 0;
        for panel in 0..NUM_PANELS {
            if let Some(pkt) = panel_packets[panel].pop() {
                let size = pkt[6] as u16; // size field in packet
                max_size = max_size.max(size);
                commands.push(UploadCommand::Packet(pkt));
                added_any = true;
            }
        }
        if !added_any {
            break;
        }
        let delay = (max_size as f32 * 3.4 + 0.5) as u16;
        commands.push(UploadCommand::Delay(delay));
    }

    // Send panel data twice for reliability.
    commands.extend_from_within(..);
    let mut timing = [0; 129];
    timing[0] = anim.loop_frame as u8;
    timing[1..65].copy_from_slice(&timing_frames);
    timing[65..].copy_from_slice(&timing_delays);
    let mut master = Vec::with_capacity(136);
    master.extend_from_slice(&[b'm', 0xff, type_idx, 1, 0, 0, 129]);
    master.extend_from_slice(&timing);
    commands.push(UploadCommand::Packet(master));
    Ok(UploadData { commands })
}

// ─── Upload Helpers ──────────────────────────────────────────────────────────

fn build_palette<'a>(
    frames: impl IntoIterator<Item = &'a PanelFrame>,
) -> Result<[[u8; 3]; 15], &'static str> {
    let mut palette = [[0u8; 3]; 15];
    let mut count = 0;

    for frame in frames {
        for i in 0..25 {
            let r = frame[i * 3];
            let g = frame[i * 3 + 1];
            let b = frame[i * 3 + 2];
            if r == 0 && g == 0 && b == 0 {
                continue; // transparent
            }
            // Check if already in palette.
            let found = palette[..count]
                .iter()
                .any(|c| c[0] == r && c[1] == g && c[2] == b);
            if found {
                continue;
            }
            if count >= 15 {
                return Err("A panel uses too many colors (max 15).");
            }
            palette[count] = [r, g, b];
            count += 1;
        }
    }
    Ok(palette)
}

fn find_in_palette(palette: &[[u8; 3]; 15], r: u8, g: u8, b: u8) -> u8 {
    for (i, c) in palette.iter().enumerate() {
        if c[0] == r && c[1] == g && c[2] == b {
            return i as u8;
        }
    }
    0xFF
}

/// Pack 25 pixels into 13 bytes (4-bit nibbles, high nibble first).
fn pack_graphic(frame: &PanelFrame, palette: &[[u8; 3]; 15]) -> [u8; 13] {
    let mut out = [0u8; 13];
    for i in 0..25 {
        let pal_idx = {
            let r = frame[i * 3];
            let g = frame[i * 3 + 1];
            let b = frame[i * 3 + 2];
            if r == 0 && g == 0 && b == 0 {
                15
            } else {
                let idx = find_in_palette(palette, r, g, b);
                if idx == 0xFF { 0 } else { idx }
            }
        };
        if i & 1 == 0 {
            out[i / 2] |= (pal_idx & 0x0F) << 4;
        } else {
            out[i / 2] |= pal_idx & 0x0F;
        }
    }
    out
}

/// Create upload packets for a block of data.
/// Packet format: [cmd='m'][panel][animation_idx][final_packet][offset_lo][offset_hi][size][data...]
fn create_upload_packets(
    packets: &mut Vec<Vec<u8>>,
    data: &[u8],
    start_offset: u16,
    panel: u8,
    anim_idx: u8,
) {
    const MAX_DATA_PER_PACKET: usize = 240;
    let mut offset = 0;
    while offset < data.len() {
        let chunk_size = MAX_DATA_PER_PACKET.min(data.len() - offset);
        let pkt_offset = start_offset + offset as u16;

        let mut pkt = Vec::with_capacity(7 + chunk_size);
        pkt.push(b'm');
        pkt.push(panel);
        pkt.push(anim_idx);
        pkt.push(0); // final_packet (set later for last master packet)
        pkt.extend_from_slice(&pkt_offset.to_le_bytes());
        pkt.push(chunk_size as u8);
        pkt.extend_from_slice(&data[offset..offset + chunk_size]);

        packets.push(pkt);
        offset += chunk_size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_image::{Rgba, RgbaImage};

    fn extract_panel(img: &RgbaImage, panel: usize) -> PanelFrame {
        gifs::sample_full_pad_panel(
            PixelView::new(img.as_raw(), img.width()),
            panel,
            gifs::full_pad_size(img.width(), img.height()).unwrap(),
        )
    }

    #[test]
    fn panel_extraction_14x15() {
        let mut img = RgbaImage::new(14, 15);
        img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        img.put_pixel(5, 5, Rgba([0, 255, 0, 255]));

        let pf0 = extract_panel(&img, 0);
        assert_eq!(pf0[48..], [0; 27]);
        assert_eq!(pf0[0], 255);
        assert_eq!(pf0[1], 0);
        assert_eq!(pf0[2], 0);

        let pf4 = extract_panel(&img, 4);
        assert_eq!(pf4[0], 0);
        assert_eq!(pf4[1], 255);
        assert_eq!(pf4[2], 0);
    }

    #[test]
    fn panel_extraction_23x24() {
        let mut img = RgbaImage::new(23, 24);
        // Panel 0, outer grid LED 0 at (0,0).
        img.put_pixel(0, 0, Rgba([128, 64, 32, 255]));
        // Panel 0, inner grid LED 0 at (1,1).
        img.put_pixel(1, 1, Rgba([10, 20, 30, 255]));

        let pf = extract_panel(&img, 0);
        assert_eq!(pf.len(), 75);
        // Outer LED 0.
        assert_eq!(pf[0], 128);
        assert_eq!(pf[1], 64);
        assert_eq!(pf[2], 32);
        // Inner LED 0 is at index 16 (after 4×4 outer).
        assert_eq!(pf[16 * 3], 10);
        assert_eq!(pf[16 * 3 + 1], 20);
        assert_eq!(pf[16 * 3 + 2], 30);
    }

    #[test]
    fn pack_graphic_roundtrip() {
        let palette: [[u8; 3]; 15] = {
            let mut p = [[0u8; 3]; 15];
            p[0] = [255, 0, 0];
            p[1] = [0, 255, 0];
            p
        };

        let mut rgb = [0u8; 25 * 3];
        rgb[0] = 255; // LED 0 R
        rgb[3] = 0;
        rgb[4] = 255;
        rgb[5] = 0; // LED 1 = green

        let frame = rgb;
        let packed = pack_graphic(&frame, &palette);

        // LED 0 → index 0 in high nibble, LED 1 → index 1 in low nibble.
        assert_eq!(packed[0], 0x01);
        // LED 2 onwards are black → index 15 (0xF).
        assert_eq!(packed[1], 0xFF);
    }

    #[test]
    fn load_rejects_wrong_dimensions() {
        // Create a minimal valid 1x1 GIF.
        let gif_data = create_test_gif(10, 10);
        let mut state = AnimationState::new();
        let result = state.load(&gif_data, 0, LightsType::Released);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("14x15 or 23x24"));
    }

    #[test]
    fn load_rejects_corrupt_data() {
        let mut state = AnimationState::new();
        let result = state.load(b"not a gif", 0, LightsType::Released);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("couldn't be read"));
    }

    #[test]
    fn load_rejects_empty_data() {
        let mut state = AnimationState::new();
        let result = state.load(&[], 0, LightsType::Released);
        assert!(result.is_err());
    }

    #[test]
    fn load_rejects_invalid_pad() {
        let gif_data = create_test_gif(14, 15);
        let mut state = AnimationState::new();
        let result = state.load(&gif_data, 2, LightsType::Released);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Invalid pad"));
    }

    #[test]
    fn load_accepts_14x15() {
        let gif_data = create_test_gif(14, 15);
        let mut state = AnimationState::new();
        let result = state.load(&gif_data, 0, LightsType::Released);
        assert!(result.is_ok());
    }

    #[test]
    fn load_accepts_23x24() {
        let gif_data = create_test_gif(23, 24);
        let mut state = AnimationState::new();
        let result = state.load(&gif_data, 0, LightsType::Released);
        assert!(result.is_ok());
    }

    #[test]
    fn load_accepts_pressed_type() {
        let gif_data = create_test_gif(14, 15);
        let mut state = AnimationState::new();
        let result = state.load(&gif_data, 1, LightsType::Pressed);
        assert!(result.is_ok());
    }

    #[test]
    fn upload_rejects_14x15() {
        let gif_data = create_test_gif(14, 15);
        let result = prepare_upload(&gif_data, 0, LightsType::Released);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("23x24"));
    }

    #[test]
    fn upload_accepts_23x24() {
        let gif_data = create_test_gif_simple(23, 24);
        let result = prepare_upload(&gif_data, 0, LightsType::Released);
        assert!(result.is_ok(), "upload failed: {:?}", result.err());
        let upload = result.unwrap();
        assert!(!upload.commands.is_empty());
    }

    #[test]
    fn upload_rejects_invalid_pad() {
        let gif_data = create_test_gif(23, 24);
        let result = prepare_upload(&gif_data, 2, LightsType::Released);
        assert!(result.is_err());
    }

    #[test]
    fn build_frame_produces_correct_size() {
        let gif_data = create_test_gif(23, 24);
        let mut state = AnimationState::new();
        state.load(&gif_data, 0, LightsType::Released).unwrap();
        let frame = state.build_frame([0, 0]);
        // 2 pads × 9 panels × 25 LEDs × 3 RGB = 1350.
        assert_eq!(frame.len(), 1350);
    }

    #[test]
    fn color_scaling() {
        // 255 * 0.6666 ≈ 169.98 → 169
        let scaled = scale_color(255);
        assert!(scaled == 169 || scaled == 170);
        assert_eq!(scale_color(0), 0);
        assert_eq!(scale_color(128), (128.0 * LED_COLOR_SCALE) as u8);
    }

    #[test]
    fn palette_max_15_colors() {
        // Create frames with 16 distinct non-black colors.
        let mut rgb = [0u8; 25 * 3];
        for i in 0..16 {
            rgb[i * 3] = (i + 1) as u8; // distinct non-zero R values
            rgb[i * 3 + 1] = 0;
            rgb[i * 3 + 2] = 0;
        }
        let frame = rgb;
        let result = build_palette(&[frame]);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("too many colors"));
    }

    // ─── Test GIF Generation Helper ─────────────────────────────────────────

    #[test]
    fn missing_trailer_keeps_complete_frames_without_retrying_eof() {
        let mut bytes = create_test_gif_simple(23, 24);
        assert_eq!(bytes.pop(), Some(0x3b));
        let mut state = AnimationState::new();
        state.load(&bytes, 0, LightsType::Released).unwrap();
        assert_eq!(state.animations[0][0].as_ref().unwrap().frames.len(), 1);
    }

    fn create_test_gif(width: u32, height: u32) -> Vec<u8> {
        let colors = (0..=255).map(|i| [i, i / 2, 0]).collect();
        let indices = (0..width * height).map(|i| i as u8).collect();
        crate::gif_fixture::encode((width, height), [(colors, indices, 0)])
    }

    fn create_test_gif_simple(width: u32, height: u32) -> Vec<u8> {
        let colors = vec![[255, 0, 0], [0, 255, 0], [0; 3]];
        let indices = (0..width * height)
            .map(|i| ((i % width + i / width) % 3) as u8)
            .collect();
        crate::gif_fixture::encode((width, height), [(colors, indices, 0)])
    }

    #[test]
    fn animation_state_new_has_no_animations() {
        let mut state = AnimationState::new();
        // build_frame should produce all zeros when no animation loaded.
        let frame = state.build_frame([0, 0]);
        assert_eq!(frame.len(), 1350);
        assert!(frame.iter().all(|&b| b == 0));
    }

    #[test]
    fn animation_double_load_replaces() {
        let gif1 = create_test_gif_simple(23, 24);
        let gif2 = create_test_gif(14, 15);
        let mut state = AnimationState::new();
        state.load(&gif1, 0, LightsType::Released).unwrap();
        state.load(&gif2, 0, LightsType::Released).unwrap();
        // Should not panic, second load replaces first.
        let frame = state.build_frame([0, 0]);
        assert_eq!(frame.len(), 1350);
    }

    #[test]
    fn upload_rejects_empty_data() {
        let result = prepare_upload(&[], 0, LightsType::Released);
        assert!(result.is_err());
    }

    #[test]
    fn upload_rejects_corrupt_data() {
        let result = prepare_upload(b"not a gif", 0, LightsType::Released);
        assert!(result.is_err());
    }
}
