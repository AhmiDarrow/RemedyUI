// Copyright 2026 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::sync::Arc;
use alloc::vec::Vec;
use vello_common::pixmap::Pixmap;

// Don't retain very large temporary surfaces after their frame. At most two
// buffers of this capacity are held (the layer spare and the blur scratch).
const MAX_RETAINED_FILTER_PIXELS: usize = 1024 * 1024;

#[derive(Debug, Default)]
pub(crate) struct FilterContext {
    /// The rendered pixmaps for each filter layer.
    layers: Vec<Option<Arc<Pixmap>>>,
    scratch: ScratchBuffer,
    spare_layer: Option<Pixmap>,
}

impl FilterContext {
    #[cfg(feature = "multithreading")]
    pub(crate) fn new(num_layers: usize) -> Self {
        Self { layers: (0..num_layers).map(|_| None).collect(), ..Self::default() }
    }

    pub(crate) fn take_pixmap(&mut self, width: u16, height: u16) -> Pixmap {
        let Some(mut pixmap) = self.spare_layer.take() else { return Pixmap::new(width, height) };
        pixmap.resize(width, height);
        pixmap.set_may_have_transparency(true);
        pixmap
    }

    /// Drops the completed frame's layers while retaining bounded scratch storage
    /// for its successor. The bucketer must release its layer references first.
    pub(crate) fn finish_frame(&mut self) {
        for layer in self.layers.drain(..).flatten() {
            let Ok(pixmap) = Arc::try_unwrap(layer) else { continue };
            let capacity = pixmap.capacity();
            if capacity <= MAX_RETAINED_FILTER_PIXELS
                && self.spare_layer.as_ref().is_none_or(|old| old.capacity() < capacity)
            {
                self.spare_layer = Some(pixmap);
            }
        }
        if self
            .scratch
            .scratch_buffer
            .as_ref()
            .is_some_and(|pixmap| pixmap.capacity() > MAX_RETAINED_FILTER_PIXELS)
        {
            self.scratch.scratch_buffer = None;
        }
    }

    pub(crate) fn scratch(&mut self) -> &mut ScratchBuffer {
        &mut self.scratch
    }

    pub(crate) fn set_layer(&mut self, id: usize, pixmap: Pixmap) {
        if id >= self.layers.len() {
            self.layers.resize_with(id + 1, || None);
        }
        self.layers[id] = Some(Arc::new(pixmap));
    }

    pub(crate) fn filter_layer(&self, id: usize) -> Option<Arc<Pixmap>> {
        self.layers.get(id).and_then(Option::as_ref).cloned()
    }
}

#[derive(Debug, Default)]
pub(crate) struct ScratchBuffer {
    scratch_buffer: Option<Pixmap>,
}

impl ScratchBuffer {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn get_scratch_buffer(&mut self, width: u16, height: u16) -> &mut Pixmap {
        match &mut self.scratch_buffer {
            None => {
                self.scratch_buffer = Some(Pixmap::new(width, height));
            }
            Some(buf) if buf.width() < width || buf.height() < height => {
                buf.resize(width, height);
            }
            Some(_) => {}
        }

        self.scratch_buffer.as_mut().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finishing_a_frame_recycles_storage_but_invalidates_layers() {
        let mut filters = FilterContext::default();
        let layer = Pixmap::new(16, 16);
        let layer_storage = layer.data_as_u8_slice().as_ptr();
        let blur_storage = filters.scratch().get_scratch_buffer(16, 16).data_as_u8_slice().as_ptr();
        filters.set_layer(1, layer);

        filters.finish_frame();
        assert!(filters.filter_layer(1).is_none());
        assert_eq!(filters.take_pixmap(8, 8).data_as_u8_slice().as_ptr(), layer_storage);
        assert_eq!(filters.scratch().get_scratch_buffer(8, 8).data_as_u8_slice().as_ptr(), blur_storage);
    }
}
