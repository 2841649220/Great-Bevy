//! Bounds and immutable CPU snapshots for mapped buffers.

use alloc::{sync::Arc, vec::Vec};
use core::ops::{Bound, Deref, Range, RangeBounds};
use std::sync::Mutex;

/// Resolves slice bounds without allowing inclusive or excluded bounds to wrap.
pub(super) fn slice_range(size: u64, bounds: impl RangeBounds<u64>) -> Option<Range<u64>> {
    let start = match bounds.start_bound() {
        Bound::Included(&value) => value,
        Bound::Excluded(&value) => value.checked_add(1)?,
        Bound::Unbounded => 0,
    };
    let end = match bounds.end_bound() {
        Bound::Included(&value) => value.checked_add(1)?,
        Bound::Excluded(&value) => value,
        Bound::Unbounded => size,
    };
    (start < end && end <= size).then_some(start..end)
}

/// One readback allocation shared by all views; the mapped range is enforced independently.
pub(crate) struct MappedBufferData {
    bytes: Arc<Vec<u8>>,
    mapped_range: Range<u64>,
}

impl MappedBufferData {
    pub(super) fn new(bytes: Vec<u8>, mapped_range: Range<u64>) -> Option<Self> {
        slice_range(bytes.len() as u64, mapped_range.clone())?;
        Some(Self {
            bytes: Arc::new(bytes),
            mapped_range,
        })
    }

    pub(super) fn view(&self, range: Range<u64>) -> Option<BufferView> {
        if range.start < self.mapped_range.start || range.end > self.mapped_range.end {
            return None;
        }
        slice_range(self.bytes.len() as u64, range.clone())?;
        Some(BufferView {
            bytes: Arc::clone(&self.bytes),
            range: usize::try_from(range.start).ok()?..usize::try_from(range.end).ok()?,
        })
    }
}

/// Releases the mapping lock before reporting an invalid view, so a caught
/// validation panic does not poison future reads or unmapping.
#[track_caller]
pub(super) fn mapped_view(slot: &Mutex<Option<MappedBufferData>>, range: Range<u64>) -> BufferView {
    let view = slot
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|data| data.view(range));
    view.expect("buffer is unmapped or requested view is outside the mapped range")
}

/// A read-only view of a mapped buffer's bytes.
///
/// Views share an immutable CPU snapshot, so taking a view does not copy the
/// buffer and an existing view remains valid after the buffer is unmapped.
#[derive(Debug)]
pub struct BufferView {
    bytes: Arc<Vec<u8>>,
    range: Range<usize>,
}

impl Deref for BufferView {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        &self.bytes[self.range.clone()]
    }
}

impl AsRef<[u8]> for BufferView {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn bounds_cover_inclusive_exclusive_and_unbounded_ranges() {
        assert_eq!(slice_range(8, ..), Some(0..8));
        assert_eq!(slice_range(8, 2..6), Some(2..6));
        assert_eq!(slice_range(8, 2..=7), Some(2..8));
        assert_eq!(
            slice_range(8, (Bound::Excluded(1), Bound::Included(5))),
            Some(2..6)
        );
    }

    #[test]
    fn bounds_reject_overflow_empty_reversed_and_out_of_bounds_ranges() {
        assert_eq!(slice_range(8, ..=u64::MAX), None);
        assert_eq!(
            slice_range(8, (Bound::Excluded(u64::MAX), Bound::Unbounded)),
            None
        );
        for range in [0..0, Range { start: 6, end: 2 }, 0..9, 9..10] {
            assert_eq!(slice_range(8, range), None);
        }
        assert_eq!(slice_range(0, ..), None);
    }

    #[test]
    fn mapped_range_limits_views_and_rejects_short_readbacks() {
        assert!(MappedBufferData::new(vec![0; 4], 0..8).is_none());
        let data = MappedBufferData::new(vec![0, 1, 2, 3, 4, 5, 6, 7], 2..6).unwrap();
        assert_eq!(data.view(3..5).unwrap().as_ref(), &[3, 4]);
        assert!(data.view(0..4).is_none());
        assert!(data.view(4..8).is_none());
        assert!(data.view(4..4).is_none());
    }

    #[test]
    fn views_share_the_original_allocation_and_survive_unmapping() {
        let bytes = vec![0, 1, 2, 3, 4, 5, 6, 7];
        let pointer = bytes.as_ptr();
        let data = MappedBufferData::new(bytes, 0..8).unwrap();
        let first = data.view(0..8).unwrap();
        let second = data.view(2..6).unwrap();
        assert_eq!(first.as_ptr(), pointer);
        assert_eq!(second.as_ptr(), pointer.wrapping_add(2));
        assert!(Arc::ptr_eq(&first.bytes, &second.bytes));
        drop(data);
        assert_eq!(second.as_ref(), &[2, 3, 4, 5]);
    }

    #[test]
    fn invalid_views_do_not_poison_later_reads_or_unmapping() {
        let slot = Mutex::new(Some(
            MappedBufferData::new(vec![0, 1, 2, 3, 4, 5, 6, 7], 2..6).unwrap(),
        ));
        assert!(std::panic::catch_unwind(|| mapped_view(&slot, 0..4)).is_err());
        assert_eq!(mapped_view(&slot, 2..6).as_ref(), &[2, 3, 4, 5]);
        slot.lock().unwrap().take();
        assert!(std::panic::catch_unwind(|| mapped_view(&slot, 2..6)).is_err());
        assert!(!slot.is_poisoned());
    }
}
