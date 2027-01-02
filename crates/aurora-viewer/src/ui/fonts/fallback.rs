// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llrender/llfontfreetype.cpp, llrender/llfontfreetype.h,
//   llrender/llfontgl.cpp, llrender/llfontgl.h, llrender/llfontregistry.cpp,
//   llrender/llfontregistry.h, llwindow/llwindowsdl.cpp,
//   llwindow/llwindowsdl.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/fonts.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Fallback fonts taken from the system, for the characters the embedded
//! fonts lack: Georgian, Armenian, Hebrew, Arabic, Japanese, Korean, Chinese,
//! Indic scripts, mathematical letters ("fancy text"), box drawing, arrows…
//! Residents put all of these in display names, group titles and chat, and
//! egui draws a square for a character no font of the family has.
//!
//! Same idea as Firestorm, whose `fonts.xml` appends installed system fonts
//! to every font (`<os name="Windows">` / `<os name="Mac">` in
//! indra/newview/skins/default/xui/en/fonts.xml, looked up by
//! LLFontRegistry::createFont in LLFontGL::getFontPathSystem), after its
//! bundled DejaVu Sans. The list here is the one of current Windows (one UI
//! font per script) instead of Firestorm's older one; the other systems are
//! best effort.
//!
//! Nothing is copied: the files are memory-mapped, so a 20 MB CJK font only
//! costs the pages of the glyphs actually drawn. Finding and checking them
//! happens on a background thread ([`start`]); the UI installs them once
//! [`ready`] (see `fonts::apply`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Once, OnceLock};

/// A script (or family of characters) and the installed fonts that can draw
/// it, best first. The first file that exists and has an outline for `probe`
/// is used; the others are then ignored.
pub struct Candidate {
    /// What the font is for (debug log).
    pub script: &'static str,
    /// A character of the script the face must be able to draw.
    pub probe: char,
    /// File names separated by `|`, whatever the directory and the case. A
    /// `#n` suffix asks for face `n` of a collection only, instead of its
    /// first face that draws `probe`.
    pub files: &'static str,
}

impl Candidate {
    fn files(&self) -> impl Iterator<Item = &'static str> {
        self.files.split('|')
    }
}

/// A file of [`Candidate::files`]: its name and the face it asks for.
fn face_spec(spec: &str) -> (&str, Option<u32>) {
    match spec.rsplit_once('#') {
        Some((file, face)) => match face.parse() {
            Ok(face) => (file, Some(face)),
            Err(_) => (spec, None),
        },
        None => (spec, None),
    }
}

const fn candidate(script: &'static str, probe: char, files: &'static str) -> Candidate {
    Candidate { script, probe, files }
}

/// Fallback order. Windows names first in each line (the release platform,
/// checked on Windows 11), then macOS (Firestorm's list) and common Linux
/// ones, both untested. Japanese comes before Korean and Chinese for the Han
/// characters they share, as in Firestorm (meiryo, MSGOTHIC, gulim, simhei,
/// msyh). For Japanese, the UI faces of the collections come first (Meiryo
/// UI, Yu Gothic UI, MS UI Gothic): their kana are proportional, where the
/// first faces give every kana a full em and space the Japanese interface
/// out like typewriter text.
#[rustfmt::skip]
pub const CANDIDATES: &[Candidate] = &[
    // Noto Sans Georgian after DejaVu: DejaVu, the first face of this line on
    // a Linux that has it, also draws Arabic, Hebrew, mathematical letters
    // and arrows for the lines below, so moving it would change their face.
    // The Noto file serves a Linux without DejaVu, which had squares.
    candidate("Georgian, Armenian", 'ღ', "segoeui.ttf|sylfaen.ttf|ARIALUNI.TTF|Arial Unicode.ttf|DejaVuSans.ttf|NotoSansGeorgian-Regular.ttf|NotoSansGeorgian[wght].ttf|FreeSans.ttf"),
    candidate("Armenian", 'Ա', "segoeui.ttf|sylfaen.ttf|ARIALUNI.TTF|Arial Unicode.ttf|NotoSansArmenian-Regular.ttf|NotoSansArmenian[wght].ttf|DejaVuSans.ttf|FreeSans.ttf"),
    candidate("Arabic", 'ب', "segoeui.ttf|tahoma.ttf|micross.ttf|arial.ttf|GeezaPro.ttc|NotoSansArabic-Regular.ttf|NotoSansArabic[wght].ttf|DejaVuSans.ttf"),
    candidate("Hebrew", 'א', "segoeui.ttf|tahoma.ttf|arial.ttf|ArialHB.ttc|NotoSansHebrew-Regular.ttf|NotoSansHebrew[wght].ttf|DejaVuSans.ttf"),
    candidate("symbols, mathematical letters", '𝓐', "seguisym.ttf|cambria.ttc|STIXGeneral.otf|STIXTwoMath.otf|NotoSansMath-Regular.ttf|DejaVuSans.ttf"),
    // `░` is absent from Noto Sans Symbols, so that file was never opened
    // and `♱ ♰ ✞` stayed squares. Symbols 2 also lacks `░`, and Fedora
    // ships the symbols face as the variable file `NotoSansSymbols[wght].ttf`
    // rather than `NotoSansSymbols-Regular.ttf`. Box drawing stays on the
    // faces that have `░`: without DejaVu, Noto Sans Mono has all of
    // `░▒▓█╔═╗` (Arch's noto-fonts and Fedora's static package install
    // `NotoSansMono-Regular.ttf`, Fedora's default the variable file). The
    // crosses and the ballot marks (`✘`, which Symbols 2 has) are their own
    // probes.
    candidate("box drawing, dingbats", '░', "seguisym.ttf|Apple Symbols.ttf|DejaVuSans.ttf|NotoSansMono-Regular.ttf|NotoSansMono[wght].ttf"),
    candidate("crosses, dingbats", '♱', "seguisym.ttf|Apple Symbols.ttf|NotoSansSymbols-Regular.ttf|NotoSansSymbols[wght].ttf|DejaVuSans.ttf"),
    candidate("ballot marks", '✘', "seguisym.ttf|Apple Symbols.ttf|NotoSansSymbols2-Regular.ttf|NotoSansSymbols[wght].ttf|NotoSansSymbols-Regular.ttf|DejaVuSans.ttf"),
    // Noto Sans CJK's collection holds the faces JP, KR, SC, TC, HK, then
    // their Mono versions (checked with fc-query on Arch's noto-fonts-cjk,
    // the upstream file Debian and Fedora ship too). Every face has every
    // character: without an index each line would find face 0 again, the
    // Japanese one, drop it as already taken and never reach the next file.
    // Fedora ships the collection as the variable file `NotoSansCJK-VF.ttc`
    // only (google-noto-sans-cjk-vf-fonts, the same faces in the same order,
    // checked with fc-query on Fedora 45); the static file stays first where
    // both are installed.
    candidate("Japanese", 'あ', "meiryo.ttc#2|YuGothM.ttc#1|msgothic.ttc#1|meiryo.ttc|YuGothR.ttc|YuGothM.ttc|msgothic.ttc|ヒラギノ角ゴシック W3.ttc|NotoSansCJK-Regular.ttc#0|NotoSansCJK-VF.ttc#0|NotoSansCJKjp-Regular.otf"),
    candidate("Korean", '한', "malgun.ttf|gulim.ttc|AppleSDGothicNeo.ttc|NotoSansCJK-Regular.ttc#1|NotoSansCJK-VF.ttc#1|NotoSansCJKkr-Regular.otf"),
    candidate("Chinese (simplified)", '们', "msyh.ttc|simsun.ttc|simhei.ttf|PingFang.ttc|NotoSansCJK-Regular.ttc#2|NotoSansCJK-VF.ttc#2|NotoSansCJKsc-Regular.otf"),
    candidate("Chinese (traditional)", '們', "msjh.ttc|mingliub.ttc|PingFang.ttc|NotoSansCJK-Regular.ttc#3|NotoSansCJK-VF.ttc#3|NotoSansCJKtc-Regular.otf"),
    candidate("Devanagari and other Indic scripts", 'ॐ', "Nirmala.ttc|Nirmala.ttf|mangal.ttf|Kohinoor.ttc|NotoSansDevanagari-Regular.ttf|NotoSansDevanagari[wght].ttf"),
    // One file per script. Nirmala is a collection: the face that draws the
    // probe is the one kept, and a face already taken (Devanagari) is not
    // loaded twice. The Noto names are the Linux packages: the static
    // `…-Regular.ttf`, then the variable `…[wght].ttf`, the only one a default
    // Fedora installs (names from Fedora 45's package index; a script
    // without a `[wght]` name has no variable file there). Fedora's own
    // default fonts come last where it installs no Noto face for a script:
    // RIT Meera New (Malayalam), Jomolhari (Tibetan), Padauk (Myanmar).
    candidate("Kannada", 'ಠ', "Nirmala.ttc|Nirmala.ttf|NotoSansKannada-Regular.ttf|NotoSansKannada[wght].ttf"),
    candidate("Oriya", '୨', "Nirmala.ttc|Nirmala.ttf|NotoSansOriya-Regular.ttf|NotoSansOriya[wght].ttf"),
    candidate("Bengali", 'অ', "Nirmala.ttc|Nirmala.ttf|NotoSansBengali-Regular.ttf|NotoSansBengali[wght].ttf"),
    candidate("Gujarati", 'અ', "Nirmala.ttc|Nirmala.ttf|NotoSansGujarati-Regular.ttf|NotoSansGujarati[wght].ttf"),
    candidate("Gurmukhi", 'ਅ', "Nirmala.ttc|Nirmala.ttf|NotoSansGurmukhi-Regular.ttf|NotoSansGurmukhi[wght].ttf"),
    candidate("Malayalam", 'അ', "Nirmala.ttc|Nirmala.ttf|NotoSansMalayalam-Regular.ttf|NotoSansMalayalam[wght].ttf|RIT-MeeraNew.otf"),
    candidate("Telugu", 'అ', "Nirmala.ttc|Nirmala.ttf|NotoSansTelugu-Regular.ttf|NotoSansTelugu[wght].ttf"),
    candidate("Sinhala", 'අ', "Nirmala.ttc|Nirmala.ttf|NotoSansSinhala-Regular.ttf|NotoSansSinhala[wght].ttf"),
    candidate("Tamil", 'ஐ', "Nirmala.ttc|Nirmala.ttf|latha.ttf|NotoSansTamil-Regular.ttf|NotoSansTamil[wght].ttf"),
    candidate("Thai, Lao, Khmer", 'ก', "LeelawUI.ttf|leelawad.ttf|tahoma.ttf|Thonburi.ttc|NotoSansThai-Regular.ttf|NotoSansThai[wght].ttf"),
    // Leelawadee UI draws the three scripts on Windows, where these two
    // lines find it already taken. A Noto file draws one script: Lao and
    // Khmer were squares on Linux (Lao only without DejaVu, which has it).
    candidate("Lao", 'ກ', "LeelawUI.ttf|NotoSansLao-Regular.ttf|NotoSansLao[wght].ttf|DejaVuSans.ttf"),
    candidate("Khmer", 'ក', "LeelawUI.ttf|NotoSansKhmer-Regular.ttf|NotoSansKhmer[wght].ttf"),
    candidate("Ethiopic, N'Ko, Tifinagh, Vai", 'ጀ', "ebrima.ttf|nyala.ttf|NotoSansEthiopic-Regular.ttf|NotoSansEthiopic[wght].ttf"),
    // Ebrima draws Vai on Windows. The Ethiopic file above does not, so the
    // Linux Noto face is a separate candidate.
    candidate("Vai", 'ꕤ', "ebrima.ttf|NotoSansVai-Regular.ttf|FreeSans.ttf"),
    candidate("Cherokee, Canadian syllabics", 'ᗩ', "gadugi.ttf|euphemia.ttf|NotoSansCanadianAboriginal-Regular.ttf|NotoSansCanadianAboriginal[wght].ttf|DejaVuSans.ttf"),
    // Gadugi draws both on Windows; on Linux the syllabics file has no
    // Cherokee, which was squares there.
    candidate("Cherokee", 'Ꮤ', "gadugi.ttf|NotoSansCherokee-Regular.ttf|NotoSansCherokee[wght].ttf"),
    candidate("Tibetan", '༺', "himalaya.ttf|NotoSerifTibetan-Regular.ttf|NotoSerifTibetan[wght].ttf|Jomolhari-alpha3c-0605331.ttf"),
    candidate("Javanese", '꧁', "javatext.ttf|NotoSansJavanese-Regular.ttf|NotoSansJavanese[wght].ttf"),
    candidate("Yi", 'ꋬ', "msyi.ttf|NotoSansYi-Regular.ttf"),
    candidate("Mongolian", 'ᠠ', "monbaiti.ttf|NotoSansMongolian-Regular.ttf"),
    candidate("Myanmar", 'က', "mmrtext.ttf|NotoSansMyanmar-Regular.ttf|NotoSansMyanmar[wght].ttf|Padauk-Regular.ttf"),
    candidate("Thaana", 'ހ', "mvboli.ttf|NotoSansThaana-Regular.ttf|NotoSansThaana[wght].ttf"),
    candidate("runes, ogham, old scripts", 'ᚱ', "seguihis.ttf|NotoSansRunic-Regular.ttf|DejaVuSans.ttf"),
    candidate("rare Han characters", '𠀀', "simsunb.ttf|mingliub.ttc"),
    // Balinese, Batak, Lepcha, Tai Tham… (Windows 11 Sans Serif Collection).
    // The scripts below are not in that probe, so each has its own file.
    // On Linux the Legacy Viewer asks fontconfig for one face per missing
    // character (`LLWindowSDL::findFallbackFontForChar`, one `FcFontMatch`,
    // indra/llwindow/llwindowsdl.cpp), and LLFontFreetype loads it only once
    // every face it has fails (llfontfreetype.cpp). egui's font families
    // are fixed when installed, so there is no lookup at draw time here: the
    // faces are chosen once, off the UI thread, one file per script, and the
    // squares were files never named.
    candidate("other scripts", 'ᬅ', "SansSerifCollection.ttf|NotoSansBalinese-Regular.ttf|NotoSansBalinese[wght].ttf"),
    // Segoe UI Historic has the Egyptian hieroglyphs (Microsoft's list of
    // its scripts; not checked on a Windows file here).
    candidate("Egyptian hieroglyphs", '𓆩', "seguihis.ttf|NotoSansEgyptianHieroglyphs-Regular.ttf"),
    candidate("Tai Le", 'ᥫ', "taile.ttf|NotoSansTaiLe-Regular.ttf"),
    // No Windows file named for these three: Linux only (`NOT_ON_WINDOWS`).
    // Cham may be in Windows 11's Sans Serif Collection; unverified, so not
    // named.
    candidate("Linear A", '𐙚', "NotoSansLinearA-Regular.ttf"),
    candidate("Bamum", '𖤐', "NotoSansBamum-Regular.ttf|NotoSansBamum[wght].ttf"),
    candidate("Cham", 'ꨄ', "NotoSansCham-Regular.ttf|NotoSansCham[wght].ttf"),
    // recent emoji missing from egui's Noto Emoji, as monochrome outlines
    candidate("recent emoji", '🫠', "seguiemj.ttf|NotoEmoji-Regular.ttf|NotoEmoji[wght].ttf|NotoEmoji-VariableFont_wght.ttf"),
];

/// Probes of the candidates that name no Windows file: a complete Windows
/// install still has squares for them, so the "no square" tests leave them
/// out there.
#[cfg(test)]
pub const NOT_ON_WINDOWS: &[char] = &['𐙚', '𖤐', 'ꨄ'];

/// Should a complete install of this system draw `c` (a candidate's
/// probe)?
#[cfg(test)]
pub fn expected_here(c: char) -> bool {
    !(cfg!(windows) && NOT_ON_WINDOWS.contains(&c))
}

/// A face of an installed font, mapped and checked: ready for egui.
pub struct SystemFace {
    /// Name in egui's `FontDefinitions`.
    pub key: String,
    /// The whole file, memory-mapped for the life of the process.
    pub data: &'static [u8],
    /// Face in the file (collections).
    pub index: u32,
    face: ttf_parser::Face<'static>,
}

impl SystemFace {
    /// Does this face draw `c`?
    #[cfg(test)]
    pub fn has(&self, c: char) -> bool {
        self.face.glyph_index(c).is_some()
    }

    /// The face for egui, its glyphs moved onto the baseline of the primary
    /// font (`primary_shift`: the primary's own `y_offset_factor`).
    pub fn font_data(&self, primary: Option<RowMetrics>, primary_shift: f32) -> egui::FontData {
        let mut data = egui::FontData::from_static(self.data);
        data.index = self.index;
        if let (Some(primary), Some(own)) = (primary, RowMetrics::of(&self.face)) {
            data.tweak.y_offset_factor = primary_shift + baseline_shift(primary, own);
        }
        // A variable face draws its default weight unless told otherwise,
        // and Noto Sans CJK's variable collection defaults to Thin. A text's
        // own weight (`semibold_format`) comes after this one and wins.
        if let Some(regular) = regular_weight(&self.face) {
            data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", regular)]);
        }
        data
    }
}

/// The `wght` a variable face is set to so that it draws its Regular: `None`
/// for a static face and for one whose default weight is already that.
pub(super) fn regular_weight(face: &ttf_parser::Face<'_>) -> Option<f32> {
    let wght = ttf_parser::Tag::from_bytes(b"wght");
    let axis = face.variation_axes().into_iter().find(|axis| axis.tag == wght)?;
    regular_in(axis.min_value, axis.def_value, axis.max_value)
}

/// Regular (400), or the end of the axis nearest to it, when the axis
/// `min..=max` does not already default to it.
fn regular_in(min: f32, default: f32, max: f32) -> Option<f32> {
    if min.is_nan() || max.is_nan() || min > max {
        return None;
    }
    let regular = 400.0_f32.clamp(min, max);
    ((regular - default).abs() >= 1.0).then_some(regular)
}

/// Vertical metrics of a face, in em: what egui builds a text row from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowMetrics {
    /// Top of the row to the baseline.
    pub ascent: f32,
    /// Ascent + descent + line gap.
    pub height: f32,
}

impl RowMetrics {
    pub fn of(face: &ttf_parser::Face<'_>) -> Option<RowMetrics> {
        let em = f32::from(face.units_per_em());
        let (ascent, descent, gap) = (f32::from(face.ascender()), f32::from(face.descender()), f32::from(face.line_gap()));
        let height = (ascent - descent + gap) / em;
        (em > 0.0 && height > 0.0).then_some(RowMetrics {
            ascent: ascent / em,
            height,
        })
    }
}

/// How far down (fraction of the font size) the glyphs of a fallback face
/// must move to sit on the primary font's baseline. egui centers the row of
/// a fallback face on the primary's row (epaint text_layout:
/// `face ascent + 0.5 * (row height - face row height)`), which is right only
/// for faces with the same proportions: Yu Gothic's tall row put Japanese a
/// quarter of the size above the Latin text around it.
pub fn baseline_shift(primary: RowMetrics, face: RowMetrics) -> f32 {
    let centered = face.ascent + 0.5 * (primary.height - face.height);
    (primary.ascent - centered).clamp(-0.5, 0.5)
}

static FACES: OnceLock<Vec<SystemFace>> = OnceLock::new();

/// Look for the fallback fonts on a background thread (once). Call it early:
/// the scan is usually over before the first frame.
pub fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("aurora-fonts".into()).spawn(|| {
            FACES.get_or_init(scan);
        });
        if let Err(e) = spawned {
            log::warn!("system fallback fonts: no thread ({e}), characters outside the embedded fonts stay squares");
            FACES.get_or_init(Vec::new);
        }
    });
}

/// The fallback faces, in order, once the scan is over (never blocks).
pub fn ready() -> Option<&'static [SystemFace]> {
    FACES.get().map(Vec::as_slice)
}

/// The fallback faces, waiting for the scan if it is still running: for the
/// recovery window and the tests, never for the viewer's frame.
pub fn wait() -> &'static [SystemFace] {
    start();
    FACES.get_or_init(scan)
}

/// `AURORA_FONT_FALLBACK=0`: embedded fonts only (comparisons, diagnostics).
pub(super) fn enabled() -> bool {
    std::env::var("AURORA_FONT_FALLBACK").map_or(true, |v| v.trim() != "0")
}

fn scan() -> Vec<SystemFace> {
    if !enabled() {
        log::info!("system fallback fonts: off (AURORA_FONT_FALLBACK=0)");
        return Vec::new();
    }
    let start = std::time::Instant::now();
    let mut dirs = super::font_dirs();
    let extra = super::extra_font_dirs(&dirs);
    dirs.extend(extra);
    let files = index_files(&dirs);
    let mut maps: HashMap<&'static str, memmap2::Mmap> = HashMap::new();
    let chosen = select(CANDIDATES, |spec, probe| {
        let (file, face) = face_spec(spec);
        if !maps.contains_key(file) {
            maps.insert(file, map_file(files.get(&file.to_lowercase())?)?);
        }
        face_with(maps.get(file)?, probe, face)
    });
    let mut faces = Vec::with_capacity(chosen.len());
    let mut kept: HashMap<&'static str, &'static [u8]> = HashMap::new();
    for (file, index, script) in chosen {
        let data = match kept.get(file) {
            Some(data) => *data,
            None => {
                let Some(map) = maps.remove(file) else { continue };
                // The mapping lives as long as the process: egui keeps the
                // font for good, and a leaked mapping is what makes the
                // slice 'static without copying the file.
                let map: &'static memmap2::Mmap = Box::leak(Box::new(map));
                kept.insert(file, &map[..]);
                &map[..]
            }
        };
        let Ok(face) = ttf_parser::Face::parse(data, index) else {
            continue;
        };
        log::debug!("system fallback font for {script}: {file}, face {index}");
        faces.push(SystemFace {
            key: format!("system:{}#{index}", file.to_lowercase()),
            data,
            index,
            face,
        });
    }
    let mapped: usize = kept.values().map(|d| d.len()).sum();
    log::info!(
        "system fallback fonts: {} faces ({:.1} MB mapped) in {:.1} ms: {}",
        faces.len(),
        mapped as f64 / 1_048_576.0,
        start.elapsed().as_secs_f64() * 1000.0,
        faces
            .iter()
            .map(|f| f.key.trim_start_matches("system:"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    faces
}

/// The faces to install, in fallback order: for each candidate, its first
/// file where `probe(file, character)` finds a face; a face already taken by
/// an earlier candidate is not repeated. Returns (file, face index, script).
fn select(candidates: &[Candidate], mut probe: impl FnMut(&'static str, char) -> Option<u32>) -> Vec<(&'static str, u32, &'static str)> {
    let mut out: Vec<(&'static str, u32, &'static str)> = Vec::new();
    for c in candidates {
        let Some((file, index)) = c.files().find_map(|f| probe(f, c.probe).map(|i| (face_spec(f).0, i))) else {
            // Once per scan, not per drawn glyph: egui does not report the
            // character it replaced with a square. Only a line none of whose
            // files is installed with the probe logs this (a file can be
            // installed and lack it); a face another script already took is
            // found here and skipped below.
            log::debug!(
                "system fallback font for {} ({}): no installed file of {} draws it",
                c.script,
                c.probe,
                c.files
            );
            continue;
        };
        if !out.iter().any(|(f, i, _)| f.eq_ignore_ascii_case(file) && *i == index) {
            out.push((file, index, c.script));
        }
    }
    out
}

/// Font files of the directories (and their subdirectories), by lowercase
/// file name; the first directory wins.
fn index_files(dirs: &[PathBuf]) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let mut stack: Vec<PathBuf> = dirs.iter().rev().cloned().collect();
    let mut visited = 0;
    let mut seen = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        if !super::first_visit(&mut seen, &dir) {
            continue;
        }
        // only directories that exist count: most XDG data directories have no fonts
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        visited += 1;
        if visited > 512 {
            break;
        }
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            // a linked directory too: NixOS profiles are trees of links
            if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
                stack.push(path);
                continue;
            }
            let ext = path.extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase);
            if !matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc")) {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                out.entry(name.to_lowercase()).or_insert(path);
            }
        }
    }
    out
}

pub(super) fn map_file(path: &Path) -> Option<memmap2::Mmap> {
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: the font file is opened read-only and never written by the
    // viewer. Windows refuses to truncate or delete a mapped file; elsewhere
    // system fonts are replaced by renaming, which leaves this mapping whole.
    unsafe { memmap2::Mmap::map(&file) }
        .inspect_err(|e| log::warn!("system fallback font {}: {e}", path.display()))
        .ok()
}

/// The first face of a font file (a collection has several) that has an
/// outline for `c`, or face `only` if it has one.
///
/// This is also what keeps a damaged file away from egui, which panics on a
/// face it cannot open: ttf-parser wants the same header and table directory
/// as egui's parser, and the `head`, `hhea` and `maxp` tables on top.
fn face_with(data: &[u8], c: char, only: Option<u32>) -> Option<u32> {
    let faces = ttf_parser::fonts_in_collection(data).unwrap_or(1).min(64);
    let usable = |i: u32| ttf_parser::Face::parse(data, i).is_ok_and(|face| draws(&face, c));
    match only {
        Some(i) => (i < faces && usable(i)).then_some(i),
        None => (0..faces).find(|&i| usable(i)),
    }
}

/// A glyph with an outline: egui draws outlines only, so a face that has
/// just a bitmap or a color layer for `c` would show nothing.
pub(super) fn draws(face: &ttf_parser::Face<'_>, c: char) -> bool {
    struct Sink;
    impl ttf_parser::OutlineBuilder for Sink {
        fn move_to(&mut self, _: f32, _: f32) {}
        fn line_to(&mut self, _: f32, _: f32) {}
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn close(&mut self) {}
    }
    face.glyph_index(c)
        .is_some_and(|glyph| face.outline_glyph(glyph, &mut Sink).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(probe: char, files: &'static str) -> Candidate {
        super::candidate("test", probe, files)
    }

    #[test]
    fn first_usable_file_of_each_candidate_in_order() {
        let list = [
            candidate('a', "missing.ttf|one.ttf|two.ttf"),
            candidate('b', "two.ttf"),
            candidate('c', "nowhere.ttf"),
        ];
        let chosen = select(&list, |file, _| matches!(file, "one.ttf" | "two.ttf").then_some(0));
        assert_eq!(
            chosen.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
            [("one.ttf", 0), ("two.ttf", 0)]
        );
    }

    #[test]
    fn a_face_serves_several_candidates_once() {
        // one file for two scripts; a collection whose second face has the
        // other character is a different face and is kept
        let list = [
            candidate('a', "Shared.ttf"),
            candidate('b', "shared.ttf"),
            candidate('c', "collection.ttc"),
            candidate('m', "collection.ttc"),
        ];
        let chosen = select(&list, |file, c| match (file.to_lowercase().as_str(), c) {
            ("shared.ttf", _) => Some(0),
            ("collection.ttc", 'c') => Some(0),
            ("collection.ttc", 'm') => Some(1),
            _ => None,
        });
        assert_eq!(
            chosen.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(),
            [("Shared.ttf", 0), ("collection.ttc", 0), ("collection.ttc", 1)]
        );
    }

    #[test]
    fn a_file_without_the_probe_is_skipped() {
        let list = [candidate('ღ', "latin-only.ttf|georgian.ttf")];
        let chosen = select(&list, |file, _| (file == "georgian.ttf").then_some(0));
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].0, "georgian.ttf");
    }

    #[test]
    fn linux_noto_files_cover_the_scripts_the_old_list_missed() {
        let has = |script: &str, file: &str| {
            CANDIDATES
                .iter()
                .any(|c| c.script == script && c.files().any(|name| face_spec(name).0.eq_ignore_ascii_case(file)))
        };
        assert!(has("Kannada", "NotoSansKannada-Regular.ttf"));
        assert!(has("Oriya", "NotoSansOriya-Regular.ttf"));
        assert!(has("Bengali", "NotoSansBengali-Regular.ttf"));
        assert!(has("Gujarati", "NotoSansGujarati-Regular.ttf"));
        assert!(has("Gurmukhi", "NotoSansGurmukhi-Regular.ttf"));
        assert!(has("Malayalam", "NotoSansMalayalam-Regular.ttf"));
        assert!(has("Telugu", "NotoSansTelugu-Regular.ttf"));
        assert!(has("Sinhala", "NotoSansSinhala-Regular.ttf"));
        assert!(has("Armenian", "NotoSansArmenian-Regular.ttf"));
        assert!(has("Georgian, Armenian", "NotoSansGeorgian-Regular.ttf"));
        assert!(has("crosses, dingbats", "NotoSansSymbols-Regular.ttf"));
        assert!(has("crosses, dingbats", "NotoSansSymbols[wght].ttf"));
        assert!(has("ballot marks", "NotoSansSymbols2-Regular.ttf"));
        assert!(has("ballot marks", "NotoSansSymbols[wght].ttf"));
        // Box drawing without DejaVu (Fedora): Symbols 2 has no `░`.
        assert!(has("box drawing, dingbats", "NotoSansMono-Regular.ttf"));
        assert!(has("box drawing, dingbats", "NotoSansMono[wght].ttf"));
        assert!(!has("box drawing, dingbats", "NotoSansSymbols2-Regular.ttf"));
        assert!(has("Chinese (traditional)", "NotoSansCJK-Regular.ttc"));
        // Fedora ships the collection as a variable file only.
        assert!(has("Chinese (traditional)", "NotoSansCJK-VF.ttc"));
        assert!(has("Vai", "NotoSansVai-Regular.ttf"));
        assert!(has("Egyptian hieroglyphs", "NotoSansEgyptianHieroglyphs-Regular.ttf"));
        assert!(has("Tai Le", "NotoSansTaiLe-Regular.ttf"));
        assert!(has("Linear A", "NotoSansLinearA-Regular.ttf"));
        assert!(has("Bamum", "NotoSansBamum-Regular.ttf"));
        assert!(has("Cham", "NotoSansCham-Regular.ttf"));
        // Scripts whose line named the font of another script only: the
        // Canadian syllabics file for Cherokee, the Thai one for Lao and Khmer.
        assert!(has("Cherokee", "NotoSansCherokee-Regular.ttf"));
        assert!(has("Khmer", "NotoSansKhmer-Regular.ttf"));
        assert!(has("Lao", "NotoSansLao-Regular.ttf"));
        // Fedora's own default fonts for these scripts, and FreeSans for Vai.
        assert!(has("Malayalam", "RIT-MeeraNew.otf"));
        assert!(has("Tibetan", "Jomolhari-alpha3c-0605331.ttf"));
        assert!(has("Myanmar", "Padauk-Regular.ttf"));
        assert!(has("Vai", "FreeSans.ttf"));
        // ttf-dejavu ships this file name; it was already the Latin fallback.
        assert!(has("Georgian, Armenian", "DejaVuSans.ttf"));
    }

    /// Fedora installs these Noto faces as variable files by default
    /// (`google-noto-sans-…-vf-fonts`; names from its package index, Fedora
    /// 45). Each follows its static file, which stays first where both are
    /// installed.
    #[test]
    fn fedora_variable_noto_files_follow_their_static_ones() {
        const FACES: &[&str] = &[
            "NotoSansGeorgian",
            "NotoSansArmenian",
            "NotoSansArabic",
            "NotoSansHebrew",
            "NotoSansDevanagari",
            "NotoSansKannada",
            "NotoSansOriya",
            "NotoSansBengali",
            "NotoSansGujarati",
            "NotoSansGurmukhi",
            "NotoSansMalayalam",
            "NotoSansTelugu",
            "NotoSansSinhala",
            "NotoSansTamil",
            "NotoSansThai",
            "NotoSansEthiopic",
            "NotoSansCanadianAboriginal",
            "NotoSansCherokee",
            "NotoSansKhmer",
            "NotoSansLao",
            "NotoSerifTibetan",
            "NotoSansJavanese",
            "NotoSansMyanmar",
            "NotoSansThaana",
            "NotoSansBalinese",
            "NotoSansBamum",
            "NotoSansCham",
        ];
        for face in FACES {
            let (fixed, variable) = (format!("{face}-Regular.ttf"), format!("{face}[wght].ttf"));
            let mut lines = CANDIDATES.iter().filter(|c| c.files().any(|f| f == fixed)).peekable();
            assert!(lines.peek().is_some(), "{fixed} is in no line");
            for line in lines {
                let files: Vec<_> = line.files().collect();
                let at = files.iter().position(|f| *f == fixed).expect("static file");
                assert_eq!(files.get(at + 1), Some(&variable.as_str()), "{}: {}", line.script, line.files);
            }
        }
        // Fedora's name for the variable Noto Emoji
        let emoji = CANDIDATES.iter().find(|c| c.script == "recent emoji").expect("emoji line");
        assert!(emoji.files().any(|f| f == "NotoEmoji-VariableFont_wght.ttf"), "{}", emoji.files);
    }

    /// DejaVu keeps its place before Noto Sans Georgian (it draws other
    /// scripts for the lines below), and Armenian asks for Segoe UI first,
    /// the face Georgian already took on Windows.
    #[test]
    fn georgian_and_armenian_keep_the_faces_they_had() {
        let files = |script: &str| {
            CANDIDATES
                .iter()
                .find(|c| c.script == script)
                .expect("line")
                .files()
                .collect::<Vec<_>>()
        };
        let georgian = files("Georgian, Armenian");
        let at = |name: &str| georgian.iter().position(|f| *f == name).expect(name);
        assert!(at("DejaVuSans.ttf") < at("NotoSansGeorgian-Regular.ttf"));
        assert_eq!(files("Armenian")[0], "segoeui.ttf");
    }

    /// The CJK scripts' faces of Noto Sans CJK's collection, as each line
    /// asks for them.
    const CJK_FACES: [(&str, u32, &str); 4] = [
        ("Japanese", 0, "JP"),
        ("Korean", 1, "KR"),
        ("Chinese (simplified)", 2, "SC"),
        ("Chinese (traditional)", 3, "TC"),
    ];

    /// Every face of the collection draws every probe: each line must ask
    /// for its own face, or it finds the Japanese face again, drops it as
    /// taken and never tries its region's .otf.
    #[test]
    fn each_cjk_line_takes_its_own_face_of_the_collection() {
        for (script, index, _) in CJK_FACES {
            let line = CANDIDATES.iter().find(|c| c.script == script).expect("CJK line");
            let wanted = format!("NotoSansCJK-Regular.ttc#{index}");
            assert!(line.files().any(|f| f == wanted), "{script}: {}", line.files);
            assert_eq!(face_spec(&wanted), ("NotoSansCJK-Regular.ttc", Some(index)));
        }
        // only the collection installed, ten faces that all draw everything
        let chosen = select(CANDIDATES, |spec, _| match face_spec(spec) {
            ("NotoSansCJK-Regular.ttc", Some(i)) => (i < 10).then_some(i),
            ("NotoSansCJK-Regular.ttc", None) => Some(0),
            _ => None,
        });
        assert_eq!(
            chosen.iter().map(|c| (c.0, c.1, c.2)).collect::<Vec<_>>(),
            CJK_FACES.map(|(script, i, _)| ("NotoSansCJK-Regular.ttc", i, script))
        );
        // the traditional Chinese .otf installed too: the collection's
        // own TC face still comes first, and nothing is dropped
        let chosen = select(CANDIDATES, |spec, _| match face_spec(spec) {
            ("NotoSansCJK-Regular.ttc", Some(i)) => (i < 10).then_some(i),
            ("NotoSansCJKtc-Regular.otf", None) => Some(0),
            _ => None,
        });
        let tc = chosen
            .iter()
            .find(|c| c.2 == "Chinese (traditional)")
            .expect("traditional Chinese face");
        assert_eq!((tc.0, tc.1), ("NotoSansCJK-Regular.ttc", 3));
        // only the variable collection installed (Fedora): the same faces
        let variable = |spec: &str| match face_spec(spec) {
            ("NotoSansCJK-VF.ttc", Some(i)) => (i < 10).then_some(i),
            ("NotoSansCJK-VF.ttc", None) => Some(0),
            _ => None,
        };
        let chosen = select(CANDIDATES, |spec, _| variable(spec));
        assert_eq!(
            chosen.iter().map(|c| (c.0, c.1, c.2)).collect::<Vec<_>>(),
            CJK_FACES.map(|(script, i, _)| ("NotoSansCJK-VF.ttc", i, script))
        );
        // both collections installed: the static one, as before
        let chosen = select(CANDIDATES, |spec, _| match face_spec(spec) {
            ("NotoSansCJK-Regular.ttc", Some(i)) => (i < 10).then_some(i),
            _ => variable(spec),
        });
        assert_eq!(
            chosen.iter().map(|c| (c.0, c.1, c.2)).collect::<Vec<_>>(),
            CJK_FACES.map(|(script, i, _)| ("NotoSansCJK-Regular.ttc", i, script))
        );
        // without the collection, each region's .otf
        let chosen = select(CANDIDATES, |spec, _| {
            (spec.starts_with("NotoSansCJK") && spec.ends_with(".otf")).then_some(0)
        });
        assert_eq!(
            chosen.iter().map(|c| c.0).collect::<Vec<_>>(),
            [
                "NotoSansCJKjp-Regular.otf",
                "NotoSansCJKkr-Regular.otf",
                "NotoSansCJKsc-Regular.otf",
                "NotoSansCJKtc-Regular.otf"
            ]
        );
    }

    /// Check the face order and the weight actually drawn. The Regular
    /// name can be a symlink to the variable collection, which defaults
    /// to Thin, so the face itself tells us whether it has a weight axis.
    #[test]
    fn installed_cjk_collection_has_the_faces_the_lines_ask_for() {
        let mut dirs = super::super::font_dirs();
        let extra = super::super::extra_font_dirs(&dirs);
        dirs.extend(extra);
        let files = index_files(&dirs);
        for file in ["NotoSansCJK-Regular.ttc", "NotoSansCJK-VF.ttc"] {
            let Some(map) = files.get(&file.to_lowercase()).and_then(|path| map_file(path)) else {
                eprintln!("{file} not installed: not checked");
                continue;
            };
            for (script, index, region) in CJK_FACES {
                let face = ttf_parser::Face::parse(&map, index).expect("face of the collection");
                let family = face
                    .names()
                    .into_iter()
                    .filter(|name| name.name_id == ttf_parser::name_id::FAMILY)
                    .find_map(|name| name.to_string())
                    .expect("family name");
                assert!(family.ends_with(region), "{file}, {script}: face {index} is {family}");
                let weight = regular_weight(&face);
                let wght = ttf_parser::Tag::from_bytes(b"wght");
                match face.variation_axes().into_iter().find(|axis| axis.tag == wght) {
                    Some(axis) => assert_eq!(weight.unwrap_or(axis.def_value), 400.0, "{file}, {script}"),
                    None => assert_eq!(weight, None, "{file}, {script}"),
                }
            }
        }
    }

    /// A variable face is drawn at its Regular whatever its default weight;
    /// a face already there, or without the axis, is left alone.
    #[test]
    fn a_variable_face_is_set_to_its_regular_weight() {
        // Noto Sans CJK's variable collection: Thin by default
        assert_eq!(regular_in(100.0, 100.0, 900.0), Some(400.0));
        assert_eq!(regular_in(200.0, 250.0, 900.0), Some(400.0));
        // Regular by default (Noto Sans Mono, Noto Sans Symbols)
        assert_eq!(regular_in(100.0, 400.0, 900.0), None);
        // no Regular in the axis: its nearest end, when that is not the default
        assert_eq!(regular_in(500.0, 700.0, 900.0), Some(500.0));
        assert_eq!(regular_in(500.0, 500.0, 900.0), None);
        // a broken axis is left alone
        assert_eq!(regular_in(900.0, 400.0, 100.0), None);
        assert_eq!(regular_in(f32::NAN, 100.0, 900.0), None);
    }

    #[test]
    fn faces_left_out_on_windows_are_probes_of_the_list() {
        for c in NOT_ON_WINDOWS {
            assert!(CANDIDATES.iter().any(|candidate| candidate.probe == *c), "{c}");
        }
        assert_eq!(expected_here('𐙚'), !cfg!(windows));
        assert!(expected_here('ღ'));
    }

    #[test]
    fn candidates_are_well_formed() {
        for c in CANDIDATES {
            assert!(c.files().all(|f| !f.is_empty() && f.contains('.')), "{}", c.script);
            // every probe is a character the embedded fonts cannot draw:
            // otherwise the candidate would never be asked for it
            assert!(
                !super::super::embedded_has(c.probe),
                "{} is already embedded ({})",
                c.probe,
                c.script
            );
        }
    }

    #[test]
    fn embedded_font_draws_its_probe_and_no_other_script() {
        let noto = include_bytes!("../../../assets/fonts/NotoSans-Regular.ttf");
        assert_eq!(face_with(noto, 'A', None), Some(0));
        assert_eq!(face_with(noto, 'Я', None), Some(0));
        assert_eq!(face_with(noto, 'ღ', None), None);
        assert_eq!(face_with(noto, '中', None), None);
        assert_eq!(face_with(b"not a font", 'A', None), None);
        assert_eq!(face_with(noto, 'A', Some(0)), Some(0));
        // a single font has no second face
        assert_eq!(face_with(noto, 'A', Some(1)), None);
    }

    #[test]
    fn a_face_suffix_asks_for_that_face_of_the_collection() {
        assert_eq!(face_spec("meiryo.ttc#2"), ("meiryo.ttc", Some(2)));
        assert_eq!(face_spec("YuGothM.ttc"), ("YuGothM.ttc", None));
        assert_eq!(face_spec("odd#name.ttf"), ("odd#name.ttf", None));
        // the face asked for is the one kept, under the file's own name
        let list = [candidate('あ', "ui.ttc#1|ui.ttc")];
        let chosen = select(&list, |spec, _| match face_spec(spec) {
            ("ui.ttc", Some(1)) => Some(1),
            ("ui.ttc", None) => Some(0),
            _ => None,
        });
        assert_eq!(chosen.iter().map(|c| (c.0, c.1)).collect::<Vec<_>>(), [("ui.ttc", 1)]);
    }

    #[test]
    fn files_are_indexed_by_lowercase_name_first_directory_first() {
        let root = std::env::temp_dir().join(format!("aurora-font-index-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b").join("nested"));
        std::fs::create_dir_all(&a).expect("temp dir");
        std::fs::create_dir_all(&b).expect("temp dir");
        for path in [a.join("Demo.TTF"), b.join("demo.ttf"), b.join("Other.otf"), b.join("notes.txt")] {
            std::fs::write(path, b"x").expect("temp file");
        }
        let files = index_files(&[a.clone(), root.join("b"), root.join("absent")]);
        assert_eq!(files.get("demo.ttf"), Some(&a.join("Demo.TTF")));
        assert_eq!(files.get("other.otf"), Some(&b.join("Other.otf")));
        assert_eq!(files.len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn linked_directories_are_indexed() {
        let root = std::env::temp_dir().join(format!("aurora-font-links-{}", std::process::id()));
        let (store, profile) = (root.join("store").join("noto"), root.join("profile"));
        std::fs::create_dir_all(&store).expect("temp dir");
        std::fs::create_dir_all(&profile).expect("temp dir");
        std::fs::write(store.join("NotoSansThai-Regular.ttf"), b"x").expect("temp file");
        std::os::unix::fs::symlink(&store, profile.join("noto")).expect("link");
        // a link back up the tree is skipped: the file keeps its short
        // path whichever entry the system lists first
        std::os::unix::fs::symlink(&profile, profile.join("noto-loop")).expect("link");
        let files = index_files(std::slice::from_ref(&profile));
        assert_eq!(
            files.get("notosansthai-regular.ttf"),
            Some(&profile.join("noto").join("NotoSansThai-Regular.ttf"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
