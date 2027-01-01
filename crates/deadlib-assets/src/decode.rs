use crate::{TextureHints, apply_texture_hints, fix_hidden_alpha};
use deadlib_image::RgbaImage;
use deadlib_render_core::SamplerDesc;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
};

/// Number of decode jobs claimed under one queue lock.
///
/// Eight amortizes synchronization while leaving enough batches to balance
/// differently sized texture files across the available workers.
const DECODE_JOB_BATCH_SIZE: usize = 8;

/// A fully resolved image load. Asset catalogs, path selection, and sampler policy
/// belong to the caller; workers apply only the supplied image options.
pub struct TextureDecodeJob {
    pub key: String,
    pub path: PathBuf,
    pub sampler: SamplerDesc,
    pub hints: TextureHints,
}

pub(crate) struct TextureDecodeResult {
    pub key: String,
    pub sampler: SamplerDesc,
    pub decoded: deadlib_image_io::ImageResult<DecodedTexture>,
}

/// A prepared upload and its original bitmap size, before resize or source hints.
pub struct DecodedTexture {
    pub image: RgbaImage,
    pub source_size: [u32; 2],
}

struct DecodeSlot {
    state: Mutex<DecodeSlotState>,
    ready: Condvar,
    empty: Condvar,
}

struct DecodeSlotState {
    results: VecDeque<TextureDecodeResult>,
    capacity: usize,
    active_workers: usize,
    cancelled: bool,
}

impl DecodeSlot {
    fn new(active_workers: usize) -> Self {
        let capacity = active_workers.max(2);
        Self {
            state: Mutex::new(DecodeSlotState {
                results: VecDeque::with_capacity(capacity),
                capacity,
                active_workers,
                cancelled: false,
            }),
            ready: Condvar::new(),
            empty: Condvar::new(),
        }
    }

    fn send(&self, result: TextureDecodeResult) -> bool {
        let mut state = self.state.lock().expect("texture decode slot poisoned");
        while state.results.len() >= state.capacity && !state.cancelled {
            state = self
                .empty
                .wait(state)
                .expect("texture decode slot poisoned");
        }
        if state.cancelled {
            return false;
        }
        state.results.push_back(result);
        self.ready.notify_one();
        true
    }

    fn receive(&self) -> Option<TextureDecodeResult> {
        let mut state = self.state.lock().expect("texture decode slot poisoned");
        loop {
            if let Some(result) = state.results.pop_front() {
                self.empty.notify_one();
                return Some(result);
            }
            if state.active_workers == 0 {
                return None;
            }
            state = self
                .ready
                .wait(state)
                .expect("texture decode slot poisoned");
        }
    }

    fn finish_worker(&self) {
        let mut state = self.state.lock().expect("texture decode slot poisoned");
        state.active_workers -= 1;
        self.ready.notify_one();
    }

    fn cancel(&self) {
        let mut state = self.state.lock().expect("texture decode slot poisoned");
        state.cancelled = true;
        state.results.clear();
        self.empty.notify_all();
    }
}

struct DecodeWorker<'a>(&'a DecodeSlot);

impl Drop for DecodeWorker<'_> {
    fn drop(&mut self) {
        self.0.finish_worker();
    }
}

#[derive(Clone, Copy)]
pub struct TextureAssetSpec {
    pub key: &'static str,
    pub path: &'static str,
}

#[must_use]
pub const fn texture_asset(path: &'static str) -> TextureAssetSpec {
    TextureAssetSpec { key: path, path }
}

fn decode_rgba(job: TextureDecodeJob) -> TextureDecodeResult {
    TextureDecodeResult {
        decoded: decode_texture(&job.path, &job.hints),
        key: job.key,
        sampler: job.sampler,
    }
}

pub fn decode_texture_image(path: &Path, hints: &TextureHints) -> deadlib_image_io::ImageResult<RgbaImage> {
    decode_texture(path, hints).map(|decoded| decoded.image)
}

pub fn decode_texture(path: &Path, hints: &TextureHints) -> deadlib_image_io::ImageResult<DecodedTexture> {
    let mut image = deadlib_image_io::open_texture(path, hints.hot_pink_color_key)?;
    let source_size = [image.width(), image.height()];
    let size = texture_image_size(source_size, hints)?;
    if size != [image.width(), image.height()] {
        image = zoom_image(image, size);
    }
    if !hints.is_default() {
        apply_texture_hints(&mut image, hints);
    }
    // Native cleanup follows color keying and the final resize, including
    // sources that gain an alpha channel during preparation.
    if !hints.is_default() && hints.alphamap {
        // Alphamaps have white RGB in every complete pixel. Only an entirely
        // transparent result needs the native hidden-color cleanup.
        if !image
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] != 0)
        {
            image.as_mut().as_chunks_mut::<4>().0.fill([0; 4]);
        }
    } else {
        fix_hidden_alpha(&mut image);
    }
    Ok(DecodedTexture { image, source_size })
}

pub fn texture_image_size(source: [u32; 2], hints: &TextureHints) -> deadlib_image_io::ImageResult<[u32; 2]> {
    let max_size = hints.max_size.unwrap_or(u32::MAX);
    let mut size = source.map(|dimension| dimension.min(max_size));
    if size.contains(&0) {
        return Err(image_limit());
    }
    let min_size = hints.min_size.unwrap_or(0);
    if hints.min_size.is_some() && (!min_size.is_power_of_two() || min_size > max_size) {
        return Err(image_limit());
    }
    let allocation = if hints.stretch || min_size != 0 {
        [size[0].checked_next_power_of_two().ok_or_else(image_limit)?,
         size[1].checked_next_power_of_two().ok_or_else(image_limit)?]
    } else { size };
    if hints.stretch || allocation.iter().any(|dimension| *dimension < min_size) {
        for dimension in &mut size {
            *dimension = dimension
                .checked_next_power_of_two()
                .ok_or_else(image_limit)?
                .max(min_size.max(8));
        }
    }
    if size.iter().any(|dimension| *dimension > max_size) {
        return Err(image_limit());
    }
    check_image_alloc(size)?;
    Ok(size)
}

fn check_image_alloc(size: [u32; 2]) -> deadlib_image_io::ImageResult<()> {
    let limit = 512 * 1024 * 1024;
    if u64::from(size[0]) * u64::from(size[1]) > limit / 4 {
        return Err(deadlib_image_io::ImageError::LimitExceeded);
    }
    Ok(())
}

fn image_limit() -> deadlib_image_io::ImageError {
    deadlib_image_io::ImageError::LimitExceeded
}

/// Raw native texture dimensions before resolution hints or image preparation.
/// GIF textures use the logical canvas, including the first frame's offsets.
pub fn texture_source_size(path: &Path) -> deadlib_image_io::ImageResult<(u32, u32)> {
    deadlib_image_io::dimensions(path)
}

/*
 * Port of RageSurfaceUtils_Zoom, copyright (c) A. Schiffler, Glenn Maynard.
 * All rights reserved.
 *
 * Permission is hereby granted, free of charge, to any person obtaining a
 * copy of this software and associated documentation files (the
 * "Software"), to deal in the Software without restriction, including
 * without limitation the rights to use, copy, modify, merge, publish,
 * distribute, and/or sell copies of the Software, and to permit persons to
 * whom the Software is furnished to do so, provided that the above
 * copyright notice(s) and this permission notice appear in all copies of
 * the Software and that both the above copyright notice(s) and this
 * permission notice appear in supporting documentation.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
 * OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
 * MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
 * THIRD PARTY RIGHTS. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS
 * INCLUDED IN THIS NOTICE BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT
 * OR CONSEQUENTIAL DAMAGES, OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS
 * OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR
 * OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
 * PERFORMANCE OF THIS SOFTWARE.
 */
// RageSurfaceUtils_Zoom uses float coordinates and 24-bit fixed-point weights;
// it floors horizontal interpolation and rounds the final vertical blend.
fn zoom_axis(source: u32, destination: u32) -> impl Iterator<Item = (u32, u32, u32)> {
    let ratio = source as f32 / destination as f32;
    (0..destination).map(move |x| {
        if source >= destination {
            let center = ratio * x as f32 + ratio / 2.0;
            let left = (center - ratio / 4.0) as u32;
            let right = (center + ratio / 4.0) as u32;
            let weight = if left == right {
                1 << 24
            } else {
                ((1.0 - (center - (left as f32 + 0.5)) / (right - left) as f32) * 16777216.0) as u32
            };
            (left, right, weight)
        } else {
            let center = (source - 1) as f32 / (destination - 1) as f32 * x as f32;
            (
                (center as u32).min(source - 1),
                ((center + 1.0) as u32).min(source - 1),
                ((1.0 - (center - center.floor())) * 16777216.0) as u32,
            )
        }
    })
}

// At exactly 2:1 both fixed-point weights are 1/2. Average all four
// byte lanes together: horizontal blends floor, then the vertical blend rounds.
#[inline(never)]
fn zoom_half(image: &RgbaImage, size: [u32; 2]) -> RgbaImage {
    let mut output = RgbaImage::new(size[0], size[1]);
    let source = image.as_raw().as_chunks::<4>().0;
    for (rows, row) in source.chunks_exact(image.width() as usize * 2).zip(
        output
            .as_mut()
            .as_chunks_mut::<4>()
            .0
            .chunks_exact_mut(size[0] as usize),
    ) {
        let (top, bottom) = rows.split_at(image.width() as usize);
        for ((pixel, top), bottom) in row
            .iter_mut()
            .zip(top.as_chunks::<2>().0)
            .zip(bottom.as_chunks::<2>().0)
        {
            let [a, b] = top.map(u32::from_le_bytes);
            let [c, d] = bottom.map(u32::from_le_bytes);
            let upper = (a & b) + (((a ^ b) & 0xfefe_fefe) >> 1);
            let lower = (c & d) + (((c ^ d) & 0xfefe_fefe) >> 1);
            *pixel = ((upper | lower) - (((upper ^ lower) & 0xfefe_fefe) >> 1)).to_le_bytes();
        }
    }
    output
}

#[inline]
fn zoom_half_x_row_copy(dst: &mut [[u8; 4]], src_row: &[[u8; 4]]) {
    for (pixel, pair) in dst.iter_mut().zip(src_row.as_chunks::<2>().0) {
        let [a, b] = pair.map(u32::from_le_bytes);
        *pixel = ((a & b) + (((a ^ b) & 0xfefe_fefe) >> 1)).to_le_bytes();
    }
}

#[inline]
fn zoom_half_x_blend_y(
    dst: &mut [[u8; 4]],
    upper_row: &[[u8; 4]],
    lower_row: &[[u8; 4]],
    wy: u32,
) {
    let inv_wy = u64::from(16_777_216 - wy);
    let wy = u64::from(wy);
    for ((pixel, top), bottom) in dst
        .iter_mut()
        .zip(upper_row.as_chunks::<2>().0)
        .zip(lower_row.as_chunks::<2>().0)
    {
        let [a, b] = top.map(u32::from_le_bytes);
        let [c, d] = bottom.map(u32::from_le_bytes);
        let u = ((a & b) + (((a ^ b) & 0xfefe_fefe) >> 1)).to_le_bytes();
        let l = ((c & d) + (((c ^ d) & 0xfefe_fefe) >> 1)).to_le_bytes();
        let u02 = u64::from(u[0]) | (u64::from(u[2]) << 32);
        let l02 = u64::from(l[0]) | (u64::from(l[2]) << 32);
        let p02 = (u02 * wy + l02 * inv_wy + 0x0080_0000_0080_0000) >> 24;
        let u13 = u64::from(u[1]) | (u64::from(u[3]) << 32);
        let l13 = u64::from(l[1]) | (u64::from(l[3]) << 32);
        let p13 = (u13 * wy + l13 * inv_wy + 0x0080_0000_0080_0000) >> 24;
        *pixel = [p02 as u8, p13 as u8, (p02 >> 32) as u8, (p13 >> 32) as u8];
    }
}

#[inline]
fn blend_vertical_row(dst: &mut [[u8; 4]], upper: &[[u8; 4]], lower: &[[u8; 4]], wy: u32) {
    let inv_wy = 16_777_216 - wy;
    let dst = dst.as_flattened_mut();
    let upper = upper.as_flattened();
    let lower = lower.as_flattened();
    // 255 * 2^24 + 2^23 = 4,286,578,688 < u32::MAX, so u32 arithmetic is exact
    // and auto-vectorizes across SIMD lanes.
    for ((out, &u), &l) in dst.iter_mut().zip(upper).zip(lower) {
        *out = ((u32::from(u) * wy + u32::from(l) * inv_wy + 0x0080_0000) >> 24) as u8;
    }
}

#[inline]
fn zoom_row_horizontal(src: &[[u8; 4]], xs: &[(u32, u32, u32)], dst: &mut [[u8; 4]]) {
    for (pixel, &(left, right, wx)) in dst.iter_mut().zip(xs) {
        let a = src[left as usize];
        let b = src[right as usize];
        let wx = u64::from(wx);
        let inv_wx = u64::from(16_777_216u32) - wx;
        let a02 = u64::from(a[0]) | (u64::from(a[2]) << 32);
        let b02 = u64::from(b[0]) | (u64::from(b[2]) << 32);
        let p02 = (a02 * wx + b02 * inv_wx) >> 24;
        let a13 = u64::from(a[1]) | (u64::from(a[3]) << 32);
        let b13 = u64::from(b[1]) | (u64::from(b[3]) << 32);
        let p13 = (a13 * wx + b13 * inv_wx) >> 24;
        *pixel = [p02 as u8, p13 as u8, (p02 >> 32) as u8, (p13 >> 32) as u8];
    }
}

fn zoom_image(mut image: RgbaImage, size: [u32; 2]) -> RgbaImage {
    while [image.width(), image.height()] != size {
        let next = std::array::from_fn::<_, 2, _>(|axis| {
            let current = [image.width(), image.height()][axis];
            let ratio = (size[axis] as f32 / current as f32).clamp(0.5, 2.0);
            (current as f32 * ratio).round_ties_even() as u32
        });
        // Beyond 2^23, f32 coordinates no longer preserve half-pixel steps.
        if image.width().max(image.height()) <= 1 << 23
            && [next[0] * 2, next[1] * 2] == [image.width(), image.height()]
        {
            image = zoom_half(&image, next);
            continue;
        }
        // Equal-axis coordinates select the same pixel through 2^22.
        // Beyond that, f32 rounding can put the unused right sample out of bounds.
        let vertical = image.width() == next[0] && image.width() <= 1 << 22;
        let horizontal = image.height() == next[1] && image.height() <= 1 << 22;
        if vertical || horizontal {
            let mut output = RgbaImage::new(next[0], next[1]);
            let width = image.width() as usize;
            let source = image.as_raw().as_chunks::<4>().0;
            let rows = output
                .as_mut()
                .as_chunks_mut::<4>()
                .0
                .chunks_exact_mut(next[0] as usize);
            if vertical {
                for (row, (top, bottom, weight)) in rows.zip(zoom_axis(image.height(), next[1])) {
                    let upper = &source[top as usize * width..(top as usize + 1) * width];
                    // Blending a source row with itself yields the same bytes.
                    if top == bottom {
                        row.copy_from_slice(upper);
                        continue;
                    }
                    let lower = &source[bottom as usize * width..(bottom as usize + 1) * width];
                    blend_vertical_row(row, upper, lower, weight);
                }
            } else if image.width() <= 1 << 23 && next[0] * 2 == image.width() {
                for (row, source) in rows.zip(source.chunks_exact(width)) {
                    zoom_half_x_row_copy(row, source);
                }
            } else {
                let xs: Vec<_> = zoom_axis(image.width(), next[0]).collect();
                for (row, source) in rows.zip(source.chunks_exact(width)) {
                    zoom_row_horizontal(source, &xs, row);
                }
            }
            image = output;
            continue;
        }
        // Exact 2:1 horizontal downscale paired with arbitrary vertical scale:
        // uses SWAR half-pixel averaging without allocating `xs` or gathering.
        if image.width() <= 1 << 23 && next[0] * 2 == image.width() {
            let mut output = RgbaImage::new(next[0], next[1]);
            let width = image.width() as usize;
            let source = image.as_raw().as_chunks::<4>().0;
            for (row, (top, bottom, wy)) in output
                .as_mut()
                .as_chunks_mut::<4>()
                .0
                .chunks_exact_mut(next[0] as usize)
                .zip(zoom_axis(image.height(), next[1]))
            {
                let upper_row = &source[top as usize * width..(top as usize + 1) * width];
                if top == bottom {
                    zoom_half_x_row_copy(row, upper_row);
                    continue;
                }
                let lower_row = &source[bottom as usize * width..(bottom as usize + 1) * width];
                zoom_half_x_blend_y(row, upper_row, lower_row, wy);
            }
            image = output;
            continue;
        }
        let xs: Vec<_> = zoom_axis(image.width(), next[0]).collect();
        let ys = zoom_axis(image.height(), next[1]);
        let mut output = RgbaImage::new(next[0], next[1]);
        let width = image.width() as usize;
        let dst_width = next[0] as usize;
        let source = image.as_raw().as_chunks::<4>().0;
        if next[1] > image.height() {
            // Vertical upscaling reuses every source row across multiple output
            // rows, so a 2-row horizontal cache halves horizontal interpolation.
            let mut row_a_y = u32::MAX;
            let mut row_b_y = u32::MAX;
            let mut row_a = vec![[0u8; 4]; dst_width];
            let mut row_b = vec![[0u8; 4]; dst_width];
            for (row, (top, bottom, wy)) in output
                .as_mut()
                .as_chunks_mut::<4>()
                .0
                .chunks_exact_mut(dst_width)
                .zip(ys)
            {
                if top == bottom {
                    let cached = if row_a_y == top {
                        &row_a
                    } else if row_b_y == top {
                        &row_b
                    } else {
                        let src_row = &source[top as usize * width..(top as usize + 1) * width];
                        zoom_row_horizontal(src_row, &xs, &mut row_a);
                        row_a_y = top;
                        &row_a
                    };
                    row.copy_from_slice(cached);
                    continue;
                }
                let (upper, lower): (&[[u8; 4]], &[[u8; 4]]) =
                    if row_a_y == top && row_b_y == bottom {
                        (&row_a, &row_b)
                    } else if row_b_y == top && row_a_y == bottom {
                        (&row_b, &row_a)
                    } else if row_a_y == top {
                        let src_row =
                            &source[bottom as usize * width..(bottom as usize + 1) * width];
                        zoom_row_horizontal(src_row, &xs, &mut row_b);
                        row_b_y = bottom;
                        (&row_a, &row_b)
                    } else if row_b_y == top {
                        let src_row =
                            &source[bottom as usize * width..(bottom as usize + 1) * width];
                        zoom_row_horizontal(src_row, &xs, &mut row_a);
                        row_a_y = bottom;
                        (&row_b, &row_a)
                    } else if row_a_y == bottom {
                        let src_row = &source[top as usize * width..(top as usize + 1) * width];
                        zoom_row_horizontal(src_row, &xs, &mut row_b);
                        row_b_y = top;
                        (&row_b, &row_a)
                    } else if row_b_y == bottom {
                        let src_row = &source[top as usize * width..(top as usize + 1) * width];
                        zoom_row_horizontal(src_row, &xs, &mut row_a);
                        row_a_y = top;
                        (&row_a, &row_b)
                    } else {
                        let top_src = &source[top as usize * width..(top as usize + 1) * width];
                        zoom_row_horizontal(top_src, &xs, &mut row_a);
                        row_a_y = top;
                        let bot_src =
                            &source[bottom as usize * width..(bottom as usize + 1) * width];
                        zoom_row_horizontal(bot_src, &xs, &mut row_b);
                        row_b_y = bottom;
                        (&row_a, &row_b)
                    };
                blend_vertical_row(row, upper, lower, wy);
            }
        } else {
            for (row, (top, bottom, wy)) in output
                .as_mut()
                .as_chunks_mut::<4>()
                .0
                .chunks_exact_mut(dst_width)
                .zip(ys)
            {
                let upper_row = &source[top as usize * width..(top as usize + 1) * width];
                if top == bottom {
                    zoom_row_horizontal(upper_row, &xs, row);
                    continue;
                }
                let lower_row = &source[bottom as usize * width..(bottom as usize + 1) * width];
                let inv_wy = u64::from(16_777_216 - wy);
                let wy = u64::from(wy);
                for (pixel, &(left, right, wx)) in row.iter_mut().zip(&xs) {
                    let spread = |p: [u8; 4]| {
                        [
                            u64::from(p[0]) | (u64::from(p[2]) << 32),
                            u64::from(p[1]) | (u64::from(p[3]) << 32),
                        ]
                    };
                    let wx = u64::from(wx);
                    let inv_wx = u64::from(16_777_216u32) - wx;
                    let c00 = spread(upper_row[left as usize]);
                    let c01 = spread(upper_row[right as usize]);
                    let c10 = spread(lower_row[left as usize]);
                    let c11 = spread(lower_row[right as usize]);
                    for c in 0..2 {
                        let upper = ((c00[c] * wx + c01[c] * inv_wx) >> 24)
                            & 0x0000_00ff_0000_00ff;
                        let lower = ((c10[c] * wx + c11[c] * inv_wx) >> 24)
                            & 0x0000_00ff_0000_00ff;
                        let pair =
                            (upper * wy + lower * inv_wy + 0x0080_0000_0080_0000) >> 24;
                        pixel[c] = pair as u8;
                        pixel[c + 2] = (pair >> 32) as u8;
                    }
                }
            }
        }
        image = output;
    }
    image
}

/// Decodes on workers while the caller consumes completed images immediately.
///
/// The bounded handoff limits retained decoded pixels to roughly one image per
/// worker instead of the full startup corpus.
///
/// # Panics
///
/// Panics if an internal worker fails.
pub(crate) fn decode_texture_jobs_with<E>(
    jobs: Vec<TextureDecodeJob>,
    mut consume: impl FnMut(TextureDecodeResult) -> Result<(), E>,
) -> Result<(), E> {
    let job_count = jobs.len();
    if job_count == 0 {
        return Ok(());
    }

    let worker_count = std::thread::available_parallelism()
        .map(std::num::NonZero::get)
        .unwrap_or(1)
        .min(job_count);
    if worker_count == 1 {
        for job in jobs {
            consume(decode_rgba(job))?;
        }
        return Ok(());
    }

    // A worker claims a whole batch, so additional workers cannot do any work.
    // Keep one worker even for a single batch to overlap decoding with uploads.
    let worker_count = worker_count.min(job_count.div_ceil(DECODE_JOB_BATCH_SIZE));

    let jobs = Mutex::new(jobs.into_iter());
    let slot = DecodeSlot::new(worker_count);
    std::thread::scope(|scope| {
        let mut workers = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let jobs = &jobs;
            let slot = &slot;
            workers.push(scope.spawn(move || {
                let _worker = DecodeWorker(slot);
                let mut batch = Vec::with_capacity(DECODE_JOB_BATCH_SIZE);
                loop {
                    {
                        let mut jobs = jobs.lock().expect("texture decode job queue poisoned");
                        batch.extend(jobs.by_ref().take(DECODE_JOB_BATCH_SIZE));
                    }
                    if batch.is_empty() {
                        return;
                    }
                    for job in batch.drain(..) {
                        if !slot.send(decode_rgba(job)) {
                            return;
                        }
                    }
                }
            }));
        }

        let mut result = Ok(());
        while let Some(decoded) = slot.receive() {
            if let Err(error) = consume(decoded) {
                slot.cancel();
                result = Err(error);
                break;
            }
        }
        for worker in workers {
            worker.join().expect("texture decode worker panicked");
        }
        result
    })
}


#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_render_core::{SamplerFilter, SamplerWrap};

    #[cfg(feature = "reference-tests")]
    #[test]
    fn primary_bitmap_observations_match_native() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let reference: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join("tests/fixtures/itgmania-primary-bitmaps/capture.json"))
                .expect("committed primary codec observations"),
        ).expect("primary bitmap JSON");
        let mut failures = Vec::new();
        let mut sources = 0;
        let mut uploads = 0;
        let rgba = |value: &serde_json::Value| -> Vec<u8> {
            value.as_array().expect("native pixels").iter().flat_map(|pixel|
                pixel.as_array().expect("RGBA").iter().map(|value|
                    u8::try_from(value.as_u64().unwrap()).unwrap())).collect()
        };
        for case in reference["cases"].as_array().unwrap() {
            let name = case["request"]["name"].as_str().unwrap();
            let path = root.join(case["source"].as_str().unwrap());
            let native = &case["native"];
            let expected_source = [native["loaded"]["width"].as_u64().unwrap() as u32,
                native["loaded"]["height"].as_u64().unwrap() as u32];
            match texture_source_size(&path) {
                Ok((width, height)) if [width, height] == expected_source => {},
                result => failures.push(format!("{name}: source dimensions {result:?}, expected {expected_source:?}")),
            }
            match deadlib_image_io::open_texture(&path, false) {
                Ok(image) => {
                    if image.as_raw() != &rgba(&native["loaded"]["pixels"]) {
                        failures.push(format!("{name}: decoded source pixels differ"));
                    }
                },
                Err(error) => failures.push(format!("{name}: source decode failed: {error}")),
            }
            sources += 1;
            let model = case["request"]["kind"] == "model";
            let hints = TextureHints {
                non_default: true, hot_pink_color_key: model, stretch: model,
                min_size: (!model).then_some(8), max_size: Some(2048),
                color_depth: Some(32), ..Default::default()
            };
            match decode_texture(&path, &hints) {
                Ok(decoded) => {
                    if serde_json::json!([decoded.image.width(), decoded.image.height()])
                        != native["dimensions"]["image"] {
                        failures.push(format!("{name}: prepared image dimensions differ"));
                    }
                    if native["upload"]["pixels_captured"] == true {
                        if decoded.image.as_raw() != &rgba(&native["upload"]["pixels"]) {
                            failures.push(format!("{name}: prepared upload pixels differ"));
                        }
                        uploads += 1;
                    } else {
                        assert_ne!(native["dimensions"]["image"], native["dimensions"]["texture"]);
                    }
                },
                Err(error) => failures.push(format!("{name}: preparation failed: {error}")),
            }
        }
        assert_eq!(sources, 35, "retain every defined primary decode");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        assert_eq!(uploads, 33, "retain every complete native upload");
    }

    #[cfg(feature = "reference-tests")]
    #[test]
    fn primary_bitmap_undefined_native_pixels_have_defined_rust_behavior() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let reference: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join("tests/fixtures/itgmania-primary-bitmaps/capture.json"))
                .expect("committed primary bitmap capture")).unwrap();
        let cases = reference["header_only"].as_array().unwrap();
        assert_eq!(cases.len(), 2);
        for case in cases {
            let path = root.join(case["source"].as_str().unwrap());
            let (width, height) = texture_source_size(&path).expect("defined native header dimensions");
            assert_eq!(serde_json::json!([width, height]), case["native"]["dimensions"]);
        }
        let minimal = root.join("tests/fixtures/itgmania-song-lua-micro/indexed-bitmap-files/os2-1.bmp");
        let decoded =
            deadlib_image_io::open_texture(&minimal, false).expect("valid minimal OS/2 bitmap");
        assert!(decoded.pixels().all(|pixel| pixel.0 == [255, 0, 255, 255]));
        let invalid = root.join("tests/fixtures/itgmania-song-lua-micro/indexed-bitmap-files/win8-unused-entry.bmp");
        assert!(
            deadlib_image_io::open_texture(&invalid, false).is_err(),
            "reject an index outside the stored palette",
        );
    }

    fn missing_job(index: usize) -> TextureDecodeJob {
        TextureDecodeJob {
            key: format!("missing-{index}"),
            path: PathBuf::from(format!("__missing_texture_{index}__.png")),
            sampler: SamplerDesc {
                filter: SamplerFilter::Nearest,
                wrap: SamplerWrap::Repeat,
                mipmaps: true,
            },
            hints: TextureHints::default(),
        }
    }


    #[test]
    fn empty_jobs_do_not_call_consumer() {
        decode_texture_jobs_with(Vec::new(), |_| -> Result<(), ()> {
            panic!("empty jobs must not call the consumer")
        })
        .expect("empty decode");
    }

    #[test]
    fn decode_failure_preserves_key_and_sampler() {
        let job = missing_job(0);
        let sampler = job.sampler;
        decode_texture_jobs_with(vec![job], |result| {
            assert_eq!(result.key, "missing-0");
            assert_eq!(result.sampler, sampler);
            assert!(result.decoded.is_err());
            Ok::<_, ()>(())
        })
        .expect("consumer accepts failures");
    }

    #[test]
    fn consumer_error_cancels_and_joins_workers() {
        let jobs = (0..32).map(missing_job).collect();
        let mut consumed = 0;
        let result = decode_texture_jobs_with(jobs, |_| {
            consumed += 1;
            Err("upload failed")
        });
        assert_eq!(result, Err("upload failed"));
        assert_eq!(consumed, 1);
    }

    #[test]
    fn workers_apply_resolved_options_without_interpreting_names() {
        let dir = crate::perf_fixture::TempDir::new("resolved-decode");
        let path = dir.path.join("source.png");
        let source = RgbaImage::from_pixel(2, 2, deadlib_image::Rgba([17, 83, 149, 255]));
        deadlib_image_io::save_png(&path, &source).expect("write decode fixture");
        let sampler = missing_job(0).sampler;
        let jobs = [false, true]
            .into_iter()
            .map(|grayscale| TextureDecodeJob {
                key: if grayscale {
                    "plain.png"
                } else {
                    "named (grayscale nearest).png"
                }
                .into(),
                path: path.clone(),
                sampler,
                hints: TextureHints {
                    non_default: grayscale,
                    grayscale,
                    ..Default::default()
                },
            })
            .collect();
        let mut consumed = 0;
        decode_texture_jobs_with(jobs, |result| {
            assert_eq!(result.sampler, sampler);
            let image = result.decoded.expect("decode fixture").image;
            if result.key == "plain.png" {
                let pixel = image.get_pixel(0, 0).0;
                assert_eq!(pixel[0], pixel[1]);
                assert_eq!(pixel[1], pixel[2]);
                assert_eq!(pixel[3], 255);
            } else {
                assert_eq!(image, source);
            }
            consumed += 1;
            Ok::<_, ()>(())
        })
        .expect("consume decoded images");
        assert_eq!(consumed, 2);
        std::fs::remove_file(path).expect("remove decode fixture");
    }

    #[test]
    fn zoom_fast_paths_match_reference_pixels() {
        fn ref_zoom_step(image: &RgbaImage, next: [u32; 2]) -> RgbaImage {
            let xs: Vec<_> = zoom_axis(image.width(), next[0]).collect();
            let ys = zoom_axis(image.height(), next[1]);
            let mut out = RgbaImage::new(next[0], next[1]);
            let width = image.width() as usize;
            let src = image.as_raw().as_chunks::<4>().0;
            for (row, (top, bottom, wy)) in out
                .as_mut()
                .as_chunks_mut::<4>()
                .0
                .chunks_exact_mut(next[0] as usize)
                .zip(ys)
            {
                let upper_row = &src[top as usize * width..(top as usize + 1) * width];
                let lower_row = &src[bottom as usize * width..(bottom as usize + 1) * width];
                for (pixel, &(left, right, wx)) in row.iter_mut().zip(&xs) {
                    for c in 0..4 {
                        let u = ((u64::from(upper_row[left as usize][c]) * u64::from(wx)
                            + u64::from(upper_row[right as usize][c]) * u64::from(16777216 - wx))
                            >> 24)
                            & 0xff;
                        let l = ((u64::from(lower_row[left as usize][c]) * u64::from(wx)
                            + u64::from(lower_row[right as usize][c]) * u64::from(16777216 - wx))
                            >> 24)
                            & 0xff;
                        pixel[c] = ((u * u64::from(wy)
                            + l * u64::from(16777216 - wy)
                            + 0x0080_0000)
                            >> 24) as u8;
                    }
                }
            }
            out
        }
        for (src_size, dst_size) in [
            ([64, 48], [32, 30]), // 2:1 horizontal + vertical downscale
            ([64, 24], [32, 40]), // 2:1 horizontal + vertical upscale
            ([64, 30], [32, 30]), // 2:1 horizontal only
            ([45, 25], [30, 40]), // arbitrary horizontal + vertical upscale (2-row cache)
            ([45, 40], [30, 27]), // arbitrary horizontal + vertical downscale
            ([30, 40], [30, 25]), // vertical only
        ] {
            let input = RgbaImage::from_fn(src_size[0], src_size[1], |x, y| {
                let h = x.wrapping_mul(2654435761) ^ y.wrapping_mul(2246822519);
                deadlib_image::Rgba(h.to_le_bytes())
            });
            let expected = ref_zoom_step(&input, dst_size);
            let actual = zoom_image(input, dst_size);
            assert_eq!(actual.as_raw(), expected.as_raw(), "{src_size:?} -> {dst_size:?}");
        }
    }

    #[test]
    fn indexed_bmp_rejects_truncation_and_excessive_allocation() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/itgmania-song-lua-micro/indexed-bitmap-files/win8.bmp");
        let original = std::fs::read(source).expect("indexed BMP input");
        let path =
            std::env::temp_dir().join(format!("invalid-indexed-bmp-{}.bmp", std::process::id()));
        let mut truncated = original.clone();
        truncated.pop();
        let mut oversized = original;
        oversized[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        for bytes in [truncated, oversized] {
            std::fs::write(&path, bytes).expect("invalid BMP source");
            assert!(decode_texture_image(&path, &TextureHints::default()).is_err());
        }
        std::fs::remove_file(path).expect("remove invalid BMP inputs");
    }
}

#[cfg(test)]
#[path = "texture_pixels_perf.rs"]
mod texture_pixels_perf;


#[cfg(test)]
mod texture_axis_performance;
