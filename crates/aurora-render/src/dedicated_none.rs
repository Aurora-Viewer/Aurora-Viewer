//! `dedicated.rs` where there is no Vulkan (macOS, on Metal): every texture
//! page comes from wgpu's allocator, which makes one MTLTexture per page and
//! frees it with the page, so the fragmentation `dedicated.rs` avoids does
//! not arise.

/// Bytes held by pages made here: none.
pub fn bytes() -> u64 {
    0
}

/// What a texture takes beside its texels is not known here.
pub fn costs(_: &wgpu::Device, _: wgpu::TextureUsages) -> Option<crate::texture_costs::TextureCosts> {
    None
}

/// Never made here: the caller falls back to wgpu's allocator.
pub fn texture(_: &wgpu::Device, _: &wgpu::TextureDescriptor, _: bool) -> Option<Result<(wgpu::Texture, u64), String>> {
    None
}
