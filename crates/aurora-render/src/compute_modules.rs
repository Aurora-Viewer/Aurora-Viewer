//! The shader modules of the compute passes, whose loops run as written on
//! Apple GPUs.
//!
//! wgpu writes a counter into every loop of a shader it checks
//! (`ShaderRuntimeChecks::force_loop_bounding`): an infinite loop is
//! undefined behaviour for the compilers behind it, and the counter ends
//! one after 2^64 passes. In Metal's language it is a pair of integers
//! counted down and tested at each pass of each loop, which Apple's
//! compiler keeps in the loops it would otherwise have unrolled. On an M5
//! Pro (Metal System Trace, the pass's GPU time in a frame, with the
//! counter then without): contact shadows 2.0 ms then 1.7, ambient
//! occlusion 1.6 then 1.4, the traced lamps' denoiser 2.6 then 2.3; the
//! whole frame 36.0 ms then 34.6 with everything traced.
//!
//! - **Compute only.** Left out of the draws' shaders too (a wgpu changed
//!   for the measure), the scene pass got slower where Apple's compiler
//!   refuses the scene's pipelines and their fallbacks draw (the Low level:
//!   5.5 ms then 6.3), and a little faster where they all compile (High:
//!   2.7 ms then 2.5). A module with a vertex or a fragment stage keeps
//!   `create_shader_module` until none is refused.
//! - **Metal only**: nothing was measured elsewhere, and the counters stay.
//! - **Every loop of the crate's shaders ends**, which is what leaving the
//!   counter out asks: a test reads them all ([`tests`],
//!   `every_loop_of_the_shaders_ends`). A new loop that is not a plain
//!   counted one is listed there with why it ends. A text read from the
//!   checkout (a shader reload, the demo's `AURORA_DEMO_WATER_SHADERS=1`)
//!   is not the one the test read: from then on the modules keep the
//!   counter ([`from_the_checkout`]).
//! - `AURORA_SHADER_LOOPS=bounded` keeps the counters, to compare.

use std::sync::OnceLock;

/// The compute passes' shader modules ([the module's documentation](self)).
pub(crate) trait ComputeModules {
    /// The module of a compute pass, from a source of this crate. Its loops
    /// run as written on Metal when all its entry points are compute ones
    /// ([`compute_only`]); a source with a vertex or a fragment stage is
    /// `create_shader_module`'s, and is made as there with a warning.
    fn create_compute_module(&self, desc: wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModule;
}

impl ComputeModules for wgpu::Device {
    fn create_compute_module(&self, desc: wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModule {
        static ASKED: OnceLock<Option<String>> = OnceLock::new();
        let asked = ASKED.get_or_init(|| std::env::var("AURORA_SHADER_LOOPS").ok());
        let compute = matches!(&desc.source, wgpu::ShaderSource::Wgsl(wgsl) if compute_only(wgsl));
        if !compute {
            log::warn!(
                "shader module {:?} is not a compute one: made with its loops counted",
                desc.label.unwrap_or_default()
            );
        }
        let checkout = used_checkout();
        if !compute || counted(self.adapter_info().backend, asked.as_deref(), checkout) {
            return self.create_shader_module(desc);
        }
        let checks = wgpu::ShaderRuntimeChecks {
            force_loop_bounding: false,
            ..wgpu::ShaderRuntimeChecks::checked()
        };
        // SAFETY: of wgpu's checks only the loops' counter is left out, which
        // asks that no loop of the shader be infinite. The sources are this
        // crate's own as it was built (none was read from the checkout,
        // `counted`), and every loop of them ends: the test
        // `every_loop_of_the_shaders_ends` reads each one.
        unsafe { self.create_shader_module_trusted(desc, checks) }
    }
}

/// Whether the loops of a compute module keep wgpu's counter on `backend`;
/// `asked` is `AURORA_SHADER_LOOPS`.
/// `checkout`: a shader's text was read from the checkout in this run
/// ([`from_the_checkout`]).
fn counted(backend: wgpu::Backend, asked: Option<&str>, checkout: bool) -> bool {
    backend != wgpu::Backend::Metal || checkout || asked.is_some_and(|asked| asked.trim().eq_ignore_ascii_case("bounded"))
}

/// A shader's text was read from the checkout (`crate::water_shader_source`:
/// a developer's shader reload, the demo's `AURORA_DEMO_WATER_SHADERS=1`).
static CHECKOUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A shader's text comes from the checkout: no test read its loops as it is
/// now, so the compute modules made from here on keep wgpu's counter
/// (common.wgsl is in most of them).
pub(crate) fn from_the_checkout() {
    CHECKOUT.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// A shader from another checkout may use different storage invariants.
/// This stays true across reloads, including a return to the baked source.
pub(crate) fn used_checkout() -> bool {
    CHECKOUT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the WGSL `source` has compute entry points and no other.
fn compute_only(source: &str) -> bool {
    let has = |stage: &str| {
        source
            .lines()
            .any(|line| line.split("//").next().is_some_and(|code| code.contains(stage)))
    };
    has("@compute") && !has("@vertex") && !has("@fragment")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_metal_leaves_the_loops_counter_out() {
        assert!(!counted(wgpu::Backend::Metal, None, false));
        assert!(!counted(wgpu::Backend::Metal, Some(""), false));
        assert!(counted(wgpu::Backend::Metal, Some("bounded"), false));
        assert!(counted(wgpu::Backend::Metal, Some(" Bounded "), false));
        // a text read from the checkout was read by no test
        assert!(counted(wgpu::Backend::Metal, None, true));
        for backend in [wgpu::Backend::Vulkan, wgpu::Backend::Dx12, wgpu::Backend::Gl] {
            assert!(counted(backend, None, false), "{backend:?}");
        }
    }

    #[test]
    fn a_source_is_a_compute_one_by_its_entry_points() {
        assert!(compute_only("@compute @workgroup_size(8, 8)\nfn cs() {}"));
        assert!(compute_only(
            "// drawn by a @fragment stage elsewhere\n@compute @workgroup_size(1) fn cs() {}"
        ));
        assert!(!compute_only("@compute @workgroup_size(1) fn cs() {}\n@fragment fn fs() {}"));
        assert!(!compute_only("@vertex fn vs() {}\n@fragment fn fs() {}"));
        assert!(!compute_only("fn helper() {}"));
    }

    /// Counted loops, a walk over a word's bits and a `loop` with its own
    /// way out give what they compute, from a module made here.
    #[test]
    fn a_compute_modules_loops_give_what_they_compute_gpu() {
        use crate::pipeline_cache::CachedPipelines;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: crate::BACKENDS,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
        const SOURCE: &str = "
            @group(0) @binding(0) var<storage, read_write> out: array<u32, 4>;
            @compute @workgroup_size(1)
            fn cs() {
                var sum = 0u;
                for (var i = 0u; i < 100u; i++) {
                    if (i == 50u) { continue; }
                    sum += i;
                }
                var ones = 0u;
                var bits = 0xb5u;
                for (; bits != 0u; bits &= bits - 1u) { ones++; }
                var steps = 0u;
                loop {
                    if (steps >= 7u) { break; }
                    steps++;
                }
                var grid = 0u;
                for (var y = -1; y <= 1; y++) {
                    for (var x = -1; x <= 1; x++) { grid += u32((x + 2) * (y + 2)); }
                }
                out[0] = sum;
                out[1] = ones;
                out[2] = steps;
                out[3] = grid;
            }";
        assert!(compute_only(SOURCE));
        let module = device.create_compute_module(wgpu::ShaderModuleDescriptor {
            label: Some("loops"),
            source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
        });
        let pipeline = device.create_compute_pipeline_cached(&wgpu::ComputePipelineDescriptor {
            label: Some("loops"),
            layout: None,
            module: &module,
            entry_point: Some("cs"),
            compilation_options: Default::default(),
            cache: None,
        });
        const BYTES: u64 = 16;
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loops out"),
            size: BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("loops readback"),
            size: crate::readback::readback_size(BYTES),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("loops"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: out.as_entire_binding(),
            }],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, &read, 0, BYTES);
        queue.submit([encoder.finish()]);
        read.map_async(wgpu::MapMode::Read, ..BYTES, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let got = crate::readback::u32_array::<4>(&read.get_mapped_range(..BYTES).expect("mapped"));
        assert_eq!(got, [4900, 5, 7, 36]);
    }

    /// A shader file whose entry points are all compute ones is not handed
    /// to `create_shader_module` as it is: its loops would keep the counter.
    /// (A source put together by a function is not seen here.)
    #[test]
    fn a_compute_shader_file_goes_through_create_compute_module() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src.clone()];
        let mut found = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("source folder").filter_map(Result::ok) {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") || path.file_name().is_some_and(|n| n == "compute_modules.rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).expect("source file");
                let lines: Vec<&str> = text.lines().collect();
                for (n, line) in lines.iter().enumerate() {
                    if !line.contains(".create_shader_module(") {
                        continue;
                    }
                    // the descriptor's own lines: up to the call's end
                    let named: Vec<&str> = lines[n..]
                        .iter()
                        .take(8)
                        .take_while(|l| !l.trim_start().starts_with("});"))
                        .filter_map(|l| l.split("include_str!(\"").nth(1)?.split('"').next())
                        .collect();
                    let folder = path.parent().expect("a file's folder");
                    let compute = !named.is_empty()
                        && named.iter().all(|file| {
                            std::fs::read_to_string(folder.join(file))
                                .is_ok_and(|wgsl| !wgsl.contains("@vertex") && !wgsl.contains("@fragment"))
                        })
                        && named
                            .iter()
                            .any(|file| std::fs::read_to_string(folder.join(file)).is_ok_and(|wgsl| compute_only(&wgsl)));
                    if compute {
                        found.push(format!("{}:{}", path.display(), n + 1));
                    }
                }
            }
        }
        assert!(found.is_empty(), "use create_compute_module (compute_modules.rs): {found:#?}");
    }

    /// A loop of a shader source: its line, its header (up to the brace)
    /// and its body.
    struct Loop {
        line: usize,
        header: String,
        body: String,
    }

    /// The loops of the WGSL `text`, comments left out: each `for`, `while`
    /// and `loop` that is a word of its own, whatever follows it (the three
    /// are reserved words; space, line breaks and comments may part one from
    /// its parenthesis or its brace, and a `while` needs no parentheses).
    fn loops(text: &str) -> Vec<Loop> {
        // the text without its comments, the line breaks kept: `//` to the
        // line's end and `/* */`, which nest (one never closed is left as
        // it is, so that it hides nothing)
        let mut code = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            if rest.starts_with("//") {
                rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
                continue;
            }
            if rest.starts_with("/*") {
                let bytes = rest.as_bytes();
                let (mut depth, mut at, mut len) = (0usize, 0usize, None);
                while len.is_none() && at + 1 < bytes.len() {
                    match &bytes[at..at + 2] {
                        b"/*" => (depth, at) = (depth + 1, at + 2),
                        b"*/" => {
                            (depth, at) = (depth - 1, at + 2);
                            len = (depth == 0).then_some(at);
                        }
                        _ => at += 1,
                    }
                }
                if let Some(len) = len {
                    // (it parts two words, as a space does)
                    code.push(' ');
                    code.extend(rest[..len].matches('\n'));
                    rest = &rest[len..];
                    continue;
                }
            }
            code.push(c);
            rest = &rest[c.len_utf8()..];
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let mut starts: Vec<usize> = ["for", "while", "loop"]
            .iter()
            .flat_map(|k| code.match_indices(k).map(|(at, k)| (at, at + k.len())))
            // a word of its own: not a part of a name
            .filter(|&(at, end)| !code[..at].ends_with(word) && !code[end..].starts_with(word))
            .map(|(at, _)| at)
            .collect();
        starts.sort_unstable();
        let mut found = Vec::new();
        let (mut line, mut counted) = (1, 0);
        for at in starts {
            line += code[counted..at].matches('\n').count();
            counted = at;
            let rest = &code[at..];
            // the header ends at the first brace outside its parentheses
            let mut depth = 0i32;
            let Some(open) = rest.char_indices().find_map(|(i, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    '{' if depth == 0 => return Some(i),
                    _ => {}
                }
                None
            }) else {
                continue;
            };
            let mut depth = 0i32;
            let close = rest[open..]
                .char_indices()
                .find_map(|(i, c)| {
                    match c {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    (depth == 0).then_some(open + i)
                })
                .unwrap_or(rest.len());
            let header = rest[..open].split_whitespace().collect::<Vec<_>>().join(" ");
            found.push(Loop {
                line,
                // (written without the space in a few places)
                header: ["for", "while"]
                    .iter()
                    .find_map(|k| Some(format!("{k} ({}", header.strip_prefix(k)?.strip_prefix('(')?)))
                    .unwrap_or(header),
                body: rest[open..close].to_owned(),
            });
        }
        found
    }

    /// Whether `body` writes the variable `name`, a field or an element of
    /// it (`n.x = …`, `n[i] = …`), or hands out a pointer to it.
    fn writes(body: &str, name: &str) -> bool {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        body.match_indices(name).any(|(at, _)| {
            let before = &body[..at];
            let mut after = body[at + name.len()..].trim_start();
            if before.ends_with(word) || before.ends_with('.') || after.starts_with(word) {
                return false;
            }
            // in parentheses of its own, `(i) = …`, it is written the same
            let mut before = before.trim_end();
            while let (Some(outer), Some(rest)) = (before.strip_suffix('('), after.strip_prefix(')')) {
                // (a call's or a test's parenthesis is not its own)
                if outer.trim_end().ends_with(word) {
                    break;
                }
                before = outer.trim_end();
                after = rest.trim_start();
            }
            // past the fields and the indices, to what is done to them
            loop {
                if let Some(field) = after.strip_prefix('.') {
                    after = field.trim_start().trim_start_matches(word).trim_start();
                    continue;
                }
                let mut depth = 0i32;
                let index = after.starts_with('[').then(|| {
                    after.char_indices().find_map(|(i, c)| {
                        match c {
                            '[' => depth += 1,
                            ']' => depth -= 1,
                            _ => {}
                        }
                        (depth == 0).then_some(i + 1)
                    })
                });
                let Some(Some(end)) = index else {
                    break;
                };
                after = after[end..].trim_start();
            }
            // a pointer to it, `&i` however it is spaced: an `&` with
            // nothing to its left to be the other side of an `a & i`
            let pointer = before
                .strip_suffix('&')
                .is_some_and(|left| !left.trim_end().ends_with(|c: char| word(c) || matches!(c, ')' | ']' | '&')));
            pointer
                || ["++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="]
                    .iter()
                    .any(|op| after.starts_with(op))
                || (after.starts_with('=') && !after.starts_with("=="))
        })
    }

    /// Whether a loop ends by its form alone: a ray query's walk, or a
    /// count upwards, `for (var i = …; i < …; i++)` (or `<=`, or `+=` a
    /// number), whose body leaves `i` alone. (Its bound is never the
    /// largest number of its type: they count texels, lights and steps.)
    /// The test is read whole: the walk's is the query alone, and the
    /// count's has no `||`, which would keep it true past the bound (an
    /// `&&` only ends the loop sooner), and hands out no pointer to `i`;
    /// the bound does not read `i` itself.
    /// The bound stays where it is: the loop writes none of the names it
    /// reads ([`writes`]); and the walk's body does not start its query
    /// again. (As far as the text shows: a field written through another
    /// name, and a global written or a query started again inside a
    /// function the body calls, are not seen.)
    fn ends_by_its_form(l: &Loop) -> bool {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if let Some(query) = l.header.strip_prefix("while (rayQueryProceed(&") {
            let Some(query) = query.strip_suffix("))").filter(|q| !q.is_empty() && q.chars().all(word)) else {
                return false;
            };
            // started again in its own loop, the walk has no end
            let body: String = l.body.chars().filter(|c| !c.is_whitespace()).collect();
            let start = format!("rayQueryInitialize(&{query}");
            return !body
                .match_indices(&start)
                .any(|(at, start)| !body[at + start.len()..].starts_with(word));
        }
        let Some(inner) = l.header.strip_prefix("for (").and_then(|h| h.strip_suffix(')')) else {
            return false;
        };
        let parts: Vec<&str> = inner.split(';').map(str::trim).collect();
        let [init, test, step] = parts[..] else {
            return false;
        };
        let Some(name) = init.strip_prefix("var ").and_then(|v| v.split([' ', ':', '=']).next()) else {
            return false;
        };
        let counts_up = test
            .strip_prefix(name)
            .map(str::trim_start)
            .is_some_and(|t| t.starts_with('<') && !t.starts_with("<<"))
            && !test.contains("||")
            && !writes(test, name);
        // the step, a whole number above 0
        let by = step.strip_prefix(name).map(str::trim).and_then(|s| {
            if s == "++" {
                return Some(1u64);
            }
            let digits = s.strip_prefix("+=")?.trim().trim_end_matches(['u', 'i']);
            let all_digits = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
            digits.parse().ok().filter(|by| all_digits && *by > 0)
        });
        // in integers: `++` and a step with `u` or `i` are theirs alone
        // (WGSL refuses them on a float); behind a bare number, by the
        // counter's declared type, or else by its first value
        let whole = |number: &str| {
            let number = number.trim_start_matches('-').trim_start();
            let number = number.strip_suffix(['u', 'i']).unwrap_or(number);
            match number.strip_prefix("0x").or(number.strip_prefix("0X")) {
                Some(hex) => !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()),
                None => !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()),
            }
        };
        let in_integers = step.ends_with("++")
            || step.ends_with(['u', 'i'])
            || init["var ".len() + name.len()..].split_once('=').is_some_and(|(kind, first)| {
                let first = first.trim();
                match kind.trim().strip_prefix(':') {
                    Some(kind) => matches!(kind.trim(), "u32" | "i32"),
                    None => first.starts_with("u32(") || first.starts_with("i32(") || whole(first),
                }
            });
        // the bound: the test up to an `&&` outside its parentheses
        let mut depth = 0i32;
        let bound = test
            .char_indices()
            .find_map(|(i, c)| {
                match c {
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth -= 1,
                    _ => {}
                }
                (depth == 0 && test[i..].starts_with("&&")).then_some(&test[..i])
            })
            .unwrap_or(test);
        // by one, the count meets every number on its way to the bound
        // (which is not the largest of its type, above). By more, it can
        // jump over the bound and wrap round under it for ever: it ends by
        // its form only under a number written there, that it cannot pass
        // by a whole step without leaving its type
        let limit = bound
            .strip_prefix(name)
            .map(|b| b.trim_start().trim_start_matches(['<', '=']).trim());
        let number = |text: &str| {
            let text = text.strip_suffix(['u', 'i']).unwrap_or(text);
            match text.strip_prefix("0x").or(text.strip_prefix("0X")) {
                Some(hex) => u64::from_str_radix(hex, 16).ok(),
                None => text.parse::<u64>().ok().filter(|_| text.chars().all(|c| c.is_ascii_digit())),
            }
        };
        let steps_up = by.is_some_and(|by| by == 1 || limit.and_then(number).is_some_and(|limit| limit.saturating_add(by) < 1 << 31));
        // the names it reads: its words but the numbers and the fields
        let read = || {
            bound
                .split(|c: char| !word(c) && c != '.')
                .filter_map(|path| path.split('.').next())
        };
        let moved = read()
            .filter(|w| *w != name && w.starts_with(|c: char| c.is_alphabetic() || c == '_'))
            .any(|w| [l.body.as_str(), step, test].iter().any(|text| writes(text, w)));
        // the counter is what is compared, and no part of what it is
        // compared with: `i <= i` and `i < i + 1u` never end
        let apart = read().filter(|w| *w == name).count() == 1;
        !name.is_empty() && counts_up && steps_up && in_integers && !writes(&l.body, name) && !moved && apart
    }

    #[test]
    fn a_pointer_to_the_counter_is_seen_however_it_is_spaced() {
        assert!(!ends("for (var i = 0u; i < n; i++) { reset(&i); }"));
        assert!(!ends("for (var i = 0u; i < n; i++) { reset(& i); }"));
        assert!(!ends("for (var i = 0u; i < n; i++) { let p = &\n i; *p = 0u; }"));
        // the binary operators read the counter, whatever their spacing
        assert!(ends(
            "for (var i = 0u; i < n; i++) { let a = mask & i; let b = mask &i; if (on && i == 2u) { continue; } }"
        ));
        assert!(ends("for (var i = 0u; i < n; i++) { let a = f(x) & i; let b = v[0] & i; }"));
    }

    #[test]
    fn a_write_to_the_counter_in_parentheses_is_a_write() {
        assert!(!ends("for (var i = 0u; i < 4u; i++) { (i) = 0u; }"));
        assert!(!ends("for (var i = 0u; i < 4u; i++) { ((i)) -= 1u; }"));
        assert!(!ends("for (var v = vec2(0u); v.x < 4u; v.x++) { (v).x = 0u; }"));
        // read in parentheses, it is left alone
        assert!(ends(
            "for (var i = 0u; i < 4u; i++) { if ((i) == 2u) { continue; } sum += (i) + f(i); a[(i)] = 0u; }"
        ));
    }

    #[test]
    fn a_step_larger_than_one_ends_only_under_a_number_it_cannot_jump_over() {
        // 0, 2147483648, 0, …: the count wraps before it is past its bound
        assert!(!ends("for (var i = 0u; i < 3000000000u; i += 2147483648u) { }"));
        assert!(!ends("for (var i = 0; i <= 2147483646; i += 2) { }"));
        // under a bound the text does not give, it is to be checked by hand
        assert!(!ends("for (var i = first; i < COLS; i += 16u) { }"));
        assert!(ends("for (var y = 0u; y < 4u; y += 2u) { }"));
        assert!(ends("for (var y = -3; y <= 3; y += 2) { }"));
        assert!(ends("for (var i = 0u; i < 0x100u && go; i += 16u) { }"));
        // by one, it meets every number on its way
        assert!(ends("for (var s = 0u; s < n; s += 1u) { }"));
        assert!(ends("for (var s = 0u; s < n; s++) { }"));
    }

    #[test]
    fn a_bound_that_reads_the_counter_proves_nothing() {
        // always true: the counter is never past itself
        assert!(!ends("for (var i = 0u; i <= i; i++) { }"));
        assert!(!ends("for (var i = 0u; i < i + 1u; i++) { }"));
        assert!(!ends("for (var i = 0u; i < max(i, n); i++) { }"));
        // after an `&&` the counter only ends the loop sooner
        assert!(ends("for (var i = 0u; i < n && i != skip; i++) { }"));
        // another name that only starts or ends like the counter is not it
        assert!(ends("for (var i = 0u; i < ni; i++) { }"));
        assert!(ends("for (var i = 0u; i < a.i; i++) { }"));
    }

    #[test]
    fn a_loop_written_in_a_rust_source_is_checked_however_it_is_laid_out() {
        let rust = "const S: &str = \"\nfor\n(\n    var i = 0u; i < 4u; i++\n) {\n    i = 0u;\n}\n\";\n";
        assert_eq!(
            unproven("a.rs", rust, false, &mut []),
            ["a.rs:2: for ( var i = 0u; i < 4u; i++ )".to_string()]
        );
        let rust = "const S: &str = \"for ( ; n != 0u; n &= n - 1u ) { }\";\nfn f() { for (a, b) in pairs { } for x in y { } }\n";
        assert_eq!(unproven("a.rs", rust, false, &mut []).len(), 1);
    }

    /// Whether the one loop of `wgsl` ends by its form.
    fn ends(wgsl: &str) -> bool {
        let found = loops(wgsl);
        assert_eq!(found.len(), 1, "{wgsl}");
        ends_by_its_form(&found[0])
    }

    #[test]
    fn a_loops_form_says_whether_it_ends() {
        assert!(ends("for (var i = 0u; i < n; i++) { sum += a[i]; }"));
        assert!(ends("for (var y = -3; y <= 3; y += 2) {\n    for_each(y); // i++\n}"));
        assert!(ends("for (var i: u32 = 0u; i < min(n, 8u); i++) { if (i == 3u) { continue; } }"));
        assert!(ends("while (rayQueryProceed(&rq)) { rayQueryConfirmIntersection(&rq); }"));
        // the counter is written, stepped by nothing or by a variable, or
        // counted down; or the loop is not a count at all
        assert!(!ends("for (var i = 0u; i < n; i++) { i = 0u; }"));
        assert!(!ends("for (var i = 0u; i < n; i++) { step(&i); }"));
        assert!(!ends("for (var i = 0u; i < n; i += 0u) { }"));
        assert!(!ends("for (var s = a; s <= b; s += by) { }"));
        assert!(!ends("for (var i = n; i >= 0u; i--) { }"));
        assert!(!ends("for (var i = 0u; i < n; j++) { }"));
        assert!(!ends("for (; boxes != 0u; boxes &= boxes - 1u) { }"));
        assert!(!ends("while (hi - lo > 1u) { lo = hi; }"));
        assert!(!ends("loop { if (done()) { break; } }"));
        // a test of the counter is no write, and the short form is read
        assert!(ends("for (var i = 0u; i < n; i++) { if (a && i != 0u && i == b) { continue; } }"));
        assert!(ends("for(var c=0;c<3;c++){ s+=v[c]; }"));
        // two loops, the inner one in the outer one's body
        let nested = loops("for (var y = 0; y < 2; y++) {\n    for (var x = 0; x < 2; x++) { x = 0; }\n}");
        assert_eq!(nested.len(), 2);
        assert!(ends_by_its_form(&nested[0]) && !ends_by_its_form(&nested[1]));
        assert_eq!((nested[0].line, nested[1].line), (1, 2));
        let line = loops("for (var y = 0; y < 2; y++) { for (var x = 0; x < 2; x++) { x = 0; } }");
        assert_eq!(line.len(), 2);
        assert!(ends_by_its_form(&line[0]) && !ends_by_its_form(&line[1]));
    }

    /// A loop is read however it is laid out. WGSL takes any space, line
    /// break or comment between `for`, `while` or `loop` and what follows,
    /// and a `while` without parentheses; a brace inside a comment opens
    /// and closes nothing, and block comments nest.
    #[test]
    fn a_loop_is_read_however_it_is_laid_out() {
        let header = |wgsl: &str| {
            let found = loops(wgsl);
            assert_eq!(found.len(), 1, "{wgsl}");
            found[0].header.clone()
        };
        assert!(!ends("for\n(var i = 0u; i < 4u; i++) { i = 0u; }"));
        assert!(ends("for\n    (var i = 0u;\n     i < 4u;\n     i++)\n{ sum += i; }"));
        assert!(ends("for  (var i = 0u; i < 4u; i++) { }"));
        assert!(ends("for/* each */(var i = 0u; i < 4u; i++) { }"));
        assert!(ends("while\n(rayQueryProceed(&rq))\n{ }"));
        assert_eq!(header("loop\n{ if (done()) { break; } }"), "loop");
        assert_eq!(header("loop\t{ }"), "loop");
        assert_eq!(header("while hi - lo > 1u { lo = hi; }"), "while hi - lo > 1u");
        assert_eq!(header("while a[at(i)] > 0 { i--; }"), "while a[at(i)] > 0");
        assert_eq!(header("while(more) { }"), "while (more)");
        // the counter is written after a brace that is a comment's
        assert!(!ends("for (var i = 0u; i < n; i++) { /* } */ i = 0u; }"));
        assert!(!ends("for (var i = 0u; i < n; i++) { /* a /* } */ b } */ i = 0u; }"));
        assert!(!ends("for (var i = 0u; i < n; i++) {\n    /* // */ i = 0u;\n}"));
        assert!(ends("for (var i = 0u; i < n; i++) { /* i = 0u; */ }"));
        // no loop in a comment, nor in a name
        assert!(loops("/* for (;;) { }\n loop { } */ // while (true) { }\nlet a = 1;").is_empty());
        assert!(loops("let before = forward(loops, meanwhile); for_each(a);").is_empty());
        // the line is the word's own
        let found = loops("/* a\n   b */\n\nfor\n(var i = 0u; i < 2u; i++) {\n    loop\n    { break; }\n}");
        assert_eq!(found.iter().map(|l| l.line).collect::<Vec<_>>(), [4, 6]);
    }

    /// The count bounds a loop only where the whole test falls with it: an
    /// `||` keeps the test true past the bound, a pointer to the counter
    /// lets the test move it, and a ray query's walk ends when the query
    /// does, not when something beside it says so.
    #[test]
    fn a_test_the_count_does_not_end_is_not_an_ending_form() {
        assert!(!ends("for (var i = 0u; i < 8u || keep; i++) { }"));
        assert!(!ends("for (var i = 0u; i < 4u || true; i++) { }"));
        assert!(!ends("for (var i = 0u; i <= n || i < m; i += 2u) { }"));
        assert!(!ends("for (var i = 0u; i < back(&i); i++) { }"));
        assert!(!ends("while (rayQueryProceed(&rq) || keep) { }"));
        assert!(!ends("while (rayQueryProceed(&rq) == more) { }"));
        // an `&&` only ends the loop sooner
        assert!(ends("for (var i = 0u; i < 8u && keep; i++) { }"));
        assert!(ends("for (var i = 0u; i <= n && a[i] != 0u && i != m; i++) { }"));
        assert!(ends("while (rayQueryProceed(&rq)) { }"));
    }

    /// The bound ends a count only if it stays where it is: a loop whose
    /// body writes a name the bound reads (the name, a field or an element
    /// of it, a pointer to it) is not seen to end. Whole names: `x` is not
    /// the field of `n.x`, nor `n` the start of `nn`.
    #[test]
    fn a_bound_the_body_moves_is_not_an_ending_form() {
        assert!(!ends("for (var i = 0u; i < n; i++) { n++; }"));
        assert!(!ends("for (var i = 0u; i < n; i++) { if (a[i] > 0.0) { n = n + 1u; } }"));
        assert!(!ends("for (var i = 0u; i < min(n, cap); i++) { cap += 1u; }"));
        assert!(!ends("for (var i = 0u; i < n; i++) { grow(&n); }"));
        assert!(!ends("for (var i = 0u; i < n.x; i++) { n.x += 1u; }"));
        assert!(!ends("for (var i = 0u; i < n.x; i++) { n = vec4u(9u); }"));
        assert!(!ends("for (var i = 0u; i < last[k]; i++) { last[k] = i + 2u; }"));
        assert!(!ends("for (var i = 0u; i < last[k].far; i++) { last[at(k, 0u)] . far = i + 2u; }"));
        assert!(!ends("for (var i = 0u; i < n && more(&n); i++) { }"));
        assert!(!ends("for (var i = 0u; i < select(a, b, c && d); i++) { d = false; }"));
        assert!(ends("for (var i = 0u; i < n.x; i++) { x = fract(sin(x) * 43758.5453 + 0.1); }"));
        assert!(ends("for (var i = 0u; i < n; i++) { nn++; n_far = 1u; cfg.n = 2u; }"));
        assert!(ends("for (var i = 0u; i < n; i++) { if (n == 3u && a[n] >= n) { sum += n; } }"));
        assert!(ends(
            "for (var i = 0u; i < last[k].far; i++) { if (last[k].far != 0u) { sum += last[i].far; } }"
        ));
        // what an `&&` beside the bound reads is the body's to write: it
        // only ends the loop sooner
        assert!(ends("for (var k = 0u; k < 3u && s < 0.0; k++) { s = shade(k); }"));
    }

    /// A ray query's walk ends because the query runs out of candidates:
    /// started again in its own loop, it never does.
    #[test]
    fn a_walk_started_again_in_its_body_is_not_an_ending_form() {
        assert!(!ends("while (rayQueryProceed(&rq)) { rayQueryInitialize(&rq, scene, ray); }"));
        assert!(!ends(
            "while (rayQueryProceed(&rq)) {\n    if (miss) {\n        rayQueryInitialize(\n            &rq,\n            scene, ray);\n    }\n}"
        ));
        assert!(!ends("while (rayQueryProceed(&rq)) { rayQueryInitialize ( & rq , scene, ray); }"));
        // another query's start, and what a walk does with its own
        assert!(ends("while (rayQueryProceed(&rq)) { rayQueryInitialize(&rq2, scene, ray); }"));
        assert!(ends("while (rayQueryProceed(&rq)) { rayQueryConfirmIntersection(&rq); }"));
    }

    /// A count reaches its bound only in integers: past 2^24 a float and
    /// one more are the same float. `++` and a step with `u` or `i` are an
    /// integer's alone, which WGSL refuses on a float; behind a bare number
    /// the counter's declared type or its first value has to say it.
    #[test]
    fn a_count_in_floats_is_not_an_ending_form() {
        assert!(!ends("for (var t = 0.0; t < 1e9; t += 1) { }"));
        assert!(!ends("for (var t = 0f; t < far; t += 1) { }"));
        assert!(!ends("for (var t = 1e3; t < far; t += 1) { }"));
        assert!(!ends("for (var t = 0x1p4; t < far; t += 1) { }"));
        assert!(!ends("for (var t = f32(first); t < far; t += 2) { }"));
        assert!(!ends("for (var t: f32 = 0; t < far; t += 1) { }"));
        // nothing here says what `first` is
        assert!(!ends("for (var t = first; t < far; t += 1) { }"));
        assert!(!ends("for (var t = -first; t <= first; t += 1) { }"));
        assert!(ends("for (var i = 0; i < n; i += 1) { }"));
        assert!(ends("for (var i = -3; i <= 3; i += 2) { }"));
        assert!(ends("for (var i = 0x1f; i < n; i += 1) { }"));
        assert!(ends("for (var i: u32 = first; i < n; i += 1) { }"));
        assert!(ends("for (var i : i32 = first; i < n; i += 1) { }"));
        assert!(ends("for (var k = i32(index); k < 144; k += 64) { }"));
        assert!(ends("for (var i = first; i < n; i++) { }"));
        assert!(ends("for (var i = lid.x; i < 128u; i += 16u) { }"));
        // what the two steps rest on
        let refused = |wgsl: &str| {
            naga::front::wgsl::parse_str(wgsl).map_or(true, |module| {
                naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                    .validate(&module)
                    .is_err()
            })
        };
        assert!(refused("fn f() { var t = 0.0; t++; }"));
        assert!(refused("fn f() { var t = 0.0; t += 1u; }"));
        assert!(refused("fn f() { var t = 0.0; t += 1i; }"));
        assert!(!refused("fn f() { var t = 0u; t++; t += 1u; }"));
        assert!(!refused("fn f() { var t = 0.0; t += 1; }"));
    }

    /// The loops that end for a reason their form does not show: the file,
    /// the header, how many of them the file has, and why they end.
    const ENDING: &[(&str, &str, usize, &str)] = &[
        (
            "shaders/skin_depth.wgsl",
            "while (a < b)",
            1,
            "binary search among at most 2 MiB of mesh data: each miss shrinks the half-open interval",
        ),
        (
            "shaders/skin_depth.wgsl",
            "for (var i = 128u*id.x + lane; i < count; i += 128u*size.x)",
            1,
            "18 to 38 groups step by at least 2304 through at most 65536 commands",
        ),
        (
            "shaders/skin_depth.wgsl",
            "for (var i = skip + lane; i < normal * WIDTH; i += 128u)",
            1,
            "a range covers at most 65536 five-word commands, traversed in steps of 128",
        ),
        (
            "shaders/skin_depth.wgsl",
            "for (var q = lane; q*32u < count; q += 128u)",
            1,
            "at most 2048 mask words cover 65536 commands; q increases by 128",
        ),
        (
            "shaders/skin_depth.wgsl",
            "while (skip_groups < groups && atomicLoad(&bins[skip_groups]) == 0u)",
            1,
            "skip_groups increases to groups, at most 32 as step is at least min(cap / 32, 4096)",
        ),
        (
            "shaders/skin_depth.wgsl",
            "for (var i = first; i < end && taken < budget; i += 32u)",
            1,
            "end is at most 65536 and i increases by 32",
        ),
        (
            "shaders/skin_depth.wgsl",
            "while (b != 0u && taken < budget)",
            1,
            "each run increments taken toward a budget of at most 32 and removes at least one set bit or breaks",
        ),
        (
            "shaders/skin_depth.wgsl",
            "for (var k = lane; k < limit*32u; k += 128u)",
            1,
            "limit is 32 and k advances by 128 through 1024 lanes",
        ),
        (
            "shaders/skin_depth.wgsl",
            "while (kept < r.z && jobs < job_limit)",
            1,
            "each pass breaks or increments kept and jobs to at most 32 and 256 respectively",
        ),
        (
            "shaders/common.wgsl",
            "for (; boxes != 0u; boxes &= boxes - 1u)",
            1,
            "each pass clears the lowest set bit of a 32-bit word",
        ),
        (
            "shaders/common.wgsl",
            "for (var held = probe_word(k, count, tiles, cell); held != 0u; held &= held - 1u)",
            1,
            "each pass clears the lowest set bit of a 32-bit word",
        ),
        (
            "shaders/common.wgsl",
            "for (var i = next_light(&lights); i >= 0; i = next_light(&lights))",
            3,
            "`next_light` clears a bit of the walk's 64 at each call, and gives -1 once none is left",
        ),
        (
            "shaders/common.wgsl",
            "for (var i = next_light(&spots); i >= 0; i = next_light(&spots))",
            4,
            "`next_light`, as above",
        ),
        (
            "shaders/common.wgsl",
            "while (bits == 0u && k < end)",
            1,
            "`k` goes up by one at each pass, to `end` at most, 128",
        ),
        (
            "shaders/env.wgsl",
            "for (var i = next_light(&lights); i >= 0; i = next_light(&lights))",
            2,
            "`next_light` (common.wgsl), as there",
        ),
        (
            "shaders/env.wgsl",
            "while (j > 0 && zs[j - 1] > gn.z)",
            1,
            "an insertion sort's step: `j` goes down by one at each pass, to 0 at most",
        ),
        (
            "shaders/object.wgsl",
            "for (var i = next_light(&lights); i >= 0; i = next_light(&lights))",
            3,
            "`next_light` (common.wgsl), as there",
        ),
        (
            "shaders/object.wgsl",
            "for (var i = next_light(&spots); i >= 0; i = next_light(&spots))",
            3,
            "`next_light` (common.wgsl), as there",
        ),
        (
            "shaders/object.wgsl",
            "for (var b = have - 1u; b > want; b--)",
            1,
            "entered with `have > want`: `b` goes down by one to `want`",
        ),
        (
            "shaders/object.wgsl",
            "for (var base_slot = 0u; base_slot < n; base_slot += BLEND_SLOTS)",
            1,
            "blend_walk keeps at most 42 keys and advances by six slots at a time",
        ),
        (
            "shaders/object.wgsl",
            "for (var left = n; left > 0u; left--)",
            1,
            "blend_cut_deep visits at most 42 slots, decreasing left to zero",
        ),
        (
            "shaders/fog.wgsl",
            "loop",
            2,
            "each leaves when `next_light` gives -1, which it does once the walk's 64 bits are cleared",
        ),
        (
            "shaders/oit_stochastic.wgsl",
            "for (var dy = -radius; dy <= radius; dy += 1)",
            1,
            "an i32 count: radius is the enclosing loop's own count, from 1 to 2",
        ),
        (
            "shaders/oit_stochastic.wgsl",
            "for (var dx = -radius; dx <= radius; dx += 1)",
            1,
            "an i32 count: radius is the enclosing loop's own count, from 1 to 2",
        ),
        (
            "shaders/smaa.wgsl",
            "loop",
            6,
            "SMAA's searches: the diagonal ones count their steps to `MAX_SEARCH_STEPS_DIAG`, the others move the \
             coordinate two texels at each pass towards an end a fixed number of steps away",
        ),
        (
            "shaders/looks.wgsl",
            "while (min_v < 255u && cumulated[min_v] < min_c)",
            1,
            "`min_v` goes up by one at each pass, to 255 at most",
        ),
        (
            "shaders/looks.wgsl",
            "while (max_v > 0u && cumulated[max_v] > max_c)",
            1,
            "`max_v` goes down by one at each pass, to 0 at most",
        ),
        (
            "shaders/gtao.wgsl",
            "for (var shift = 5u; shift < 6u; shift--)",
            1,
            "six passes, 5 down to 0: the unsigned counter then wraps past 6",
        ),
        (
            "shaders/cull.wgsl",
            "for (var base = 0u; base < n; base += 256u)",
            1,
            "n is the classify workgroups, a 32-bit count of faces over 128: under 2^25, which 256 more cannot wrap",
        ),
        (
            "shaders/contact_shadows_filter.wgsl",
            "for (var k = i32(index); k < TILE * TILE; k += 64)",
            1,
            "TILE is a constant, 12: by 64 from under 64 to 144",
        ),
        (
            "shaders/histogram.wgsl",
            "for (var j = lid.y; j < ROWS; j += 16u)",
            1,
            "ROWS is a constant, 72: by 16 from under 16",
        ),
        (
            "shaders/histogram.wgsl",
            "for (var i = lid.x; i < COLS; i += 16u)",
            1,
            "COLS is a constant, 128: by 16 from under 16",
        ),
        (
            "shaders/cull.wgsl",
            "for (var off = 1u; off < 256u; off <<= 1u)",
            1,
            "the offset doubles from 1: eight passes",
        ),
        (
            "shaders/cull.wgsl",
            "for (var off = 1u; off < 128u; off <<= 1u)",
            1,
            "the offset doubles from 1: seven passes",
        ),
        (
            "shaders/exposure.wgsl",
            "for (var n = 128u; n > 0u; n >>= 1u)",
            1,
            "the count halves from 128: eight passes shared by both reductions",
        ),
        (
            "exposure.rs",
            "for (var k = sg_lane; k < sg_count; k += sg_size)",
            2,
            "sg_size is the GPU subgroup width (>= 4) and sg_count <= 64",
        ),
        (
            "shaders/water_ocean.wgsl",
            "for (var len = 2u; len <= N; len = len << 1u)",
            1,
            "the length doubles from 2 to `N`, 256",
        ),
        (
            "water_ocean_gpu.rs",
            "for (var half = 2u; half <= reg_max_half; half = half << 1u)",
            1,
            "half doubles from 2 up to reg_max_half <= 128",
        ),
        (
            "water_ocean_gpu.rs",
            "for (var len = span << 1u; len <= N; len = len << 1u)",
            1,
            "len doubles from 2 * span up to N (256)",
        ),
        (
            "shaders/rt_pose.wgsl",
            "while (hi - lo > 1u)",
            1,
            "a binary search: `mid` is strictly between the two, and one of them takes it",
        ),
        (
            "shaders/rt_lights.wgsl",
            "for (var i = next_light(&walk); i < MAX_LIGHTS; i = next_light(&walk))",
            2,
            "its `next_light` clears a bit of the set's 64 at each call, and gives `MAX_LIGHTS` once none is left",
        ),
        (
            "shaders/rt_lights.wgsl",
            "for (var i = next_light(&near); i < MAX_LIGHTS; i = next_light(&near))",
            3,
            "`next_light`, as above",
        ),
        (
            "shaders/rt_lights.wgsl",
            "for (; sent < samples; sent++)",
            1,
            "a count upwards whose body only sets `sent` to 2 as it leaves",
        ),
        (
            "shaders/frame_gen.wgsl",
            "for (var s = step_scale; s <= break_dist && keep; s += step_scale)",
            1,
            "`step_scale` is a texel's length, above 0, and `break_dist` at most 0.71: a few thousand passes at most",
        ),
    ];

    /// The loops of a source file (`name`, under `src`) that neither end by
    /// their form nor are listed in [`ENDING`], whose uses are counted in
    /// `listed`. Of a Rust source, only the loops written in WGSL.
    fn unproven(name: &str, text: &str, wgsl: bool, listed: &mut [usize]) -> Vec<String> {
        let mut unknown = Vec::new();
        for l in loops(text) {
            // (a Rust `for` has neither behind its parenthesis, however the
            // WGSL one is spaced)
            let wgsl_for = l
                .header
                .strip_prefix("for (")
                .map(str::trim_start)
                .is_some_and(|h| h.starts_with("var ") || h.starts_with(';'));
            if !wgsl && !wgsl_for {
                continue;
            }
            if ends_by_its_form(&l) {
                continue;
            }
            match ENDING.iter().position(|(file, header, ..)| *file == name && *header == l.header) {
                Some(i) => listed[i] += 1,
                None => unknown.push(format!("{name}:{}: {}", l.line, l.header)),
            }
        }
        unknown
    }

    /// No loop of this crate's shaders is infinite, which
    /// [`ComputeModules::create_compute_module`] relies on: each is a count
    /// upwards or a ray query's walk ([`ends_by_its_form`]), or is listed in
    /// [`ENDING`] with why it ends. The `.wgsl` files, and the loops written
    /// in WGSL inside the Rust sources (a `for (var …` or `for (; …`).
    #[test]
    fn every_loop_of_the_shaders_ends() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src.clone()];
        let mut unknown = Vec::new();
        let mut listed = vec![0usize; ENDING.len()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("source folder").filter_map(Result::ok) {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                // (this file's own tests write loops that do not end)
                if path.file_name().is_some_and(|n| n == "compute_modules.rs") {
                    continue;
                }
                let wgsl = path.extension().is_some_and(|e| e == "wgsl");
                if !wgsl && path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let name = path.strip_prefix(&src).expect("under src").to_string_lossy().replace('\\', "/");
                let text = std::fs::read_to_string(&path).expect("source file");
                unknown.extend(unproven(&name, &text, wgsl, &mut listed));
            }
        }
        assert!(
            unknown.is_empty(),
            "loops that are not a plain count upwards: check that each ends, then list it in ENDING with why: {unknown:#?}"
        );
        let other: Vec<_> = ENDING
            .iter()
            .zip(&listed)
            .filter(|(e, seen)| e.2 != **seen)
            .map(|(e, seen)| format!("{}: `{}` {} times, {seen} found", e.0, e.1, e.2))
            .collect();
        assert!(
            other.is_empty(),
            "ENDING no longer counts the shaders' loops (check a new one before counting it): {other:#?}"
        );
    }
}
