"""Install the separately distributed motion capture worker for the current user."""

import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import venv


HERE = Path(__file__).resolve().parent
ENVIRONMENT = "v1"
PLATFORMS = {
    ("Windows", "x86_64"): ("core.txt", 238),
    ("Linux", "x86_64"): ("core.txt", 276),
    ("Darwin", "arm64"): ("core.txt", 221),
    ("Darwin", "x86_64"): ("x86_64-apple-darwin.txt", 293),
}


def configuration():
    system = platform.system()
    arch = platform.machine().lower()
    arch = {"amd64": "x86_64", "aarch64": "arm64"}.get(arch, arch)
    if (system, arch) not in PLATFORMS:
        raise RuntimeError(f"No locked package set for {system}/{arch}.")
    if sys.implementation.name != "cpython" or sys.version_info[:2] != (3, 12):
        raise RuntimeError("Launch setup with native CPython 3.12.")
    if system == "Linux":
        libc, version = platform.libc_ver()
        if libc != "glibc" or tuple(map(int, version.split(".")[:2])) < (2, 28):
            raise RuntimeError("Linux requires x86-64 and glibc 2.28 or newer.")
    if system == "Darwin" and int(platform.mac_ver()[0].split(".")[0]) < 13:
        raise RuntimeError("The locked macOS wheel set requires macOS 13 or newer.")
    if override := os.environ.get("AURORA_MOTION_INSTALL_ROOT"):
        root = Path(override)
        if not root.is_absolute():
            raise RuntimeError("The companion directory must be absolute.")
        return root, PLATFORMS[system, arch]
    folder = Path.home() / ".local" / "share"
    if system == "Windows":
        folder = Path(os.environ["LOCALAPPDATA"])
    elif system == "Darwin":
        folder = Path.home() / "Library" / "Application Support"
    elif (xdg := os.environ.get("XDG_DATA_HOME")) and Path(xdg).is_absolute():
        folder = Path(xdg)
    return folder / "AuroraMotionCapture" / ENVIRONMENT, PLATFORMS[system, arch]


def install(root, lock, source):
    root.mkdir(parents=True, exist_ok=True)
    # Exclusive file keeps two setup instances from writing the same venv.
    lock_file = root / ".installing"
    with lock_file.open("x"):
        pass
    try:
        environment = root / "venv"
        python = environment / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
        if not python.is_file():
            venv.EnvBuilder(with_pip=True).create(environment)
        subprocess.run(
            [str(python), "-I", "-m", "pip", "--isolated", "install",
             "--disable-pip-version-check", "--no-cache-dir", "--require-hashes",
             "--only-binary", ":all:", "--index-url", "https://pypi.org/simple",
             "-r", str(lock)],
            check=True,
        )
        subprocess.run([str(python), "-I", "-m", "pip", "--isolated", "check"], check=True)
        subprocess.run(
            [str(python), "-I", "-c",
             "import cv2, numpy, mediapipe, PIL\n"
             "with mediapipe.solutions.pose.Pose(model_complexity=1), "
             "mediapipe.solutions.hands.Hands(model_complexity=0), "
             "mediapipe.solutions.face_mesh.FaceMesh(refine_landmarks=True):\n"
             "    pass\n"],
            check=True,
        )
        # Publish the worker only once the environment has passed its checks.
        pending = root / "worker.py.pending"
        shutil.copyfile(source, pending)
        pending.replace(root / "worker.py")
    finally:
        lock_file.unlink()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--plan", action="store_true", help="show the plan without writing or downloading")
    parser.add_argument("--accept-licenses", action="store_true", help="confirm the upstream notices for this installation")
    args = parser.parse_args()
    root, (lock_name, download_mb) = configuration()
    source = HERE / "worker.py"
    if not source.is_file():
        source = HERE.parent.parent / "crates" / "aurora-viewer" / "src" / "webcam_capture.py"
    lock = HERE / lock_name
    if not source.is_file() or not lock.is_file():
        raise RuntimeError("Setup files are missing. Extract the complete companion source bundle.")
    print("Aurora Motion Capture Setup")
    print(f"Install directory: {root}")
    print(f"First install: approximately {download_mb} MB of packages, excluding Python itself.")
    print("Allow 1.5 GiB of free space for the environment and temporary files.")
    print((HERE / "THIRD-PARTY.md").read_text(encoding="utf-8"))
    if args.plan:
        return
    if not args.accept_licenses and input("Type INSTALL to download from PyPI and install the local worker: ").strip() != "INSTALL":
        print("Setup canceled.")
        return
    install(root, lock, source)
    print("Setup complete. Open Webcam and Video Motion Tracking in your motion-capture build.")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError, EOFError, subprocess.CalledProcessError) as error:
        print(f"Setup stopped: {error}", file=sys.stderr)
        sys.exit(1)
