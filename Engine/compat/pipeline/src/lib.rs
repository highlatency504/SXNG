#![cfg(all(windows, target_arch = "x86_64"))]

mod cache;
mod diagnostic;
mod ffi;
mod identity;
mod interface;
mod native;
mod pipeline;
mod stream;

pub use diagnostic::{Failure, Phase};
pub use interface::{
    INPUT_LAYOUT, RESOURCE_HEAP, RootView, SAMPLER_HEAP, Stage as GuestStage, VIEW_CBV, VIEW_SRV,
    VIEW_UAV, build_root as build_guest_root,
};
pub use native::serialize_versioned;
pub use pipeline::{Factory, Pipeline, Stage};
pub use stream::{GraphicsState, MAX_STREAM, PipelineStream, RECTANGLE_TOPOLOGY};
