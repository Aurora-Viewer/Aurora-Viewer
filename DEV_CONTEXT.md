# DEV_CONTEXT

## Scope
- PR #5764 (`feat/mouselook-free-pointer`): mouse-only first-person controls. Preserve ordinary mouselook, third-person drag capture and script clicks.
- Pushed and replied: `5e645adf9` (Controls yaw, two-button walking, zoom readout and session lens cleanup), `d6e340364` (turn keys during avatar steering).

## Follow-up changes (crates/aurora-viewer/src)
- Thread 5019642744: `app.rs` sets `free_turn` before the Game Controls snapshot; `agent.rs` uses the same flag for steering. `game_control/tests.rs` checks the packet axes for keys and the movement pad in both mouselook modes.
- Thread 5019642759: `camera/mod.rs` clears the session lens and restores the rendered FOV before flycam copies it, including raw joystick activation. The test renders the zoom first and checks the active and retained angles and ordinary framing.

## Validation
- No build, test run or human acceptance for these fixes. The user runs `aurora-tools.cmd`. Review policy: push fixes before replying and leave thread resolution to CodeRabbit.
- Check mouse-only turns and GameControlData (yaw vs. strafe), own-avatar steering, Controls camera direction, disabling two-button walking, gamepad zoom readout and switching to and from flycam after zooming.
