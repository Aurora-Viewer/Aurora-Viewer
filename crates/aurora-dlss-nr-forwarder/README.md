# `aurora-dlss-nr-forwarder`

Minimal, self-contained Vulkan-only forwarder DLL (`nvngx.dll_dlssnr.dll`) for
Aurora Viewer's experimental DLSS 5 Neural Rendering path (`dlss_nr.rs`).

## Why it exists

NVIDIA's signed `nvngx_dlssnr.dll` inspects the module path owning its caller's
return address and returns `FAIL_PlatformError` unless that path contains
`nvngx.dll` (matching `_nvngx.dll`). Building this crate locally and copying
the resulting DLL to `nvngx.dll_dlssnr.dll` eliminates the need to download an
unsigned prebuilt forwarder binary from a third-party release.

## Build & install (Windows)

```powershell
cargo build --release -p aurora-dlss-nr-forwarder
Copy-Item target\release\aurora_dlss_nr_forwarder.dll "$env:LOCALAPPDATA\aurora-dlss\nvngx.dll_dlssnr.dll" -Force
```
