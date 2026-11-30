use crate::renderer::diligent_registry::DiligentHandle;
use alloc::sync::Arc;
use bevy_utils::define_atomic_id;
use core::ops::{Deref, RangeBounds};
use std::sync::Mutex;
use wgpu_types::{BufferAddress, BufferUsages};

pub use super::buffer_data::BufferView;
use super::buffer_data::{mapped_view, slice_range, MappedBufferData};

define_atomic_id!(BufferId);

/// A GPU-accessible buffer.
///
/// The primary handle is a Diligent [`IBuffer`](diligent_rs::Buffer)
/// (M1-4b-2: the transition wgpu buffer is gone - `Deref` no longer exists;
/// size/usage/as_entire_binding are inherent methods).
///
/// Can be created via [`RenderDevice::create_buffer`](crate::renderer::RenderDevice::create_buffer).
#[derive(Clone)]
pub struct Buffer {
    pub(crate) id: BufferId,
    /// Removes the non-owning registry pointer after the last buffer clone drops.
    /// Declared before `value` so the entry is removed before its handle releases.
    pub(crate) _registry_registration:
        Option<Arc<crate::renderer::diligent_registry::RegistryRegistration>>,
    /// The Diligent buffer. `None` only when the Diligent creation failed
    /// (logged).
    pub(crate) value: Option<DiligentHandle<diligent_rs::Buffer>>,
    /// The size of the buffer allocation in bytes.
    pub(crate) size: u64,
    /// The usages the buffer was created with.
    pub(crate) usage: BufferUsages,
    /// The diligent immediate context of the creating device (used by the
    /// blocking map paths; the handle is `Send + Sync`).
    pub(crate) context_handle: Option<DiligentHandle<diligent_rs::DeviceContext>>,
    /// The Diligent device needed to fence GPU work before a blocking map.
    pub(crate) device_handle: Option<DiligentHandle<diligent_rs::RenderDevice>>,
    /// The mapped readback data (set by `RenderDevice::map_buffer` /
    /// `CommandEncoder::map_buffer_on_submit`; cleared by `unmap`).
    pub(crate) mapped: Arc<Mutex<Option<MappedBufferData>>>,
    /// A pending texture readback (set by `CommandEncoder::copy_texture_to_buffer`;
    /// packed by `BufferSlice::map_async` from same-format staging textures).
    pub(crate) pending_readback: Arc<Mutex<Vec<crate::texture::TextureReadbackPending>>>,
}

impl core::fmt::Debug for Buffer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Buffer")
            .field("id", &self.id)
            .field("diligent", &self.value.is_some())
            .field("size", &self.size)
            .finish()
    }
}

impl Buffer {
    #[inline]
    pub fn id(&self) -> BufferId {
        self.id
    }

    /// Returns a [`BufferSlice`] referring to the portion of `self`'s
    /// contents indicated by `bounds`, in bytes.
    #[track_caller]
    pub fn slice(&self, bounds: impl RangeBounds<BufferAddress>) -> BufferSlice<'_> {
        let core::ops::Range { start, end } = slice_range(self.size, bounds)
            .expect("buffer slice bounds overflow or are empty, reversed, or out of range");
        let size = end - start;
        BufferSlice {
            inner: WgpuBufferSlice {
                buffer: self,
                offset: start,
                size: core::num::NonZeroU64::new(size).unwrap(),
            },
        }
    }

    /// Gains read access to the mapped bytes of the buffer (the buffer must
    /// have been mapped via map_buffer_on_submit/RenderDevice::map_buffer).
    #[track_caller]
    pub fn get_mapped_range(&self) -> BufferView {
        self.slice(..).get_mapped_range()
    }

    /// Unmaps the buffer from host memory (discards the mapped readback
    /// data).
    pub fn unmap(&self) {
        *self.mapped.lock().unwrap() = None;
    }

    /// Returns the length of the buffer allocation in bytes.
    pub fn size(&self) -> BufferAddress {
        self.size
    }

    /// Returns the usages this buffer was created with.
    pub fn usage(&self) -> BufferUsages {
        self.usage
    }

    /// Returns the binding view of the entire buffer.
    pub fn as_entire_binding(&self) -> crate::render_resource::BindingResource<'_> {
        crate::render_resource::BindingResource::Buffer(self.as_entire_buffer_binding())
    }

    /// Returns the binding view of the entire buffer.
    pub fn as_entire_buffer_binding(&self) -> crate::render_resource::BufferBinding<'_> {
        crate::render_resource::BufferBinding {
            buffer: self,
            offset: 0,
            size: None,
        }
    }

    /// Stores the mapped readback data (consumed by `get_mapped_range`).
    pub(crate) fn store_mapped(
        &self,
        data: Vec<u8>,
        range: core::ops::Range<u64>,
    ) -> Result<(), crate::render_resource::BufferAsyncError> {
        let data =
            MappedBufferData::new(data, range).ok_or(crate::render_resource::BufferAsyncError)?;
        *self.mapped.lock().unwrap() = Some(data);
        Ok(())
    }

    /// The Diligent buffer, when this instance has one.
    pub(crate) fn diligent(&self) -> Option<&diligent_rs::Buffer> {
        self.value.as_deref()
    }

    /// The diligent immediate context, when this buffer was created by a
    /// device with an engine (used by the blocking map paths).
    pub(crate) fn context(&self) -> Option<&diligent_rs::DeviceContext> {
        self.context_handle.as_deref()
    }
}

/// A slice of a [`Buffer`], to be used for vertex or index data or to be
/// mapped.
#[derive(Clone, Copy, Debug)]
pub struct BufferSlice<'a> {
    inner: WgpuBufferSlice<'a>,
}

/// The deref target of [`BufferSlice`] (mirrors the wgpu `BufferSlice` shape:
/// consumer code that derefs a bevy `BufferSlice` - e.g. `*buffer.slice(..)` -
/// receives a value of this type, which converts back to a [`BufferSlice`]).
#[derive(Clone, Copy, Debug)]
pub struct WgpuBufferSlice<'a> {
    buffer: &'a Buffer,
    offset: BufferAddress,
    size: core::num::NonZeroU64,
}

impl<'a> Deref for BufferSlice<'a> {
    type Target = WgpuBufferSlice<'a>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<'a> From<WgpuBufferSlice<'a>> for BufferSlice<'a> {
    fn from(value: WgpuBufferSlice<'a>) -> Self {
        Self { inner: value }
    }
}

impl<'a> From<BufferSlice<'a>> for WgpuBufferSlice<'a> {
    fn from(value: BufferSlice<'a>) -> Self {
        value.inner
    }
}

impl<'a> BufferSlice<'a> {
    /// Returns the [`BufferId`] of the buffer this is a slice of.
    #[inline]
    pub fn id(&self) -> BufferId {
        self.inner.buffer.id
    }

    /// Returns the buffer this is a slice of.
    pub fn buffer(&self) -> &'a Buffer {
        self.inner.buffer
    }

    /// Returns the offset in the buffer this slice starts at.
    pub fn offset(&self) -> BufferAddress {
        self.inner.offset
    }

    /// Returns the size of this slice.
    pub fn size(&self) -> crate::render_resource::BufferSize {
        self.inner.size
    }

    /// Gains read access to the mapped bytes of the buffer (the buffer must
    /// have been mapped via `map_buffer_on_submit`/`RenderDevice::map_buffer`).
    #[track_caller]
    pub fn get_mapped_range(&self) -> BufferView {
        mapped_view(
            &self.inner.buffer.mapped,
            self.inner.offset..self.inner.offset + self.inner.size.get(),
        )
    }

    /// Maps the buffer to host memory and invokes the callback with the
    /// result (blocking map: the diligent readback executes immediately).
    ///
    /// When a texture readback was recorded for this buffer via
    /// `CommandEncoder::copy_texture_to_buffer`, the readback is executed
    /// here (the texture contents were captured when the copy was encoded).
    /// Write mappings and buffers without MAP_READ usage return an error.
    pub fn map_async(
        &self,
        mode: crate::render_resource::MapMode,
        callback: impl FnOnce(Result<(), crate::render_resource::BufferAsyncError>) + Send + 'static,
    ) {
        let result = self.map_async_blocking(mode);
        callback(result);
    }

    pub(crate) fn map_async_blocking(
        &self,
        mode: crate::render_resource::MapMode,
    ) -> Result<(), crate::render_resource::BufferAsyncError> {
        let buffer = self.inner.buffer;
        // Write mappings cannot be represented by the immutable readback snapshot.
        // Reject them before consuming a pending copy or reading undefined native bytes.
        if !matches!(mode, crate::render_resource::MapMode::Read)
            || !buffer.usage.contains(BufferUsages::MAP_READ)
        {
            return Err(crate::render_resource::BufferAsyncError);
        }
        let range = self.inner.offset..self.inner.offset + self.inner.size.get();
        let _guard = crate::renderer::diligent_registry::context_guard();
        if buffer.mapped.lock().unwrap().is_some() {
            return Err(crate::render_resource::BufferAsyncError);
        }
        let Some(context) = buffer.context() else {
            return Err(crate::render_resource::BufferAsyncError);
        };
        let Some(diligent) = buffer.diligent() else {
            return Err(crate::render_resource::BufferAsyncError);
        };
        let Some(device) = buffer.device_handle.as_deref() else {
            return Err(crate::render_resource::BufferAsyncError);
        };
        let map_type = diligent_rs::diligent_sys::bindings::_MAP_TYPE::MAP_READ as _;
        crate::renderer::render_device::wait_for_gpu(device, context).map_err(|err| {
            bevy_log::warn!("diligent: waiting before buffer map failed: {err}");
            crate::render_resource::BufferAsyncError
        })?;
        // SAFETY: the fence completed prior GPU work, the context guard excludes
        // new commands and overlapping mappings, and this MAP_READ buffer stays
        // borrowed through the initialized CPU snapshot and native unmap.
        let mapped = unsafe { context.map_buffer(diligent, map_type, true) }
            .map_err(|_| crate::render_resource::BufferAsyncError)?;
        let Some(mapped) = mapped else {
            return Err(crate::render_resource::BufferAsyncError);
        };
        let mut data = mapped.as_slice().to_vec();
        drop(mapped);
        let pending = core::mem::take(&mut *buffer.pending_readback.lock().unwrap());
        for readback in &pending {
            if let Err(err) = readback.apply(&mut data) {
                bevy_log::warn!("diligent: texture readback failed: {err}");
                *buffer.pending_readback.lock().unwrap() = pending;
                return Err(crate::render_resource::BufferAsyncError);
            }
        }
        buffer.store_mapped(data, range)
    }
}

impl<'a> From<BufferSlice<'a>> for crate::render_resource::BufferBinding<'a> {
    fn from(value: BufferSlice<'a>) -> Self {
        let inner = value.inner;
        crate::render_resource::BufferBinding {
            buffer: inner.buffer,
            offset: inner.offset,
            size: Some(inner.size),
        }
    }
}

impl<'a> From<BufferSlice<'a>> for crate::render_resource::BindingResource<'a> {
    fn from(value: BufferSlice<'a>) -> Self {
        crate::render_resource::BindingResource::Buffer(value.into())
    }
}
