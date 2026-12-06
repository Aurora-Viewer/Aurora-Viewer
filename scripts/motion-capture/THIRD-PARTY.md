# Motion capture companion

The companion runs the Google MediaPipe body, hand and face models on this
computer. It starts when you request tracking. Setup gets the locked Python
packages from PyPI. The Viewer package includes neither this setup nor the
Python runtime, models or installed dependencies.

- MediaPipe and OpenCV use Apache-2.0. The OpenCV wheel also contains FFmpeg
  (LGPL-2.1), and the desktop Linux wheel also contains Qt (LGPL-3.0).
- The Python runtime is installed separately under its Python Software
  Foundation license. Base packages include NumPy (BSD-3-Clause) and Pillow
  (MIT-CMU). Each upstream wheel retains its own license files and metadata.
  The lock files identify the exact dependency versions and archive hashes.
- The optional web-video tools (yt-dlp, Deno and an external FFmpeg) and
  optional RTMPose ONNX weights are installed separately. Website links
  access the chosen website. Use media you have permission to process.

Upstream terms and model information:

- MediaPipe packages: https://pypi.org/project/mediapipe/0.10.21/
- Google model cards: https://github.com/google-ai-edge/mediapipe/blob/master/docs/solutions/models.md
- OpenCV wheel notices: https://pypi.org/project/opencv-contrib-python/4.11.0.86/#licensing
- Python license: https://docs.python.org/3.12/license.html

The downloader installs upstream wheels directly. A separate distributor
who mirrors or repackages wheels, weights or optional executables must
follow the terms of those specific files.
