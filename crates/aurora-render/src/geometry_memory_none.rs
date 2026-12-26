//! Metal has no memory that comes to a buffer already in use: the geometry
//! arena grows by copies there (geometry_memory.rs).
use crate::arena::in_place::squeeze::Squeezed;
use crate::arena::in_place::{Answer, Memory, Part, Run};
use std::time::Duration;

pub(crate) fn bytes() -> u64 {
    0
}

pub(crate) fn passing() -> u64 {
    0
}

pub(crate) fn device_opening() {}

pub(crate) fn most(_device: &wgpu::Device) -> Option<u64> {
    None
}

pub(crate) struct Paused;

pub(crate) fn paused() -> Paused {
    Paused
}

/// Never made on Metal.
pub(crate) enum Blocks {}

impl Blocks {
    pub fn new(_device: &wgpu::Device, _descriptors: [&wgpu::BufferDescriptor<'_>; 3]) -> Option<([wgpu::Buffer; 3], Self)> {
        None
    }

    pub fn go_over(&mut self, _buffers: [&mut wgpu::Buffer; 3], _parts: Vec<Part>) -> GoOver {
        match *self {}
    }

    pub fn leaving(&self, _runs: Vec<Run>) -> Option<Leaving> {
        match *self {}
    }
}

impl Memory for Blocks {
    fn ask(&mut self, _run: Run) {
        match *self {}
    }

    fn fill(&mut self, _run: Run, _holes: Vec<Part>) {
        match *self {}
    }

    fn squeeze(&mut self, _runs: Vec<Squeezed>) {
        match *self {}
    }

    fn hear(&mut self, _within: Duration) -> Option<Answer> {
        match *self {}
    }
}

/// Never made either.
pub(crate) enum GoOver {}

impl GoOver {
    pub fn submit(self, _device: &wgpu::Device, _queue: &wgpu::Queue, _submit: impl FnOnce([wgpu::CommandBuffer; 2])) {
        match self {}
    }
}

/// Never made either.
pub(crate) enum Leaving {}

impl Leaving {
    pub fn submitted(self, _queue: &wgpu::Queue) {
        match self {}
    }
}
