"""Refresh zarg screenshots on an unlocked Windows desktop.

Requires Pillow 11.2.1 or later, pywinauto, and built zarg and zarc binaries. The script opens
and controls windows on the current desktop; do not use the desktop during a
run. Workspace release binaries are preferred, followed by PATH.
Tab and Change commits action captures are added with lowercase suffixes.

    python -m pip install "Pillow>=11.2.1" pywinauto
    cargo build --release --bin zarg --bin zarc
    python scripts/update_zarg_screenshots_windows.py
    python scripts/update_zarg_screenshots_windows.py --output-dir DIR
"""

import ctypes
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

import update_zarg_screenshots as shared


class Node:
    ROLES = {
        "Button": "button",
        "MenuItem": "button",
        "Edit": "entry",
        "Hyperlink": "link",
        "ComboBox": "combo box",
        "CheckBox": "toggle button",
        "RadioButton": "toggle button",
        "Window": "frame",
    }

    def __init__(self, control):
        self.control = control

    def get_name(self):
        return self.control.element_info.name or ""

    def get_role_name(self):
        control_type = self.control.element_info.control_type
        return self.ROLES.get(control_type, control_type.lower())

    def get_editable_text_iface(self):
        return self

    def set_text_contents(self, value):
        self.control.iface_value.SetValue(str(value))
        return True


class WindowsAccessibility(shared.Accessibility):
    def __init__(self, process):
        from pywinauto import Desktop

        self.process = process
        self.desktop = Desktop(backend="uia")
        self.main_handle = None

    def frames(self):
        windows = [
            window
            for window in self.desktop.windows(
                process=self.process.pid, visible_only=True
            )
            if window.window_text()
        ]
        if self.main_handle is None:
            for window in windows:
                if "ZAR Archive Manager" in window.window_text():
                    self.main_handle = window.handle
                    break
        main = next(
            (window for window in windows if window.handle == self.main_handle), None
        )
        if main is not None:
            windows.remove(main)
            windows.insert(0, main)
        return [Node(window) for window in windows]

    def walk(self, node):
        if node.control.element_info.control_type == "TitleBar":
            return
        yield node
        for control in node.control.children():
            yield from self.walk(Node(control))

    def find(self, name, frame=0, role=None):
        if role == "toggle button":
            role = None
        return super().find(name, frame, role)

    def click(self, name, frame=0, role=None):
        from pywinauto.uia_defines import NoPatternInterfaceError

        node = self.wait(
            lambda: (
                candidate
                if (candidate := self.find(name, frame, role))
                and candidate.control.is_enabled()
                else None
            ),
            f"{name!r} to become enabled",
        )
        if role == "toggle button":
            self.frame(frame).control.set_focus()
            node.control.click_input()
        else:
            try:
                node.control.iface_invoke.Invoke()
            except NoPatternInterfaceError:
                node.control.click_input()
        time.sleep(0.2)

    def set_first_entry(self, value):
        entry = next(
            (
                node
                for node in self.walk(self.frame(1))
                if node.get_role_name() == "entry"
            ),
            None,
        )
        if entry is None:
            raise RuntimeError("Could not find the extraction destination")
        entry.set_text_contents(value)
        self.wait(
            lambda: entry.control.iface_value.CurrentValue == str(value),
            "extraction destination to update",
        )

    def choose_existing_file_ask(self):
        self.select_combo(3, "Ask")

    def select_combo(self, index, value):
        for attempt in range(3):
            frame = self.frame(1)
            combos = [
                node for node in self.walk(frame) if node.get_role_name() == "combo box"
            ]
            if len(combos) <= index:
                raise RuntimeError(f"Could not find combo box {index}")
            frame.control.set_focus()
            combos[index].control.click_input()
            time.sleep(0.5)
            if any(node.get_name() == value for node in self.walk(self.frame(1))):
                self.find(value, 1).control.click_input()
                time.sleep(0.2)
                return
        raise RuntimeError(f"Could not open combo box {index} to select {value!r}")


def capture_window(work, staging, name, title, process, env):
    from PIL import ImageGrab
    from pywinauto import Desktop

    time.sleep(0.4)
    windows = Desktop(backend="uia").windows(process=process.pid, visible_only=True)
    matching = [window for window in windows if title in window.window_text()]
    if len(matching) != 1:
        raise RuntimeError(
            f"Expected exactly one window containing {title!r}; "
            f"got {[window.window_text() for window in windows]}"
        )
    window = matching[0]
    window.set_focus()
    foreground_window = ctypes.windll.user32.GetForegroundWindow
    foreground_window.restype = ctypes.c_void_p
    if foreground_window() != window.handle:
        raise RuntimeError(f"Could not focus {title!r} for capture")
    time.sleep(0.2)
    rectangle = window.rectangle()
    image = ImageGrab.grab(
        bbox=(rectangle.left, rectangle.top, rectangle.right, rectangle.bottom),
        all_screens=True,
    )
    if image.width < 1 or image.height < 1:
        raise RuntimeError(f"Empty capture for {title!r}")
    image.save(staging / f"zarg-{name}.png")
    print(f"Captured {name}", flush=True)


def create_encrypted_fixture(work, env):
    source = work / "encrypted-fixture.txt"
    source.write_text("Screenshot fixture\n", encoding="utf-8")
    shared.run(
        "zarc",
        "create",
        "--no-config",
        "--no-progress",
        "--password-stdin",
        "--encryption-scope",
        "data",
        str(work / "encrypted.zar"),
        str(source),
        input=secrets.token_hex(16) + "\n",
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        timeout=60,
    )


def main(output_dir=shared.MEDIA):
    if sys.platform != "win32":
        raise RuntimeError("Windows screenshot automation requires Windows")
    try:
        import PIL.ImageGrab
        import pywinauto
    except ImportError as error:
        raise RuntimeError(
            'Install screenshot dependencies with: python -m pip install "Pillow>=11.2.1" pywinauto'
        ) from error
    for program in ("zarc", "zarg"):
        if not shutil.which(program, path=shared.executable_path()):
            raise RuntimeError(f"Missing required program: {program}")
    if not shared.ARCHIVE.is_file():
        raise RuntimeError(f"Missing required archive: {shared.ARCHIVE}")
    expected = shared.check_screenshot_inventory(output_dir)

    with tempfile.TemporaryDirectory(prefix="zarg-screenshots-") as directory:
        work = Path(directory)
        archive = work / shared.ARCHIVE.name
        shutil.copyfile(shared.ARCHIVE, archive)
        broken = work / "broken.zar"
        shutil.copyfile(archive, broken)
        with broken.open("r+b") as file:
            file.write(b"\0")
        env = os.environ.copy()
        env.update(
            APPDATA=str(work / "config"),
            LOCALAPPDATA=str(work / "local"),
            PATH=shared.executable_path(),
        )
        create_encrypted_fixture(work, env)
        settings = work / "config" / "zarg"
        settings.mkdir(parents=True)
        (settings / "settings.conf").write_text(
            f"theme=dark\nrecent={work / 'encrypted.zar'}\nrecent={broken}\n",
            encoding="utf-8",
        )
        with tempfile.TemporaryDirectory(
            prefix=".zarg-screenshots-", dir=output_dir
        ) as directory:
            staging = Path(directory)
            shared.run(
                sys.executable, __file__, "--automate", str(work), str(staging), env=env
            )
            actual = {path.name for path in staging.glob("zarg-*.png")}
            if actual != expected:
                raise RuntimeError(
                    f"Incomplete capture: missing={expected - actual}, extra={actual - expected}"
                )
            shared.install_screenshots(staging, sorted(expected), output_dir)
    print(f"Updated {len(expected)} screenshots in {output_dir}")


if __name__ == "__main__":
    try:
        if len(sys.argv) == 4 and sys.argv[1] == "--automate":
            shared.Accessibility = WindowsAccessibility
            shared.capture_window = capture_window
            shared.automate(Path(sys.argv[2]), Path(sys.argv[3]), show_stderr=True)
        elif len(sys.argv) == 3 and sys.argv[1] == "--output-dir":
            main(Path(sys.argv[2]))
        elif len(sys.argv) == 1:
            main()
        else:
            raise ValueError(
                "Usage: update_zarg_screenshots_windows.py [--output-dir DIR]"
            )
    except (
        OSError,
        ValueError,
        RuntimeError,
        subprocess.CalledProcessError,
        subprocess.TimeoutExpired,
    ) as error:
        print(f"Screenshot update failed: {error}", file=sys.stderr)
        sys.exit(1)
