# Motion capture companion

The companion runs the Google MediaPipe body, hand and face models on this
computer. It starts when you request tracking. Setup gets the locked Python
packages from PyPI. The experimental Viewer includes this setup and worker
source. It downloads Python, models and dependencies only after consent.

- The pinned MediaPipe 0.10.21 wheel includes Google's legacy TFLite models
  and its Apache-2.0 package license. See the versioned model list below for
  model provenance and upstream model cards. OpenCV uses Apache-2.0. Its
  wheel also contains FFmpeg (LGPL-2.1), and the desktop Linux wheel also
  contains Qt (LGPL-3.0).
- Setup downloads the Python runtime from Astral's Python Build Standalone
  release and checks its SHA-256. The runtime retains the Python Software
  Foundation license and bundled notices. Base packages include NumPy (BSD-3-Clause) and Pillow
  (MIT-CMU). Each upstream wheel retains its own license files and metadata.
  The lock files identify the exact dependency versions and archive hashes.
- The optional web-video tools (yt-dlp, Deno and an external FFmpeg) and
  optional RTMPose ONNX weights are installed separately. Website links
  access the chosen website. Use media you have permission to process.

Upstream terms and model information:

- MediaPipe packages: https://pypi.org/project/mediapipe/0.10.21/
- Google model cards and model files for the pinned release: https://github.com/google-ai-edge/mediapipe/blob/v0.10.21/docs/solutions/models.md
- OpenCV wheel notices: https://pypi.org/project/opencv-contrib-python/4.11.0.86/#licensing
- Python license: https://docs.python.org/3.12/license.html
- Python Build Standalone runtime: https://github.com/astral-sh/python-build-standalone/releases/tag/20260807

The downloader installs upstream wheels directly. A separate distributor
who mirrors or repackages wheels, weights or optional executables must
follow the terms of those specific files.
