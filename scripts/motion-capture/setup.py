"""Install the separately distributed motion capture worker for the current user."""

import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
from time import monotonic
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


def progress(stage):
    if path := os.environ.get("AURORA_MOTION_PROGRESS_FILE"):
        Path(path).write_text(stage, encoding="ascii")


def check_packages(python):
    command = [str(python), "-I", "-m", "pip", "--isolated", "check"]
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    print(result.stdout, end="", flush=True)
    if not result.returncode:
        return
    # The pinned universal2 wheel contains an ARM slice but its WHEEL file
    # declares only x86_64 (MediaPipe #6112). Keep all other pip errors fatal.
    if (platform.system(), platform.machine()) == ("Darwin", "arm64") and result.stdout.strip() == (
        "mediapipe 0.10.21 is not supported on this platform"
    ):
        print("Checking the pinned MediaPipe universal2 wheel with native model initialization.", flush=True)
        return
    result.check_returncode()


@contextmanager
def installation_lock(root, name=".install-lock"):
    # The OS releases the lock even when the process is killed. Keep the file
    # in place so concurrent launches always lock the same file.
    with (root / name).open("a+b") as guard:
        guard.seek(0)
        try:
            if os.name == "nt":
                import msvcrt
                msvcrt.locking(guard.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(guard, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            raise RuntimeError("Another installation is running or the lock is unavailable.") from error
        yield


def install(root, lock, source):
    root.mkdir(parents=True, exist_ok=True)
    with installation_lock(root):
        receipt = root / "ready"
        repair = root / "repair-packages"
        reinstall = receipt.is_file() or repair.is_file()
        receipt.unlink(missing_ok=True)
        package_start = monotonic()
        progress("packages")
        environment = root / "venv"
        if environment.is_symlink() or environment.is_junction():
            raise RuntimeError("The tracking virtual environment must be a local directory.")
        python = environment / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
        try:
            pip_works = python.is_file() and subprocess.run(
                [str(python), "-I", "-m", "pip", "--version"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False,
            ).returncode == 0
        except OSError:
            pip_works = False
        if not pip_works:
            venv.EnvBuilder(with_pip=True, clear=True).create(environment)
        subprocess.run(
            [str(python), "-I", "-m", "pip", "--isolated", "install",
             "--disable-pip-version-check", "--progress-bar", "off", "--no-cache-dir",
             "--no-compile", "--require-hashes",
             "--only-binary", ":all:", "--timeout", "25", "--retries", "2",
             *(["--force-reinstall"] if reinstall and pip_works else []),
             "--index-url", "https://pypi.org/simple",
             "-r", str(lock)],
            check=True,
        )
        verify_start = monotonic()
        print(f"Tracking packages installed in {verify_start - package_start:.1f} s.", flush=True)
        progress("verify")
        repair.touch()
        check_packages(python)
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
        # Last write, after both dependency verification and worker publication.
        receipt_pending = root / "ready.pending"
        receipt_pending.write_text("1", encoding="ascii")
        repair.unlink()
        receipt_pending.replace(receipt)
        print(f"Tracking models and packages verified in {monotonic() - verify_start:.1f} s.", flush=True)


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
