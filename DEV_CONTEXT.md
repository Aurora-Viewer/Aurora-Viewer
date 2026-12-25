# DEV_CONTEXT

## Scope
- PR #5764 (`feat/mouselook-free-pointer`): mouse-only first-person controls. Preserve ordinary mouselook, third-person drag capture and script clicks.
- Pushed and replied: `5e645adf9` (Controls yaw, two-button walking, zoom readout and session lens cleanup), `d6e340364` (turn keys during avatar steering).

## Follow-up changes (crates/aurora-viewer/src)
- Thread 5019642744: `app.rs` sets `free_turn` before the Game Controls snapshot; `agent.rs` uses the same flag for steering. `game_control/tests.rs` checks the packet axes for keys and the movement pad in both mouselook modes.
- Thread 5019642759: `camera/mod.rs` clears the session lens and restores the rendered FOV before flycam copies it, including raw joystick activation. The test renders the zoom first and checks the active and retained angles and ordinary framing.
- Latest CodeRabbit follow-up changes are local and unvalidated: `app.rs` cancels a right-button gesture when mouselook is toggled; `click_pick.rs` records whether a deferred press began in free-pointer mode and suppresses replay after a mode change; Gamepad zoom seeds from the existing free lens; Controls reflects RLVa FOV limits; an RLVa preference change clears transient mouselook lenses.

## Rebase and validation
- Rebased the branch onto the local `upstream/main` snapshot. Official camera/photo/flycam/RLVa changes were retained alongside the free-pointer changes; the obsolete `TASKS.md` was dropped because official `main` removed it.
- The aspect-dependent `free_lens` clamp is effective: `free_lens` persists across frames, `update_unrestricted` runs every frame, and `base_fov` subsequently consumes the corrected value after a window aspect change. The `max(min).min(max)` form is intentional because extreme window shapes can make the bounds cross and `f32::clamp` would panic.
- Branch's latest confirmed pushed commit before the current local edits: `fdb401247` (`Record rebase push status`).
- Current follow-up edits are not committed or pushed; no build, test run or human acceptance is claimed. The user runs `aurora-tools.cmd`. Review policy: push fixes before replying and leave thread resolution to CodeRabbit.
- Check mouse-only turns and GameControlData (yaw vs. strafe), own-avatar steering, Controls camera direction, disabling two-button walking, gamepad zoom readout and switching to and from flycam after zooming.
