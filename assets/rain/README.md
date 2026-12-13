# Rain sounds

The loops of the rain (the rain prototype's ambience): field recordings from
Freesound, cut, levelled and converted for Aurora.

| File | Recording | Licence |
|---|---|---|
| `rain-light.ogg` | "Light Rain" by Jeffreys2, https://freesound.org/people/Jeffreys2/sounds/137022/ | CC0 1.0 |
| `rain-heavy.ogg` | "Ambiance Heavy Rain Loop" by DWOBoyle, https://freesound.org/people/DWOBoyle/sounds/136971/ | CC BY 4.0 |
| `rain-roof.ogg` | "Rain Indoor Cabin (loop)" by PhilllChabbb, https://freesound.org/people/PhilllChabbb/sounds/232731/ | CC0 1.0 |
| `thunder-*.ogg` | "Three mighty thunders in row" by Nimlos, https://freesound.org/people/Nimlos/sounds/522025/ | CC0 1.0 |
| `puddle-step-1..4.ogg` | "Walking through puddle" by NachtmahrTV, https://freesound.org/people/NachtmahrTV/sounds/553238/ | CC0 1.0 |
| `wet-step-1..3.ogg` | "Footsteps / walking on wet gravel (3 of 3)" by Dominik_W, https://freesound.org/people/Dominik_W/sounds/398686/ | CC0 1.0 |
| `snow-hush.ogg` | "Quiet_Snow_Forest.wav" by soundconvincer, https://freesound.org/people/soundconvincer/sounds/554933/ | CC BY 4.0 |
| `snow-step-1..6.ogg` | "Footstep in the Snow #1" (ID 0208) by gamin, BigSoundBank, https://bigsoundbank.com/on-snow-s0208.html | CC0 1.0 |

"Ambiance Heavy Rain Loop" is by DWOBoyle, licensed under Creative Commons
Attribution 4.0 (https://creativecommons.org/licenses/by/4.0/); changed as
below.

Changes: all are 48 kHz stereo Ogg Vorbis (quality 4), brought toward an RMS
level of -24 dBFS, peaks kept under -1 dBFS (light: -24.0 dBFS, heavy:
-30.2 dBFS, roof: -24.0 dBFS; the player makes up the difference). The light
loop is 60 s built from random pieces (1 to 2 s, from 0.8 s in) of its 7 s
recording, each crossfaded into the next over 0.4 s (equal power), the last
into the first, so that it loops without a seam or a short repeat; its
rumble below 150 Hz is taken out (second-order high-pass). The roof loop has
its rumble below 80 Hz taken out (second-order high-pass).

The thunder clips are five pieces of that one recording, 48 kHz mono Ogg
Vorbis (quality 5): `thunder-far` (1 to 12 s), `thunder-crack-1` (28.2 s,
18 s long), `thunder-crack-2` (60.7 s, 14 s), `thunder-double` (94.7 s,
18 s) and `thunder-roll` (125.5 s, 13 s). Its steady background (wind) is
taken out by noise reduction from a quiet stretch (77 to 82 s; the roll,
from the rain alone, 116 to 124 s), the rumble below 25 Hz by a high-pass;
each fades in over 20 ms and out over its last 4 to 6 s, peaks at -1 dBFS.

## Footsteps and the snowfall hush

The footsteps in puddles and on wet ground
(`crates/aurora-viewer/src/scene/footsteps.rs`) are cut as follows. The
steps are single steps at their original sample rate, mono, Ogg Vorbis
(quality 5): each from 15 ms before the step to where it dies away, with a
3 ms fade-in, a fade-out to silence (80 ms, shorter on short steps) and 30 ms
of silence after, at most 0.6 s. Puddle: 4 steps of the recording, starting
at 4.105, 4.755, 8.885 and 11.715 s. Wet gravel: 3 steps, starting at 7.765,
26.515 and 28.215 s. Each kind is levelled with one gain (its loudest step at
-3 dBFS), so its steps keep their relative loudness.

The hush while snow falls (`scene/snow_hush.rs`) is Aurora's own loop (an
earlier city snowfall recording sounded like rain). It comes from
soundconvincer's "Quiet_Snow_Forest" (quiet snowfall by a chalet in Quebec,
a calm evening; 44.1 kHz stereo, 723 s): 45 s from 235.0 s, the calmest stretch of the recording (every
second within 7 dB, no bird call, gust or knock). Changes: low-passed at
3 kHz (2 poles); looped without a seam by a 1.5 s equal-power crossfade of
the next 1.5 s into its start; normalised to a peak of -1 dBFS (+46 dB)
without limiting; then low-passed again at 800 Hz (two 2-pole passes), with
no new normalisation: at 3 kHz the recording's faint hiss, raised with it,
still sounded like rain, and the human picked the 800 Hz version by ear
(2026-12-13), a muffled stillness, quieter than the 3 kHz one. 44.1 kHz
stereo Ogg Vorbis, quality 5. Played with a low gain (`hush_gain`):
a hush is meant to be faint.

The snow steps are cut the same way, from BigSoundBank's
"Footstep in the Snow #1" (44.1 kHz mono WAV, 38.3 s). 6 steps, the long
ones with the softest sound (the least high crunch, for powder snow), starting
at 13.938, 22.668, 0.584, 7.942, 21.930 and 25.332 s, each ending before the
next sound of the recording; levelled together with one gain (+1.3 dB, the
loudest at -3 dBFS). Mono at 44.1 kHz, Ogg Vorbis quality 5.

## Wanted

Recordings the rain still needs. Each has an open slot in
`crates/aurora-viewer/src/scene/rain_sound.rs` with a fallback, so the
rain sounds complete without them; a recording filling a slot takes over
from its fallback. Same format as above: 48 kHz stereo Ogg Vorbis, a
seamless loop of 30 s or more with no recognisable repeat, levelled to
about -24 dBFS RMS with peaks under -1 dBFS, under CC0 or CC BY (credited
in the table above).

| File | What it should sound like | Until then |
|---|---|---|
| `rain-light.ogg` (replace) | Light rain outdoors: a soft, even patter. The current one sounds too much like a recording of a single spot. | the current loop |
| `rain-drizzle.ogg` (new) | Lighter still: sparse drips and a faint patter, the first drops of a shower. | the light loop |
| `rain-roof-light.ogg` (new) | Light rain on a roof, heard from inside. | the light loop, muffled |
| `rain-roof-drizzle.ogg` (new) | A drizzle heard from inside: drips off the eaves, an odd tap on the roof. | the light rain indoors |
