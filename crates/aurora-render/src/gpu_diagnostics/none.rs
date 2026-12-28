//! Metal (macOS) has no fault report and no pass markers: devices open as
//! before, and the report's reader stays portable.
use super::{LaterLoss, Report};
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct Recorder;

impl Recorder {
    pub(crate) fn new(_device: &wgpu::Device, _plan: &vulkan::Plan) -> Arc<Self> {
        Arc::new(Self)
    }
    pub(crate) fn lost(self: &Arc<Self>, _confirmed: bool) {}
    pub(crate) fn has_markers(&self) -> bool {
        false
    }
    pub(crate) fn frame(self: &Arc<Self>) -> Option<FrameMarkers> {
        None
    }
}

/// Never made on Metal.
pub(crate) struct FrameMarkers;

impl FrameMarkers {
    pub(crate) fn mark(&self, _encoder: &mut wgpu::CommandEncoder, _pass: usize) {}
    pub(crate) fn take(&self, tail: wgpu::CommandEncoder) -> Vec<wgpu::CommandEncoder> {
        vec![tail]
    }
    pub(crate) fn submitted(self, _queue: &wgpu::Queue) {}
}

pub fn first_loss() -> Option<Report> {
    None
}

pub fn set_sink(_sink: impl Fn(&Report, &[u8]) + Send + Sync + 'static) {}

pub fn later_loss() -> Option<LaterLoss> {
    None
}

/// Never made on Metal.
pub enum LossNote {
    Later,
    Remember(super::Remember),
}

pub fn set_loss_sink(_sink: impl Fn(LossNote) + Send + Sync + 'static) {}

pub(crate) mod vulkan {
    /// Never offered on Metal.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Plan {
        pub(crate) offered: bool,
        pub(crate) enabled: bool,
    }
    impl Plan {
        pub(crate) fn query(_adapter: &wgpu::Adapter) -> Self {
            Self::default()
        }
        pub(crate) fn asks(&self) -> bool {
            false
        }
        pub(crate) fn without_geometry(&mut self) {}
        pub(crate) fn disable(&mut self) {}
        pub(crate) fn refused(&mut self, _e: &dyn std::fmt::Display) {}
        pub(crate) fn or_without<T, E>(&mut self, mut open: impl FnMut(&Self) -> Result<T, E>) -> Result<T, E> {
            open(self)
        }
    }
    pub(crate) fn open(
        adapter: &wgpu::Adapter,
        descriptor: &wgpu::DeviceDescriptor<'_>,
        _plan: &Plan,
    ) -> Result<(wgpu::Device, wgpu::Queue), String> {
        pollster::block_on(adapter.request_device(descriptor)).map_err(|e| e.to_string())
    }
}
