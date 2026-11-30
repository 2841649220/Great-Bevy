mod fallback_image;
mod gpu_image;
mod manual_texture_view;
mod texture_attachment;
mod texture_cache;

pub use crate::render_resource::DefaultImageSampler;
use bevy_image::{CompressedImageFormatSupport, CompressedImageFormats, ImageLoader, ImagePlugin};
pub use fallback_image::*;
pub use gpu_image::*;
pub use manual_texture_view::*;
pub use texture_attachment::*;
pub use texture_cache::*;

/// Texture copies captured in command order and awaiting a CPU readback.
///
/// The native copy is recorded when the encoder requests it, so later writes to
/// the source cannot change the captured contents. Packing into a MAP_READ buffer
/// uses the requested offset, row pitch, crop and array-layer layout.
pub struct TextureReadbackPending {
    device: crate::renderer::RenderDevice,
    staging: Vec<crate::renderer::diligent_registry::DiligentHandle<diligent_rs::Texture>>,
    layout: crate::render_resource::texture_readback::ReadbackLayout,
}

impl TextureReadbackPending {
    pub(crate) fn capture(
        render_device: &crate::renderer::RenderDevice,
        source: crate::render_resource::TexelCopyTextureInfo<'_>,
        destination: crate::render_resource::TexelCopyBufferInfo<'_>,
        size: wgpu_types::Extent3d,
    ) -> Result<Self, String> {
        use crate::render_resource::texture_readback::{
            ReadbackLayout, ReadbackLayoutDescriptor, TextureCopyRegion,
        };
        use wgpu_types::{BufferUsages, TextureAspect, TextureDimension, TextureUsages};
        if source.texture.dimension() != TextureDimension::D2
            || source.texture.sample_count() != 1
            || source.aspect != TextureAspect::All
            || !source.texture.usage().contains(TextureUsages::COPY_SRC)
            || !destination
                .buffer
                .usage()
                .contains(BufferUsages::COPY_DST | BufferUsages::MAP_READ)
        {
            return Err("texture-to-buffer copies require a single-sample 2D texture and a COPY_DST | MAP_READ buffer".into());
        }
        let texture_size = source.texture.size();
        let (block_width, block_height) = source.texture.format().block_dimensions();
        let mip_size = TextureCopyRegion {
            texture_size: [
                texture_size.width,
                texture_size.height,
                texture_size.depth_or_array_layers,
            ],
            is_volume: false,
            mip_level: source.mip_level,
            mip_level_count: source.texture.mip_level_count(),
            origin: [source.origin.x, source.origin.y, source.origin.z],
            extent: [size.width, size.height, size.depth_or_array_layers],
            block_dimensions: [block_width, block_height],
        }
        .validate()?;
        let block_bytes = source
            .texture
            .format()
            .block_copy_size(None)
            .ok_or("texture format has no copyable byte layout")?;
        if !destination
            .layout
            .offset
            .is_multiple_of(u64::from(block_bytes))
        {
            return Err(
                "texture copy buffer offset is not aligned to the format block size".into(),
            );
        }
        let row_bytes = u64::from(size.width.div_ceil(block_width)) * u64::from(block_bytes);
        let rows = size.height.div_ceil(block_height);
        let bytes_per_row = match destination.layout.bytes_per_row {
            Some(stride) if stride.is_multiple_of(wgpu_types::COPY_BYTES_PER_ROW_ALIGNMENT) => {
                u64::from(stride)
            }
            None if rows == 1 && size.depth_or_array_layers == 1 => row_bytes,
            _ => return Err("texture copy requires a 256-byte-aligned bytes_per_row".into()),
        };
        if size.depth_or_array_layers > 1 && destination.layout.rows_per_image.is_none() {
            return Err("texture array copy requires rows_per_image".into());
        }
        let layout = ReadbackLayout::new(ReadbackLayoutDescriptor {
            buffer_size: destination.buffer.size(),
            offset: destination.layout.offset,
            bytes_per_row,
            rows_per_image: destination.layout.rows_per_image.unwrap_or(rows),
            row_bytes,
            rows,
            layers: size.depth_or_array_layers,
            origin: [
                u64::from(source.origin.x / block_width) * u64::from(block_bytes),
                u64::from(source.origin.y / block_height),
            ],
        })?;
        let context = render_device
            .diligent_context_handle()
            .ok_or("Diligent context is unavailable")?;
        if destination
            .buffer
            .context()
            .map(diligent_rs::DeviceContext::as_raw)
            != Some(context.as_raw())
        {
            return Err("texture copy destination belongs to another device".into());
        }
        let device = render_device
            .diligent_device()
            .ok_or("Diligent device is unavailable")?;
        let texture = source
            .texture
            .diligent()
            .ok_or("source texture has no Diligent handle")?;
        let format = diligent_rs::format::to_diligent(source.texture.format())
            .map_err(|err| err.to_string())?;
        let _guard = crate::renderer::diligent_registry::context_guard();
        if destination.buffer.mapped.lock().unwrap().is_some() {
            return Err("cannot copy into a mapped buffer".into());
        }
        let mut staging = Vec::new();
        for layer in 0..size.depth_or_array_layers {
            let captured = device
                .create_staging_texture(
                    "bevy_texture_readback_staging",
                    mip_size[0],
                    mip_size[1],
                    format,
                )
                .map_err(|err| err.to_string())?;
            context
                .copy_texture(
                    texture,
                    source.mip_level,
                    source.origin.z + layer,
                    &captured,
                    0,
                    0,
                )
                .map_err(|err| err.to_string())?;
            staging.push(crate::renderer::diligent_registry::DiligentHandle::new(
                alloc::sync::Arc::new(captured),
            ));
        }
        Ok(Self {
            device: render_device.clone(),
            staging,
            layout,
        })
    }

    pub(crate) fn apply(&self, data: &mut [u8]) -> Result<(), String> {
        let context = self
            .device
            .diligent_context_handle()
            .ok_or("Diligent context is unavailable")?;
        let _guard = crate::renderer::diligent_registry::context_guard();
        self.device.wait_for_gpu()?;
        for (layer, staging) in self.staging.iter().enumerate() {
            // SAFETY: the fence completed the captured copy, the staging texture is
            // owned here, and the context guard covers this exclusive map and unmap.
            let mapped = unsafe {
                context.map_texture_subresource(
                    staging,
                    0,
                    0,
                    diligent_rs::diligent_sys::bindings::_MAP_TYPE::MAP_READ as _,
                    true,
                )
            }
            .map_err(|err| err.to_string())?
            .ok_or("texture readback map is unavailable")?;
            // SAFETY: the validated crop lies in the copied mip; only initialized
            // texel bytes are read, and the CPU destination cannot alias the mapping.
            unsafe {
                self.layout
                    .copy_layer(mapped.as_ptr(), mapped.stride(), layer, data)
            }?;
        }
        Ok(())
    }
}

use crate::{
    extract_resource::ExtractResourcePlugin, init_gpu_resource, render_asset::RenderAssetPlugin,
    render_resource::DefaultImageSamplerDescriptor, GpuResourceAppExt, Render, RenderApp,
    RenderStartup, RenderSystems,
};
use bevy_app::{App, Plugin};
use bevy_asset::AssetApp;
use bevy_ecs::prelude::*;
use bevy_log::warn;

#[derive(Default)]
pub struct TexturePlugin;

impl Plugin for TexturePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            RenderAssetPlugin::<GpuImage>::default(),
            ExtractResourcePlugin::<ManualTextureViews>::default(),
        ))
        .init_resource::<ManualTextureViews>();
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .init_resource::<ManualTextureViews>()
                .init_gpu_resource::<TextureCache>()
                .allow_ambiguous_resource::<TextureCache>()
                .add_systems(
                    Render,
                    update_texture_cache_system.in_set(RenderSystems::Cleanup),
                );
        }
    }

    fn finish(&self, app: &mut App) {
        if !ImageLoader::SUPPORTED_FORMATS.is_empty() {
            let supported_compressed_formats = if let Some(resource) =
                app.world().get_resource::<CompressedImageFormatSupport>()
            {
                resource.0
            } else {
                warn!("CompressedImageFormatSupport resource not found. It should either be initialized in finish() of \
                       RenderPlugin, or manually if not using the RenderPlugin or the WGPU backend.");
                CompressedImageFormats::NONE
            };

            app.register_asset_loader(ImageLoader::new(supported_compressed_formats));
        }
        let default_sampler = app.get_added_plugins::<ImagePlugin>()[0]
            .default_sampler
            .clone();

        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.insert_resource(DefaultImageSamplerDescriptor(default_sampler.clone()));
            render_app.add_systems(
                RenderStartup,
                (
                    init_gpu_resource::<DefaultImageSampler>,
                    init_gpu_resource::<FallbackImage>,
                    init_gpu_resource::<FallbackImageZero>,
                    init_gpu_resource::<FallbackImageCubemap>,
                    init_gpu_resource::<FallbackImageFormatMsaaCache>,
                )
                    .chain()
                    .ambiguous_with_all(),
            );
        }
    }
}
