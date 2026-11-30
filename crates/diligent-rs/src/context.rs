//! Immediate device context: state setting, draw commands, flushing and
//! CPU-GPU data transfer (buffer/texture updates, copies and readback maps).

use std::marker::PhantomData;

use diligent_sys::bindings as sys;

use crate::error::{Error, Result};
use crate::handle::{Handle, NonOwning};
use crate::resource::{Buffer, Fence, PipelineState, ShaderResourceBinding};
use crate::texture::Texture;

/// Owning handle to the immediate device context (`IDeviceContext`).
///
/// Single-threaded by design: all methods mutate the engine's command
/// recording state and must be called from the thread that created this
/// context (see the crate-level threading notes).
pub struct DeviceContext {
    handle: Handle<sys::IDeviceContext>,
}

impl DeviceContext {
    /// Wraps a device-context pointer returned by the engine.
    ///
    /// # Safety
    ///
    /// `ptr` must be an `IDeviceContext` instance returned by
    /// `IEngineFactory::CreateDeviceAndContexts` (the engine AddRefs it);
    /// ownership is transferred to the wrapper, which releases it on drop.
    /// Only engine-returned pointers may be passed here - arbitrary pointers
    /// would be dereferenced on drop.
    pub unsafe fn from_raw(ptr: *mut sys::IDeviceContext) -> Self {
        Self {
            handle: Handle::from_raw(ptr),
        }
    }

    /// The raw context pointer (for escape hatches into the C API).
    pub fn as_raw(&self) -> *mut sys::IDeviceContext {
        self.handle.as_ptr()
    }

    fn vtbl(&self) -> &sys::IDeviceContextMethods {
        unsafe { &(*(*self.as_raw()).pVtbl).DeviceContext }
    }

    /// Binds the pipeline state for subsequent draws.
    pub fn set_pipeline_state(&self, pso: &PipelineState) {
        let set = self
            .vtbl()
            .SetPipelineState
            .expect("diligent-rs: IDeviceContext::SetPipelineState missing from vtable");
        // Safety: `pso` is a live pipeline state held by the caller.
        unsafe { set(self.as_raw(), pso.as_raw()) };
    }

    /// Commits shader resources of an SRB, transitioning them to the states
    /// required by the draw command.
    pub fn commit_shader_resources(&self, srb: Option<&ShaderResourceBinding>) {
        let commit = self
            .vtbl()
            .CommitShaderResources
            .expect("diligent-rs: IDeviceContext::CommitShaderResources missing from vtable");
        // Safety: `srb` is a live SRB held by the caller (or null, which the
        // engine allows when the pipeline has no shader resources).
        unsafe {
            commit(
                self.as_raw(),
                srb.map_or(std::ptr::null_mut(), |s| s.as_raw()),
                sys::_RESOURCE_STATE_TRANSITION_MODE::RESOURCE_STATE_TRANSITION_MODE_TRANSITION
                    as sys::RESOURCE_STATE_TRANSITION_MODE,
            )
        };
    }

    /// Binds vertex buffers starting at `start_slot`, with one byte offset
    /// per buffer. The context keeps strong references to the buffers.
    pub fn set_vertex_buffers(
        &self,
        start_slot: u32,
        buffers: &[&Buffer],
        offsets: &[u64],
    ) -> Result<()> {
        if buffers.len() != offsets.len() {
            return Err(Error::InvalidArgument(
                "buffers and offsets must have the same length",
            ));
        }
        let buffer_ptrs: Vec<*mut sys::IBuffer> = buffers.iter().map(|b| b.as_raw()).collect();
        let set = self
            .vtbl()
            .SetVertexBuffers
            .expect("diligent-rs: IDeviceContext::SetVertexBuffers missing from vtable");
        // Safety: the arrays are valid for the duration of the call and all
        // buffers are alive; the RESET flag unbinds previous buffers.
        unsafe {
            set(
                self.as_raw(),
                start_slot,
                buffer_ptrs.len() as u32,
                buffer_ptrs.as_ptr(),
                offsets.as_ptr(),
                sys::_RESOURCE_STATE_TRANSITION_MODE::RESOURCE_STATE_TRANSITION_MODE_TRANSITION
                    as sys::RESOURCE_STATE_TRANSITION_MODE,
                sys::_SET_VERTEX_BUFFERS_FLAGS::SET_VERTEX_BUFFERS_FLAG_RESET
                    as sys::SET_VERTEX_BUFFERS_FLAGS,
            )
        };
        Ok(())
    }

    /// Binds render targets; render target size for viewports is derived
    /// from the bound targets (0, 0).
    pub fn set_render_targets(&self, rtvs: &[NonOwning<'_, sys::ITextureView>]) {
        let view_ptrs: Vec<*mut sys::ITextureView> = rtvs.iter().map(|v| v.as_ptr()).collect();
        let set = self
            .vtbl()
            .SetRenderTargets
            .expect("diligent-rs: IDeviceContext::SetRenderTargets missing from vtable");
        // Safety: the array is valid for the duration of the call; the
        // views are borrowed from the swap chain, which is held by the
        // caller.
        unsafe {
            set(
                self.as_raw(),
                view_ptrs.len() as u32,
                view_ptrs.as_ptr().cast_mut(),
                std::ptr::null_mut(),
                sys::_RESOURCE_STATE_TRANSITION_MODE::RESOURCE_STATE_TRANSITION_MODE_TRANSITION
                    as sys::RESOURCE_STATE_TRANSITION_MODE,
            )
        };
    }

    /// Sets the viewport array (DirectX convention).
    pub fn set_viewports(&self, viewports: &[sys::Viewport]) {
        let set = self
            .vtbl()
            .SetViewports
            .expect("diligent-rs: IDeviceContext::SetViewports missing from vtable");
        // Safety: the viewport array is valid for the duration of the call;
        // RT width/height 0 = derive from bound render target.
        unsafe {
            set(
                self.as_raw(),
                viewports.len() as u32,
                viewports.as_ptr(),
                0,
                0,
            )
        };
    }

    /// Clears the render target view to `color` (RGBA, 0..1).
    pub fn clear_render_target(&self, rtv: &NonOwning<'_, sys::ITextureView>, color: [f32; 4]) {
        let clear = self
            .vtbl()
            .ClearRenderTarget
            .expect("diligent-rs: IDeviceContext::ClearRenderTarget missing from vtable");
        // Safety: `rtv` is a live render target view held (borrowed) by the
        // caller; the color array is valid for the duration of the call.
        unsafe {
            clear(
                self.as_raw(),
                rtv.as_ptr(),
                color.as_ptr().cast(),
                sys::_RESOURCE_STATE_TRANSITION_MODE::RESOURCE_STATE_TRANSITION_MODE_TRANSITION
                    as sys::RESOURCE_STATE_TRANSITION_MODE,
            )
        };
    }

    /// Issues a non-indexed draw with `num_vertices` vertices, 1 instance.
    pub fn draw(&self, num_vertices: u32) -> Result<()> {
        if num_vertices == 0 {
            return Err(Error::InvalidArgument("num_vertices must be > 0"));
        }
        let attribs = sys::DrawAttribs {
            NumVertices: num_vertices,
            Flags: sys::_DRAW_FLAGS::DRAW_FLAG_NONE as sys::DRAW_FLAGS,
            NumInstances: 1,
            StartVertexLocation: 0,
            FirstInstanceLocation: 0,
        };
        let draw = self
            .vtbl()
            .Draw
            .expect("diligent-rs: IDeviceContext::Draw missing from vtable");
        // Safety: `attribs` is a valid draw command description.
        unsafe { draw(self.as_raw(), &attribs) };
        Ok(())
    }

    /// Submits the current command list to the GPU.
    pub fn flush(&self) {
        let flush = self
            .vtbl()
            .Flush
            .expect("diligent-rs: IDeviceContext::Flush missing from vtable");
        // Safety: no arguments beyond the context itself.
        unsafe { flush(self.as_raw()) };
    }

    /// Notifies the engine the frame is complete so it can reclaim stale
    /// resources. Must be called once per frame.
    pub fn finish_frame(&self) {
        let finish = self
            .vtbl()
            .FinishFrame
            .expect("diligent-rs: IDeviceContext::FinishFrame missing from vtable");
        // Safety: no arguments beyond the context itself.
        unsafe { finish(self.as_raw()) };
    }

    /// Enqueues a GPU signal of `fence` to `value` after all previously
    /// submitted commands complete (`IDeviceContext::EnqueueSignal`,
    /// bindings.rs:12246). Pair with [`Fence::wait`] on the CPU to stall
    /// until a staging readback is ready.
    pub fn enqueue_signal(&self, fence: &Fence, value: u64) -> Result<()> {
        let signal = self
            .vtbl()
            .EnqueueSignal
            .ok_or(Error::MissingMethod("IDeviceContext::EnqueueSignal"))?;
        // Safety: `fence` is alive and was created as FENCE_TYPE_GENERAL.
        unsafe { signal(self.as_raw(), fence.as_raw(), value) };
        Ok(())
    }

    /// Updates the contents of a buffer in GPU memory
    /// (`IDeviceContext::UpdateBuffer` - the `write_buffer` equivalent).
    ///
    /// `offset + data.len()` must not exceed the buffer size. The update is
    /// recorded in command order at the point of the call.
    pub fn update_buffer(&self, buffer: &Buffer, offset: u64, data: &[u8]) -> Result<()> {
        let size = buffer.size()?;
        let end = offset
            .checked_add(data.len() as u64)
            .ok_or_else(|| Error::InvalidArgument("buffer update range overflows u64"))?;
        if end > size {
            return Err(Error::Message(format!(
                "buffer update range {offset}..{end} exceeds the buffer size {size}"
            )));
        }
        let update = self
            .vtbl()
            .UpdateBuffer
            .ok_or(Error::MissingMethod("IDeviceContext::UpdateBuffer"))?;
        // Safety: `buffer` is alive, `data` is valid for the duration of the
        // call (the engine copies it synchronously) and the range was
        // validated against the buffer size above.
        unsafe {
            update(
                self.as_raw(),
                buffer.as_raw(),
                offset,
                data.len() as u64,
                data.as_ptr().cast(),
                sys::_RESOURCE_STATE_TRANSITION_MODE::RESOURCE_STATE_TRANSITION_MODE_TRANSITION
                    as sys::RESOURCE_STATE_TRANSITION_MODE,
            )
        };
        Ok(())
    }

    /// Copies a byte range from one buffer into another
    /// (`IDeviceContext::CopyBuffer`). The copy is recorded in command
    /// order; for readback the destination is a staging buffer (see
    /// [`RenderDevice::create_staging_buffer`](crate::RenderDevice::create_staging_buffer)).
    pub fn copy_buffer(
        &self,
        src: &Buffer,
        src_offset: u64,
        dst: &Buffer,
        dst_offset: u64,
        size: u64,
    ) -> Result<()> {
        if size == 0 {
            return Err(Error::InvalidArgument("copy size must be > 0"));
        }
        let src_size = src.size()?;
        let dst_size = dst.size()?;
        let src_end = src_offset
            .checked_add(size)
            .ok_or(Error::InvalidArgument("copy source range overflows u64"))?;
        if src_end > src_size {
            return Err(Error::Message(format!(
                "copy source range {src_offset}..{src_end} exceeds the source buffer size {src_size}"
            )));
        }
        let dst_end = dst_offset.checked_add(size).ok_or(Error::InvalidArgument(
            "copy destination range overflows u64",
        ))?;
        if dst_end > dst_size {
            return Err(Error::Message(format!(
                "copy destination range {dst_offset}..{dst_end} exceeds the destination buffer size {dst_size}"
            )));
        }
        let copy = self
            .vtbl()
            .CopyBuffer
            .ok_or(Error::MissingMethod("IDeviceContext::CopyBuffer"))?;
        let transition =
            sys::_RESOURCE_STATE_TRANSITION_MODE::RESOURCE_STATE_TRANSITION_MODE_TRANSITION
                as sys::RESOURCE_STATE_TRANSITION_MODE;
        // Safety: both buffers are alive and the ranges were validated
        // against their sizes above.
        unsafe {
            copy(
                self.as_raw(),
                src.as_raw(),
                src_offset,
                transition,
                dst.as_raw(),
                dst_offset,
                size,
                transition,
            )
        };
        Ok(())
    }

    /// Copies a whole texture subresource into another texture's subresource
    /// (`IDeviceContext::CopyTexture` with a null source box = the entire
    /// subresource). For readback the destination is a staging texture of the
    /// same format and size (see
    /// [`RenderDevice::create_staging_texture`](crate::RenderDevice::create_staging_texture)).
    pub fn copy_texture(
        &self,
        src: &Texture,
        src_mip_level: u32,
        src_slice: u32,
        dst: &Texture,
        dst_mip_level: u32,
        dst_slice: u32,
    ) -> Result<()> {
        let mut attribs: sys::CopyTextureAttribs = unsafe { std::mem::zeroed() };
        attribs.pSrcTexture = src.as_raw();
        attribs.SrcMipLevel = src_mip_level;
        attribs.SrcSlice = src_slice;
        // Null source box: the engine copies the entire subresource.
        attribs.pSrcBox = std::ptr::null();
        attribs.SrcTextureTransitionMode =
            sys::_RESOURCE_STATE_TRANSITION_MODE::RESOURCE_STATE_TRANSITION_MODE_TRANSITION
                as sys::RESOURCE_STATE_TRANSITION_MODE;
        attribs.pDstTexture = dst.as_raw();
        attribs.DstMipLevel = dst_mip_level;
        attribs.DstSlice = dst_slice;
        attribs.DstX = 0;
        attribs.DstY = 0;
        attribs.DstZ = 0;
        attribs.DstTextureTransitionMode =
            sys::_RESOURCE_STATE_TRANSITION_MODE::RESOURCE_STATE_TRANSITION_MODE_TRANSITION
                as sys::RESOURCE_STATE_TRANSITION_MODE;
        let copy = self
            .vtbl()
            .CopyTexture
            .ok_or(Error::MissingMethod("IDeviceContext::CopyTexture"))?;
        // Safety: both textures are alive for the duration of the call; the
        // engine copies the subresource synchronously into the command
        // stream.
        unsafe { copy(self.as_raw(), &attribs) };
        Ok(())
    }

    /// Maps a buffer for CPU access (`IDeviceContext::MapBuffer`).
    ///
    /// Returns `Ok(None)` when `do_not_wait` is set and the GPU has not
    /// finished using the buffer yet (the cross-frame readback pattern:
    /// retry on a later frame). Diligent's D3D12 backend does not guarantee
    /// that `do_not_wait: false` waits for prior GPU work; callers must fence
    /// that work before mapping if completion is required.
    ///
    /// The returned [`MappedBuffer`] unmaps the buffer on drop; the map
    /// region covers the whole buffer.
    ///
    /// # Safety
    ///
    /// No other mapping of `buffer` may be live, even through another context or
    /// shared native handle. The caller must synchronize prior GPU access and
    /// prevent GPU writes or overlapping CPU access until the mapping is dropped.
    /// For a readable mapping, all bytes exposed by [`MappedBuffer::as_slice`]
    /// must be initialized. `do_not_wait` alone does not establish these guarantees.
    pub unsafe fn map_buffer<'a>(
        &'a self,
        buffer: &'a Buffer,
        map_type: sys::MAP_TYPE,
        do_not_wait: bool,
    ) -> Result<Option<MappedBuffer<'a>>> {
        let size = usize::try_from(buffer.size()?)
            .ok()
            .filter(|&size| size <= isize::MAX as usize)
            .ok_or(Error::InvalidArgument(
                "mapped buffer size exceeds the addressable slice length",
            ))?;
        let map_flags = if do_not_wait {
            sys::_MAP_FLAGS::MAP_FLAG_DO_NOT_WAIT as sys::MAP_FLAGS
        } else {
            sys::_MAP_FLAGS::MAP_FLAG_NONE as sys::MAP_FLAGS
        };
        let map = self
            .vtbl()
            .MapBuffer
            .ok_or(Error::MissingMethod("IDeviceContext::MapBuffer"))?;
        let mut mapped: sys::PVoid = std::ptr::null_mut();
        // Safety: `buffer` is alive; `mapped` is an out param.
        unsafe {
            map(
                self.as_raw(),
                buffer.as_raw(),
                map_type,
                map_flags,
                &mut mapped,
            )
        };
        if mapped.is_null() {
            return Ok(None);
        }
        Ok(Some(MappedBuffer {
            context: self.as_raw(),
            buffer: buffer.as_raw(),
            map_type,
            data: mapped.cast::<u8>(),
            size,
            _marker: PhantomData,
        }))
    }

    /// Maps a texture subresource for CPU access
    /// (`IDeviceContext::MapTextureSubresource`; null region = the whole
    /// subresource - the staging-texture readback pattern).
    ///
    /// Returns `Ok(None)` when `do_not_wait` is set and the GPU has not
    /// finished using the subresource yet. Diligent's D3D12 backend does not
    /// guarantee that `do_not_wait: false` waits for prior GPU work; callers
    /// must fence that work before mapping if completion is required.
    ///
    /// The returned [`MappedTexture`] unmaps the subresource on drop.
    ///
    /// # Safety
    ///
    /// No other mapping of this subresource may be live. The caller must
    /// synchronize prior GPU access and prevent GPU writes or overlapping CPU
    /// access until the mapping is dropped. Bytes read through the returned raw
    /// pointers must be initialized and lie within the mapped subresource.
    pub unsafe fn map_texture_subresource<'a>(
        &'a self,
        texture: &'a Texture,
        mip_level: u32,
        array_slice: u32,
        map_type: sys::MAP_TYPE,
        do_not_wait: bool,
    ) -> Result<Option<MappedTexture<'a>>> {
        let map_flags = if do_not_wait {
            sys::_MAP_FLAGS::MAP_FLAG_DO_NOT_WAIT as sys::MAP_FLAGS
        } else {
            sys::_MAP_FLAGS::MAP_FLAG_NONE as sys::MAP_FLAGS
        };
        let map = self
            .vtbl()
            .MapTextureSubresource
            .ok_or(Error::MissingMethod(
                "IDeviceContext::MapTextureSubresource",
            ))?;
        let mut mapped: sys::MappedTextureSubresource = unsafe { std::mem::zeroed() };
        // Safety: `texture` is alive; `mapped` is an out param; the null map
        // region maps the entire subresource.
        unsafe {
            map(
                self.as_raw(),
                texture.as_raw(),
                mip_level,
                array_slice,
                map_type,
                map_flags,
                std::ptr::null(),
                &mut mapped,
            )
        };
        if mapped.pData.is_null() {
            return Ok(None);
        }
        Ok(Some(MappedTexture {
            context: self.as_raw(),
            texture: texture.as_raw(),
            mip_level,
            array_slice,
            data: mapped.pData.cast::<u8>(),
            stride: mapped.Stride as usize,
            depth_stride: mapped.DepthStride as usize,
            _marker: PhantomData,
        }))
    }
}

/// A buffer mapped for CPU access; unmaps on drop (`IDeviceContext::UnmapBuffer`
/// with the map type the buffer was mapped with).
///
/// The mapped buffer must outlive this object (it holds the buffer's raw
/// pointer, used by the unmap on drop).
pub struct MappedBuffer<'a> {
    context: *mut sys::IDeviceContext,
    buffer: *mut sys::IBuffer,
    map_type: sys::MAP_TYPE,
    data: *mut u8,
    size: usize,
    _marker: PhantomData<(&'a DeviceContext, &'a Buffer)>,
}

impl MappedBuffer<'_> {
    /// The mapped bytes (the whole buffer).
    ///
    /// Panics for a write-only mapping, whose previous contents may be undefined.
    pub fn as_slice(&self) -> &[u8] {
        assert!(
            self.map_type == sys::_MAP_TYPE::MAP_READ as sys::MAP_TYPE
                || self.map_type == sys::_MAP_TYPE::MAP_READ_WRITE as sys::MAP_TYPE,
            "cannot read a write-only buffer mapping"
        );
        // Safety: the map region covers the whole buffer (the wrapper only
        // ever maps whole buffers) and the mapping is alive until this
        // object is dropped. The unsafe map call establishes initialization,
        // GPU synchronization and exclusive mapping; its size is <= isize::MAX.
        unsafe { std::slice::from_raw_parts(self.data, self.size) }
    }

    /// The raw mapped pointer (for escape hatches into the C API).
    pub fn as_ptr(&self) -> *mut u8 {
        self.data
    }

    /// The mapped size in bytes.
    pub fn size(&self) -> usize {
        self.size
    }
}

impl Drop for MappedBuffer<'_> {
    fn drop(&mut self) {
        let unmap = unsafe {
            (*(*self.context).pVtbl)
                .DeviceContext
                .UnmapBuffer
                .as_ref()
                .expect("diligent-rs: IDeviceContext::UnmapBuffer missing from vtable")
        };
        // Safety: the buffer was mapped with `map_type` by this context and
        // is unmapped exactly once here.
        unsafe { unmap(self.context, self.buffer, self.map_type) };
    }
}

/// A texture subresource mapped for CPU access; unmaps on drop
/// (`IDeviceContext::UnmapTextureSubresource` with the map type the
/// subresource was mapped with).
///
/// Rows are `stride` bytes apart (`MappedTextureSubresource::Stride`); the
/// last row may be shorter than `stride` when the texture width is not
/// row-pitch aligned.
pub struct MappedTexture<'a> {
    context: *mut sys::IDeviceContext,
    texture: *mut sys::ITexture,
    mip_level: u32,
    array_slice: u32,
    data: *mut u8,
    stride: usize,
    depth_stride: usize,
    _marker: PhantomData<(&'a DeviceContext, &'a Texture)>,
}

impl MappedTexture<'_> {
    /// The row stride in bytes (`MappedTextureSubresource::Stride`).
    pub fn stride(&self) -> usize {
        self.stride
    }

    /// The depth-slice stride in bytes (`MappedTextureSubresource::DepthStride`).
    pub fn depth_stride(&self) -> usize {
        self.depth_stride
    }

    /// The raw mapped pointer (for escape hatches into the C API).
    pub fn as_ptr(&self) -> *mut u8 {
        self.data
    }

    /// The pointer to row `row` (rows are `stride()` bytes apart).
    ///
    /// This only computes an address. Dereferencing it requires checking that
    /// the row and byte range lie within the mapped subresource.
    pub fn row(&self, row: usize) -> *mut u8 {
        self.data.wrapping_add(row.wrapping_mul(self.stride))
    }
}

impl Drop for MappedTexture<'_> {
    fn drop(&mut self) {
        let unmap = unsafe {
            (*(*self.context).pVtbl)
                .DeviceContext
                .UnmapTextureSubresource
                .as_ref()
                .expect("diligent-rs: IDeviceContext::UnmapTextureSubresource missing from vtable")
        };
        // Safety: the subresource was mapped with `map_type` by this
        // context and is unmapped exactly once here.
        unsafe { unmap(self.context, self.texture, self.mip_level, self.array_slice) };
    }
}

#[cfg(test)]
mod cpu_tests {
    use super::*;
    use std::{cell::Cell, sync::OnceLock};

    // These COM-style test objects exercise the production wrapper and real generated
    // vtable layouts. No driver or native Diligent library is involved.
    #[repr(C)]
    struct TestBuffer {
        interface: sys::IBuffer,
        desc: sys::BufferDesc,
        bytes: [u8; 4],
    }

    #[repr(C)]
    struct TestContext {
        interface: sys::IDeviceContext,
        copies: Cell<usize>,
        maps: Cell<usize>,
        unmaps: Cell<usize>,
    }

    unsafe extern "C" fn release_buffer(
        object: *mut sys::IObject,
    ) -> sys::ReferenceCounterValueType {
        // SAFETY: the interface is the first field and owns this allocation.
        drop(unsafe { Box::from_raw(object.cast::<TestBuffer>()) });
        0
    }

    unsafe extern "C" fn release_context(
        object: *mut sys::IObject,
    ) -> sys::ReferenceCounterValueType {
        // SAFETY: the interface is the first field and owns this allocation.
        drop(unsafe { Box::from_raw(object.cast::<TestContext>()) });
        0
    }

    unsafe extern "C" fn buffer_desc(
        object: *mut sys::IDeviceObject,
    ) -> *const sys::DeviceObjectAttribs {
        // SAFETY: only TestBuffer's vtable points to this method.
        let buffer = unsafe { &*object.cast::<TestBuffer>() };
        (&buffer.desc as *const sys::BufferDesc).cast()
    }

    unsafe extern "C" fn copy_buffer(
        context: *mut sys::IDeviceContext,
        _source: *mut sys::IBuffer,
        _source_offset: u64,
        _source_transition: sys::RESOURCE_STATE_TRANSITION_MODE,
        _destination: *mut sys::IBuffer,
        _destination_offset: u64,
        _size: u64,
        _destination_transition: sys::RESOURCE_STATE_TRANSITION_MODE,
    ) {
        // SAFETY: only TestContext's vtable points to this method.
        let context = unsafe { &*context.cast::<TestContext>() };
        context.copies.set(context.copies.get() + 1);
    }

    unsafe extern "C" fn map_buffer(
        context: *mut sys::IDeviceContext,
        buffer: *mut sys::IBuffer,
        _map_type: sys::MAP_TYPE,
        _flags: sys::MAP_FLAGS,
        data: *mut sys::PVoid,
    ) {
        // SAFETY: the test owns both objects and supplies the out parameter.
        let context = unsafe { &*context.cast::<TestContext>() };
        context.maps.set(context.maps.get() + 1);
        unsafe { *data = (*buffer.cast::<TestBuffer>()).bytes.as_mut_ptr().cast() };
    }

    unsafe extern "C" fn unmap_buffer(
        context: *mut sys::IDeviceContext,
        _buffer: *mut sys::IBuffer,
        _map_type: sys::MAP_TYPE,
    ) {
        // SAFETY: only TestContext's vtable points to this method.
        let context = unsafe { &*context.cast::<TestContext>() };
        context.unmaps.set(context.unmaps.get() + 1);
    }

    fn buffer(size: u64) -> Buffer {
        static VTABLE: OnceLock<sys::IBufferVtbl> = OnceLock::new();
        let vtable = VTABLE.get_or_init(|| {
            // SAFETY: this generated vtable contains only nullable function pointers.
            let mut vtable: sys::IBufferVtbl = unsafe { std::mem::zeroed() };
            vtable.Object.Release = Some(release_buffer);
            vtable.DeviceObject.GetDesc = Some(buffer_desc);
            vtable
        });
        // SAFETY: BufferDesc consists of integer fields and nullable pointers.
        let mut desc: sys::BufferDesc = unsafe { std::mem::zeroed() };
        desc.Size = size;
        let object = Box::new(TestBuffer {
            interface: sys::IBuffer {
                pVtbl: std::ptr::from_ref(vtable).cast_mut(),
            },
            desc,
            bytes: [1, 2, 3, 4],
        });
        // SAFETY: transfers a single owned reference to the production wrapper.
        unsafe { Buffer::from_raw(Box::into_raw(object).cast()) }
    }

    fn context() -> DeviceContext {
        static VTABLE: OnceLock<sys::IDeviceContextVtbl> = OnceLock::new();
        let vtable = VTABLE.get_or_init(|| {
            // SAFETY: this generated vtable contains only nullable function pointers.
            let mut vtable: sys::IDeviceContextVtbl = unsafe { std::mem::zeroed() };
            vtable.Object.Release = Some(release_context);
            vtable.DeviceContext.CopyBuffer = Some(copy_buffer);
            vtable.DeviceContext.MapBuffer = Some(map_buffer);
            vtable.DeviceContext.UnmapBuffer = Some(unmap_buffer);
            vtable
        });
        let object = Box::new(TestContext {
            interface: sys::IDeviceContext {
                pVtbl: std::ptr::from_ref(vtable).cast_mut(),
            },
            copies: Cell::new(0),
            maps: Cell::new(0),
            unmaps: Cell::new(0),
        });
        // SAFETY: transfers a single owned reference to the production wrapper.
        unsafe { DeviceContext::from_raw(Box::into_raw(object).cast()) }
    }

    fn state(context: &DeviceContext) -> &TestContext {
        // SAFETY: all contexts in these tests are live TestContext objects.
        unsafe { &*context.as_raw().cast::<TestContext>() }
    }

    #[test]
    fn copy_overflow_returns_errors_without_calling_native_code() {
        let context = context();
        let source = buffer(4);
        let destination = buffer(4);
        assert!(context
            .copy_buffer(&source, u64::MAX, &destination, 0, 4)
            .is_err());
        assert!(context
            .copy_buffer(&source, 0, &destination, u64::MAX, 4)
            .is_err());
        assert_eq!(state(&context).copies.get(), 0);
    }

    #[test]
    fn copy_range_validation_preserves_exact_boundary_copies() {
        let context = context();
        let source = buffer(4);
        let destination = buffer(4);
        assert!(context.copy_buffer(&source, 1, &destination, 0, 4).is_err());
        assert!(context.copy_buffer(&source, 0, &destination, 1, 4).is_err());
        assert!(context.copy_buffer(&source, 0, &destination, 0, 0).is_err());
        assert_eq!(state(&context).copies.get(), 0);
        context.copy_buffer(&source, 0, &destination, 0, 4).unwrap();
        assert_eq!(state(&context).copies.get(), 1);
    }

    #[test]
    fn oversized_mapping_is_rejected_before_calling_native_code() {
        let context = context();
        let buffer = buffer(u64::MAX);
        // SAFETY: no GPU work or other mappings exist; no returned bytes are read.
        let result = unsafe { context.map_buffer(&buffer, sys::_MAP_TYPE::MAP_READ as _, true) };
        assert!(result.is_err());
        assert_eq!(state(&context).maps.get(), 0);
    }

    #[test]
    fn write_only_mapping_cannot_produce_a_readable_slice() {
        let context = context();
        let buffer = buffer(4);
        // SAFETY: this mock mapping is exclusive and all four bytes are initialized.
        let mapped = unsafe { context.map_buffer(&buffer, sys::_MAP_TYPE::MAP_WRITE as _, true) }
            .unwrap()
            .unwrap();
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mapped.as_slice())).is_err()
        );
    }

    #[test]
    fn readable_mapping_unmaps_exactly_once() {
        let context = context();
        let buffer = buffer(4);
        // SAFETY: this mock mapping is exclusive and all four bytes are initialized.
        let mapped = unsafe { context.map_buffer(&buffer, sys::_MAP_TYPE::MAP_READ as _, true) }
            .unwrap()
            .unwrap();
        assert_eq!(mapped.as_slice(), &[1, 2, 3, 4]);
        assert_eq!(mapped.size(), 4);
        assert_eq!(state(&context).unmaps.get(), 0);
        drop(mapped);
        assert_eq!(state(&context).unmaps.get(), 1);
    }

    #[test]
    fn row_address_calculation_does_not_require_an_in_bounds_row() {
        let mut bytes = [0u8; 4];
        // No native mapping is involved, so this address-only test must not unmap.
        let mapped = std::mem::ManuallyDrop::new(MappedTexture {
            context: std::ptr::null_mut(),
            texture: std::ptr::null_mut(),
            mip_level: 0,
            array_slice: 0,
            data: bytes.as_mut_ptr(),
            stride: 2,
            depth_stride: 4,
            _marker: PhantomData,
        });
        assert_eq!(mapped.row(1), bytes.as_mut_ptr().wrapping_add(2));
        assert_eq!(
            mapped.row(usize::MAX),
            bytes.as_mut_ptr().wrapping_add(usize::MAX.wrapping_mul(2))
        );
    }
}
