//! CPU regression tests for production rendering code, without linking DiligentCore.
//!
//! After `cargo check -p bevy_render`, set `DILIGENT_TEST_BINDINGS` to the generated
//! `target/debug/build/diligent-sys-*/out/bindings.rs` and run:
//! `rustc --edition=2024 --test tools/render_cpu_tests.rs -o target/render_cpu_tests.exe`.

extern crate alloc;
extern crate self as diligent_sys;

#[path = "../crates/bevy_render/build.rs"]
mod native_links;

#[path = "../crates/bevy_render/src/render_resource/buffer_data.rs"]
mod buffer_data;

#[path = "../crates/bevy_render/src/render_resource/texture_readback.rs"]
mod texture_readback;

#[allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    suspicious_runtime_symbol_definitions
)]
pub mod bindings {
    include!(env!("DILIGENT_TEST_BINDINGS"));
}

#[path = "../crates/diligent-rs/src/context.rs"]
pub mod context;
#[path = "../crates/diligent-rs/src/desc.rs"]
pub mod desc;
#[path = "../crates/diligent-rs/src/error.rs"]
pub mod error;
#[path = "../crates/diligent-rs/src/handle.rs"]
pub mod handle;
#[path = "../crates/diligent-rs/src/resource.rs"]
pub mod resource;
#[path = "../crates/diligent-rs/src/texture.rs"]
pub mod texture;
