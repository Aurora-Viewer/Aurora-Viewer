# Synthetic audio fixtures

Original synthetic tones generated with FFmpeg (libvorbis). They contain no
grid or user assets.

`abrupt-tone.ogg` is a 120 ms, 440 Hz mono cosine at 44.1 kHz, amplitude
0.6, cut without an envelope. It reproduces nonzero decoded clip boundaries
and Vorbis edge ringing for issue #1653.

```sh
ffmpeg -f lavfi -i 'aevalsrc=0.6*cos(2*PI*440*t):s=44100:d=0.12' -c:a libvorbis -q:a 5 -map_metadata -1 abrupt-tone.ogg
```

`stereo-48k.ogg` and `stereo-128k.ogg` are 100 ms of a 440 Hz (left) and
660 Hz (right) sine, amplitude 0.5, at 48 kHz and 128 kHz; `three-channels.ogg`
is 50 ms of 440, 550 and 660 Hz sines at 44.1 kHz. They are sound assets in
formats the upload never makes, read as the Legacy Viewer reads them (issue
#3766).

```sh
ffmpeg -f lavfi -i 'aevalsrc=0.5*sin(2*PI*440*t)|0.5*sin(2*PI*660*t):s=48000:d=0.1' -c:a libvorbis -q:a 0 -map_metadata -1 stereo-48k.ogg
ffmpeg -f lavfi -i 'aevalsrc=0.5*sin(2*PI*440*t)|0.5*sin(2*PI*660*t):s=128000:d=0.1' -c:a libvorbis -q:a 0 -map_metadata -1 stereo-128k.ogg
ffmpeg -f lavfi -i 'aevalsrc=0.5*sin(2*PI*440*t)|0.5*sin(2*PI*550*t)|0.5*sin(2*PI*660*t):s=44100:d=0.05' -c:a libvorbis -q:a 0 -map_metadata -1 three-channels.ogg
```

`icecast-intro.mp3` is a 0.4 s, 440 Hz mono tone at 44.1 kHz with an ID3v2
header and a Xing/Info length. `icecast-intro-id3v1.mp3` is the same file
with a trailing ID3v1 tag. `icecast-intro-noxing.mp3` is the same tone
without Xing or ID3. `icecast-live.mp3` is a 0.6 s, 660 Hz mono tone at
44.1 kHz. `icecast-live-48k.mp3` is a 0.6 s stereo tone at 48 kHz. The
tests concatenate an intro and a live file on a non-seekable reader, the
way an Icecast mount plays a short MP3 intro and then the broadcast.

```sh
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=44100:duration=0.4' -ac 1 -c:a libmp3lame -b:a 128k icecast-intro.mp3
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=44100:duration=0.4' -ac 1 -c:a libmp3lame -b:a 128k -write_xing 0 -id3v2_version 0 icecast-intro-noxing.mp3
ffmpeg -f lavfi -i 'sine=frequency=660:sample_rate=44100:duration=0.6' -ac 1 -c:a libmp3lame -b:a 128k icecast-live.mp3
ffmpeg -f lavfi -i 'sine=frequency=660:sample_rate=48000:duration=0.6' -ac 2 -c:a libmp3lame -b:a 192k icecast-live-48k.mp3
```
