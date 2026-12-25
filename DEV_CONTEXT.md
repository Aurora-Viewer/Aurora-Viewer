# DEV_CONTEXT

## Scope
- PR #5764 (`feat/mouselook-free-pointer`): mouse-only first-person controls. Preserve ordinary mouselook, third-person drag capture and script clicks.
- Pushed and replied: `5e645adf9` (Controls yaw, two-button walking, zoom readout and session lens cleanup), `d6e340364` (turn keys during avatar steering).

## Follow-up changes (crates/aurora-viewer/src)
- Thread 5019642744: `app.rs` sets `free_turn` before the Game Controls snapshot; `agent.rs` uses the same flag for steering. `game_control/tests.rs` checks the packet axes for keys and the movement pad in both mouselook modes.
- Thread 5019642759: `camera/mod.rs` clears the session lens and restores the rendered FOV before flycam copies it, including raw joystick activation. The test renders the zoom first and checks the active and retained angles and ordinary framing.
- Pushed `ae9430802` (initial gesture, deferred press, gamepad and FOV changes) and `6b176e373` (test call signature). Four inline replies and one summary were posted. At that head, 11 of 29 threads were open, including nine new findings. No further replies or thread resolution in this pass.
- Current local scope: bug fixes only, mouse-only accessibility first. No new hover behavior. `app.rs`, `app/cursor_hold.rs` and `app/window_drag_cursor.rs` prevent camera capture, recentering, title-drag confinement and numeric scrub warping in free-pointer mouselook. Mark an eligible two-button walk on either press, not on the next frame.
- `app/click_pick.rs`: distinguish third person, gun and free pointer. Cancel old camera gestures and stale world presses before replay, including before GPU ticket creation. Keep releases and UI barriers. Added a queue regression test. Do not accept the suggestion to replay a third-person Alt focus as a free-pointer object press.
- Source fixes: close `restore_suppressed_sounds`, use `track_fov_limits`' change result before saving, share the test `Pending` initializer, and gate the test-only lens helper.
- RLVa FOV follow-up is local: accepted `setcam_fov=force` replaces held/free/gamepad transient lenses once; malformed, denied and non-force commands do not. Later user zoom remains available and is bounded by active `fovmin`/`fovmax`. Controls reads and writes use the effective RLVa angle and the same bounds; held right-button zoom uses those bounds too. `camera_force` now returns whether a force was applied, including repeats, and `forced_camera_fov` shares parsing with effective camera settings.

## Rebase and validation
- Rebased the branch onto the local `upstream/main` snapshot. Official camera/photo/flycam/RLVa changes were retained alongside the free-pointer changes; the obsolete `TASKS.md` was dropped because official `main` removed it.
- The aspect-dependent `free_lens` clamp is effective: `free_lens` persists across frames, `update_unrestricted` runs every frame, and `base_fov` subsequently consumes the corrected value after a window aspect change. The `max(min).min(max)` form is intentional because extreme window shapes can make the bounds cross and `f32::clamp` would panic.
- The user requested a commit and inline replies for the input and RLVa changes. Not built, tested or accepted; the user runs `aurora-tools.cmd`. No merge requested.
- Controls reads the effective angle before clearing a force. Retain the unedited session angle under temporary limits, clamp the first increment to the displayed starting angle, and use the actual viewport during the frame. Added regression cases for command acceptance, Controls and held zoom. Thread 5054142942 also covers gamepad handoff, which remains out of scope.
- The user chose only the RLVa forced-view/FOV fix from the remaining review findings; do not change shortcut conflicts or joystick zoom handoff. No hover behavior.
- Check free-pointer entry with a button held, focus return, window and number drags, right drag across reset/seat/teleport, rapid two-button releases and normal third-person orbit after a fresh press.
- Check mouse-only turns and GameControlData (yaw vs. strafe), own-avatar steering, Controls camera direction, disabling two-button walking, gamepad zoom readout and switching to and from flycam after zooming.
