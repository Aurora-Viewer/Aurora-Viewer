//! Which kernels run: asked of the processor once, by what they use, never by its name.

use std::sync::atomic::{AtomicU8, Ordering};

/// The ways through the vector kernels, from the least the processor has to the most. All give the same bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Path {
    /// What any processor runs; vectors only where the compiler makes them.
    Portable,
    /// SSSE3 and SSE4.1.
    Sse41,
    /// The same, POPCNT and AVX: Sandy Bridge, Ivy Bridge, Bulldozer.
    Avx,
    /// The same, AVX2, FMA, BMI1, BMI2 and LZCNT.
    Avx2,
}

/// Every path, fastest first.
pub const PATHS: [Path; 4] = [Path::Avx2, Path::Avx, Path::Sse41, Path::Portable];

const PORTABLE: u8 = Path::Portable as u8;
const SSE41: u8 = Path::Sse41 as u8;
const AVX: u8 = Path::Avx as u8;
const AVX2: u8 = Path::Avx2 as u8;
const UNKNOWN: u8 = 0xFF;
/// Never more than [`Path::best`]: the kernels rely on it.
static PATH: AtomicU8 = AtomicU8::new(UNKNOWN);

/// The way to take. One load, so that each kernel of each face may ask.
#[inline(always)]
pub fn path() -> Path {
    if !cfg!(target_arch = "x86_64") {
        return Path::Portable;
    }
    match PATH.load(Ordering::Relaxed) {
        PORTABLE => Path::Portable,
        SSE41 => Path::Sse41,
        AVX => Path::Avx,
        AVX2 => Path::Avx2,
        _ => ask(),
    }
}

/// The best this processor has, or the lesser way `AURORA_MESH_CPU` names.
#[cold]
fn ask() -> Path {
    let asked = std::env::var("AURORA_MESH_CPU").ok().and_then(|name| match name.trim() {
        "portable" => Some(Path::Portable),
        "sse41" => Some(Path::Sse41),
        "avx" => Some(Path::Avx),
        "avx2" => Some(Path::Avx2),
        _ => None,
    });
    let best = Path::best();
    let path = asked.map_or(best, |asked| asked.min(best));
    PATH.store(path as u8, Ordering::Relaxed);
    path
}

impl Path {
    /// The best this processor has.
    pub fn best() -> Self {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("ssse3") && is_x86_feature_detected!("sse4.1") {
            if !(is_x86_feature_detected!("avx") && is_x86_feature_detected!("popcnt")) {
                return Self::Sse41;
            }
            let bits = is_x86_feature_detected!("bmi1") && is_x86_feature_detected!("bmi2") && is_x86_feature_detected!("lzcnt");
            if bits && is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
                return Self::Avx2;
            }
            return Self::Avx;
        }
        Self::Portable
    }

    /// Whether this processor has the path's instructions.
    #[inline]
    pub fn supported(self) -> bool {
        self <= Self::best()
    }
}

/// For tests and measures: takes this way from now on, or the best one there is when the processor lacks it. `None` asks again.
#[doc(hidden)]
pub fn force(path: Option<Path>) {
    PATH.store(path.map_or(UNKNOWN, |p| p.min(Path::best()) as u8), Ordering::Relaxed);
}
