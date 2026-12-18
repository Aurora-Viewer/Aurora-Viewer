//! The driver's own report of a GPU device loss (`VK_EXT_device_fault`),
//! for the crash report: asked for when the device is created, where the
//! driver offers it, and read once after the first loss. It costs nothing
//! until a loss. The public part is fixed words and counts (model.rs); the
//! addresses and the driver's texts stay in a private file on the PC.
//! Ported from KanikaBreed's GPU breadcrumbs (#2649), its fault part.
mod model;
pub use model::Report;
#[cfg(not(target_os = "macos"))]
mod recorder;
#[cfg(target_os = "macos")]
#[path = "none.rs"]
mod recorder;
pub(crate) use recorder::Recorder;
#[cfg(target_os = "macos")]
pub(crate) use recorder::vulkan;
pub use recorder::{first_loss, set_sink};
#[cfg(not(target_os = "macos"))]
pub(crate) mod vulkan;
