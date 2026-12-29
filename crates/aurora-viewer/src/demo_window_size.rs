//! AURORA_DEMO_WINDOW_SIZE_SWITCH=<frame>:<width>x<height>[,…]: the
//! window asked for that size (logical pixels) at those frames, as a user
//! dragging its edge would end; the renderer reconfigures its surface at
//! each one (present.rs). Frame generation's pacing thread, which presents
//! on the swapchain itself, is what it is for (aurora-render
//! frame_gen_present.rs).

/// The sizes, sorted by frame; empty when the variable is unset (a bad
/// entry is skipped and logged).
pub fn from_env() -> Vec<(u64, (u32, u32))> {
    std::env::var("AURORA_DEMO_WINDOW_SIZE_SWITCH")
        .map(|v| parse(&v))
        .unwrap_or_default()
}

fn parse(v: &str) -> Vec<(u64, (u32, u32))> {
    let mut out: Vec<(u64, (u32, u32))> = v
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .filter_map(|e| {
            let parsed = e.split_once(':').and_then(|(f, size)| {
                let (w, h) = size.split_once('x')?;
                let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
                (w >= 200 && h >= 150).then_some((f.trim().parse().ok()?, (w, h)))
            });
            if parsed.is_none() {
                log::warn!("AURORA_DEMO_WINDOW_SIZE_SWITCH: `{e}` skipped (expected <frame>:<width>x<height>)");
            }
            parsed
        })
        .collect();
    out.sort_by_key(|(frame, _)| *frame);
    out
}

/// The size to ask for on `frame`, taken from `switches`.
pub fn due(switches: &mut Vec<(u64, (u32, u32))>, frame: u64) -> Option<(u32, u32)> {
    let mut size = None;
    while switches.first().is_some_and(|(at, _)| *at <= frame) {
        size = Some(switches.remove(0).1);
    }
    size
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sorted_and_skips_bad_entries() {
        assert_eq!(
            parse("900:1280x720, 700:1600x900,x:3,800:100x100,1000:12"),
            vec![(700, (1600, 900)), (900, (1280, 720))]
        );
        assert!(parse("").is_empty());
    }

    #[test]
    fn due_takes_the_last_passed_size() {
        let mut s = vec![(700, (1600, 900)), (710, (1280, 720))];
        assert_eq!(due(&mut s, 600), None);
        assert_eq!(due(&mut s, 720), Some((1280, 720)));
        assert!(s.is_empty());
    }
}
