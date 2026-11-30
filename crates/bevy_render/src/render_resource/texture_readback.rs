//! Checked byte layouts shared by texture transfers, readbacks and screenshots.

pub(crate) struct TextureCopyRegion {
    pub texture_size: [u32; 3],
    pub is_volume: bool,
    pub mip_level: u32,
    pub mip_level_count: u32,
    pub origin: [u32; 3],
    pub extent: [u32; 3],
    pub block_dimensions: [u32; 2],
}

impl TextureCopyRegion {
    /// Checks the mip, bounds and compressed-format alignment before native calls.
    pub(crate) fn validate(&self) -> Result<[u32; 3], &'static str> {
        if self.mip_level >= self.mip_level_count || self.mip_level >= u32::BITS {
            return Err("texture copy mip level is out of range");
        }
        let mip_size = [
            (self.texture_size[0] >> self.mip_level).max(1),
            (self.texture_size[1] >> self.mip_level).max(1),
            if self.is_volume {
                (self.texture_size[2] >> self.mip_level).max(1)
            } else {
                self.texture_size[2]
            },
        ];
        let mut end = [0; 3];
        for axis in 0..3 {
            if self.extent[axis] == 0 {
                return Err("texture copy extent must be nonzero");
            }
            end[axis] = self.origin[axis]
                .checked_add(self.extent[axis])
                .filter(|&end| end <= mip_size[axis])
                .ok_or("texture copy exceeds the mip bounds")?;
        }
        for axis in 0..2 {
            let block = self.block_dimensions[axis];
            if block == 0
                || !self.origin[axis].is_multiple_of(block)
                || (!self.extent[axis].is_multiple_of(block) && end[axis] != mip_size[axis])
            {
                return Err("texture copy is not aligned to format blocks");
            }
        }
        Ok(mip_size)
    }
}

/// Byte layout after converting texture coordinates to format block coordinates.
pub(crate) struct ReadbackLayoutDescriptor {
    pub buffer_size: u64,
    pub offset: u64,
    pub bytes_per_row: u64,
    pub rows_per_image: u32,
    pub row_bytes: u64,
    pub rows: u32,
    pub layers: u32,
    /// Horizontal byte offset and vertical block-row offset in the source mip.
    pub origin: [u64; 2],
}

pub(crate) struct ReadbackLayout {
    buffer_size: usize,
    offset: usize,
    bytes_per_row: usize,
    layer_stride: usize,
    row_bytes: usize,
    rows: usize,
    layers: usize,
    origin: [usize; 2],
}

impl ReadbackLayout {
    pub(crate) fn new(desc: ReadbackLayoutDescriptor) -> Result<Self, &'static str> {
        if desc.row_bytes == 0 || desc.rows == 0 || desc.layers == 0 {
            return Err("texture readback extent must be nonzero");
        }
        if desc.bytes_per_row < desc.row_bytes || desc.rows_per_image < desc.rows {
            return Err("texture readback row or image pitch is too small");
        }
        let layer_stride = desc
            .bytes_per_row
            .checked_mul(u64::from(desc.rows_per_image))
            .ok_or("texture readback image pitch overflows")?;
        let end = layer_stride
            .checked_mul(u64::from(desc.layers - 1))
            .and_then(|bytes| {
                desc.bytes_per_row
                    .checked_mul(u64::from(desc.rows - 1))
                    .and_then(|rows| bytes.checked_add(rows))
            })
            .and_then(|bytes| bytes.checked_add(desc.offset))
            .and_then(|bytes| bytes.checked_add(desc.row_bytes))
            .ok_or("texture readback range overflows")?;
        if end > desc.buffer_size {
            return Err("texture readback exceeds the destination buffer");
        }
        let addressable = |value| {
            usize::try_from(value)
                .ok()
                .filter(|&value| value <= isize::MAX as usize)
                .ok_or("texture readback layout exceeds addressable memory")
        };
        Ok(Self {
            buffer_size: addressable(desc.buffer_size)?,
            offset: addressable(desc.offset)?,
            bytes_per_row: addressable(desc.bytes_per_row)?,
            layer_stride: addressable(layer_stride)?,
            row_bytes: addressable(desc.row_bytes)?,
            rows: desc.rows as usize,
            layers: desc.layers as usize,
            origin: [addressable(desc.origin[0])?, addressable(desc.origin[1])?],
        })
    }

    pub(crate) fn buffer_size(&self) -> usize {
        self.buffer_size
    }

    pub(crate) fn offset(&self) -> usize {
        self.offset
    }

    pub(crate) fn bytes_per_row(&self) -> usize {
        self.bytes_per_row
    }

    pub(crate) fn layer_stride(&self) -> usize {
        self.layer_stride
    }

    /// Copies meaningful row bytes, preserving destination padding and untouched bytes.
    ///
    /// # Safety
    ///
    /// `source` must refer to a live, synchronized mapping containing the requested
    /// source rows. Each requested row's `row_bytes` must be initialized and readable.
    /// The source region must not overlap `destination`.
    pub(crate) unsafe fn copy_layer(
        &self,
        source: *const u8,
        source_stride: usize,
        layer: usize,
        destination: &mut [u8],
    ) -> Result<(), &'static str> {
        if layer >= self.layers || destination.len() < self.buffer_size {
            return Err("texture readback layer or destination is out of bounds");
        }
        if source_stride
            < self.origin[0]
                .checked_add(self.row_bytes)
                .ok_or("texture readback source row overflows")?
        {
            return Err("texture readback source row pitch is too small");
        }
        // Check the furthest source address before performing any pointer arithmetic.
        self.origin[1]
            .checked_add(self.rows - 1)
            .and_then(|row| row.checked_mul(source_stride))
            .and_then(|bytes| bytes.checked_add(self.origin[0]))
            .and_then(|bytes| bytes.checked_add(self.row_bytes))
            .filter(|&bytes| bytes <= isize::MAX as usize)
            .ok_or("texture readback source range overflows")?;
        for row in 0..self.rows {
            let source_offset = (self.origin[1] + row) * source_stride + self.origin[0];
            let destination_offset =
                self.offset + layer * self.layer_stride + row * self.bytes_per_row;
            // SAFETY: the caller guarantees live initialized source row bytes. The
            // constructor and checks above bound all offsets; padding is never read.
            let bytes =
                unsafe { core::slice::from_raw_parts(source.add(source_offset), self.row_bytes) };
            destination[destination_offset..destination_offset + self.row_bytes]
                .copy_from_slice(bytes);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor() -> ReadbackLayoutDescriptor {
        ReadbackLayoutDescriptor {
            buffer_size: 16,
            offset: 0,
            bytes_per_row: 8,
            rows_per_image: 2,
            row_bytes: 4,
            rows: 2,
            layers: 1,
            origin: [0, 0],
        }
    }

    #[test]
    fn native_and_requested_row_pitches_can_differ_without_reading_padding() {
        // The last row has no padding allocated after it.
        let source = [1, 2, 3, 4, 99, 99, 5, 6, 7, 8];
        let layout = ReadbackLayout::new(descriptor()).unwrap();
        let mut destination = [42; 16];
        // SAFETY: two initialized four-byte rows exist at offsets 0 and 6.
        unsafe { layout.copy_layer(source.as_ptr(), 6, 0, &mut destination) }.unwrap();
        assert_eq!(
            destination,
            [1, 2, 3, 4, 42, 42, 42, 42, 5, 6, 7, 8, 42, 42, 42, 42]
        );
    }

    #[test]
    fn crop_origin_and_buffer_offset_are_applied() {
        let source = [0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
        let layout = ReadbackLayout::new(ReadbackLayoutDescriptor {
            offset: 3,
            bytes_per_row: 4,
            row_bytes: 2,
            origin: [1, 1],
            ..descriptor()
        })
        .unwrap();
        let mut destination = [42; 16];
        // SAFETY: rows 1 and 2 contain the initialized crop at horizontal offset 1.
        unsafe { layout.copy_layer(source.as_ptr(), 4, 0, &mut destination) }.unwrap();
        assert_eq!(&destination[3..5], &[2, 3]);
        assert_eq!(&destination[7..9], &[6, 7]);
        assert_eq!(destination[2], 42);
        assert_eq!(destination[5], 42);
        assert_eq!(destination[9], 42);
    }

    #[test]
    fn array_layers_honor_rows_per_image_and_last_row_does_not_require_padding() {
        let layout = ReadbackLayout::new(ReadbackLayoutDescriptor {
            buffer_size: 36,
            offset: 0,
            rows_per_image: 3,
            layers: 2,
            ..descriptor()
        })
        .unwrap();
        let source = [1, 2, 3, 4, 5, 6, 7, 8];
        let mut destination = [42; 36];
        for layer in 0..2 {
            // SAFETY: each staging layer contains two initialized four-byte rows.
            unsafe { layout.copy_layer(source.as_ptr(), 4, layer, &mut destination) }.unwrap();
        }
        assert_eq!(&destination[0..4], &[1, 2, 3, 4]);
        assert_eq!(&destination[8..12], &[5, 6, 7, 8]);
        assert_eq!(&destination[24..28], &[1, 2, 3, 4]);
        assert_eq!(&destination[32..36], &[5, 6, 7, 8]);
        assert_eq!(&destination[12..24], &[42; 12]);
    }

    #[test]
    fn invalid_and_overflowing_layouts_are_rejected() {
        for desc in [
            ReadbackLayoutDescriptor {
                buffer_size: 11,
                ..descriptor()
            },
            ReadbackLayoutDescriptor {
                bytes_per_row: 3,
                ..descriptor()
            },
            ReadbackLayoutDescriptor {
                rows_per_image: 1,
                ..descriptor()
            },
            ReadbackLayoutDescriptor {
                rows: 0,
                ..descriptor()
            },
            ReadbackLayoutDescriptor {
                layers: 0,
                ..descriptor()
            },
            ReadbackLayoutDescriptor {
                offset: u64::MAX,
                ..descriptor()
            },
            ReadbackLayoutDescriptor {
                bytes_per_row: u64::MAX,
                ..descriptor()
            },
            ReadbackLayoutDescriptor {
                buffer_size: u64::MAX,
                ..descriptor()
            },
        ] {
            assert!(ReadbackLayout::new(desc).is_err());
        }
    }

    #[test]
    fn invalid_native_pitch_and_destination_are_rejected_before_reading() {
        let layout = ReadbackLayout::new(descriptor()).unwrap();
        let pointer = core::ptr::null();
        // SAFETY: each call is rejected before accessing the deliberately null source.
        unsafe {
            assert!(layout.copy_layer(pointer, 3, 0, &mut [0; 16]).is_err());
            assert!(layout.copy_layer(pointer, 8, 0, &mut [0; 8]).is_err());
            assert!(layout.copy_layer(pointer, 8, 1, &mut [0; 16]).is_err());
        }
    }

    #[test]
    fn region_checks_mip_bounds_layer_counts_and_overflow() {
        let region = TextureCopyRegion {
            texture_size: [8, 8, 4],
            is_volume: false,
            mip_level: 1,
            mip_level_count: 4,
            origin: [1, 1, 2],
            extent: [3, 3, 2],
            block_dimensions: [1, 1],
        };
        assert_eq!(region.validate(), Ok([4, 4, 4]));
        assert!(TextureCopyRegion {
            origin: [u32::MAX, 0, 0],
            ..region
        }
        .validate()
        .is_err());
        assert!(TextureCopyRegion {
            mip_level: 4,
            ..region
        }
        .validate()
        .is_err());
        assert!(TextureCopyRegion {
            is_volume: true,
            ..region
        }
        .validate()
        .is_err());
        assert!(TextureCopyRegion {
            extent: [0, 3, 2],
            ..region
        }
        .validate()
        .is_err());
    }

    #[test]
    fn compressed_regions_allow_partial_blocks_only_at_the_mip_edge() {
        let region = TextureCopyRegion {
            texture_size: [6, 6, 1],
            is_volume: false,
            mip_level: 0,
            mip_level_count: 1,
            origin: [4, 4, 0],
            extent: [2, 2, 1],
            block_dimensions: [4, 4],
        };
        assert!(region.validate().is_ok());
        assert!(TextureCopyRegion {
            origin: [2, 4, 0],
            ..region
        }
        .validate()
        .is_err());
        assert!(TextureCopyRegion {
            origin: [0, 0, 0],
            extent: [2, 2, 1],
            ..region
        }
        .validate()
        .is_err());
    }
}
