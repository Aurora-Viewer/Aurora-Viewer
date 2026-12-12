//! `AURORA_VRAM_FILL_MB=<n>`: video memory taken and kept resident, a test
//! tool that brings a large card near its budget, where a smaller one plays.
//!
//! `AURORA_VRAM_BUDGET_MB` only changes the budget the viewer reads; the
//! driver still has room, and Windows never has to move memory out. Some
//! stalls only happen there: on the grid a card at 9.5 of its 12.1 GB
//! budget waited 115–140 ms in each submit while the ray tracer made large
//! allocations (rt_shadows.rs, `SETTLE_FRAMES`), which a 16 GB card with
//! room to spare never showed. This takes the memory for real, in buffers
//! of 256 MB (each its own allocation of the driver, past wgpu's blocks),
//! and touches each one every frame, so that the driver must keep them all
//! resident, as it does the memory a busy region keeps in use.
//!
//! Made with the renderer, again after a lost device; a buffer the memory
//! refuses ends the fill there (the log says how much was taken).

use std::sync::OnceLock;

const CHUNK: u64 = 256 << 20;

/// The megabytes asked for, if any (at most 64 GB).
pub(crate) fn asked() -> Option<u64> {
    static MB: OnceLock<Option<u64>> = OnceLock::new();
    *MB.get_or_init(|| parse(std::env::var("AURORA_VRAM_FILL_MB").ok().as_deref()))
}

fn parse(value: Option<&str>) -> Option<u64> {
    value?.trim().parse::<u64>().ok().filter(|&mb| mb > 0).map(|mb| mb.min(64 << 10))
}

pub(crate) struct VramFill {
    buffers: Vec<wgpu::Buffer>,
}

impl VramFill {
    /// The fill `AURORA_VRAM_FILL_MB` asks for, or `None` without it.
    pub(crate) fn from_env(device: &wgpu::Device) -> Option<Self> {
        let mb = asked()?;
        let mut left = mb << 20;
        let mut buffers = Vec::new();
        while left > 0 {
            let size = left.min(CHUNK);
            match crate::gpu_alloc::try_buffer(
                device,
                &wgpu::BufferDescriptor {
                    label: Some("vram fill"),
                    size,
                    usage: wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            ) {
                Ok(buffer) => buffers.push(buffer),
                Err(why) => {
                    log::warn!("vram fill: stopped, the memory refused a buffer ({why})");
                    break;
                }
            }
            left -= size;
        }
        let taken: u64 = buffers.iter().map(|b| b.size()).sum();
        log::info!("vram fill: {} MB of video memory taken (asked {mb} MB), kept resident", taken >> 20);
        Some(Self { buffers })
    }

    /// Uses each buffer in this frame's work (a clear of its first bytes),
    /// so that the driver keeps all of them in video memory.
    pub(crate) fn touch(&self, encoder: &mut wgpu::CommandEncoder) {
        for buffer in &self.buffers {
            encoder.clear_buffer(buffer, 0, Some(4));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn vram_fill_reads_megabytes() {
        assert_eq!(parse(None), None);
        assert_eq!(parse(Some("")), None);
        assert_eq!(parse(Some("0")), None);
        assert_eq!(parse(Some("abc")), None);
        assert_eq!(parse(Some(" 9000 ")), Some(9000));
        assert_eq!(parse(Some("999999999")), Some(64 << 10));
    }
}
