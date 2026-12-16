//! Pure-CPU software rasterizer for `egui` [`ClippedPrimitive`] paint output.
//!
//! Renders triangles directly into a caller-supplied 32-bit BGRA (Win32 DIB) or
//! RGBA (PNG / preview) pixel buffer with zero GPU driver, OpenGL, or swapchain
//! allocations. Font atlas and monochrome masks are automatically stored as
//! 1-byte `AlphaOnly` textures to cut resident RAM by 4x.

use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, ImageData, Primitive, Vertex};
use egui::{Rect, TextureFilter, TextureId, TextureOptions, TextureWrapMode, TexturesDelta};

/// Target byte layout of the output pixel buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// Blue, Green, Red, Alpha (`BI_RGB` top-down 32bpp Windows DIBSection).
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    Bgra,
    /// Red, Green, Blue, Alpha (`PNG` / image buffer).
    Rgba,
}

#[derive(Clone, Debug)]
enum TexturePixels {
    /// Monochrome / white-alpha mask where `R == G == B == A` (1 byte/pixel).
    AlphaOnly(Vec<u8>),
    /// Full premultiplied sRGBA texture (4 bytes/pixel).
    PremulRgba(Vec<u8>),
}

#[derive(Clone, Debug)]
struct CpuTexture {
    width: usize,
    height: usize,
    options: TextureOptions,
    pixels: TexturePixels,
}

impl CpuTexture {
    fn from_image_data(image: &ImageData, options: TextureOptions) -> Self {
        let [raw_w, raw_h] = image.size();
        let raw_pixels = match image {
            ImageData::Color(color_image) => color_image.pixels.as_slice(),
        };
        let Some(pixel_count) = raw_w.checked_mul(raw_h) else {
            return Self {
                width: 0,
                height: 0,
                options,
                pixels: TexturePixels::AlphaOnly(Vec::new()),
            };
        };
        if pixel_count == 0 || raw_pixels.len() < pixel_count {
            return Self {
                width: 0,
                height: 0,
                options,
                pixels: TexturePixels::AlphaOnly(Vec::new()),
            };
        }
        let valid_pixels = &raw_pixels[..pixel_count];

        let is_white_alpha = valid_pixels.iter().all(|c| {
            let a = c.a();
            c.r() == a && c.g() == a && c.b() == a
        });

        let pixels = if is_white_alpha {
            TexturePixels::AlphaOnly(valid_pixels.iter().map(|c| c.a()).collect())
        } else if let Some(byte_len) = valid_pixels.len().checked_mul(4) {
            let mut bytes = Vec::with_capacity(byte_len);
            for c in valid_pixels {
                bytes.extend_from_slice(&c.to_array());
            }
            TexturePixels::PremulRgba(bytes)
        } else {
            return Self {
                width: 0,
                height: 0,
                options,
                pixels: TexturePixels::AlphaOnly(Vec::new()),
            };
        };

        Self {
            width: raw_w,
            height: raw_h,
            options,
            pixels,
        }
    }

    fn memory_bytes(&self) -> usize {
        match &self.pixels {
            TexturePixels::AlphaOnly(v) => v.capacity(),
            TexturePixels::PremulRgba(v) => v.capacity(),
        }
    }

    fn apply_partial(&mut self, pos: [usize; 2], image: &ImageData, options: TextureOptions) {
        let [sub_w, sub_h] = image.size();
        if sub_w == 0 || sub_h == 0 || self.width == 0 || self.height == 0 {
            return;
        }
        let Some(end_x) = pos[0].checked_add(sub_w) else {
            return;
        };
        let Some(end_y) = pos[1].checked_add(sub_h) else {
            return;
        };
        let Some(sub_pixels) = sub_w.checked_mul(sub_h) else {
            return;
        };
        if end_x > self.width || end_y > self.height {
            return;
        }

        let src = match image {
            ImageData::Color(color_image) => color_image.pixels.as_slice(),
        };
        if src.len() < sub_pixels {
            return;
        }
        self.options = options;

        if matches!(self.pixels, TexturePixels::AlphaOnly(_)) {
            let patch_is_alpha = src[..sub_pixels].iter().all(|c| {
                let a = c.a();
                c.r() == a && c.g() == a && c.b() == a
            });
            if !patch_is_alpha {
                self.promote_to_rgba();
            }
        }

        match &mut self.pixels {
            TexturePixels::AlphaOnly(dst) => {
                for row in 0..sub_h {
                    let dst_off = (pos[1] + row) * self.width + pos[0];
                    let src_off = row * sub_w;
                    for col in 0..sub_w {
                        dst[dst_off + col] = src[src_off + col].a();
                    }
                }
            }
            TexturePixels::PremulRgba(dst) => {
                for row in 0..sub_h {
                    let dst_off = ((pos[1] + row) * self.width + pos[0]) * 4;
                    let src_off = row * sub_w;
                    for col in 0..sub_w {
                        let c = src[src_off + col].to_array();
                        dst[dst_off + col * 4..dst_off + col * 4 + 4].copy_from_slice(&c);
                    }
                }
            }
        }
    }

    fn promote_to_rgba(&mut self) {
        if let TexturePixels::AlphaOnly(alpha) = &self.pixels {
            let cap = alpha.len().saturating_mul(4);
            let mut rgba = Vec::with_capacity(cap);
            for &a in alpha {
                rgba.extend_from_slice(&[a, a, a, a]);
            }
            self.pixels = TexturePixels::PremulRgba(rgba);
        }
    }

    #[inline]
    fn wrap_coord(&self, mut t: f32) -> f32 {
        match self.options.wrap_mode {
            TextureWrapMode::ClampToEdge => t.clamp(0.0, 1.0),
            TextureWrapMode::Repeat => t.rem_euclid(1.0),
            TextureWrapMode::MirroredRepeat => {
                t = t.rem_euclid(2.0);
                if t > 1.0 { 2.0 - t } else { t }
            }
        }
    }

    #[inline]
    fn sample_alpha(&self, u: f32, v: f32) -> u8 {
        if self.width == 0 || self.height == 0 {
            return 0;
        }
        let TexturePixels::AlphaOnly(data) = &self.pixels else {
            return self.sample_rgba(u, v)[3];
        };
        let u = self.wrap_coord(u);
        let v = self.wrap_coord(v);
        let w = self.width;
        let h = self.height;

        if self.options.magnification == TextureFilter::Nearest {
            let x = ((u * w as f32).floor() as isize).clamp(0, w as isize - 1) as usize;
            let y = ((v * h as f32).floor() as isize).clamp(0, h as isize - 1) as usize;
            return data[y * w + x];
        }

        let fx = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let x0 = fx as usize;
        let y0 = fy as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let wx = ((fx - x0 as f32) * 256.0) as u32;
        let wy = ((fy - y0 as f32) * 256.0) as u32;
        let iwx = 256 - wx;
        let iwy = 256 - wy;

        let a00 = data[y0 * w + x0] as u32;
        let a10 = data[y0 * w + x1] as u32;
        let a01 = data[y1 * w + x0] as u32;
        let a11 = data[y1 * w + x1] as u32;

        let top = a00 * iwx + a10 * wx;
        let bot = a01 * iwx + a11 * wx;
        ((top * iwy + bot * wy + 32768) >> 16).min(255) as u8
    }

    #[inline]
    fn sample_rgba(&self, u: f32, v: f32) -> [u8; 4] {
        if self.width == 0 || self.height == 0 {
            return [0, 0, 0, 0];
        }
        match &self.pixels {
            TexturePixels::AlphaOnly(_) => {
                let a = self.sample_alpha(u, v);
                [a, a, a, a]
            }
            TexturePixels::PremulRgba(data) => {
                let u = self.wrap_coord(u);
                let v = self.wrap_coord(v);
                let w = self.width;
                let h = self.height;

                if self.options.magnification == TextureFilter::Nearest {
                    let x = ((u * w as f32).floor() as isize).clamp(0, w as isize - 1) as usize;
                    let y = ((v * h as f32).floor() as isize).clamp(0, h as isize - 1) as usize;
                    let idx = (y * w + x) * 4;
                    return [data[idx], data[idx + 1], data[idx + 2], data[idx + 3]];
                }

                let fx = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
                let fy = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
                let x0 = fx as usize;
                let y0 = fy as usize;
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let wx = ((fx - x0 as f32) * 256.0) as u32;
                let wy = ((fy - y0 as f32) * 256.0) as u32;
                let iwx = 256 - wx;
                let iwy = 256 - wy;

                let i00 = (y0 * w + x0) * 4;
                let i10 = (y0 * w + x1) * 4;
                let i01 = (y1 * w + x0) * 4;
                let i11 = (y1 * w + x1) * 4;

                let mut out = [0u8; 4];
                for c in 0..4 {
                    let c00 = data[i00 + c] as u32;
                    let c10 = data[i10 + c] as u32;
                    let c01 = data[i01 + c] as u32;
                    let c11 = data[i11 + c] as u32;
                    let top = c00 * iwx + c10 * wx;
                    let bot = c01 * iwx + c11 * wx;
                    out[c] = ((top * iwy + bot * wy + 32768) >> 16).min(255) as u8;
                }
                out
            }
        }
    }
}

/// CPU software rasterizer consuming `egui` clipped primitives and textures.
#[derive(Default)]
pub struct SoftwareRenderer {
    textures: HashMap<TextureId, CpuTexture>,
}

impl SoftwareRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of currently allocated textures.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }

    /// Approximate heap bytes held by resident textures.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn texture_memory_bytes(&self) -> usize {
        self.textures.values().map(CpuTexture::memory_bytes).sum()
    }

    /// Release all cached textures (called when hiding the window to tray).
    #[allow(dead_code)]
    pub fn clear_textures(&mut self) {
        self.textures.clear();
        self.textures.shrink_to_fit();
    }

    /// Apply `egui::TexturesDelta` updates (allocations, partial uploads, frees).
    pub fn update_textures(&mut self, delta: &TexturesDelta) {
        for (id, image_delta) in &delta.set {
            if let Some(pos) = image_delta.pos {
                if let Some(existing) = self.textures.get_mut(id) {
                    existing.apply_partial(pos, &image_delta.image, image_delta.options);
                }
            } else {
                let tex = CpuTexture::from_image_data(&image_delta.image, image_delta.options);
                self.textures.insert(*id, tex);
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    /// Render clipped primitives into a tightly-packed 32bpp `dst` buffer (`width * height * 4` bytes).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        dst: &mut [u8],
        width: usize,
        height: usize,
        pixels_per_point: f32,
        clear_rgba: [u8; 4],
        primitives: &[ClippedPrimitive],
        format: PixelFormat,
    ) {
        let expected_len = width.saturating_mul(height).saturating_mul(4);
        if width == 0 || height == 0 || dst.len() < expected_len {
            return;
        }
        let dst = &mut dst[..expected_len];
        clear_buffer(dst, clear_rgba, format);

        for ClippedPrimitive {
            clip_rect,
            primitive,
        } in primitives
        {
            let Primitive::Mesh(mesh) = primitive else {
                continue;
            };
            let Some(tex) = self.textures.get(&mesh.texture_id) else {
                continue;
            };
            let Some(clip) = clip_bounds(clip_rect, width, height, pixels_per_point) else {
                continue;
            };

            let indices = &mesh.indices;
            let vertices = &mesh.vertices;
            let mut i = 0;
            while i + 2 < indices.len() {
                // Attempt fast axis-aligned uniform-color quad rasterization across pairs of triangles.
                if i + 5 < indices.len() {
                    if let Some(quad) = detect_axis_aligned_quad(
                        vertices,
                        &indices[i..i + 6],
                        pixels_per_point,
                    ) {
                        rasterize_quad(dst, width, clip, tex, &quad, format);
                        i += 6;
                        continue;
                    }
                }

                let i0 = indices[i] as usize;
                let i1 = indices[i + 1] as usize;
                let i2 = indices[i + 2] as usize;
                if i0 < vertices.len() && i1 < vertices.len() && i2 < vertices.len() {
                    rasterize_triangle(
                        dst,
                        width,
                        clip,
                        tex,
                        &vertices[i0],
                        &vertices[i1],
                        &vertices[i2],
                        pixels_per_point,
                        format,
                    );
                }
                i += 3;
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ClipBounds {
    min_x: usize,
    min_y: usize,
    max_x: usize,
    max_y: usize,
}

#[derive(Clone, Copy)]
struct AxisAlignedQuad {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    color: [u8; 4],
}

fn clear_buffer(dst: &mut [u8], clear_rgba: [u8; 4], format: PixelFormat) {
    let pixel = match format {
        PixelFormat::Bgra => [clear_rgba[2], clear_rgba[1], clear_rgba[0], clear_rgba[3]],
        PixelFormat::Rgba => clear_rgba,
    };
    for chunk in dst.as_chunks_mut::<4>().0 {
        chunk.copy_from_slice(&pixel);
    }
}

fn clip_bounds(
    clip_rect: &Rect,
    width: usize,
    height: usize,
    pixels_per_point: f32,
) -> Option<ClipBounds> {
    if !clip_rect.is_positive() {
        return None;
    }
    let min_x = (clip_rect.min.x * pixels_per_point).floor().max(0.0) as isize;
    let min_y = (clip_rect.min.y * pixels_per_point).floor().max(0.0) as isize;
    let max_x = (clip_rect.max.x * pixels_per_point).ceil().min(width as f32) as isize;
    let max_y = (clip_rect.max.y * pixels_per_point)
        .ceil()
        .min(height as f32) as isize;
    if max_x <= min_x || max_y <= min_y {
        return None;
    }
    Some(ClipBounds {
        min_x: min_x.max(0) as usize,
        min_y: min_y.max(0) as usize,
        max_x: max_x.min(width as isize) as usize,
        max_y: max_y.min(height as isize) as usize,
    })
}

/// Exact division by 255 for products of two `u8` values (`x` in `0..=65025`).
#[inline(always)]
fn div255(x: u32) -> u32 {
    (x + 1 + ((x + 1) >> 8)) >> 8
}

#[inline(always)]
fn blend_premul_pixel(pixel: &mut [u8], sr: u32, sg: u32, sb: u32, sa: u32, format: PixelFormat) {
    if (sr | sg | sb | sa) == 0 {
        return;
    }
    if sa == 255 {
        match format {
            PixelFormat::Bgra => {
                pixel[0] = sb.min(255) as u8;
                pixel[1] = sg.min(255) as u8;
                pixel[2] = sr.min(255) as u8;
                pixel[3] = 255;
            }
            PixelFormat::Rgba => {
                pixel[0] = sr.min(255) as u8;
                pixel[1] = sg.min(255) as u8;
                pixel[2] = sb.min(255) as u8;
                pixel[3] = 255;
            }
        }
        return;
    }

    let inv_a = 255 - sa.min(255);
    match format {
        PixelFormat::Bgra => {
            let db = pixel[0] as u32;
            let dg = pixel[1] as u32;
            let dr = pixel[2] as u32;
            let da = pixel[3] as u32;
            pixel[0] = (sb + div255(db * inv_a)).min(255) as u8;
            pixel[1] = (sg + div255(dg * inv_a)).min(255) as u8;
            pixel[2] = (sr + div255(dr * inv_a)).min(255) as u8;
            pixel[3] = (sa + div255(da * inv_a)).min(255) as u8;
        }
        PixelFormat::Rgba => {
            let dr = pixel[0] as u32;
            let dg = pixel[1] as u32;
            let db = pixel[2] as u32;
            let da = pixel[3] as u32;
            pixel[0] = (sr + div255(dr * inv_a)).min(255) as u8;
            pixel[1] = (sg + div255(dg * inv_a)).min(255) as u8;
            pixel[2] = (sb + div255(db * inv_a)).min(255) as u8;
            pixel[3] = (sa + div255(da * inv_a)).min(255) as u8;
        }
    }
}

#[inline(always)]
fn pixel_span_range(min_px: f32, max_px: f32, clip_min: usize, clip_max: usize) -> Option<(usize, usize)> {
    let start = ((min_px - 0.5).ceil() as isize).max(clip_min as isize);
    let end = ((max_px - 0.5).ceil() as isize).min(clip_max as isize);
    if end <= start {
        None
    } else {
        Some((start as usize, end as usize))
    }
}

/// Detect whether 6 indices (`tri1` + `tri2`) tile an axis-aligned uniform-color rectangle
/// with axis-aligned UVs.
fn detect_axis_aligned_quad(
    vertices: &[Vertex],
    idx: &[u32],
    pixels_per_point: f32,
) -> Option<AxisAlignedQuad> {
    let mut unique = [0u32; 4];
    let mut unique_len = 0usize;
    for &id in idx {
        if (id as usize) >= vertices.len() {
            return None;
        }
        if !unique[..unique_len].contains(&id) {
            if unique_len == 4 {
                return None;
            }
            unique[unique_len] = id;
            unique_len += 1;
        }
    }
    if unique_len != 4 {
        return None;
    }

    let mut counts = [0u8; 4];
    for &id in idx {
        for (slot, &u) in unique.iter().enumerate() {
            if id == u {
                counts[slot] += 1;
                break;
            }
        }
    }
    // Two triangles sharing one diagonal of a quad must use two vertices twice and two once.
    let mut ones = 0;
    let mut twos = 0;
    let mut diag_a = 0usize;
    let mut diag_b = 0usize;
    for (slot, &c) in counts.iter().enumerate() {
        match c {
            1 => ones += 1,
            2 => {
                if twos == 0 {
                    diag_a = slot;
                } else {
                    diag_b = slot;
                }
                twos += 1;
            }
            _ => return None,
        }
    }
    if ones != 2 || twos != 2 {
        return None;
    }

    let v: [Vertex; 4] = [
        vertices[unique[0] as usize],
        vertices[unique[1] as usize],
        vertices[unique[2] as usize],
        vertices[unique[3] as usize],
    ];
    let color = v[0].color.to_array();
    if v[1].color.to_array() != color
        || v[2].color.to_array() != color
        || v[3].color.to_array() != color
    {
        return None;
    }

    // Shared edge must be diagonal (neither horizontal nor vertical) so the two triangles tile the full rect.
    if (v[diag_a].pos.x - v[diag_b].pos.x).abs() < 1e-4
        || (v[diag_a].pos.y - v[diag_b].pos.y).abs() < 1e-4
    {
        return None;
    }

    let mut x0 = f32::INFINITY;
    let mut y0 = f32::INFINITY;
    let mut x1 = f32::NEG_INFINITY;
    let mut y1 = f32::NEG_INFINITY;
    for vert in &v {
        x0 = x0.min(vert.pos.x);
        y0 = y0.min(vert.pos.y);
        x1 = x1.max(vert.pos.x);
        y1 = y1.max(vert.pos.y);
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }

    const EPS: f32 = 1e-3;
    let mut tl_uv = None;
    let mut tr_uv = None;
    let mut bl_uv = None;
    let mut br_uv = None;
    for vert in &v {
        let near_l = (vert.pos.x - x0).abs() <= EPS;
        let near_r = (vert.pos.x - x1).abs() <= EPS;
        let near_t = (vert.pos.y - y0).abs() <= EPS;
        let near_b = (vert.pos.y - y1).abs() <= EPS;
        match (near_l, near_r, near_t, near_b) {
            (true, false, true, false) => tl_uv = Some(vert.uv),
            (false, true, true, false) => tr_uv = Some(vert.uv),
            (true, false, false, true) => bl_uv = Some(vert.uv),
            (false, true, false, true) => br_uv = Some(vert.uv),
            _ => return None,
        }
    }

    let (tl, tr, bl, br) = (tl_uv?, tr_uv?, bl_uv?, br_uv?);
    if (tl.y - tr.y).abs() > 1e-5
        || (bl.y - br.y).abs() > 1e-5
        || (tl.x - bl.x).abs() > 1e-5
        || (tr.x - br.x).abs() > 1e-5
    {
        return None;
    }

    Some(AxisAlignedQuad {
        x0: x0 * pixels_per_point,
        y0: y0 * pixels_per_point,
        x1: x1 * pixels_per_point,
        y1: y1 * pixels_per_point,
        u0: tl.x,
        v0: tl.y,
        u1: br.x,
        v1: br.y,
        color,
    })
}

fn rasterize_quad(
    dst: &mut [u8],
    stride_px: usize,
    clip: ClipBounds,
    tex: &CpuTexture,
    quad: &AxisAlignedQuad,
    format: PixelFormat,
) {
    let Some((x_start, x_end)) = pixel_span_range(quad.x0, quad.x1, clip.min_x, clip.max_x) else {
        return;
    };
    let Some((y_start, y_end)) = pixel_span_range(quad.y0, quad.y1, clip.min_y, clip.max_y) else {
        return;
    };

    let vr = quad.color[0] as u32;
    let vg = quad.color[1] as u32;
    let vb = quad.color[2] as u32;
    let va = quad.color[3] as u32;
    if (vr | vg | vb | va) == 0 {
        return;
    }

    // Constant-UV fast path (solid rectangles, dividers, backgrounds, highlights).
    if (quad.u0 - quad.u1).abs() <= 1e-7 && (quad.v0 - quad.v1).abs() <= 1e-7 {
        let [tr, tg, tb, ta] = tex.sample_rgba(quad.u0, quad.v0);
        let sr = div255(vr * tr as u32);
        let sg = div255(vg * tg as u32);
        let sb = div255(vb * tb as u32);
        let sa = div255(va * ta as u32);
        if (sr | sg | sb | sa) == 0 {
            return;
        }
        if sa == 255 {
            let pixel = match format {
                PixelFormat::Bgra => [sb.min(255) as u8, sg.min(255) as u8, sr.min(255) as u8, 255],
                PixelFormat::Rgba => [sr.min(255) as u8, sg.min(255) as u8, sb.min(255) as u8, 255],
            };
            for y in y_start..y_end {
                let row_start = (y * stride_px + x_start) * 4;
                let row_end = (y * stride_px + x_end) * 4;
                for dst_px in dst[row_start..row_end].as_chunks_mut::<4>().0 {
                    dst_px.copy_from_slice(&pixel);
                }
            }
        } else {
            for y in y_start..y_end {
                let row_start = (y * stride_px + x_start) * 4;
                let row_end = (y * stride_px + x_end) * 4;
                for dst_px in dst[row_start..row_end].as_chunks_mut::<4>().0 {
                    blend_premul_pixel(dst_px, sr, sg, sb, sa, format);
                }
            }
        }
        return;
    }

    let inv_w = 1.0 / (quad.x1 - quad.x0);
    let inv_h = 1.0 / (quad.y1 - quad.y0);
    let du = (quad.u1 - quad.u0) * inv_w;
    let dv = (quad.v1 - quad.v0) * inv_h;

    match tex.pixels {
        TexturePixels::AlphaOnly(_) => {
            for y in y_start..y_end {
                let py = y as f32 + 0.5;
                let v = quad.v0 + (py - quad.y0) * dv;
                let row_off = y * stride_px * 4;
                for x in x_start..x_end {
                    let px = x as f32 + 0.5;
                    let u = quad.u0 + (px - quad.x0) * du;
                    let ta = tex.sample_alpha(u, v) as u32;
                    if ta == 0 {
                        continue;
                    }
                    let (sr, sg, sb, sa) = if ta == 255 {
                        (vr, vg, vb, va)
                    } else {
                        (
                            div255(vr * ta),
                            div255(vg * ta),
                            div255(vb * ta),
                            div255(va * ta),
                        )
                    };
                    let idx = row_off + x * 4;
                    blend_premul_pixel(&mut dst[idx..idx + 4], sr, sg, sb, sa, format);
                }
            }
        }
        TexturePixels::PremulRgba(_) => {
            for y in y_start..y_end {
                let py = y as f32 + 0.5;
                let v = quad.v0 + (py - quad.y0) * dv;
                let row_off = y * stride_px * 4;
                for x in x_start..x_end {
                    let px = x as f32 + 0.5;
                    let u = quad.u0 + (px - quad.x0) * du;
                    let [tr, tg, tb, ta] = tex.sample_rgba(u, v);
                    if (tr | tg | tb | ta) == 0 {
                        continue;
                    }
                    let sr = div255(vr * tr as u32);
                    let sg = div255(vg * tg as u32);
                    let sb = div255(vb * tb as u32);
                    let sa = div255(va * ta as u32);
                    let idx = row_off + x * 4;
                    blend_premul_pixel(&mut dst[idx..idx + 4], sr, sg, sb, sa, format);
                }
            }
        }
    }
}

#[inline(always)]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}

#[inline(always)]
fn is_top_left_edge(ax: f32, ay: f32, bx: f32, by: f32) -> bool {
    let dy = by - ay;
    let dx = bx - ax;
    dy < 0.0 || (dy == 0.0 && dx > 0.0)
}

#[allow(clippy::too_many_arguments)]
fn rasterize_triangle(
    dst: &mut [u8],
    stride_px: usize,
    clip: ClipBounds,
    tex: &CpuTexture,
    v0: &Vertex,
    v1_in: &Vertex,
    v2_in: &Vertex,
    pixels_per_point: f32,
    format: PixelFormat,
) {
    let x0 = v0.pos.x * pixels_per_point;
    let y0 = v0.pos.y * pixels_per_point;
    let mut x1 = v1_in.pos.x * pixels_per_point;
    let mut y1 = v1_in.pos.y * pixels_per_point;
    let mut x2 = v2_in.pos.x * pixels_per_point;
    let mut y2 = v2_in.pos.y * pixels_per_point;

    let mut area2 = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
    if area2.abs() < 1e-6 {
        return;
    }

    let (mut v1, mut v2) = (*v1_in, *v2_in);
    if area2 < 0.0 {
        std::mem::swap(&mut x1, &mut x2);
        std::mem::swap(&mut y1, &mut y2);
        std::mem::swap(&mut v1, &mut v2);
        area2 = -area2;
    }

    let min_x = x0.min(x1).min(x2);
    let max_x = x0.max(x1).max(x2);
    let min_y = y0.min(y1).min(y2);
    let max_y = y0.max(y1).max(y2);

    let Some((x_start, x_end)) = pixel_span_range(min_x, max_x, clip.min_x, clip.max_x) else {
        return;
    };
    let Some((y_start, y_end)) = pixel_span_range(min_y, max_y, clip.min_y, clip.max_y) else {
        return;
    };

    let tl0 = is_top_left_edge(x1, y1, x2, y2);
    let tl1 = is_top_left_edge(x2, y2, x0, y0);
    let tl2 = is_top_left_edge(x0, y0, x1, y1);
    let inv_area = 1.0 / area2;

    let c0 = v0.color.to_array();
    let c1 = v1.color.to_array();
    let c2 = v2.color.to_array();
    let uniform_color = c0 == c1 && c1 == c2;
    let constant_uv =
        (v0.uv.x - v1.uv.x).abs() <= 1e-7
            && (v1.uv.x - v2.uv.x).abs() <= 1e-7
            && (v0.uv.y - v1.uv.y).abs() <= 1e-7
            && (v1.uv.y - v2.uv.y).abs() <= 1e-7;
    let const_tex = if constant_uv {
        Some(tex.sample_rgba(v0.uv.x, v0.uv.y))
    } else {
        None
    };

    for y in y_start..y_end {
        let py = y as f32 + 0.5;
        let row_off = y * stride_px * 4;
        for x in x_start..x_end {
            let px = x as f32 + 0.5;
            let e0 = edge_fn(x1, y1, x2, y2, px, py);
            if if tl0 { e0 < 0.0 } else { e0 <= 0.0 } {
                continue;
            }
            let e1 = edge_fn(x2, y2, x0, y0, px, py);
            if if tl1 { e1 < 0.0 } else { e1 <= 0.0 } {
                continue;
            }
            let e2 = edge_fn(x0, y0, x1, y1, px, py);
            if if tl2 { e2 < 0.0 } else { e2 <= 0.0 } {
                continue;
            }

            let w0 = (e0 * inv_area).clamp(0.0, 1.0);
            let w1 = (e1 * inv_area).clamp(0.0, 1.0);
            let w2 = (e2 * inv_area).clamp(0.0, 1.0);

            let (vr, vg, vb, va) = if uniform_color {
                (c0[0] as u32, c0[1] as u32, c0[2] as u32, c0[3] as u32)
            } else {
                (
                    (c0[0] as f32 * w0 + c1[0] as f32 * w1 + c2[0] as f32 * w2 + 0.5) as u32,
                    (c0[1] as f32 * w0 + c1[1] as f32 * w1 + c2[1] as f32 * w2 + 0.5) as u32,
                    (c0[2] as f32 * w0 + c1[2] as f32 * w1 + c2[2] as f32 * w2 + 0.5) as u32,
                    (c0[3] as f32 * w0 + c1[3] as f32 * w1 + c2[3] as f32 * w2 + 0.5) as u32,
                )
            };

            let [tr, tg, tb, ta] = if let Some(t) = const_tex {
                t
            } else {
                let u = v0.uv.x * w0 + v1.uv.x * w1 + v2.uv.x * w2;
                let v = v0.uv.y * w0 + v1.uv.y * w1 + v2.uv.y * w2;
                tex.sample_rgba(u, v)
            };

            let sr = div255(vr * tr as u32);
            let sg = div255(vg * tg as u32);
            let sb = div255(vb * tb as u32);
            let sa = div255(va * ta as u32);
            let idx = row_off + x * 4;
            blend_premul_pixel(&mut dst[idx..idx + 4], sr, sg, sb, sa, format);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, ColorImage, Pos2, epaint::Mesh};

    fn white_tex_delta() -> TexturesDelta {
        let mut img = ColorImage::filled([2, 2], Color32::WHITE);
        img.pixels[0] = Color32::WHITE;
        TexturesDelta {
            set: vec![(
                TextureId::Managed(0),
                egui::epaint::ImageDelta::full(img, TextureOptions::NEAREST),
            )],
            free: Vec::new(),
        }
    }

    #[test]
    fn alpha_only_compression_cuts_font_atlas_to_one_byte_per_pixel() {
        let mut renderer = SoftwareRenderer::new();
        let mut img = ColorImage::filled([8, 8], Color32::TRANSPARENT);
        img.pixels[0] = Color32::from_rgba_premultiplied(120, 120, 120, 120);
        img.pixels[9] = Color32::WHITE;
        let delta = TexturesDelta {
            set: vec![(
                TextureId::Managed(0),
                egui::epaint::ImageDelta::full(img, TextureOptions::LINEAR),
            )],
            free: Vec::new(),
        };
        renderer.update_textures(&delta);
        assert_eq!(renderer.texture_count(), 1);
        assert!(renderer.texture_memory_bytes() <= 128);
        renderer.clear_textures();
        assert_eq!(renderer.texture_count(), 0);
    }

    #[test]
    fn renders_opaque_solid_quad_in_bgra_and_rgba() {
        let mut renderer = SoftwareRenderer::new();
        renderer.update_textures(&white_tex_delta());

        let mut mesh = Mesh::with_texture(TextureId::Managed(0));
        let red = Color32::from_rgb(200, 40, 20);
        mesh.vertices = vec![
            Vertex { pos: Pos2::new(2.0, 2.0), uv: Pos2::ZERO, color: red },
            Vertex { pos: Pos2::new(6.0, 2.0), uv: Pos2::ZERO, color: red },
            Vertex { pos: Pos2::new(6.0, 6.0), uv: Pos2::ZERO, color: red },
            Vertex { pos: Pos2::new(2.0, 6.0), uv: Pos2::ZERO, color: red },
        ];
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        let prims = vec![ClippedPrimitive {
            clip_rect: Rect::from_min_max(Pos2::ZERO, Pos2::new(8.0, 8.0)),
            primitive: Primitive::Mesh(mesh),
        }];

        let mut bgra = vec![0u8; 8 * 8 * 4];
        renderer.render(&mut bgra, 8, 8, 1.0, [10, 20, 30, 255], &prims, PixelFormat::Bgra);
        let inside_bgra = &bgra[(3 * 8 + 3) * 4..(3 * 8 + 3) * 4 + 4];
        assert_eq!(inside_bgra, &[20, 40, 200, 255]);
        let outside_bgra = &bgra[0..4];
        assert_eq!(outside_bgra, &[30, 20, 10, 255]);

        let mut rgba = vec![0u8; 8 * 8 * 4];
        renderer.render(&mut rgba, 8, 8, 1.0, [10, 20, 30, 255], &prims, PixelFormat::Rgba);
        let inside_rgba = &rgba[(3 * 8 + 3) * 4..(3 * 8 + 3) * 4 + 4];
        assert_eq!(inside_rgba, &[200, 40, 20, 255]);
    }

    #[test]
    fn triangle_rasterization_respects_clip_rect_and_blending() {
        let mut renderer = SoftwareRenderer::new();
        renderer.update_textures(&white_tex_delta());

        let mut mesh = Mesh::with_texture(TextureId::Managed(0));
        // Semi-transparent blue premultiplied: alpha ~50% (128), blue = 128.
        let half_blue = Color32::from_rgba_premultiplied(0, 0, 128, 128);
        mesh.vertices = vec![
            Vertex { pos: Pos2::new(0.0, 0.0), uv: Pos2::ZERO, color: half_blue },
            Vertex { pos: Pos2::new(8.0, 0.0), uv: Pos2::ZERO, color: half_blue },
            Vertex { pos: Pos2::new(0.0, 8.0), uv: Pos2::ZERO, color: half_blue },
        ];
        mesh.indices = vec![0, 1, 2];

        let prims = vec![ClippedPrimitive {
            clip_rect: Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(4.0, 4.0)),
            primitive: Primitive::Mesh(mesh),
        }];

        let mut rgba = vec![0u8; 8 * 8 * 4];
        renderer.render(&mut rgba, 8, 8, 1.0, [200, 0, 0, 255], &prims, PixelFormat::Rgba);

        // Inside triangle & clip (1, 1): red blends down by ~50% to ~100, blue becomes ~128.
        let p_in = &rgba[(8 + 1) * 4..(8 + 1) * 4 + 4];
        assert!(p_in[0] >= 98 && p_in[0] <= 101);
        assert_eq!(p_in[2], 128);

        // Outside clip (5, 1) even though near triangle: remains background [200, 0, 0, 255].
        let p_clip = &rgba[(8 + 5) * 4..(8 + 5) * 4 + 4];
        assert_eq!(p_clip, &[200, 0, 0, 255]);
    }
}
