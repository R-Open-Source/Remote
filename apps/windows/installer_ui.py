"""Exercise the actual Chinese Inno wizard, only inside the Windows CI fixture."""

import ctypes as c
import os
import subprocess
import time
from ctypes import wintypes as wt

user = c.WinDLL("user32", use_last_error=True)
callback = c.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
user.EnumChildWindows.argtypes = (wt.HWND, callback, wt.LPARAM)
user.SendMessageW.argtypes = (wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
user.PostMessageW.argtypes = user.SendMessageW.argtypes
user.GetClassNameW.argtypes = (wt.HWND, wt.LPWSTR, c.c_int)
user.GetWindowThreadProcessId.argtypes = (wt.HWND, c.POINTER(wt.DWORD))
user.IsWindowVisible.argtypes = (wt.HWND,)
user.IsWindowEnabled.argtypes = (wt.HWND,)
user.GetDlgItem.argtypes = (wt.HWND, c.c_int)
user.GetDlgItem.restype = wt.HWND
WM_GETTEXT, WM_SETTEXT, WM_CLOSE, BM_CLICK = 13, 12, 16, 245


def pid(hwnd):
    value = wt.DWORD()
    user.GetWindowThreadProcessId(hwnd, c.byref(value))
    return value.value


def kind(hwnd):
    buf = c.create_unicode_buffer(128)
    user.GetClassNameW(hwnd, buf, len(buf))
    return buf.value


def text(hwnd):
    buf = c.create_unicode_buffer(2048)
    user.SendMessageW(hwnd, WM_GETTEXT, len(buf), c.addressof(buf))
    return buf.value


def set_path(edit, path):
    buf = c.create_unicode_buffer(str(path))
    user.SendMessageW(edit, WM_SETTEXT, 0, c.addressof(buf))
    if text(edit) != str(path):
        raise RuntimeError("Could not set directory in the test wizard")


def visible(parent=None):
    handles = []
    user.EnumChildWindows(parent, callback(lambda h, _: handles.append(h) or True), 0)
    return [h for h in handles if user.IsWindowVisible(h)]


def wait(lookup, label):
    end = time.monotonic() + 20
    while time.monotonic() < end:
        if value := lookup():
            return value
        time.sleep(0.1)
    raise TimeoutError(label)


def control(parent, classes, label=""):
    return wait(
        lambda: next(
            (
                h
                for h in visible(parent)
                if kind(h) in classes and user.IsWindowEnabled(h) and label in text(h)
            ),
            None,
        ),
        f"Missing {label or classes} in {kind(parent)}",
    )


def click(parent, label):
    # Native Yes/No buttons follow Windows' language on some runners.
    default_id = {"是": 6, "否": 7}.get(label)
    button = default_id and user.GetDlgItem(parent, default_id)
    if not button:
        button = control(parent, ("TNewButton", "Button"), label)
    if not user.PostMessageW(button, BM_CLICK, 0, 0):
        raise c.WinError(c.get_last_error())


def check_wizard(setup, version, parent):
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise RuntimeError("The wizard check needs a disposable Windows VM")
    target = parent / "ROpenSource" / "Remote"
    edits = ("TNewPathEdit", "TNewEdit", "Edit")
    launcher = subprocess.Popen([setup, "/SP-", "/LANG=zh_CN", "/NORESTART"])
    owner = None
    try:
        wizard = wait(
            lambda: next(
                (
                    h
                    for h in visible()
                    if kind(h) == "TWizardForm" and f"Remote {version}" in text(h)
                ),
                None,
            ),
            "Missing Remote setup wizard",
        )
        owner = pid(wizard)
        # The Inno loader launches the wizard in a child process. Never send
        # input to unrelated windows, even if they have a matching title.
        if owner != launcher.pid:
            parent_id = subprocess.check_output(
                [
                    "powershell.exe",
                    "-NoProfile",
                    "-Command",
                    f"(Get-CimInstance Win32_Process -Filter 'ProcessId={owner}').ParentProcessId",
                ],
                text=True,
                timeout=15,
            )
            if int(parent_id) != launcher.pid:
                raise RuntimeError("Unexpected setup process")

        def modal():
            # Inno's extra Delphi TApplication window is always visible.
            return next(
                (
                    h
                    for h in visible()
                    if pid(h) == owner and kind(h) in ("TSelectFolderForm", "#32770")
                ),
                None,
            )

        edit = control(wizard, edits)
        for selected in (target.parent / "Rime", target.parent, parent):
            click(wizard, "浏览")
            picker = wait(modal, "Folder picker did not open")
            set_path(control(picker, edits), selected)
            click(picker, "确定")
            wait(
                lambda: not modal() and text(edit) == str(target), "Wrong Browse result"
            )
        print("PASS Browse shows final path before Next", target, flush=True)

        # An unrelated directory at the actual destination must still warn.
        target.mkdir()
        click(wizard, "下一步")
        warning = wait(modal, "No warning for an existing destination")
        wait(
            lambda: (
                "文件夹已存在" in text(warning)
                and any(str(target) in text(h) for h in visible(warning))
            ),
            "Unexpected existing-folder warning",
        )
        click(warning, "否")
        wait(lambda: not modal(), "Could not decline install")
        target.rmdir()
        print(
            "PASS unknown existing destination still requires confirmation", flush=True
        )

        for mode in ("browse", "type"):
            if mode == "type":
                set_path(edit, parent)
            click(wizard, "下一步")
            wait(
                lambda: modal() or not user.IsWindowVisible(edit),
                "Next did not advance",
            )
            if modal() or text(edit) != str(target):
                raise RuntimeError(f"Unexpected prompt or wrong path after {mode}")
            click(wizard, "上一步")
            wait(
                lambda: user.IsWindowVisible(edit), "Could not return to directory page"
            )
            print("PASS no parent folder warning after", mode, flush=True)
        user.PostMessageW(wizard, WM_CLOSE, 0, 0)
        click(wait(modal, "Missing cancel confirmation"), "是")
        if launcher.wait(timeout=30) != 2:
            raise RuntimeError("Expected cancellation before installation")
    except Exception:
        for window in visible():
            if pid(window) == owner:
                for h in [window, *visible(window)]:
                    print("Wizard control", kind(h), ascii(text(h)[:180]))
        raise
    finally:
        if launcher.poll() is None:
            subprocess.run(
                ["taskkill.exe", "/PID", str(launcher.pid), "/T", "/F"],
                check=False,
                timeout=15,
            )
            launcher.wait(timeout=15)
