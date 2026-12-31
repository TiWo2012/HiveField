//! Kitty graphics protocol support (APC `G` sequences).
//!
//! Implements the subset terminals actually emit: direct data (`t=d`) in raw
//! RGB/RGBA or PNG (`f=100`), transmit-and-display (`a=T`), plus transmit
//! (`a=t`) + put (`a=p`) by image id. Placements are anchored at the cursor
//! cell when the command arrives. Kitty chunking (`m=1`) is supported.

use std::collections::HashMap;

use base64::Engine as _;
use image::GenericImageView;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub image_id: u32,
    pub placement_id: u32,
    /// Grid cell coordinate of the top-left corner.
    pub col: usize,
    pub row: usize,
    /// Cell extent (0 = natural size in cells, resolved from px/cell size).
    pub cols: u32,
    pub rows: u32,
    pub z: i32,
}

#[derive(Clone, Debug)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct KittyState {
    pub images: HashMap<u32, ImageData>,
    pub placements: Vec<Placement>,
    chunk: Vec<u8>,
    chunk_control: HashMap<String, String>,
}

struct Control {
    pairs: HashMap<String, String>,
}

impl Control {
    fn parse(s: &str) -> Self {
        let mut pairs = HashMap::new();
        for part in s.split(',') {
            if let Some((k, v)) = part.split_once('=') {
                pairs.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
        Self { pairs }
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.pairs.get(key).map(|s| s.as_str())
    }
    fn u32(&self, key: &str) -> Option<u32> {
        self.get(key)?.parse().ok()
    }
    fn i32(&self, key: &str) -> Option<i32> {
        self.get(key)?.parse().ok()
    }
}

fn decode_base64(data: &[u8]) -> Option<Vec<u8>> {
    let engine = base64::engine::general_purpose::STANDARD;
    engine.decode(data).ok()
}

fn decode_image(control: &Control, data: &[u8]) -> Option<ImageData> {
    let format = control.u32("f").unwrap_or(32);
    let raw = decode_base64(data)?;
    match format {
        100 => {
            let img = image::load_from_memory(&raw).ok()?;
            let (width, height) = img.dimensions();
            Some(ImageData {
                width,
                height,
                rgba: img.to_rgba8().into_raw(),
            })
        }
        24 | 32 => {
            let width = control.u32("s")?;
            let height = control.u32("v")?;
            let bpp = if format == 24 { 3 } else { 4 };
            if raw.len() != (width * height) as usize * bpp {
                return None;
            }
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for px in raw.chunks_exact(bpp) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], if bpp == 4 { px[3] } else { 255 }]);
            }
            Some(ImageData {
                width,
                height,
                rgba,
            })
        }
        _ => None,
    }
}

impl KittyState {
    /// Feed one APC payload (the bytes after the leading `G`).
    pub fn feed(&mut self, payload: &[u8]) -> Option<String> {
        let split = payload.iter().position(|b| *b == b';');
        let (control_bytes, data) = match split {
            Some(i) => (&payload[..i], &payload[i + 1..]),
            None => (payload, &[][..]),
        };
        let control_str = String::from_utf8_lossy(control_bytes);
        let control = Control::parse(&control_str);

        let more = control.u32("m") == Some(1);
        if more || !self.chunk.is_empty() {
            if self.chunk.is_empty() {
                self.chunk_control = control.pairs.clone();
            }
            self.chunk.extend_from_slice(data);
            if more {
                return Some("OK".into());
            }
            let completed = std::mem::take(&mut self.chunk);
            let ctrl = Control {
                pairs: std::mem::take(&mut self.chunk_control),
            };
            return self.dispatch(&ctrl, &completed);
        }
        self.dispatch(&control, data)
    }

    fn dispatch(&mut self, control: &Control, data: &[u8]) -> Option<String> {
        let action = control.get("a").unwrap_or("t");
        let image_id = control.u32("i").unwrap_or(0);
        match action {
            "q" => Some("OK".into()),
            "d" | "f" | "t" | "T" | "p" => {
                if action != "p" {
                    let Some(img) = decode_image(control, data) else {
                        return Some("EBADIMAGE".into());
                    };
                    self.images.insert(image_id, img);
                }
                if action == "t" {
                    return Some("OK".into());
                }
                if !self.images.contains_key(&image_id) {
                    return Some("ENOIMAGE".into());
                }
                self.placements.push(Placement {
                    image_id,
                    placement_id: control.u32("p").unwrap_or(0),
                    col: 0,
                    row: 0,
                    cols: control.u32("c").unwrap_or(0),
                    rows: control.u32("r").unwrap_or(0),
                    z: control.i32("z").unwrap_or(0),
                });
                Some("OK".into())
            }
            _ => Some("EUNSUPPORTED".into()),
        }
    }

    pub fn clear(&mut self) {
        self.images.clear();
        self.placements.clear();
        self.chunk.clear();
        self.chunk_control.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(s: &str) -> Vec<u8> {
        s.as_bytes().to_vec()
    }

    #[test]
    fn raw_rgba_image_is_transmitted_and_placed() {
        let mut k = KittyState::default();
        // 2x1 RGBA: red, green.
        let data =
            base64::engine::general_purpose::STANDARD.encode([255, 0, 0, 255, 0, 255, 0, 255]);
        let reply = k.feed(&payload(&format!("a=T,f=32,s=2,v=1,i=7;{data}")));
        assert_eq!(reply.as_deref(), Some("OK"));
        assert_eq!(k.images[&7].width, 2);
        assert_eq!(k.placements.len(), 1);
        assert_eq!(k.placements[0].image_id, 7);
    }

    #[test]
    fn transmit_only_does_not_place() {
        let mut k = KittyState::default();
        let data = base64::engine::general_purpose::STANDARD.encode([1, 2, 3, 255]);
        k.feed(&payload(&format!("a=t,f=32,s=1,v=1,i=3;{data}")));
        assert_eq!(k.placements.len(), 0);
        k.feed(&payload("a=p,i=3"));
        assert_eq!(k.placements.len(), 1);
    }

    #[test]
    fn chunked_transmission_reassembles() {
        let mut k = KittyState::default();
        let full = base64::engine::general_purpose::STANDARD.encode([10u8, 20, 30, 40]);
        let (a, b) = full.split_at(4);
        assert_eq!(
            k.feed(&payload(&format!("a=T,f=32,s=1,v=1,i=9,m=1;{a}")))
                .as_deref(),
            Some("OK")
        );
        assert!(k.images.is_empty());
        assert_eq!(k.feed(&payload(&format!("m=0;{b}"))).as_deref(), Some("OK"));
        assert_eq!(k.images[&9].rgba, vec![10, 20, 30, 40]);
        assert_eq!(k.placements.len(), 1);
    }

    #[test]
    fn missing_image_is_reported() {
        let mut k = KittyState::default();
        assert_eq!(k.feed(&payload("a=p,i=99")).as_deref(), Some("ENOIMAGE"));
    }

    #[test]
    fn unsupported_action_is_reported() {
        let mut k = KittyState::default();
        assert_eq!(k.feed(&payload("a=z,i=1")).as_deref(), Some("EUNSUPPORTED"));
    }

    #[test]
    fn malformed_image_is_reported() {
        let mut k = KittyState::default();
        assert_eq!(
            k.feed(&payload("a=T,f=32,s=2,v=2,i=1;AAAA")).as_deref(),
            Some("EBADIMAGE")
        );
    }

    #[test]
    fn png_data_is_decoded() {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());
        let mut k = KittyState::default();
        assert_eq!(
            k.feed(&payload(&format!("a=T,f=100,i=4;{data}")))
                .as_deref(),
            Some("OK")
        );
        let im = &k.images[&4];
        assert_eq!((im.width, im.height), (2, 2));
        assert_eq!(&im.rgba[..4], &[1, 2, 3, 255]);
    }
}
