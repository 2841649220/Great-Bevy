//! Headless regressions for transfers through the real D3D12 backend.

use super::*;
use crate::render_resource::{
    util::BufferInitDescriptor, BufferDescriptor, CommandEncoderDescriptor, MapMode,
    TexelCopyBufferInfo, TexelCopyTextureInfo, TextureDescriptor,
};
use wgpu_types::{
    BufferUsages, Extent3d, Origin3d, TexelCopyBufferLayout, TextureAspect, TextureDimension,
    TextureFormat, TextureUsages,
};

#[expect(
    clippy::arc_with_non_send_sync,
    reason = "DiligentHandle requires Arc ownership; these tests record on one thread"
)]
fn device_and_queue() -> (RenderDevice, RenderQueue) {
    let factory = diligent_rs::EngineFactoryD3D12::d3d12().expect("D3D12 factory");
    let (device, context) = factory
        .create_device_and_contexts()
        .expect("D3D12 device and context");
    let render_device = RenderDevice::from_parts(
        Some(DiligentHandle::new(Arc::new(factory))),
        Some(DiligentHandle::new(Arc::new(device))),
        Some(DiligentHandle::new(Arc::new(context))),
        diligent_pso::DiligentBackend::D3D12,
        None,
        Device::new(default(), default()),
        None,
    );
    let queue = RenderQueue::new();
    queue.attach(&render_device);
    (render_device, queue)
}

#[test]
#[ignore = "requires a D3D12 adapter and native Diligent library"]
fn initialized_buffers_remain_writable_and_maps_honor_ranges() {
    let (device, queue) = device_and_queue();
    let source = device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("mutable_initial_data"),
        contents: &[1; 16],
        usage: BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
    });
    assert!(source.diligent().is_some());
    queue.write_buffer(&source, 4, &[9; 4]);
    let destination = device.create_buffer(&BufferDescriptor {
        label: Some("range_readback"),
        size: 16,
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    encoder.copy_buffer_to_buffer(&source, 0, &destination, 0, 16);
    let (sender, receiver) = std::sync::mpsc::channel();
    encoder.map_buffer_on_submit(&destination, MapMode::Read, 4..12, move |result| {
        sender.send(result).unwrap();
    });
    queue.submit([encoder.finish()]);
    receiver.recv().unwrap().unwrap();
    let view = destination.slice(4..12).get_mapped_range();
    assert_eq!(view.as_ref(), &[9, 9, 9, 9, 1, 1, 1, 1]);
    assert!(destination
        .slice(4..12)
        .map_async_blocking(MapMode::Read)
        .is_err());
    destination.unmap();
    assert_eq!(view.as_ref(), &[9, 9, 9, 9, 1, 1, 1, 1]);
    assert!(destination
        .slice(..)
        .map_async_blocking(MapMode::Write)
        .is_err());
}

#[test]
#[ignore = "requires a D3D12 adapter and native Diligent library"]
fn texture_copies_honor_mips_layers_layout_and_capture_time() {
    let (device, queue) = device_and_queue();
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("mip_array_transfer"),
        size: Extent3d {
            width: 8,
            height: 8,
            depth_or_array_layers: 2,
        },
        mip_level_count: 2,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    assert!(texture.diligent().is_some());
    let upload_size = Extent3d {
        width: 4,
        height: 4,
        depth_or_array_layers: 2,
    };
    let upload_layout = TexelCopyBufferLayout {
        offset: 8,
        bytes_per_row: Some(20),
        rows_per_image: Some(5),
    };
    // The final row ends at 184; no extra padding is allocated after it.
    let mut upload = vec![0; 184];
    for layer in 0..2 {
        for y in 0..4 {
            for x in 0..4 {
                let offset = 8 + layer * 100 + y * 20 + x * 4;
                upload[offset..offset + 4].copy_from_slice(&[x as u8, y as u8, layer as u8, 255]);
            }
        }
    }
    let upload_destination = TexelCopyTextureInfo {
        texture: &texture,
        mip_level: 1,
        origin: Origin3d::ZERO,
        aspect: TextureAspect::All,
    };
    let context = device.diligent_context_handle().unwrap();
    {
        let _guard = diligent_registry::context_guard();
        assert!(diligent_upload_texture(
            &context,
            texture.diligent().unwrap().as_raw(),
            &upload_destination,
            &upload[..183],
            upload_layout,
            upload_size,
        )
        .is_err());
    }
    queue.write_texture(upload_destination, &upload, upload_layout, upload_size);
    let destination = device.create_buffer(&BufferDescriptor {
        label: Some("cropped_array_readback"),
        size: 1048,
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        TexelCopyTextureInfo {
            origin: Origin3d { x: 1, y: 1, z: 0 },
            ..upload_destination
        },
        TexelCopyBufferInfo {
            buffer: &destination,
            layout: TexelCopyBufferLayout {
                offset: 16,
                bytes_per_row: Some(256),
                rows_per_image: Some(3),
            },
        },
        Extent3d {
            width: 2,
            height: 2,
            depth_or_array_layers: 2,
        },
    );
    encoder.copy_texture_to_buffer(
        TexelCopyTextureInfo {
            origin: Origin3d { x: 0, y: 0, z: 1 },
            ..upload_destination
        },
        TexelCopyBufferInfo {
            buffer: &destination,
            layout: TexelCopyBufferLayout::default(),
        },
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    // Later source uploads must not alter either captured copy.
    upload.fill(77);
    queue.write_texture(upload_destination, &upload, upload_layout, upload_size);
    destination
        .slice(..)
        .map_async_blocking(MapMode::Read)
        .unwrap();
    let view = destination.get_mapped_range();
    assert_eq!(&view[..4], &[0, 0, 1, 255]);
    for layer in 0..2 {
        for row in 0..2 {
            let offset = 16 + layer * 768 + row * 256;
            assert_eq!(
                &view[offset..offset + 8],
                &[
                    1,
                    (row + 1) as u8,
                    layer as u8,
                    255,
                    2,
                    (row + 1) as u8,
                    layer as u8,
                    255
                ],
            );
        }
    }
    assert_eq!(&view[24..272], &[0; 248]);
    destination.unmap();
}
