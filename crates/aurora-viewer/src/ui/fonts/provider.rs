// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llrender/llfontfreetype.cpp, llrender/llfontfreetype.h,
//     llwindow/llwindowsdl.cpp, llwindow/llwindowsdl.h,
//     llwindow/llwindowmacosx.cpp, llwindow/llwindowwin32.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// December 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! System font fallback for a character none of the configured faces draws,
//! asked from the operating system on demand: fontconfig on Linux
//! (`FcFontMatch`), CoreText on macOS (`CTFontCreateForString`) and DirectWrite
//! on Windows (`IDWriteFontFallback::MapCharacters`), following
//! `LLFontFreetype::addGlyph` and `LLWindow::findFallbackFontForChar` in the
//! Second Life viewer. The answer is checked for an outline glyph and kept for
//! the life of the process, misses included; no font directory is scanned and
//! no face is ranked here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once, OnceLock};

use egui::{FallbackRequest, FontData, FontFamily, FontInsert, FontPriority, FontProvider, InsertFontFamily};

use super::fallback::{self, RowMetrics};

#[derive(Clone, Debug)]
struct Found {
    path: PathBuf,
    index: u32,
    label: String,
}

struct Raw {
    path: PathBuf,
    index: Option<u32>,
    postscript: Option<String>,
    label: String,
}

struct Backend {
    enabled: bool,
    inner: Option<platform::Inner>,
}

#[derive(Clone, Copy)]
struct Baseline {
    primary: Option<RowMetrics>,
    shift: f32,
    scale: f32,
}

impl Default for Baseline {
    fn default() -> Self {
        Self {
            primary: None,
            shift: 0.0,
            scale: 1.0,
        }
    }
}

static BASELINE: Mutex<Option<Baseline>> = Mutex::new(None);
static STARTED: Once = Once::new();
static BACKEND: OnceLock<Backend> = OnceLock::new();

#[derive(Default)]
struct Cache {
    found: Mutex<HashMap<char, Option<Found>>>,
    maps: Mutex<HashMap<PathBuf, Arc<memmap2::Mmap>>>,
}

static CACHE: OnceLock<Cache> = OnceLock::new();

/// Keep the current primary font's metrics for the faces discovered later.
pub fn set_baseline(primary: Option<RowMetrics>, shift: f32, scale: f32) {
    if let Ok(mut baseline) = BASELINE.lock() {
        *baseline = Some(Baseline { primary, shift, scale });
    }
}

fn baseline() -> Baseline {
    BASELINE.lock().ok().and_then(|baseline| *baseline).unwrap_or_default()
}

/// Initialise the system font service on a background thread. Call it early,
/// next to `fallback::start`; the UI installs the provider when [`install`]
/// can add it.
pub fn start() {
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("aurora-font-provider".into()).spawn(|| {
            let start = std::time::Instant::now();
            let enabled = fallback::enabled();
            let inner = if enabled { platform::init() } else { None };
            if !enabled {
                log::info!("system fallback on demand: off (AURORA_FONT_FALLBACK=0)");
            } else if inner.is_some() {
                log::info!(
                    "system fallback on demand: system lookup ready in {:.1} ms",
                    start.elapsed().as_secs_f64() * 1000.0
                );
            } else {
                log::warn!("system fallback on demand: no system font lookup, characters outside the configured fonts stay squares");
            }
            let _ = BACKEND.set(Backend { enabled, inner });
        });
        if let Err(e) = spawned {
            log::warn!("system fallback on demand: no thread ({e}), characters outside the configured fonts stay squares");
            let _ = BACKEND.set(Backend {
                enabled: false,
                inner: None,
            });
        }
    });
}

/// Adds the provider to the viewer's context once the system lookup is ready;
/// false while it is not. The caller stops at the first true and keeps that
/// itself: a mark in egui's memory went with it when a layout was restored or
/// reset, and each time added one more provider. The addition makes egui
/// reload its fonts, which clears the squares cached before it was there.
pub fn install(ctx: &egui::Context) -> bool {
    let Some(backend) = BACKEND.get() else {
        return false;
    };
    if !backend.enabled || backend.inner.is_none() {
        return true;
    }
    ctx.add_font_provider(Arc::new(SystemFontProvider));
    log::info!("system fallback on demand: provider installed");
    true
}

struct SystemFontProvider;

impl FontProvider for SystemFontProvider {
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let c = request.cluster.chars().next()?;
        font_for(request.family, c)
    }
}

fn font_for(family: &FontFamily, c: char) -> Option<FontInsert> {
    let backend = BACKEND.get()?;
    if !backend.enabled || backend.inner.is_none() {
        return None;
    }
    let cache = CACHE.get_or_init(Cache::default);
    let found = cached(cache, c)?;
    let map = mapped(cache, &found.path)?;
    let face = ttf_parser::Face::parse(&map, found.index).ok()?;
    if !fallback::draws(&face, c) {
        return None;
    }
    let baseline = baseline();
    let own = RowMetrics::of(&face);
    let regular = fallback::regular_weight(&face);
    let blob: egui::epaint::text::Blob = map;
    let mut data = FontData::from_blob(blob, found.index);
    data.tweak.scale = baseline.scale;
    if let (Some(primary), Some(own)) = (baseline.primary, own) {
        data.tweak.y_offset_factor = baseline.shift + fallback::baseline_shift(primary, own);
    }
    if let Some(regular) = regular {
        data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", regular)]);
    }
    log::debug!(
        "system fallback on demand for U+{:04X}: {} ({})",
        c as u32,
        found.path.display(),
        found.label
    );
    let key = font_key(&found.path, found.index);
    Some(FontInsert::new(
        &key,
        data,
        vec![InsertFontFamily {
            family: family.clone(),
            priority: FontPriority::Lowest,
        }],
    ))
}

/// The number of the face in its file, from fontconfig's `index`: the upper 16
/// bits hold the named style of a variable font (its `FcFreeTypeQuery`), which
/// FreeType takes as it is and `ttf_parser` refuses as a face out of bounds.
/// The weight is set apart (`fallback::regular_weight`).
#[cfg(any(target_os = "linux", test))]
fn face_number(fontconfig_index: i32) -> u32 {
    u32::from((fontconfig_index & 0xFFFF) as u16)
}

/// egui's key for a face: the path as the system gave it (its case and bytes
/// kept, so two files that differ only in case stay distinct) and its index.
fn font_key(path: &Path, index: u32) -> String {
    format!("system:{path:?}#{index}")
}

fn cached(cache: &Cache, c: char) -> Option<Found> {
    if let Ok(found) = cache.found.lock()
        && let Some(answer) = found.get(&c)
    {
        return answer.clone();
    }
    let answer = resolve(cache, c);
    if let Ok(mut found) = cache.found.lock() {
        found.insert(c, answer.clone());
    }
    answer
}

fn resolve(cache: &Cache, c: char) -> Option<Found> {
    let backend = BACKEND.get()?;
    let inner = backend.inner.as_ref()?;
    let raw = inner.lookup(c)?;
    if is_last_resort(&raw.path, &raw.label) {
        return None;
    }
    let map = mapped(cache, &raw.path)?;
    let index = match raw.index {
        Some(index) => index,
        None => face_for_postscript(&map, raw.postscript.as_deref())?,
    };
    let face = ttf_parser::Face::parse(&map, index).ok()?;
    if !fallback::draws(&face, c) {
        return None;
    }
    Some(Found {
        path: raw.path,
        index,
        label: raw.label,
    })
}

fn mapped(cache: &Cache, path: &Path) -> Option<Arc<memmap2::Mmap>> {
    if let Ok(maps) = cache.maps.lock()
        && let Some(map) = maps.get(path)
    {
        return Some(Arc::clone(map));
    }
    let map = Arc::new(fallback::map_file(path)?);
    if let Ok(mut maps) = cache.maps.lock() {
        maps.entry(path.to_path_buf()).or_insert_with(|| Arc::clone(&map));
    }
    Some(map)
}

fn is_last_resort(path: &Path, label: &str) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_lowercase();
    let label = label.to_lowercase();
    [name, label]
        .iter()
        .any(|text| text.contains("lastresort") || text.contains("last_resort") || text.contains("last resort"))
}

fn face_for_postscript(data: &[u8], wanted: Option<&str>) -> Option<u32> {
    let faces = ttf_parser::fonts_in_collection(data).unwrap_or(1).min(64);
    if faces <= 1 {
        return Some(0);
    }
    let wanted = wanted?;
    (0..faces).find(|&index| {
        let Ok(face) = ttf_parser::Face::parse(data, index) else {
            return false;
        };
        face.names().into_iter().any(|name| {
            name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME && name.to_string().is_some_and(|name| name.eq_ignore_ascii_case(wanted))
        })
    })
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::ptr::{self, NonNull};

    use objc2_core_foundation::{CFRetained, CFString, CFURL};

    use super::Raw;

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CTFontRef = *const c_void;

    #[repr(C)]
    struct CFRange {
        location: isize,
        length: isize,
    }

    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        static kCTFontURLAttribute: CFStringRef;
        fn CTFontCreateUIFontForLanguage(ui_type: u32, size: f64, language: CFStringRef) -> CTFontRef;
        fn CTFontCreateForString(current: CTFontRef, string: CFStringRef, range: CFRange) -> CTFontRef;
        fn CTFontCopyAttribute(font: CTFontRef, attribute: CFStringRef) -> CFTypeRef;
        fn CTFontCopyPostScriptName(font: CTFontRef) -> CFStringRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
    }

    pub struct Inner {
        base: usize,
    }

    // SAFETY: CoreText font references are documented as thread-safe, and
    // `base` is only ever read.
    unsafe impl Send for Inner {}
    // SAFETY: as above.
    unsafe impl Sync for Inner {}

    pub fn init() -> Option<Inner> {
        // kCTFontUIFontSystem
        // SAFETY: a size of 0 and a null language are the documented defaults. The
        // font given back is ours, and kept for the life of the process.
        let base = unsafe { CTFontCreateUIFontForLanguage(2, 0.0, ptr::null()) };
        (!base.is_null()).then_some(Inner { base: base as usize })
    }

    impl Inner {
        pub fn lookup(&self, c: char) -> Option<Raw> {
            let base = self.base as CTFontRef;
            let text = c.to_string();
            let string = CFString::from_str(&text);
            let range = CFRange {
                location: 0,
                length: text.encode_utf16().count() as isize,
            };
            let string_ref = CFRetained::as_ptr(&string).as_ptr().cast();
            // SAFETY: `base` is the live font `init` kept, `string` outlives the
            // call, and `range` is the whole of it in UTF-16 units.
            let font = unsafe { CTFontCreateForString(base, string_ref, range) };
            if font.is_null() {
                return None;
            }
            let outcome = (|| {
                // SAFETY: `font` is not null and released only after this closure;
                // the attribute is CoreText's own constant.
                let url_ref = unsafe { CTFontCopyAttribute(font, kCTFontURLAttribute) };
                // SAFETY: this attribute's value is a CFURL, and a Copy function
                // hands its reference over: `CFRetained` releases it once.
                let url = unsafe { CFRetained::<CFURL>::from_raw(NonNull::new(url_ref as *mut CFURL)?) };
                let path = url.to_file_path()?;
                // SAFETY: as above, `font` is live.
                let postscript_ref = unsafe { CTFontCopyPostScriptName(font) };
                // SAFETY: a CFString whose reference is ours, as the URL's.
                let postscript = unsafe { CFRetained::<CFString>::from_raw(NonNull::new(postscript_ref as *mut CFString)?) }.to_string();
                Some(Raw {
                    path: path.clone(),
                    index: None,
                    label: postscript.clone(),
                    postscript: Some(postscript),
                })
            })();
            // SAFETY: `font` is ours (a Create function), and not used after this.
            unsafe { CFRelease(font) };
            outcome.filter(|raw: &Raw| !raw.path.as_os_str().is_empty())
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::ptr;

    use super::Raw;

    type FcBool = c_int;
    type FcResult = c_int;

    const FC_MATCH_PATTERN: c_int = 0;
    const FC_RESULT_MATCH: c_int = 0;

    struct Api {
        pattern_create: unsafe extern "C" fn() -> *mut c_void,
        pattern_add_char_set: unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void) -> FcBool,
        pattern_add_bool: unsafe extern "C" fn(*mut c_void, *const c_char, FcBool) -> FcBool,
        pattern_destroy: unsafe extern "C" fn(*mut c_void),
        pattern_get_string: unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut *mut u8) -> FcResult,
        pattern_get_integer: unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut c_int) -> FcResult,
        char_set_create: unsafe extern "C" fn() -> *mut c_void,
        char_set_add_char: unsafe extern "C" fn(*mut c_void, u32) -> FcBool,
        char_set_destroy: unsafe extern "C" fn(*mut c_void),
        config_substitute: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> FcBool,
        default_substitute: unsafe extern "C" fn(*mut c_void),
        font_match: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut FcResult) -> *mut c_void,
    }

    // SAFETY: function pointers into a library that is never closed; fontconfig
    // is thread-safe once `FcInit` returned, before an `Inner` exists.
    unsafe impl Send for Api {}
    // SAFETY: as above.
    unsafe impl Sync for Api {}

    pub struct Inner {
        api: &'static Api,
    }

    pub fn init() -> Option<Inner> {
        // SAFETY: a constant C string; the library runs its own initialisers only.
        let mut handle = unsafe { libc::dlopen(c"libfontconfig.so.1".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if handle.is_null() {
            // SAFETY: as above.
            handle = unsafe { libc::dlopen(c"libfontconfig.so".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        }
        if handle.is_null() {
            return None;
        }
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let name = CString::new($name).ok()?;
                // SAFETY: `handle` is open (not null) and `name` ends with a zero.
                let symbol = unsafe { libc::dlsym(handle, name.as_ptr()) };
                if symbol.is_null() {
                    return None;
                }
                // SAFETY: the symbol exists, and `$ty` is the signature that
                // fontconfig.h declares for this name.
                unsafe { std::mem::transmute::<*mut c_void, $ty>(symbol) }
            }};
        }
        let init: unsafe extern "C" fn() -> FcBool = sym!("FcInit", unsafe extern "C" fn() -> FcBool);
        let api = Api {
            pattern_create: sym!("FcPatternCreate", unsafe extern "C" fn() -> *mut c_void),
            pattern_add_char_set: sym!(
                "FcPatternAddCharSet",
                unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void) -> FcBool
            ),
            pattern_add_bool: sym!(
                "FcPatternAddBool",
                unsafe extern "C" fn(*mut c_void, *const c_char, FcBool) -> FcBool
            ),
            pattern_destroy: sym!("FcPatternDestroy", unsafe extern "C" fn(*mut c_void)),
            pattern_get_string: sym!(
                "FcPatternGetString",
                unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut *mut u8) -> FcResult
            ),
            pattern_get_integer: sym!(
                "FcPatternGetInteger",
                unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut c_int) -> FcResult
            ),
            char_set_create: sym!("FcCharSetCreate", unsafe extern "C" fn() -> *mut c_void),
            char_set_add_char: sym!("FcCharSetAddChar", unsafe extern "C" fn(*mut c_void, u32) -> FcBool),
            char_set_destroy: sym!("FcCharSetDestroy", unsafe extern "C" fn(*mut c_void)),
            config_substitute: sym!(
                "FcConfigSubstitute",
                unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> FcBool
            ),
            default_substitute: sym!("FcDefaultSubstitute", unsafe extern "C" fn(*mut c_void)),
            font_match: sym!(
                "FcFontMatch",
                unsafe extern "C" fn(*mut c_void, *mut c_void, *mut FcResult) -> *mut c_void
            ),
        };
        // SAFETY: `FcInit`, which takes nothing and may be called again.
        if unsafe { init() } == 0 {
            return None;
        }
        Some(Inner {
            api: Box::leak(Box::new(api)),
        })
    }

    impl Inner {
        pub fn lookup(&self, c: char) -> Option<Raw> {
            let api = self.api;
            // SAFETY: a constructor without arguments; null is checked below.
            let charset = unsafe { (api.char_set_create)() };
            if charset.is_null() {
                return None;
            }
            // SAFETY: `charset` is the live set made above.
            unsafe { (api.char_set_add_char)(charset, c as u32) };
            // SAFETY: a constructor without arguments; null is checked below.
            let pattern = unsafe { (api.pattern_create)() };
            if pattern.is_null() {
                // SAFETY: `charset` is ours, and not used after this.
                unsafe { (api.char_set_destroy)(charset) };
                return None;
            }
            let outcome = (|| {
                // SAFETY: both are live, the name is a constant C string, and the
                // pattern takes a reference of its own to the set.
                if unsafe { (api.pattern_add_char_set)(pattern, c"charset".as_ptr(), charset) } == 0 {
                    return None;
                }
                // SAFETY: `pattern` is live, the name a constant C string.
                if unsafe { (api.pattern_add_bool)(pattern, c"scalable".as_ptr(), 1) } == 0 {
                    return None;
                }
                // SAFETY: a null configuration means the current one.
                unsafe { (api.config_substitute)(ptr::null_mut(), pattern, FC_MATCH_PATTERN) };
                // SAFETY: `pattern` is live.
                unsafe { (api.default_substitute)(pattern) };
                let mut result: FcResult = !FC_RESULT_MATCH;
                // SAFETY: as above, and `result` is written during the call only.
                let matched = unsafe { (api.font_match)(ptr::null_mut(), pattern, &mut result) };
                if matched.is_null() {
                    return None;
                }
                let mut file: *mut u8 = ptr::null_mut();
                // SAFETY: `matched` is a live pattern of ours; `file` is given a
                // string that belongs to it.
                let has_file =
                    unsafe { (api.pattern_get_string)(matched, c"file".as_ptr(), 0, &mut file) } == FC_RESULT_MATCH && !file.is_null();
                let path = if has_file {
                    // SAFETY: `file` is not null, ends with a zero, and is copied
                    // before `matched`, which owns it, is destroyed.
                    let name = unsafe { CStr::from_ptr(file as *const c_char) };
                    // the bytes as they are: a file name on Linux need not be UTF-8
                    Some(PathBuf::from(OsStr::from_bytes(name.to_bytes())))
                } else {
                    None
                };
                let mut index = 0 as c_int;
                // SAFETY: `matched` is live, and `index` is a c_int of ours.
                if unsafe { (api.pattern_get_integer)(matched, c"index".as_ptr(), 0, &mut index) } != FC_RESULT_MATCH {
                    index = 0;
                }
                // SAFETY: `matched` is ours, and nothing borrowed from it is left.
                unsafe { (api.pattern_destroy)(matched) };
                let path = path?;
                Some(Raw {
                    path,
                    index: Some(super::face_number(index)),
                    postscript: None,
                    label: "fontconfig".to_owned(),
                })
            })();
            // SAFETY: both are ours, live until here and not used after.
            unsafe {
                (api.pattern_destroy)(pattern);
                (api.char_set_destroy)(charset);
            }
            outcome
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::ptr;

    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_READING_DIRECTION, DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWriteCreateFactory, IDWriteFactory2, IDWriteFont,
        IDWriteFontCollection, IDWriteFontFallback, IDWriteLocalFontFileLoader, IDWriteNumberSubstitution, IDWriteTextAnalysisSource,
        IDWriteTextAnalysisSource_Impl,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::{Interface, OutRef, PCWSTR, implement};

    use super::Raw;

    #[implement(IDWriteTextAnalysisSource)]
    struct AnalysisSource(Vec<u16>);

    const LOCALE: &[u16] = &[b'e' as u16, b'n' as u16, b'-' as u16, b'u' as u16, b's' as u16, 0];

    impl IDWriteTextAnalysisSource_Impl for AnalysisSource_Impl {
        fn GetTextAtPosition(&self, textposition: u32, textstring: *mut *mut u16, textlength: *mut u32) -> windows::core::Result<()> {
            let position = textposition as usize;
            if position >= self.0.len() {
                // SAFETY: DirectWrite passes two valid places to write to.
                unsafe {
                    *textstring = ptr::null_mut();
                    *textlength = 0;
                }
            } else {
                // SAFETY: as above; `position` is inside the text, which DirectWrite
                // only reads and which lives as long as this object.
                unsafe {
                    *textstring = self.0.as_ptr().add(position) as *mut u16;
                    *textlength = (self.0.len() - position) as u32;
                }
            }
            Ok(())
        }

        fn GetTextBeforePosition(&self, textposition: u32, textstring: *mut *mut u16, textlength: *mut u32) -> windows::core::Result<()> {
            let length = (textposition as usize).min(self.0.len());
            if length == 0 {
                // SAFETY: DirectWrite passes two valid places to write to.
                unsafe {
                    *textstring = ptr::null_mut();
                    *textlength = 0;
                }
            } else {
                // SAFETY: as above; the text is only read, and lives as long as this
                // object.
                unsafe {
                    *textstring = self.0.as_ptr() as *mut u16;
                    *textlength = length as u32;
                }
            }
            Ok(())
        }

        fn GetParagraphReadingDirection(&self) -> DWRITE_READING_DIRECTION {
            DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
        }

        fn GetLocaleName(&self, textposition: u32, textlength: *mut u32, localename: *mut *mut u16) -> windows::core::Result<()> {
            let remaining = (self.0.len() as u32).saturating_sub(textposition);
            // SAFETY: two valid places to write to, given by DirectWrite, which only
            // reads the name: a constant that ends with a zero.
            unsafe {
                *textlength = remaining;
                *localename = LOCALE.as_ptr() as *mut u16;
            }
            Ok(())
        }

        fn GetNumberSubstitution(
            &self,
            textposition: u32,
            textlength: *mut u32,
            numbersubstitution: OutRef<IDWriteNumberSubstitution>,
        ) -> windows::core::Result<()> {
            let remaining = (self.0.len() as u32).saturating_sub(textposition);
            // SAFETY: a valid place to write to, given by DirectWrite.
            unsafe {
                *textlength = remaining;
            }
            numbersubstitution.write(None)
        }
    }

    pub struct Inner {
        factory: IDWriteFactory2,
        fallback: IDWriteFontFallback,
    }

    pub fn init() -> Option<Inner> {
        // SAFETY: no pointer is passed; this thread, ours, is not in an apartment.
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() } {
            log::debug!("system fallback on demand: CoInitializeEx failed: {e}");
        }
        // SAFETY: the interface asked for is the type of the answer.
        let factory: IDWriteFactory2 = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()? };
        // SAFETY: `factory` is a live interface.
        let fallback = unsafe { factory.GetSystemFontFallback().ok()? };
        Some(Inner { factory, fallback })
    }

    impl Inner {
        pub fn lookup(&self, c: char) -> Option<Raw> {
            let mut text = Vec::with_capacity(2);
            let mut buffer = [0u16; 2];
            let unit = c.encode_utf16(&mut buffer);
            text.extend_from_slice(unit);
            let length = text.len() as u32;
            let source: IDWriteTextAnalysisSource = AnalysisSource(text).into();
            let mut mapped_length = 0u32;
            let mut mapped_font: Option<IDWriteFont> = None;
            let mut scale = 1.0f32;
            // SAFETY: `source` and the three results outlive the call, `length` is
            // the text's own, and a null collection and family mean the system's.
            unsafe {
                self.fallback
                    .MapCharacters(
                        &source,
                        0,
                        length,
                        None::<&IDWriteFontCollection>,
                        PCWSTR::null(),
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        &mut mapped_length,
                        &mut mapped_font,
                        &mut scale,
                    )
                    .ok()?;
            }
            let font = mapped_font?;
            // SAFETY: `font` is a live interface.
            let face = unsafe { font.CreateFontFace().ok()? };
            // SAFETY: `face` is a live interface.
            let index = unsafe { face.GetIndex() };
            let mut count = 0u32;
            // SAFETY: without an array, only the number of files is written.
            unsafe { face.GetFiles(&mut count, None).ok()? };
            if count == 0 {
                return None;
            }
            let mut files = Vec::with_capacity(count as usize);
            files.resize_with(count as usize, || None);
            // SAFETY: `files` has room for the `count` files just told.
            unsafe { face.GetFiles(&mut count, Some(files.as_mut_ptr())).ok()? };
            let file = files.into_iter().take(count as usize).flatten().next()?;
            // SAFETY: `file` is a live interface.
            let loader = unsafe { file.GetLoader().ok()? };
            let local: IDWriteLocalFontFileLoader = loader.cast().ok()?;
            let mut key: *mut c_void = ptr::null_mut();
            let mut key_len = 0u32;
            // SAFETY: `key` is given a place that belongs to `file`, which outlives
            // its uses below.
            unsafe { file.GetReferenceKey(&mut key, &mut key_len).ok()? };
            if key.is_null() {
                return None;
            }
            // SAFETY: the key and its length are those `file` just gave, and
            // `local` is that file's loader.
            let path_len = unsafe { local.GetFilePathLengthFromKey(key, key_len).ok()? } as usize;
            let mut path = vec![0u16; path_len.saturating_add(1)];
            // SAFETY: as above; `path` has room for the length told and its zero.
            unsafe { local.GetFilePathFromKey(key, key_len, &mut path).ok()? };
            let end = path.iter().position(|&unit| unit == 0).unwrap_or(path.len());
            let path = PathBuf::from(String::from_utf16_lossy(&path[..end]));
            let label = path.file_name().and_then(|name| name.to_str()).unwrap_or("DirectWrite").to_owned();
            let _ = &self.factory;
            Some(Raw {
                path,
                index: Some(index),
                postscript: None,
                label,
            })
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod platform {
    use super::Raw;

    pub struct Inner;

    pub fn init() -> Option<Inner> {
        None
    }

    impl Inner {
        pub fn lookup(&self, _c: char) -> Option<Raw> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait() -> &'static Backend {
        start();
        for _ in 0..5000 {
            if let Some(backend) = BACKEND.get() {
                return backend;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("the system font lookup did not initialize");
    }

    #[test]
    fn font_key_keeps_path_case() {
        let upper = font_key(Path::new("/Library/Fonts/Foo.ttf"), 0);
        let lower = font_key(Path::new("/Library/Fonts/foo.ttf"), 0);
        assert_ne!(upper, lower);
        assert_ne!(
            font_key(Path::new("/Library/Fonts/Foo.ttf"), 0),
            font_key(Path::new("/Library/Fonts/Foo.ttf"), 1)
        );
        assert!(upper.contains("Foo.ttf"));
        assert!(lower.contains("foo.ttf"));
    }

    #[test]
    fn a_named_style_of_a_variable_font_keeps_its_face_number() {
        assert_eq!(face_number(0), 0);
        assert_eq!(face_number(2), 2);
        // the fourth named style of the only face, then of a collection's third
        assert_eq!(face_number(4 << 16), 0);
        assert_eq!(face_number((4 << 16) | 2), 2);
        // the variable font itself, which fontconfig marks with the sign bit
        assert_eq!(face_number(i32::MIN | 1), 1);
    }

    #[test]
    fn system_lookup_covers_a_common_glyph_on_every_system() {
        if !fallback::enabled() {
            return;
        }
        let backend = wait();
        if backend.inner.is_none() {
            return;
        }
        let faces = fallback::wait();
        let probes: Vec<char> = ['ღ', 'A', 'あ', 'ᐰ']
            .into_iter()
            .filter(|&c| faces.iter().any(|face| face.has(c)))
            .collect();
        if probes.is_empty() {
            eprintln!("no installed font from the configured list to probe the system lookup");
            return;
        }
        assert!(
            probes.iter().any(|&c| font_for(&FontFamily::Proportional, c).is_some()),
            "the system lookup resolves a glyph an installed font draws: {probes:?}"
        );
        assert!(
            font_for(&FontFamily::Proportional, '\u{0378}').is_none(),
            "an unassigned codepoint is a miss"
        );
        assert!(font_for(&FontFamily::Proportional, '\u{0378}').is_none(), "a miss stays cached");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn shipped_macos_fonts_draw_the_reported_characters() {
        if !fallback::enabled() {
            return;
        }
        wait();
        let installed = |paths: &[&str]| paths.iter().any(|path| PathBuf::from(path).exists());
        let cases = [
            (
                'ᐰ',
                [
                    "/System/Library/Fonts/Supplemental/EuphemiaCAS.ttc",
                    "/System/Library/Fonts/Supplemental/NotoSansCanadianAboriginal-Regular.otf",
                ],
            ),
            (
                '𒀭',
                [
                    "/System/Library/Fonts/Supplemental/NotoSansCuneiform-Regular.ttf",
                    "/Library/Fonts/NotoSansCuneiform-Regular.ttf",
                ],
            ),
        ];
        for (c, paths) in cases {
            if installed(&paths) {
                assert!(
                    font_for(&FontFamily::Proportional, c).is_some(),
                    "an installed font draws U+{:04X} {c}",
                    c as u32
                );
            } else {
                eprintln!("no installed font for U+{:04X} {c}: {paths:?}", c as u32);
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn egui_finds_a_character_from_the_system_provider() {
        if !fallback::enabled() || !PathBuf::from("/System/Library/Fonts/Supplemental/EuphemiaCAS.ttc").exists() {
            return;
        }
        wait();
        let ctx = egui::Context::default();
        let mut definitions = egui::FontDefinitions::empty();
        definitions.font_data.insert(
            "test-inter".into(),
            Arc::new(FontData::from_static(include_bytes!("../../../assets/fonts/Inter-Regular.ttf"))),
        );
        definitions.families.insert(FontFamily::Proportional, vec!["test-inter".into()]);
        ctx.set_fonts(definitions);
        let provider: Arc<dyn FontProvider> = Arc::new(SystemFontProvider);
        ctx.add_font_provider(provider);
        let mut has = false;
        let output = ctx.run_ui(Default::default(), |ui| {
            has = ui.fonts_mut(|fonts| fonts.has_glyph(&egui::FontId::proportional(14.0), 'ᐰ'));
        });
        let _ = crate::ui::login::test_output(output);
        assert!(has, "the system provider draws Canadian syllabics Inter lacks");
    }
}
