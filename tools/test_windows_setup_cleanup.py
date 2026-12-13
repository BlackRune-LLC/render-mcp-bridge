"""Exercise the real Windows setup cleanup entry point on a private desktop.

Pass a debug build of Render Bridge. All executable copies, ownership records
and redirected user data are created under a temporary fixture directory.
"""

import argparse
import ctypes
from ctypes import wintypes
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import uuid

import pywintypes
import win32api
import win32con
import win32event
import win32file
import win32pipe
import win32process
import win32service

ACK = b"\x01"
NO_WINDOW = subprocess.CREATE_NO_WINDOW
WAIT_FINISHED = 0


def pipe():
    security = pywintypes.SECURITY_ATTRIBUTES()
    security.bInheritHandle = True
    return win32pipe.CreatePipe(security, 0)


def launch(executable, args, desktop, env, input_handle, output_handle):
    info = win32process.STARTUPINFO()
    info.lpDesktop = "WinSta0\\" + desktop
    info.dwFlags = win32con.STARTF_USESTDHANDLES
    info.hStdInput = input_handle
    info.hStdOutput = info.hStdError = output_handle
    process, thread, pid, _ = win32process.CreateProcess(
        str(executable),
        subprocess.list2cmdline([str(executable), *map(str, args)]),
        None, None, True, NO_WINDOW, env, str(executable.parent), info,
    )
    thread.Close()
    return process, pid


def wait(process, message):
    assert win32event.WaitForSingleObject(process, 5000) == WAIT_FINISHED, message


def dispose(process):
    if process is not None:
        if win32event.WaitForSingleObject(process, 0) != WAIT_FINISHED:
            win32api.TerminateProcess(process, 1)
            wait(process, "Could not stop the fixture child process")
        process.Close()


def image_id(handle):
    info = win32file.GetFileInformationByHandle(handle)
    return "-".join(format(info[index], "x") for index in (4, 8, 9))


def ready(pipe_handle):
    deadline = time.monotonic() + 5
    while not win32pipe.PeekNamedPipe(pipe_handle, 1)[1]:
        assert time.monotonic() < deadline, "Installed helper did not acknowledge"
        time.sleep(0.01)
    assert win32file.ReadFile(pipe_handle, 1)[1] == ACK


def map_image(handle):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateFileMappingW.argtypes = (
        wintypes.HANDLE, wintypes.LPVOID, wintypes.DWORD, wintypes.DWORD,
        wintypes.DWORD, wintypes.LPCWSTR,
    )
    kernel.CreateFileMappingW.restype = wintypes.HANDLE
    page_readonly = 0x02
    sec_image = 0x01000000
    mapping = kernel.CreateFileMappingW(int(handle), None, page_readonly | sec_image, 0, 0, None)
    if not mapping:
        raise ctypes.WinError(ctypes.get_last_error())
    return mapping


def scenario(image, root, keep_mapped, source_is_installed=False):
    root.mkdir()
    downloads = root / "Downloads"
    downloads.mkdir()
    installed = root / "Installation"
    installed.mkdir()
    local = root / "Local"
    local.mkdir()
    source = downloads / ("RenderBridge.exe" if source_is_installed else "Render Bridge (download).exe")
    other = downloads / "Unrelated.exe"
    app = installed / "RenderBridge.exe"
    for destination in (source, other, app):
        shutil.copyfile(image, destination)
    (installed / "render-bridge-install.owner").write_bytes(b"Render Bridge installer v1\n")
    with app.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").digest()
    (installed / "render-bridge-app.owner").write_bytes(b"Render Bridge app v1\n" + digest)
    if source_is_installed:
        (downloads / "render-bridge-install.owner").write_bytes(b"Render Bridge installer v1\n")
        (downloads / "render-bridge-app.owner").write_bytes(b"Render Bridge app v1\n" + digest)

    desktop_name = f"RBSetupCleanup_{uuid.uuid4().hex}"
    desktop = win32service.CreateDesktop(desktop_name, 0, 0x01ff, None)
    env = dict(os.environ, LOCALAPPDATA=str(local), TEMP=str(root), TMP=str(root))
    source_input, write_source = pipe()
    source_read, source_output = pipe()
    helper_read, helper_output = pipe()
    source_process = helper_process = None
    mapped = None
    try:
        source_process, source_pid = launch(
            source, ["cli", "call", "server_status", "--stdin"], desktop_name, env,
            source_input, source_output,
        )
        source_handle = win32file.CreateFile(str(source), win32con.GENERIC_READ, 7, None, 3, 0, None)
        try:
            identity = image_id(source_handle)
            mapped = map_image(source_handle)
        finally:
            source_handle.Close()
        helper_process, _ = launch(
            app, ["--finish-setup", installed, source_pid, source, identity, "close"],
            desktop_name, env, source_input, helper_output,
        )
        if source_is_installed:
            wait(helper_process, "Cleanup did not reject a second installed app as its source")
            assert win32process.GetExitCodeProcess(helper_process) != 0
            assert not win32pipe.PeekNamedPipe(helper_read, 1)[1]
            assert source.is_file(), "Cleanup affected a verified installation"
            return
        ready(helper_read)
        assert source.is_file(), "Setup was deleted before the source process exited"

        # Invalid CLI JSON exits before reading a credential or opening a socket.
        win32file.WriteFile(write_source, b"x")
        wait(source_process, "Source process did not exit")

        if not keep_mapped:
            # Keep the executable's image section alive briefly after the PID signals.
            # The old helper entered a modal warning at its first denied disposition.
            assert win32event.WaitForSingleObject(helper_process, 250) != WAIT_FINISHED
            assert source.is_file()
            win32api.CloseHandle(mapped)
            mapped = None
        wait(helper_process, "Cleanup helper blocked on the private desktop")
        status = win32process.GetExitCodeProcess(helper_process)
        notice = installed / "render-bridge-setup-cleanup.txt"
        if keep_mapped:
            assert status != 0, "Retaining the setup download must report cleanup failure"
            assert source.is_file()
            assert str(source) in notice.read_text(encoding="utf-8")
        else:
            assert status == 0, f"Setup cleanup exited with code {status}"
            assert not source.exists(), "The verified setup download was retained"
            assert not notice.exists(), "Successful cleanup left a warning"
        assert app.is_file(), "Cleanup affected the installed app"
        assert other.is_file(), "Cleanup affected another file in Downloads"
    finally:
        dispose(helper_process)
        dispose(source_process)
        if mapped is not None:
            win32api.CloseHandle(mapped)
        for handle in (source_input, write_source, source_read, source_output, helper_read, helper_output):
            handle.Close()
        desktop.CloseDesktop()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="render-bridge-cleanup-fixture-") as directory:
        root = Path(directory)
        image = options.image.resolve(strict=True)
        scenario(image, root / "released image", keep_mapped=False)
        print("Passed: hidden helper waits for the executable image section to release")
        scenario(image, root / "held image", keep_mapped=True)
        print("Passed: hidden helper exits and reports the retained path when Windows keeps the image mapped")
        scenario(image, root / "installed source", keep_mapped=False, source_is_installed=True)
        print("Passed: hidden helper refuses to remove the app from another verified installation")


if __name__ == "__main__":
    main()
