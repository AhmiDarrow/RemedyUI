//! A frame sent across a browser worker boundary. Tile pixels are already rastered when
//! the frame crosses, so no fonts, native pictures, or device handles are serialized.

use std::fmt;
use std::time::Duration;

use remedy_ui_core::{Color, Rect};
use serde::{Deserialize, Serialize};

use super::{CompositeOp, Damage, FramePlan, LayerId, TileKey};

const MAGIC: [u8; 4] = *b"RUI1";
const PREFIX_LEN: usize = 8;
const MAX_METADATA_BYTES: usize = 16 * 1024 * 1024;
const MAX_PACKET_BYTES: usize = 128 * 1024 * 1024;

/// A premultiplied RGBA8 tile, with consecutive rows and no stride padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileUpload {
    /// The layer owning the tile.
    pub layer: LayerId,
    /// The tile's cache key in the layer.
    pub key: TileKey,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Premultiplied RGBA8 pixels.
    pub rgba: Vec<u8>,
}

/// One presentation. The receiver retains uploaded tiles across frames and releases them
/// as directed by the plan. It must consume frames in order or invalidate its tile cache.
#[derive(Clone, Debug)]
pub struct WorkerFrame {
    /// Target width in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// The target's clear color.
    pub background: Color,
    /// The compositor plan, with no raster requests.
    pub plan: FramePlan,
    /// Rastered tiles to replace or add.
    pub uploads: Vec<TileUpload>,
}

/// A frame cannot be sent or consumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransportError {
    /// Invalid packet header or metadata.
    InvalidPacket,
    /// Dimensions are outside the compositor's range.
    InvalidDimensions,
    /// Tile dimensions and actual byte count disagree.
    InvalidPixels,
    /// Packet or metadata exceeds the transport limit.
    TooLarge,
    /// A worker frame contains display lists instead of rastered tiles.
    UnrasteredTiles,
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidPacket => "invalid compositor worker packet",
            Self::InvalidDimensions => "invalid compositor worker frame or tile dimensions",
            Self::InvalidPixels => "compositor worker tile byte count does not match its dimensions",
            Self::TooLarge => "compositor worker packet exceeds its size limit",
            Self::UnrasteredTiles => "compositor worker frames require rastered tiles",
        })
    }
}

impl std::error::Error for TransportError {}

#[derive(Deserialize, Serialize)]
struct Header<Released, Ops, Rects> {
    width: u32,
    height: u32,
    background: Color,
    released: Released,
    ops: Ops,
    damage: Rects,
    animating: bool,
    pending: usize,
    wake_in: Option<Duration>,
    tiles: Vec<TileHeader>,
}

type OwnedHeader = Header<Vec<(LayerId, TileKey)>, Vec<CompositeOp>, Vec<Rect>>;

#[derive(Deserialize, Serialize)]
struct TileHeader {
    layer: LayerId,
    key: TileKey,
    width: u32,
    height: u32,
}

impl WorkerFrame {
    /// Encodes a single buffer suitable for transferring in a worker message.
    pub fn encode(&self) -> Result<Vec<u8>, TransportError> {
        dimensions(self.width, self.height)?;
        if !self.plan.raster.is_empty() {
            return Err(TransportError::UnrasteredTiles);
        }
        let mut pixel_len = 0;
        let mut tiles = Vec::with_capacity(self.uploads.len());
        for tile in &self.uploads {
            if pixel_bytes(tile.width, tile.height)? != tile.rgba.len() {
                return Err(TransportError::InvalidPixels);
            }
            pixel_len = packet_len(pixel_len, tile.rgba.len())?;
            tiles.push(TileHeader {
                layer: tile.layer,
                key: tile.key,
                width: tile.width,
                height: tile.height,
            });
        }
        let metadata = serde_json::to_vec(&Header {
            width: self.width,
            height: self.height,
            background: self.background,
            released: self.plan.released.as_slice(),
            ops: self.plan.ops.as_slice(),
            damage: self.plan.damage.rects(),
            animating: self.plan.animating,
            pending: self.plan.pending,
            wake_in: self.plan.wake_in,
            tiles,
        })
        .map_err(|_| TransportError::InvalidPacket)?;
        if metadata.len() > MAX_METADATA_BYTES {
            return Err(TransportError::TooLarge);
        }
        let mut packet = Vec::with_capacity(packet_len(PREFIX_LEN + metadata.len(), pixel_len)?);
        packet.extend_from_slice(&MAGIC);
        packet.extend_from_slice(&(metadata.len() as u32).to_le_bytes());
        packet.extend_from_slice(&metadata);
        for tile in &self.uploads {
            packet.extend_from_slice(&tile.rgba);
        }
        Ok(packet)
    }

    /// Decodes a frame and checks the pixel data before it reaches the renderer.
    pub fn decode(packet: &[u8]) -> Result<Self, TransportError> {
        if packet.len() > MAX_PACKET_BYTES {
            return Err(TransportError::TooLarge);
        }
        let Some(packet) = packet.strip_prefix(&MAGIC) else {
            return Err(TransportError::InvalidPacket);
        };
        let Some((length, body)) = packet.split_first_chunk::<4>() else {
            return Err(TransportError::InvalidPacket);
        };
        let metadata_len = u32::from_le_bytes(*length) as usize;
        if metadata_len > MAX_METADATA_BYTES {
            return Err(TransportError::TooLarge);
        }
        let Some((metadata, mut pixels)) = body.split_at_checked(metadata_len) else {
            return Err(TransportError::InvalidPacket);
        };
        let header: OwnedHeader =
            serde_json::from_slice(metadata).map_err(|_| TransportError::InvalidPacket)?;
        dimensions(header.width, header.height)?;
        let mut uploads = Vec::with_capacity(header.tiles.len());
        for tile in header.tiles {
            let len = pixel_bytes(tile.width, tile.height)?;
            let Some((rgba, remaining)) = pixels.split_at_checked(len) else {
                return Err(TransportError::InvalidPixels);
            };
            pixels = remaining;
            uploads.push(TileUpload {
                layer: tile.layer,
                key: tile.key,
                width: tile.width,
                height: tile.height,
                rgba: rgba.to_vec(),
            });
        }
        if !pixels.is_empty() {
            return Err(TransportError::InvalidPixels);
        }
        let mut damage = Damage::new();
        for rect in header.damage {
            damage.add(rect);
        }
        Ok(Self {
            width: header.width,
            height: header.height,
            background: header.background,
            plan: FramePlan {
                raster: Vec::new(),
                released: header.released,
                ops: header.ops,
                damage,
                animating: header.animating,
                pending: header.pending,
                wake_in: header.wake_in,
            },
            uploads,
        })
    }
}

fn dimensions(width: u32, height: u32) -> Result<(), TransportError> {
    if width == 0 || height == 0 || width > u32::from(u16::MAX) || height > u32::from(u16::MAX) {
        return Err(TransportError::InvalidDimensions);
    }
    Ok(())
}

fn pixel_bytes(width: u32, height: u32) -> Result<usize, TransportError> {
    dimensions(width, height)?;
    let len = u64::from(width) * u64::from(height) * 4;
    if len > MAX_PACKET_BYTES as u64 {
        return Err(TransportError::TooLarge);
    }
    Ok(len as usize)
}

fn packet_len(before: usize, after: usize) -> Result<usize, TransportError> {
    before.checked_add(after).filter(|&len| len <= MAX_PACKET_BYTES).ok_or(TransportError::TooLarge)
}

#[cfg(test)]
mod tests {
    use remedy_ui_core::CornerRadii;

    use crate::paint::Affine;

    use super::*;

    fn frame() -> WorkerFrame {
        let layer = LayerId(7);
        let key = TileKey { col: -1, row: 0, scale: 64 };
        let rect = Rect::new(0.0, 0.0, 2.0, 1.0);
        WorkerFrame {
            width: 320,
            height: 240,
            background: Color::TRANSPARENT,
            plan: FramePlan {
                released: vec![(LayerId(8), key)],
                ops: vec![
                    CompositeOp::PushClip { transform: Affine::IDENTITY, rect, radii: CornerRadii::ZERO },
                    CompositeOp::Tile {
                        layer,
                        key,
                        transform: Affine::IDENTITY,
                        rect,
                        raster_scale: 1.0,
                        area: rect,
                    },
                    CompositeOp::PopClip,
                ],
                damage: Damage::of(rect),
                pending: 4,
                animating: true,
                wake_in: Some(Duration::from_millis(17)),
                ..FramePlan::default()
            },
            uploads: vec![TileUpload { layer, key, width: 2, height: 1, rgba: vec![0, 1, 2, 3, 4, 5, 6, 7] }],
        }
    }

    #[test]
    fn transports_pixels_and_the_compositor_plan() -> Result<(), TransportError> {
        let frame = frame();
        let packet = frame.encode()?;
        assert!(frame.uploads.first().is_some_and(|tile| packet.ends_with(&tile.rgba)));
        let received = WorkerFrame::decode(&packet)?;
        assert_eq!((received.width, received.height), (frame.width, frame.height));
        assert_eq!(received.background, frame.background);
        assert_eq!(received.plan.released, frame.plan.released);
        assert_eq!(received.plan.ops, frame.plan.ops);
        assert_eq!(received.plan.damage, frame.plan.damage);
        assert_eq!(received.plan.wake_in, frame.plan.wake_in);
        assert_eq!(received.plan.pending, frame.plan.pending);
        assert_eq!(received.plan.animating, frame.plan.animating);
        assert_eq!(received.uploads, frame.uploads);
        Ok(())
    }

    #[test]
    fn rejects_damaged_packets_and_invalid_pixel_sizes() -> Result<(), TransportError> {
        let mut frame = frame();
        let mut packet = frame.encode()?;
        packet.pop();
        assert_eq!(WorkerFrame::decode(&packet).err(), Some(TransportError::InvalidPixels));
        packet.extend_from_slice(&[7, 8]);
        assert_eq!(WorkerFrame::decode(&packet).err(), Some(TransportError::InvalidPixels));
        let Some(first) = packet.first_mut() else { return Err(TransportError::InvalidPacket) };
        *first = b'X';
        assert_eq!(WorkerFrame::decode(&packet).err(), Some(TransportError::InvalidPacket));

        let Some(tile) = frame.uploads.first_mut() else { return Err(TransportError::InvalidPixels) };
        tile.rgba.pop();
        assert_eq!(frame.encode().err(), Some(TransportError::InvalidPixels));
        if let Some(tile) = frame.uploads.first_mut() {
            tile.height = 0;
        }
        assert_eq!(frame.encode().err(), Some(TransportError::InvalidDimensions));
        Ok(())
    }
}
