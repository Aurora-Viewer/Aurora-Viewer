//! The DeleteItems dialog of an object's contents.
use super::*;

fn frame(ctx: &egui::Context, tool: &mut BuildTool, events: Vec<egui::Event>) -> Option<ContentsDelete> {
    let p = crate::theme::Theme::default().palette();
    let mut answer = None;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
        events,
        ..Default::default()
    };
    crate::ui::login::test_output(ctx.run_ui(input, |ui| {
        answer = show(ui.ctx(), &p, tool);
    }));
    answer
}

fn pending() -> ContentsDelete {
    ContentsDelete::new(
        Uuid::from_u128(1),
        vec![Uuid::from_u128(2), Uuid::from_u128(3)],
        String::new(),
        false,
    )
}

#[test]
fn asks_while_confirmation_is_on_and_deletes_at_once_when_off() {
    let mut tool = BuildTool::default();
    assert!(tool.confirm_contents_delete, "deletes are confirmed by default, like DeleteItems");
    assert_eq!(ask(&mut tool, pending()), None);
    assert_eq!(tool.ui.contents_delete, Some(pending()));
    let mut tool = BuildTool {
        confirm_contents_delete: false,
        ..Default::default()
    };
    assert_eq!(ask(&mut tool, pending()), Some(pending()));
    assert_eq!(tool.ui.contents_delete, None);
    // nothing selected: nothing to ask
    let mut tool = BuildTool::default();
    assert_eq!(
        ask(&mut tool, ContentsDelete::new(Uuid::from_u128(1), vec![], String::new(), true)),
        None
    );
    assert_eq!(tool.ui.contents_delete, None);
}

#[test]
fn the_dialog_waits_for_an_answer_and_escape_cancels() {
    let ctx = egui::Context::default();
    let mut tool = BuildTool::default();
    assert_eq!(frame(&ctx, &mut tool, vec![]), None, "no question, no dialog");
    tool.ui.contents_delete = Some(pending());
    for _ in 0..3 {
        assert_eq!(frame(&ctx, &mut tool, vec![]), None);
    }
    assert!(tool.ui.contents_delete.is_some(), "the question stays until answered");
    let escape = |pressed| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    assert_eq!(frame(&ctx, &mut tool, vec![escape(true), escape(false)]), None);
    assert!(tool.ui.contents_delete.is_none(), "Escape is Cancel: nothing deleted");
}

#[test]
fn an_open_window_question_goes_with_its_window() {
    let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let open = ContentsDelete::new(Uuid::from_u128(1), vec![Uuid::from_u128(2)], String::new(), true);
    for (listed, kept) in [(Some(Uuid::from_u128(1)), true), (Some(Uuid::from_u128(9)), false), (None, false)] {
        let mut tool = BuildTool::default();
        tool.ui.contents_delete = Some(open.clone());
        drop_if_window_gone(&mut tool, &world, listed);
        assert_eq!(tool.ui.contents_delete.is_some(), kept, "Open window on {listed:?}");
    }
    // Build › Contents closed: its question goes too
    let mut tool = BuildTool::default();
    tool.ui.contents_delete = Some(pending());
    drop_if_window_gone(&mut tool, &world, Some(Uuid::from_u128(1)));
    assert_eq!(tool.ui.contents_delete, None);
}
