// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llrender/llgl.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Which GPU the renderer opens (#894). wgpu's `request_adapter` with
//! `PowerPreference::HighPerformance` already puts a discrete GPU first, but
//! only among the adapters Vulkan shows and that can present to the window,
//! and it says nothing of the others. Here every adapter is listed in the
//! log with its type, memory and whether it can present, then tried in an
//! order of our own: the user's choice (`AURORA_GPU`, Preferences ›
//! Graphics), then discrete before integrated before the rest, the larger
//! video memory first. An adapter that fails to open hands over to the next
//! instead of ending the session.
//!
//! On hybrid PCs NVIDIA's implicit `VK_LAYER_NV_optimus` layer can hide the
//! discrete GPU from Vulkan altogether, following the NVIDIA Control
//! Panel's "Preferred graphics processor" for the program; Windows ›
//! Graphics settings do not reach it. When only an integrated GPU is seen,
//! the log says so (`hint`). The Legacy Viewer, on OpenGL, exports
//! `NvOptimusEnablement` / `AmdPowerXpressRequestHighPerformance` (llgl.cpp);
//! the viewer exports them too (aurora-viewer's main.rs), for the drivers
//! that read them.

/// The kind of an adapter, in the order the automatic choice prefers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Discrete,
    Integrated,
    Other,
    Virtual,
    Cpu,
}

impl Kind {
    pub fn from_wgpu(t: wgpu::DeviceType) -> Kind {
        match t {
            wgpu::DeviceType::DiscreteGpu => Kind::Discrete,
            wgpu::DeviceType::IntegratedGpu => Kind::Integrated,
            wgpu::DeviceType::Other => Kind::Other,
            wgpu::DeviceType::VirtualGpu => Kind::Virtual,
            wgpu::DeviceType::Cpu => Kind::Cpu,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Discrete => "discrete",
            Kind::Integrated => "integrated",
            Kind::Other => "other",
            Kind::Virtual => "virtual",
            Kind::Cpu => "software",
        }
    }
}

/// One adapter Vulkan shows.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub name: String,
    pub kind: Kind,
    /// Device-local memory (MB), when it could be read.
    pub vram_mb: Option<u64>,
    /// It can present to the viewer's window.
    pub surface: bool,
}

/// The adapter asked for: none (automatic), its number in the log's list,
/// or a part of its name (any case).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    Auto,
    Index(usize),
    Name(String),
}

impl Wanted {
    /// `AURORA_GPU` or the setting: empty or `auto` for the automatic choice.
    pub fn parse(value: &str) -> Wanted {
        let v = value.trim();
        if v.is_empty() || v.eq_ignore_ascii_case("auto") {
            Wanted::Auto
        } else if let Ok(i) = v.parse::<usize>() {
            Wanted::Index(i)
        } else {
            Wanted::Name(v.to_lowercase())
        }
    }

    /// The adapter asked for. A name can match several adapters (the same
    /// card shown by two Vulkan drivers, or twice by one): the first that
    /// can present wins, so a duplicate that cannot does not hide it (#2025).
    fn find(&self, candidates: &[Candidate]) -> Option<usize> {
        match self {
            Wanted::Auto => None,
            Wanted::Index(i) => (*i < candidates.len()).then_some(*i),
            Wanted::Name(n) => {
                // Preferences saves the whole name: when one adapter has it
                // exactly, a longer name that contains it ("… RX 5700 XT")
                // must not take its place
                let exact = |c: &Candidate| c.name.to_lowercase() == *n;
                let part = |c: &Candidate| c.name.to_lowercase().contains(n.as_str());
                let strict = candidates.iter().any(exact);
                let matches = |c: &Candidate| if strict { exact(c) } else { part(c) };
                candidates
                    .iter()
                    .position(|c| matches(c) && c.surface)
                    .or_else(|| candidates.iter().position(matches))
            }
        }
    }
}

/// Why the first adapter of a plan comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The one asked for.
    Wanted,
    /// One was asked for, but no adapter matches it: automatic.
    WantedNotFound,
    /// The adapter asked for is there but cannot present to the window:
    /// automatic.
    WantedCannotPresent,
    Automatic,
}

impl Reason {
    /// The startup warning for a choice that could not be followed, with
    /// the value asked for; `None` when there is nothing to warn about.
    pub fn warning(self, asked: &str) -> Option<String> {
        match self {
            Reason::WantedNotFound => Some(format!("GPU: \"{asked}\" asked for, no adapter matches it: automatic choice")),
            Reason::WantedCannotPresent => Some(format!(
                "GPU: \"{asked}\" asked for, found but it cannot present to the window: automatic choice"
            )),
            Reason::Wanted | Reason::Automatic => None,
        }
    }
}

/// The adapters to try, in order (indices into the candidates), and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub order: Vec<usize>,
    pub reason: Reason,
}

/// The order to try the adapters in. Those that cannot present to the
/// window are left out: wgpu could not draw to it with them.
pub fn plan(candidates: &[Candidate], wanted: &Wanted) -> Plan {
    let mut auto: Vec<usize> = (0..candidates.len()).filter(|&i| candidates[i].surface).collect();
    // stable: the loader's order breaks the remaining ties
    auto.sort_by_key(|&i| (candidates[i].kind, std::cmp::Reverse(candidates[i].vram_mb.unwrap_or(0))));
    let reason = match (wanted, wanted.find(candidates)) {
        (Wanted::Auto, _) => Reason::Automatic,
        (_, Some(i)) if candidates[i].surface => {
            auto.retain(|&j| j != i);
            auto.insert(0, i);
            Reason::Wanted
        }
        (_, Some(_)) => Reason::WantedCannotPresent,
        (_, None) => Reason::WantedNotFound,
    };
    Plan { order: auto, reason }
}

/// Why the automatic choice may not be what the user expects. The log
/// says it at startup, and Preferences › Graphics › Graphics card shows it,
/// since a tester on a hybrid PC could not tell why the integrated GPU drew
/// the viewer (#894).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// Only an integrated GPU is visible to Vulkan.
    NoDiscrete,
    /// A discrete GPU is visible but cannot present to the window.
    DiscreteCannotPresent,
}

impl Notice {
    pub fn log_line(self) -> &'static str {
        match self {
            Notice::NoDiscrete => {
                "no discrete GPU visible to Vulkan: on a hybrid PC the NVIDIA Control Panel's \
                 \"Preferred graphics processor\" for aurora-viewer.exe (VK_LAYER_NV_optimus) can hide it, \
                 and a driver left in that state until the PC restarts; \
                 Windows › Graphics settings do not apply to Vulkan"
            }
            Notice::DiscreteCannotPresent => {
                "the discrete GPU cannot present to the viewer's window (is the monitor plugged into the motherboard?)"
            }
        }
    }
}

/// The notice for these adapters, if any: no discrete GPU shown, or one
/// that cannot present. "No discrete GPU" only where NVIDIA's Optimus layer
/// is installed (`optimus`, asked only then): it is what can hide the
/// card, and the notice's advice (the NVIDIA Control Panel) is for it. On
/// every PC with only an integrated GPU, and off Windows, it named a card
/// and a setting the PC does not have, in Preferences and in each crash
/// report's GPU notice row.
pub fn hint(candidates: &[Candidate], optimus: impl FnOnce() -> bool) -> Option<Notice> {
    let discrete = candidates.iter().filter(|c| c.kind == Kind::Discrete);
    if discrete.clone().count() == 0 {
        (candidates.iter().any(|c| c.kind == Kind::Integrated) && optimus()).then_some(Notice::NoDiscrete)
    } else if discrete.clone().all(|c| !c.surface) {
        Some(Notice::DiscreteCannotPresent)
    } else {
        None
    }
}

/// NVIDIA's Optimus layer, which can hide the NVIDIA card of a hybrid PC
/// from Vulkan (`hint`).
pub const OPTIMUS_LAYER: &str = "VK_LAYER_NV_optimus";

/// Which Vulkan driver showed the card the start's message names (#6148).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// A driver of its own: the card maker's, or Mesa's on Linux.
    Own,
    /// Microsoft's Dozen (Vulkan on Direct3D 12), while Vulkan also lists
    /// another GPU driver: `AURORA_VULKAN_DRIVERS=keep`, or the loader's
    /// driver variables set by the user, let Dozen in beside it, and
    /// `AURORA_GPU` can pick it. That driver failed too, but the PC has one:
    /// the box must not say it has none.
    Dozen,
    /// Dozen, and no other GPU driver listed: at this start Vulkan reached
    /// the card through no driver of its maker. Not proof that the PC has
    /// none: the loader's driver variables, set by the user, can hide it.
    DozenOnly,
}

/// The card the start's message names when no card opened (#6148): the
/// first in the order tried whose error is one of Aurora's reasons (`Lack`),
/// the one the user most likely wants, with that reason and the driver that
/// showed it. `dozen_only`: Vulkan listed the cards only once Dozen was let
/// back in. `failed` holds the cards tried and their errors, in the plan's
/// order. None when no error is one of them: the last error stands, as
/// before.
pub fn lacking(candidates: &[Candidate], failed: &[(usize, String)], dozen_only: bool) -> Option<(String, Lack, Driver)> {
    failed.iter().find_map(|(i, why)| {
        let lack = Lack::find(why)?;
        let gpu = &candidates.get(*i)?.name;
        Some((gpu.clone(), lack, driver(candidates, gpu, dozen_only)))
    })
}

/// The driver that showed the adapter `name`. Dozen alone only when no
/// other adapter listed is a GPU with a driver of its own: a software
/// renderer (llvmpipe, SwiftShader) is no driver of the card's maker. Not
/// matched card by card: Dozen's name holds Direct3D 12's name for the card,
/// which need not be the Vulkan driver's, and a wrong match would tell a PC
/// that has the maker's driver that it has none.
fn driver(candidates: &[Candidate], name: &str, dozen_only: bool) -> Driver {
    if dozen_only {
        Driver::DozenOnly
    } else if dozen_card(name).is_none() {
        Driver::Own
    } else if candidates.iter().any(|c| c.kind != Kind::Cpu && dozen_card(&c.name).is_none()) {
        Driver::Dozen
    } else {
        Driver::DozenOnly
    }
}

/// Dozen's name for a card (Mesa's Vulkan on Direct3D 12,
/// `vulkan_drivers.rs`): `Microsoft Direct3D12 (<the card>)`.
const DOZEN_NAME: (&str, &str) = ("Microsoft Direct3D12 (", ")");

/// The card behind Dozen's name, when `name` is one.
pub fn dozen_card(name: &str) -> Option<&str> {
    let (open, close) = DOZEN_NAME;
    name.strip_prefix(open)?.strip_suffix(close).filter(|card| !card.is_empty())
}

/// The start of the startup warning when a software renderer draws: the
/// crash report looks for it (aurora-viewer's crash/summary.rs).
pub const SOFTWARE_LOG: &str = "drawing on the CPU (software renderer)";

/// What a card lacks that Aurora needs, Aurora's own reasons for not
/// opening it (`main_thread.rs` `open_device`): written in its error, and
/// found again there by the login card, which translates it, and by the
/// crash report, which publishes it and no other error text (#3740).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lack {
    DescriptorIndexing,
    FirstInstance,
    StorageBuffers { found: u32, needed: u32 },
}

const LACKS_DESCRIPTOR_INDEXING: &str = "the GPU driver lacks descriptor indexing (texture binding arrays)";
const LACKS_FIRST_INSTANCE: &str = "INDIRECT_FIRST_INSTANCE unsupported";
const STORAGE_BUFFERS: (&str, &str, &str) = ("the GPU driver allows ", " storage buffers per shader stage, ", " are needed");

impl Lack {
    /// The error's words, in English, as the log has them.
    pub fn message(self) -> String {
        match self {
            Lack::DescriptorIndexing => LACKS_DESCRIPTOR_INDEXING.into(),
            Lack::FirstInstance => LACKS_FIRST_INSTANCE.into(),
            Lack::StorageBuffers { found, needed } => {
                let (a, b, c) = STORAGE_BUFFERS;
                format!("{a}{found}{b}{needed}{c}")
            }
        }
    }

    /// The reason inside an error's text (`device request failed: …`), when
    /// it is one of Aurora's.
    pub fn find(why: &str) -> Option<Lack> {
        if why.contains(LACKS_DESCRIPTOR_INDEXING) {
            return Some(Lack::DescriptorIndexing);
        }
        if why.contains(LACKS_FIRST_INSTANCE) {
            return Some(Lack::FirstInstance);
        }
        let (a, b, c) = STORAGE_BUFFERS;
        let rest = &why[why.find(a)? + a.len()..];
        let (found, rest) = rest.split_once(b)?;
        let needed = rest.split_once(c)?.0;
        Some(Lack::StorageBuffers {
            found: found.parse().ok()?,
            needed: needed.parse().ok()?,
        })
    }
}

/// The software renderer's warning (`Software::log_line`) as a public
/// crash report may give it: the card's name and Aurora's own reason, never
/// a driver's error text nor the name asked for (`AURORA_GPU` is the
/// user's free text), which stay in the session log.
pub fn public_line(line: &str) -> Option<String> {
    let rest = line.strip_prefix(SOFTWARE_LOG)?;
    // the name asked for first: its free text may hold any of the words below
    Some(if rest.starts_with(": \"") {
        format!("{SOFTWARE_LOG}: the GPU asked for not found, and no GPU visible to Vulkan (its driver missing or not loaded?)")
    } else if let Some((gpu, why)) = rest.split_once(" could not be opened: ") {
        let why = Lack::find(why).map_or_else(|| "a driver error, in the session log".to_owned(), Lack::message);
        format!("{SOFTWARE_LOG}{gpu} could not be opened: {why}")
    } else {
        line.to_owned()
    })
}

/// Why the adapter that opened is a software renderer (Mesa's llvmpipe,
/// #3740): the viewer still runs, drawing every frame on the CPU, so a busy
/// scene takes long enough for the "not responding" box, and the user was
/// told nothing. The login screen, Preferences › Graphics › Graphics card,
/// the stall box and the crash report say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Software {
    /// Asked for (`AURORA_GPU` or Preferences › Graphics): not a fallback.
    Chosen,
    /// A GPU is listed but failed to open (the first tried, and why): a
    /// driver without descriptor indexing, which Aurora needs (#3740's
    /// Intel HD 5500).
    Failed { gpu: String, why: String },
    /// A GPU is listed but cannot present to the viewer's window.
    CannotPresent(String),
    /// Vulkan shows no GPU at all, only the software renderer: the GPU's
    /// driver is missing or not loaded (#5899, after a driver update). The
    /// card asked for, when one was.
    NoGpu { asked: Option<String> },
}

impl Software {
    pub fn log_line(&self) -> String {
        match self {
            Software::Chosen => format!("{SOFTWARE_LOG}, the one asked for (AURORA_GPU or Preferences › Graphics)"),
            Software::Failed { gpu, why } => format!("{SOFTWARE_LOG}: {gpu} could not be opened: {why}"),
            Software::CannotPresent(gpu) => format!("{SOFTWARE_LOG}: {gpu} cannot present to the viewer's window"),
            Software::NoGpu { asked: Some(asked) } => format!(
                "{SOFTWARE_LOG}: \"{asked}\" asked for, not found, and no GPU visible to Vulkan (its driver missing or not loaded?)"
            ),
            Software::NoGpu { asked: None } => {
                format!("{SOFTWARE_LOG}: no GPU visible to Vulkan (its driver missing or not loaded?)")
            }
        }
    }
}

/// Why the adapter `opened` draws, when it is a software renderer.
/// `failed` holds the adapters tried before it and their errors, in the
/// plan's order; `asked` the value of `AURORA_GPU` or the setting.
pub fn software(candidates: &[Candidate], plan: &Plan, opened: usize, failed: &[(usize, String)], asked: &str) -> Option<Software> {
    if candidates.get(opened)?.kind != Kind::Cpu {
        return None;
    }
    if plan.reason == Reason::Wanted && plan.order.first() == Some(&opened) {
        return Some(Software::Chosen);
    }
    let gpu = |i: usize| candidates.get(i).filter(|c| c.kind != Kind::Cpu);
    if let Some((c, why)) = failed.iter().find_map(|(i, why)| gpu(*i).map(|c| (c, why))) {
        return Some(Software::Failed {
            gpu: c.name.clone(),
            why: why.clone(),
        });
    }
    if let Some(c) = candidates.iter().find(|c| c.kind != Kind::Cpu && !c.surface) {
        return Some(Software::CannotPresent(c.name.clone()));
    }
    let asked = (plan.reason == Reason::WantedNotFound).then(|| asked.trim().to_owned());
    Some(Software::NoGpu { asked })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, kind: Kind, vram: Option<u64>, surface: bool) -> Candidate {
        Candidate {
            name: name.into(),
            kind,
            vram_mb: vram,
            surface,
        }
    }

    #[test]
    fn automatic_puts_discrete_first_then_more_memory() {
        let list = [
            c("Intel(R) Graphics", Kind::Integrated, Some(512), true),
            c("NVIDIA GeForce RTX 5070", Kind::Discrete, Some(12227), true),
            c("Microsoft Basic Render Driver", Kind::Cpu, None, true),
            c("AMD Radeon RX 6400", Kind::Discrete, Some(4080), true),
        ];
        let p = plan(&list, &Wanted::Auto);
        assert_eq!(p.order, vec![1, 3, 0, 2]);
        assert_eq!(p.reason, Reason::Automatic);
    }

    #[test]
    fn adapters_that_cannot_present_are_left_out() {
        let list = [
            c("Intel(R) Graphics", Kind::Integrated, Some(512), true),
            c("NVIDIA GeForce RTX 5070", Kind::Discrete, Some(12227), false),
        ];
        assert_eq!(plan(&list, &Wanted::Auto).order, vec![0]);
        // asked for by name, it still cannot be used
        let p = plan(&list, &Wanted::parse("rtx"));
        assert_eq!(p.order, vec![0]);
        assert_eq!(p.reason, Reason::WantedCannotPresent);
        assert_eq!(hint(&list, || false), Some(Notice::DiscreteCannotPresent));
    }

    #[test]
    fn the_wanted_adapter_comes_first_and_the_rest_stay_as_fallbacks() {
        let list = [
            c("NVIDIA GeForce RTX 5070", Kind::Discrete, Some(12227), true),
            c("Intel(R) Graphics", Kind::Integrated, Some(512), true),
        ];
        let p = plan(&list, &Wanted::parse(" intel "));
        assert_eq!(p.order, vec![1, 0]);
        assert_eq!(p.reason, Reason::Wanted);
        let p = plan(&list, &Wanted::parse("1"));
        assert_eq!(p.order, vec![1, 0]);
        // an index or a name that matches nothing: automatic
        let p = plan(&list, &Wanted::parse("7"));
        assert_eq!((p.order, p.reason), (vec![0, 1], Reason::WantedNotFound));
        let p = plan(&list, &Wanted::parse("radeon"));
        assert_eq!(p.reason, Reason::WantedNotFound);
    }

    #[test]
    fn a_saved_gpu_that_is_gone_falls_back_to_the_automatic_choice() {
        // #894: the card chosen in Preferences disabled in Device Manager,
        // or hidden by the driver: the viewer still starts, on what is left
        let only_intel = [c("Intel(R) UHD Graphics", Kind::Integrated, Some(128), true)];
        let p = plan(&only_intel, &Wanted::parse("NVIDIA GeForce RTX 3060 Laptop GPU"));
        assert_eq!((p.order, p.reason), (vec![0], Reason::WantedNotFound));
        let only_nvidia = [c("NVIDIA GeForce RTX 3060 Laptop GPU", Kind::Discrete, Some(6144), true)];
        let p = plan(&only_nvidia, &Wanted::parse("Intel(R) UHD Graphics"));
        assert_eq!((p.order, p.reason), (vec![0], Reason::WantedNotFound));
    }

    #[test]
    fn a_name_matching_twice_takes_the_one_that_can_present() {
        // #2025: the same card listed twice (two Vulkan drivers, or one
        // shown twice), the first copy unable to present
        let list = [
            c("AMD Radeon RX 5700 (RADV NAVI10)", Kind::Discrete, Some(8176), false),
            c("AMD Radeon RX 5700 (RADV NAVI10)", Kind::Discrete, Some(8176), true),
            c("llvmpipe (LLVM 21.1.0, 256 bits)", Kind::Cpu, None, true),
        ];
        let p = plan(&list, &Wanted::parse("AMD Radeon RX 5700 (RADV NAVI10)"));
        assert_eq!((p.order, p.reason), (vec![1, 2], Reason::Wanted));
        // a part of the name, same rule
        let p = plan(&list, &Wanted::parse("rx 5700"));
        assert_eq!((p.order, p.reason), (vec![1, 2], Reason::Wanted));
        // an index names one adapter: it is not swapped for its twin
        let p = plan(&list, &Wanted::parse("0"));
        assert_eq!((p.order, p.reason), (vec![1, 2], Reason::WantedCannotPresent));
    }

    #[test]
    fn an_exact_name_is_not_swapped_for_a_longer_one_that_contains_it() {
        let list = [
            c("AMD Radeon RX 5700", Kind::Discrete, Some(8176), false),
            c("AMD Radeon RX 5700 XT", Kind::Discrete, Some(8176), true),
        ];
        // the saved card cannot present: automatic, not its namesake
        let p = plan(&list, &Wanted::parse("AMD Radeon RX 5700"));
        assert_eq!((p.order, p.reason), (vec![1], Reason::WantedCannotPresent));
        // a part of the name still reaches the one that can present
        let p = plan(&list, &Wanted::parse("rx 5700"));
        assert_eq!((p.order, p.reason), (vec![1], Reason::Wanted));
    }

    #[test]
    fn a_name_matching_only_adapters_that_cannot_present_says_so() {
        let list = [
            c("AMD Radeon RX 5700 (RADV NAVI10)", Kind::Discrete, Some(8176), false),
            c("AMD Radeon RX 5700 (RADV NAVI10)", Kind::Discrete, Some(8176), false),
            c("llvmpipe (LLVM 21.1.0, 256 bits)", Kind::Cpu, None, true),
        ];
        let p = plan(&list, &Wanted::parse("rx 5700"));
        assert_eq!((p.order, p.reason), (vec![2], Reason::WantedCannotPresent));
    }

    #[test]
    fn the_warning_tells_a_missing_adapter_from_one_that_cannot_present() {
        let missing = Reason::WantedNotFound.warning("rx 5700").expect("a warning");
        assert!(missing.contains("\"rx 5700\"") && missing.contains("no adapter matches"));
        let blocked = Reason::WantedCannotPresent.warning("rx 5700").expect("a warning");
        assert!(blocked.contains("cannot present"));
        assert_eq!(Reason::Wanted.warning("rx 5700"), None);
        assert_eq!(Reason::Automatic.warning(""), None);
    }

    #[test]
    fn no_adapter_that_can_present_leaves_nothing_to_try() {
        let list = [c("NVIDIA GeForce RTX 3060", Kind::Discrete, Some(6144), false)];
        assert!(plan(&list, &Wanted::Auto).order.is_empty());
        assert!(plan(&[], &Wanted::Auto).order.is_empty());
    }

    #[test]
    fn parse_reads_auto_numbers_and_names() {
        assert_eq!(Wanted::parse(""), Wanted::Auto);
        assert_eq!(Wanted::parse("Auto"), Wanted::Auto);
        assert_eq!(Wanted::parse("0"), Wanted::Index(0));
        assert_eq!(Wanted::parse("NVIDIA GeForce"), Wanted::Name("nvidia geforce".into()));
    }

    #[test]
    fn hint_when_only_an_integrated_gpu_is_seen() {
        let list = [c("Intel(R) Graphics", Kind::Integrated, Some(512), true)];
        // only where Optimus can hide a card: not on every laptop with
        // integrated graphics alone, nor off Windows
        assert_eq!(hint(&list, || true), Some(Notice::NoDiscrete));
        assert_eq!(hint(&list, || false), None);
        assert!(Notice::NoDiscrete.log_line().contains(OPTIMUS_LAYER));
        let list = [c("NVIDIA GeForce RTX 4090", Kind::Discrete, Some(24138), true)];
        assert_eq!(hint(&list, || panic!("not asked with a discrete GPU")), None);
    }

    #[test]
    fn the_start_names_the_first_card_tried_that_lacks_a_feature() {
        let list = [
            c("NVIDIA GeForce GTX 660", Kind::Discrete, Some(2048), true),
            c("Intel(R) HD Graphics 4600", Kind::Integrated, Some(512), true),
            c(
                "Microsoft Direct3D12 (Intel(R) Iris(R) Xe Graphics)",
                Kind::Integrated,
                Some(512),
                true,
            ),
        ];
        let lacks = |l: Lack| format!("device request failed: {}", l.message());
        // a driver's own error first, then two lacks: the first lack, in the
        // order tried (the plan's, not the list's)
        let failed = [
            (0, "device request failed: VK_ERROR_INITIALIZATION_FAILED".to_owned()),
            (1, lacks(Lack::FirstInstance)),
            (2, lacks(Lack::DescriptorIndexing)),
        ];
        assert_eq!(
            lacking(&list, &failed, false),
            Some(("Intel(R) HD Graphics 4600".into(), Lack::FirstInstance, Driver::Own))
        );
        let reversed = [failed[2].clone(), failed[1].clone()];
        // Dozen's name says it, without the retry; the other cards are
        // native: Dozen, but not Dozen alone
        assert_eq!(
            lacking(&list, &reversed, false),
            Some((list[2].name.clone(), Lack::DescriptorIndexing, Driver::Dozen))
        );
        // listed only once Dozen was let back in: every card is Dozen's
        assert_eq!(lacking(&list, &failed, true).map(|l| l.2), Some(Driver::DozenOnly));
        // no lack among the errors: none, the last error stands
        assert_eq!(lacking(&list, &failed[..1], false), None);
        assert_eq!(lacking(&list, &[], false), None);
    }

    #[test]
    fn dozen_alone_only_when_no_other_gpu_driver_is_listed() {
        let dozen = "Microsoft Direct3D12 (Intel(R) Iris(R) Xe Graphics)";
        let lacks = format!("device request failed: {}", Lack::DescriptorIndexing.message());
        // AURORA_VULKAN_DRIVERS=keep: the card's own driver and Dozen both
        // listed. The native one fails for another reason, or AURORA_GPU
        // picks Dozen first: Dozen is named, but the PC has a driver
        let keep = [
            c("Intel(R) Iris(R) Xe Graphics", Kind::Integrated, Some(512), true),
            c(dozen, Kind::Integrated, Some(512), true),
        ];
        let failed = [
            (0, "device request failed: VK_ERROR_INITIALIZATION_FAILED".to_owned()),
            (1, lacks.clone()),
        ];
        assert_eq!(lacking(&keep, &failed, false).map(|l| l.2), Some(Driver::Dozen));
        let wanted = plan(&keep, &Wanted::parse("direct3d12"));
        assert_eq!(wanted.order, vec![1, 0]);
        let failed: Vec<_> = wanted.order.iter().map(|&i| (i, lacks.clone())).collect();
        assert_eq!(
            lacking(&keep, &failed, false),
            Some((dozen.into(), Lack::DescriptorIndexing, Driver::Dozen))
        );
        // a native driver of another card counts too: no claim card by card
        let other = [
            c("NVIDIA GeForce GTX 660", Kind::Discrete, Some(2048), true),
            c(dozen, Kind::Integrated, Some(512), true),
        ];
        assert_eq!(lacking(&other, &[(1, lacks.clone())], false).map(|l| l.2), Some(Driver::Dozen));
        // Dozen's cards and a software renderer only: no maker's driver
        let alone = [
            c(dozen, Kind::Integrated, Some(512), true),
            c("Microsoft Direct3D12 (Microsoft Basic Render Driver)", Kind::Cpu, None, true),
            c(LLVMPIPE, Kind::Cpu, None, true),
        ];
        // (the same list when VK_LOADER_DRIVERS_SELECT picks Dozen alone on
        // a PC with the maker's driver: the box says what Vulkan showed at
        // this start, not that the PC has no such driver)
        assert_eq!(lacking(&alone, &[(0, lacks)], false).map(|l| l.2), Some(Driver::DozenOnly));
    }

    #[test]
    fn dozens_name_holds_the_card() {
        assert_eq!(
            dozen_card("Microsoft Direct3D12 (Intel(R) Iris(R) Xe Graphics)"),
            Some("Intel(R) Iris(R) Xe Graphics")
        );
        assert_eq!(dozen_card("Intel(R) Iris(R) Xe Graphics"), None);
        assert_eq!(dozen_card("Microsoft Direct3D12 ()"), None);
    }

    const LLVMPIPE: &str = "llvmpipe (LLVM 19.1.7, 256 bits)";

    #[test]
    fn a_gpu_that_opens_is_no_software_case() {
        let list = [
            c("Intel(R) HD Graphics 5500 (BDW GT2)", Kind::Integrated, Some(0), true),
            c(LLVMPIPE, Kind::Cpu, Some(11854), true),
        ];
        let p = plan(&list, &Wanted::Auto);
        assert_eq!(software(&list, &p, 0, &[], ""), None);
    }

    #[test]
    fn software_after_a_gpu_that_failed_names_it_and_why() {
        // #3740: the HD 5500's Mesa driver has no descriptor indexing
        let list = [
            c("Intel(R) HD Graphics 5500 (BDW GT2)", Kind::Integrated, Some(0), true),
            c(LLVMPIPE, Kind::Cpu, Some(11854), true),
        ];
        let p = plan(&list, &Wanted::Auto);
        let why = "device request failed: the GPU driver lacks descriptor indexing (texture binding arrays)";
        let s = software(&list, &p, 1, &[(0, why.into())], "").unwrap();
        assert_eq!(
            s,
            Software::Failed {
                gpu: "Intel(R) HD Graphics 5500 (BDW GT2)".into(),
                why: why.into()
            }
        );
        let line = s.log_line();
        assert!(line.starts_with(SOFTWARE_LOG));
        assert!(line.contains("HD Graphics 5500") && line.contains("descriptor indexing"));
    }

    #[test]
    fn of_several_gpus_that_failed_the_first_tried_is_named() {
        let list = [
            c("Intel(R) UHD Graphics 620", Kind::Integrated, Some(0), true),
            c("NVIDIA GeForce GTX 1050", Kind::Discrete, Some(4096), true),
            c(LLVMPIPE, Kind::Cpu, None, true),
        ];
        let p = plan(&list, &Wanted::Auto);
        assert_eq!(p.order, vec![1, 0, 2]);
        let failed = [(1, "first".to_owned()), (0, "second".to_owned())];
        let s = software(&list, &p, 2, &failed, "").unwrap();
        assert_eq!(
            s,
            Software::Failed {
                gpu: "NVIDIA GeForce GTX 1050".into(),
                why: "first".into()
            }
        );
    }

    #[test]
    fn software_beside_a_gpu_that_cannot_present_names_it() {
        let list = [
            c("NVIDIA GeForce RTX 3060", Kind::Discrete, Some(12288), false),
            c(LLVMPIPE, Kind::Cpu, None, true),
        ];
        let p = plan(&list, &Wanted::Auto);
        assert_eq!(
            software(&list, &p, 1, &[], ""),
            Some(Software::CannotPresent("NVIDIA GeForce RTX 3060".into()))
        );
    }

    #[test]
    fn software_alone_means_no_gpu_visible() {
        // #5899: the GTX 1660 gone from Vulkan after a driver update
        let list = [c(LLVMPIPE, Kind::Cpu, None, true)];
        let p = plan(&list, &Wanted::Auto);
        let s = software(&list, &p, 0, &[], "").unwrap();
        assert_eq!(s, Software::NoGpu { asked: None });
        assert!(s.log_line().contains("no GPU visible to Vulkan"));
        // the card saved in Preferences is named
        let p = plan(&list, &Wanted::parse("NVIDIA GeForce GTX 1660"));
        assert_eq!(p.reason, Reason::WantedNotFound);
        let s = software(&list, &p, 0, &[], " NVIDIA GeForce GTX 1660 ").unwrap();
        assert_eq!(
            s,
            Software::NoGpu {
                asked: Some("NVIDIA GeForce GTX 1660".into())
            }
        );
        assert!(s.log_line().contains("\"NVIDIA GeForce GTX 1660\" asked for"));
    }

    #[test]
    fn software_asked_for_is_chosen_not_a_fallback() {
        let list = [
            c("NVIDIA GeForce RTX 4090", Kind::Discrete, Some(24138), true),
            c(LLVMPIPE, Kind::Cpu, None, true),
        ];
        let p = plan(&list, &Wanted::parse("llvmpipe"));
        assert_eq!(software(&list, &p, 1, &[], "llvmpipe"), Some(Software::Chosen));
        // a GPU asked for that failed: the software renderer that took its
        // place is a fallback, and the notice names the GPU
        let p = plan(&list, &Wanted::parse("RTX 4090"));
        let s = software(&list, &p, 1, &[(0, "lost".into())], "RTX 4090");
        assert_eq!(
            s,
            Some(Software::Failed {
                gpu: "NVIDIA GeForce RTX 4090".into(),
                why: "lost".into()
            })
        );
    }

    #[test]
    fn aurora_s_own_reasons_are_found_again_and_only_they_are_published() {
        for lack in [
            Lack::DescriptorIndexing,
            Lack::FirstInstance,
            Lack::StorageBuffers { found: 4, needed: 5 },
        ] {
            assert_eq!(Lack::find(&format!("device request failed: {}", lack.message())), Some(lack));
        }
        assert_eq!(Lack::find("device request failed: Failed to load /usr/lib/libvulkan_x.so"), None);
        let failed = Software::Failed {
            gpu: "Intel(R) HD Graphics 5500".into(),
            why: format!("device request failed: {}", Lack::DescriptorIndexing.message()),
        };
        assert_eq!(
            public_line(&failed.log_line()).as_deref(),
            Some(
                "drawing on the CPU (software renderer): Intel(R) HD Graphics 5500 could not be opened: the GPU driver lacks descriptor indexing (texture binding arrays)"
            )
        );
        let private = Software::Failed {
            gpu: "GPU".into(),
            why: "device request failed: /home/someone/icd.json".into(),
        };
        assert!(!public_line(&private.log_line()).unwrap().contains("someone"));
        let asked = Software::NoGpu {
            asked: Some("my own words".into()),
        };
        assert!(!public_line(&asked.log_line()).unwrap().contains("my own words"));
        let tricky = Software::NoGpu {
            asked: Some("/home/someone could not be opened: x".into()),
        };
        assert!(!public_line(&tricky.log_line()).unwrap().contains("someone"));
        let none = Software::NoGpu { asked: None }.log_line();
        assert_eq!(public_line(&none), Some(none));
        assert_eq!(public_line("no discrete GPU visible to Vulkan"), None);
    }
}
