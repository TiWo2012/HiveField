//! A simple shelf-packing RGBA atlas for rasterised glyphs.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub struct Atlas {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8 pixels, `width * height * 4` bytes.
    pub data: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
    dirty: Vec<DirtyRect>,
    full_dirty: bool,
}

impl Atlas {
    pub const PADDING: u32 = 1;

    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0; (width * height * 4) as usize],
            cursor_x: 0,
            cursor_y: 0,
            row_height: 0,
            dirty: Vec::new(),
            full_dirty: true,
        }
    }

    /// Reserve `width` x `height` pixels (with a one-pixel gutter on the right
    /// and bottom). Returns `None` when the shelf packer runs out of space.
    pub fn alloc(&mut self, width: u32, height: u32) -> Option<AtlasRegion> {
        if width == 0 || height == 0 || width + Self::PADDING > self.width {
            return None;
        }
        let need_w = width + Self::PADDING;
        if self.cursor_x + need_w > self.width {
            // Next shelf.
            self.cursor_y += self.row_height;
            self.cursor_x = 0;
            self.row_height = 0;
        }
        if self.cursor_y + height + Self::PADDING > self.height {
            return None;
        }
        let region = AtlasRegion {
            x: self.cursor_x,
            y: self.cursor_y,
            width,
            height,
        };
        self.cursor_x += need_w;
        self.row_height = self.row_height.max(height + Self::PADDING);
        Some(region)
    }

    /// Copy RGBA pixels into a previously allocated region and record the
    /// modified rectangle for upload.
    pub fn write(&mut self, region: AtlasRegion, pixels: &[u8]) {
        debug_assert_eq!(pixels.len(), (region.width * region.height * 4) as usize);
        for row in 0..region.height {
            let src = (row * region.width * 4) as usize;
            let dst = (((region.y + row) * self.width + region.x) * 4) as usize;
            self.data[dst..dst + (region.width * 4) as usize]
                .copy_from_slice(&pixels[src..src + (region.width * 4) as usize]);
        }
        self.dirty.push(DirtyRect {
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
        });
    }

    pub fn take_dirty(&mut self) -> (bool, Vec<DirtyRect>) {
        (
            std::mem::take(&mut self.full_dirty),
            std::mem::take(&mut self.dirty),
        )
    }

    /// Merge dirty rects into a bounding box (used by tests/diagnostics).
    pub fn dirty_bounds(&self) -> Option<DirtyRect> {
        let mut iter = self.dirty.iter();
        let first = *iter.next()?;
        let (mut x0, mut y0, mut x1, mut y1) = (
            first.x,
            first.y,
            first.x + first.width,
            first.y + first.height,
        );
        for r in iter {
            x0 = x0.min(r.x);
            y0 = y0.min(r.y);
            x1 = x1.max(r.x + r.width);
            y1 = y1.max(r.y + r.height);
        }
        Some(DirtyRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocates_with_padding_and_wraps_to_next_shelf() {
        let mut a = Atlas::new(16, 16);
        let r1 = a.alloc(6, 4).unwrap();
        assert_eq!((r1.x, r1.y, r1.width, r1.height), (0, 0, 6, 4));
        let r2 = a.alloc(6, 4).unwrap();
        assert_eq!((r2.x, r2.y), (7, 0));
        // 7 + 7 = 14, only 2 px left: wraps to a new shelf at y = 5.
        let r3 = a.alloc(6, 4).unwrap();
        assert_eq!((r3.x, r3.y), (0, 5));
    }

    #[test]
    fn returns_none_when_full() {
        // 12 wide fits two 4x4 tiles (4+1 gutter each); 10 tall fits two rows.
        let mut a = Atlas::new(12, 10);
        assert_eq!(a.alloc(4, 4).unwrap().x, 0);
        assert_eq!(a.alloc(4, 4).unwrap().x, 5);
        let third = a.alloc(4, 4).unwrap();
        assert_eq!((third.x, third.y), (0, 5));
        assert_eq!(a.alloc(4, 4).unwrap().x, 5);
        // Next shelf would start at y = 10, leaving no room.
        assert!(a.alloc(4, 4).is_none());
        assert!(a.alloc(13, 1).is_none());
        assert!(a.alloc(0, 1).is_none());
    }

    #[test]
    fn write_copies_pixels_and_tracks_dirty_rects() {
        let mut a = Atlas::new(8, 8);
        let region = a.alloc(2, 2).unwrap();
        let pixels = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        a.write(region, &pixels);
        // Row 0 of the tile lands at the start of the atlas; row 1 lands one
        // atlas row (8 px = 32 bytes) later. The gutter stays untouched.
        assert_eq!(&a.data[0..8], &pixels[0..8]);
        assert_eq!(&a.data[8..16], &[0; 8]);
        assert_eq!(&a.data[32..40], &pixels[8..16]);
        assert_eq!(&a.data[40..48], &[0; 8]);
        let (full, dirty) = a.take_dirty();
        assert!(full);
        assert_eq!(
            dirty,
            vec![DirtyRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2
            }]
        );
        let (full, dirty) = a.take_dirty();
        assert!(!full);
        assert!(dirty.is_empty());
    }

    #[test]
    fn dirty_bounds_merges_rects() {
        let mut a = Atlas::new(32, 32);
        let r1 = a.alloc(4, 4).unwrap();
        a.write(r1, &[0; 64]);
        let r2 = a.alloc(8, 4).unwrap();
        a.write(r2, &[0; 128]);
        let b = a.dirty_bounds().unwrap();
        assert_eq!(
            b,
            DirtyRect {
                x: 0,
                y: 0,
                width: 13,
                height: 4
            }
        );
    }
}
