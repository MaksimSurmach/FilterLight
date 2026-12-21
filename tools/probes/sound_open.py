"""Synthetic, per-file observation only. See docs/testing/platforms-04.md."""

import ctypes
import os
from pathlib import Path
import select
import struct
import subprocess
import sys
import tempfile
import wave


def read_fixture(path, count):
    for _ in range(count):
        with path.open("rb") as sound:
            if sound.read(4) != b"RIFF":
                raise ValueError("Invalid fixture")


def trials(path, sample):
    # A separate process stands in for the expected reader. The observer
    # itself is a known unrelated reader, as during local verification.
    for count in (1, 16):
        subprocess.run(
            [sys.executable, "-I", "-c",
             f"for _ in range({count}):\n with open('probe.wav','rb') as f: f.read(4)"],
            cwd=path.parent, timeout=5, check=True,
        )
        signals = sample()
        print(f"child opens={count} signals={signals} missed={max(0, count - signals)}")
    read_fixture(path, 1)
    print(f"unrelated opens=1 false_candidates={sample()}")


def linux(path):
    libc = ctypes.CDLL(None, use_errno=True)
    in_open = 0x20  # <sys/inotify.h>
    fd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
    if fd < 0:
        raise OSError(ctypes.get_errno(), "inotify_init1")
    try:
        watch = libc.inotify_add_watch(fd, os.fsencode(path), in_open)
        if watch < 0:
            raise OSError(ctypes.get_errno(), "inotify_add_watch")

        def sample():
            if not select.select([fd], [], [], 0.25)[0]:
                return 0
            # A single inode watch has no variable-length filename.
            records = os.read(fd, 4096)
            for wd, mask, _, size in struct.iter_unpack("=iIII", records):
                if wd != watch or mask != in_open or size:
                    raise ValueError("Unexpected event or lost watch")
            return len(records) // 16

        read_fixture(path, 1)
        if sample() != 1:
            raise ValueError("Open control failed")
        trials(path, sample)
    finally:
        os.close(fd)


def macos(path):
    with path.open("r+b", buffering=0) as sound, select.kqueue() as queue:
        event = select.kevent(
            sound.fileno(), filter=select.KQ_FILTER_VNODE,
            flags=select.KQ_EV_ADD | select.KQ_EV_CLEAR,
            fflags=select.KQ_NOTE_WRITE | select.KQ_NOTE_ATTRIB,
        )
        queue.control([event], 0)

        def sample():
            events = queue.control([], 1, 0.25)
            for item in events:
                if item.flags & select.KQ_EV_ERROR:
                    raise ValueError("Vnode watch failed")
                print(f"vnode flags={item.fflags:#x}")
            return len(events)

        trials(path, sample)
        sound.seek(-1, os.SEEK_END)
        sound.write(b"\x01")
        if not sample():
            raise ValueError("Write control failed")


def main():
    if sys.platform not in ("linux", "darwin") or os.geteuid() == 0 or len(sys.argv) != 1:
        sys.exit("Run without arguments as a regular Linux or macOS user.")
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "probe.wav"
        with wave.open(str(path), "wb") as sound:
            sound.setparams((1, 2, 8000, 0, "NONE", "NONE"))
            sound.writeframes(bytes(160))
        (linux if sys.platform == "linux" else macos)(path)
        print("control passed")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.SubprocessError, wave.Error) as error:
        sys.exit(f"Discard run. Check temporary storage and OS support ({type(error).__name__}).")
