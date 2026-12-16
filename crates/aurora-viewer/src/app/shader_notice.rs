//! The shader notice in the app (`ui/shader_notice.rs`): what the renderer's
//! last frame says of its pipelines, given to the interface.

use super::App;
use aurora_render::ShaderWork;

/// `AURORA_DEMO_SHADER_NOTICE=compiling` or `loading`: the demo shows that
/// notice all the time, for the captures (docs/TESTING.md).
fn demo_notice() -> Option<ShaderWork> {
    static ASKED: std::sync::OnceLock<Option<ShaderWork>> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| demo_notice_of(std::env::var("AURORA_DEMO_SHADER_NOTICE").ok().as_deref()))
}

fn demo_notice_of(value: Option<&str>) -> Option<ShaderWork> {
    match value {
        Some("compiling") => Some(ShaderWork::Compiling),
        Some("loading") => Some(ShaderWork::Loading),
        _ => None,
    }
}

impl App {
    /// At each frame, before the interface is drawn.
    pub(super) fn follow_shader_notice(&mut self, ctx: &egui::Context) {
        let work = self.last_render.shader_work.or_else(|| demo_notice().filter(|_| self.demo));
        let work = self.shader_notice.follow(work, ctx.input(|i| i.time));
        crate::ui::shader_notice::set(ctx, work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_variable_names_one_of_the_two_notices() {
        assert_eq!(demo_notice_of(Some("compiling")), Some(ShaderWork::Compiling));
        assert_eq!(demo_notice_of(Some("loading")), Some(ShaderWork::Loading));
        assert_eq!(demo_notice_of(Some("1")), None);
        assert_eq!(demo_notice_of(None), None);
    }
}
