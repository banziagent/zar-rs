"""Refresh zarg screenshots through AT-SPI automation.

When a graphical session and a focused-window capture tool are available
(spectacle on KDE, gnome-screenshot on GNOME, import with xdotool on X11),
the zarg windows open on the current window manager and each capture grabs
the focused window; do not change the window focus while captures run.
AT-SPI is enabled on the session bus for the run and restored afterwards.
Without a usable session, or with --weston, a private headless Weston
compositor is used instead (requires Weston, weston-debug, and
weston-screenshooter). Both paths need Linux, PyGObject with Atspi 2.0,
Pillow, D-Bus, gdbus, and built zarg and zarc binaries. Workspace release
binaries are preferred; otherwise binaries are resolved from PATH.
The history fixture is copied to temporary storage; images are staged before
replacement. The regenerated zarg-kernel.png depicts the history fixture.
--check-wayland checks the isolated compositor without starting zarg.
--output-dir DIR writes to a directory with the existing screenshot inventory.
Tab and Change commits action captures are added with lowercase suffixes.

Example from the repository root:
    cargo build --bin zarg --bin zarc
    /usr/bin/python3 scripts/update_zarg_screenshots.py [--weston]
"""

import json
import importlib
from itertools import islice
import os
from pathlib import Path
import re
import secrets
import select
import shutil
import stat
import subprocess
import sys
import tempfile
import time

if sys.platform != "win32":
    import pty

ROOT = Path(__file__).resolve().parents[1]
ARCHIVE = ROOT / "testdata" / "archive_with_history.zar"
MEDIA = ROOT / "doc" / "media"


def run(*args, **kwargs):
    return subprocess.run(args, check=True, text=True, **kwargs)


def stop_process(process):
    if process.poll() is None:
        try:
            process.terminate()
        except ProcessLookupError:
            pass
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            print(f"Forcibly stopping process {process.pid}", file=sys.stderr)
            try:
                process.kill()
            except ProcessLookupError:
                pass
            process.wait(timeout=10)


def check_python_dependencies(atspi):
    try:
        importlib.import_module("PIL.Image")
        if atspi:
            gi = importlib.import_module("gi")
            gi.require_version("Atspi", "2.0")
    except (ImportError, ValueError) as error:
        raise RuntimeError(
            f"Missing Python screenshot dependency for {sys.executable}: {error}"
        ) from error


def executable_path():
    return os.pathsep.join(
        (str(ROOT / "target" / "release"), os.environ.get("PATH", os.defpath))
    )


def isolated_environment(work, runtime):
    env = os.environ.copy()
    for key in (
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "DBUS_SESSION_BUS_ADDRESS",
        "AT_SPI_BUS_ADDRESS",
        "GNOME_KEYRING_CONTROL",
        "SSH_AUTH_SOCK",
    ):
        env.pop(key, None)
    env.update(
        HOME=str(work),
        XDG_RUNTIME_DIR=str(runtime),
        XDG_CONFIG_HOME=str(work / "config"),
        XDG_DATA_HOME=str(work / "data"),
        XDG_CACHE_HOME=str(work / "cache"),
        GSETTINGS_BACKEND="memory",
        WAYLAND_DISPLAY="wayland-test",
        PATH=executable_path(),
    )
    return env


def session_environment(work):
    """Keep the current desktop session while isolating configuration."""
    env = os.environ.copy()
    for key in ("GNOME_KEYRING_CONTROL", "SSH_AUTH_SOCK"):
        env.pop(key, None)
    env.update(
        HOME=str(work),
        XDG_CONFIG_HOME=str(work / "config"),
        XDG_DATA_HOME=str(work / "data"),
        XDG_CACHE_HOME=str(work / "cache"),
        GSETTINGS_BACKEND="memory",
        PATH=executable_path(),
    )
    return env


def session_capture_command(output):
    """Return the command capturing the focused window on the current desktop."""
    if not (os.environ.get("WAYLAND_DISPLAY") or os.environ.get("DISPLAY")):
        return None
    if shutil.which("spectacle"):
        return [
            "spectacle",
            "--background",
            "--activewindow",
            "--nonotify",
            "--output",
            str(output),
        ]
    if shutil.which("gnome-screenshot"):
        return ["gnome-screenshot", "--window", f"--file={output}"]
    if os.environ.get("DISPLAY") and shutil.which("xdotool") and shutil.which("import"):
        return [
            "sh",
            "-c",
            'exec import -window "$(xdotool getactivewindow)" "$1"',
            "capture",
            str(output),
        ]
    return None


def capture_backend(force_weston=False):
    """Prefer the current window manager; fall back to headless Weston."""
    if not force_weston and session_capture_command(Path("capture-probe.png")):
        return "session"
    return "weston"


def start_session_bus(env):
    config = Path(env["HOME"]) / "session-bus.conf"
    config.write_text(
        """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <include>/usr/share/dbus-1/session.conf</include>
  <policy context="default">
    <deny send_destination="org.freedesktop.portal.Desktop"/>
    <deny send_destination="org.freedesktop.secrets"/>
    <deny send_destination="org.kde.kwalletd5"/>
    <deny send_destination="org.kde.kwalletd6"/>
  </policy>
</busconfig>
""",
        encoding="utf-8",
    )
    bus = subprocess.Popen(
        ["dbus-daemon", f"--config-file={config}", "--nofork", "--print-address=1"],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    ready = False
    try:
        if bus.stdout is None or bus.stderr is None:
            raise RuntimeError("Cannot read the private D-Bus daemon output")
        readable, _, _ = select.select([bus.stdout], [], [], 10)
        if not readable:
            raise RuntimeError("Timed out starting the private D-Bus session")
        address = bus.stdout.readline().strip()
        if not address:
            if bus.poll() is None:
                raise RuntimeError("Private D-Bus daemon returned no address")
            error = bus.stderr.read().strip()
            raise RuntimeError(
                f"Private D-Bus daemon exited with status {bus.returncode}: {error}"
            )
        env["DBUS_SESSION_BUS_ADDRESS"] = address
        ready = True
        return bus
    finally:
        if not ready:
            stop_process(bus)
            if bus.stdout is not None:
                bus.stdout.close()
            if bus.stderr is not None:
                bus.stderr.close()


def atspi_property_call(env, method, *arguments):
    return run(
        "gdbus",
        "call",
        "--session",
        "--dest",
        "org.a11y.Bus",
        "--object-path",
        "/org/a11y/bus",
        "--method",
        f"org.freedesktop.DBus.Properties.{method}",
        "org.a11y.Status",
        *arguments,
        env=env,
        stdout=subprocess.PIPE,
        timeout=10,
    )


def enable_atspi(env):
    for property_name in ("IsEnabled", "ScreenReaderEnabled"):
        atspi_property_call(env, "Set", property_name, "<true>")


def session_atspi(env):
    """Enable AT-SPI on the current session, returning properties to restore."""
    previous = {
        property_name: "true" in atspi_property_call(env, "Get", property_name).stdout
        for property_name in ("IsEnabled", "ScreenReaderEnabled")
    }
    enable_atspi(env)
    return previous


def restore_atspi(env, previous):
    for property_name, value in previous.items():
        atspi_property_call(env, "Set", property_name, f"<{str(value).lower()}>")


def session_atspi_bus_socket(env):
    result = run(
        "gdbus",
        "call",
        "--session",
        "--dest",
        "org.a11y.Bus",
        "--object-path",
        "/org/a11y/bus",
        "--method",
        "org.a11y.Bus.GetAddress",
        env=env,
        stdout=subprocess.PIPE,
        timeout=10,
    )
    match = re.search(r"unix:path=([^,'\"]+)", result.stdout)
    return Path(match.group(1)) if match else None


def ensure_session_atspi_bus(env):
    """Restart the accessibility launcher if its advertised socket is stale."""
    path = session_atspi_bus_socket(env)
    if path is None or path.is_socket():
        return
    if not shutil.which("systemctl"):
        raise RuntimeError(f"The accessibility bus socket {path} is missing")
    run(
        "systemctl", "--user", "restart", "at-spi-dbus-bus.service", env=env, timeout=15
    )
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if path.is_socket():
            return
        time.sleep(0.2)
    raise RuntimeError(f"The accessibility bus socket {path} did not appear")


def start_weston(work, runtime, env):
    server = subprocess.Popen(
        [
            "weston",
            "--backend=headless",
            "--socket=wayland-test",
            "--width=1280",
            "--height=800",
            "--renderer=pixman",
            "--idle-time=0",
            "--no-config",
            "--debug",
            f"--log={work / 'weston.log'}",
        ],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    ready = False
    try:
        socket = runtime / "wayland-test"
        for _ in range(100):
            if server.poll() is not None:
                log_path = work / "weston.log"
                log = (
                    log_path.read_text(encoding="utf-8", errors="replace")
                    if log_path.is_file()
                    else "Weston did not create its log"
                )
                raise RuntimeError(
                    f"Weston exited with status {server.returncode}: {log}"
                )
            try:
                if stat.S_ISSOCK(socket.stat().st_mode):
                    ready = True
                    return server
            except FileNotFoundError:
                pass
            time.sleep(0.1)
        raise RuntimeError("Timed out starting the isolated Weston display")
    finally:
        if not ready:
            stop_process(server)


def check_wayland():
    if sys.platform != "linux":
        raise RuntimeError("The Weston check requires Linux")
    check_python_dependencies(atspi=False)
    for program in ("dbus-daemon", "gdbus", "weston", "weston-screenshooter"):
        if not shutil.which(program):
            raise RuntimeError(f"Missing required program: {program}")
    with tempfile.TemporaryDirectory(prefix="zarg-wayland-") as directory:
        # Wayland socket paths must fit in sockaddr_un, even with a long TMPDIR.
        with tempfile.TemporaryDirectory(
            prefix="zarg-weston-", dir="/tmp"
        ) as runtime_dir:
            work, runtime = Path(directory), Path(runtime_dir)
            env = isolated_environment(work, runtime)
            bus = start_session_bus(env)
            try:
                enable_atspi(env)
                server = start_weston(work, runtime, env)
                try:
                    run("weston-screenshooter", env=env, cwd=work, timeout=15)
                    if server.poll() is not None:
                        raise RuntimeError(
                            f"Weston exited with status {server.returncode} during capture"
                        )
                    if bus.poll() is not None:
                        raise RuntimeError(
                            f"Private D-Bus daemon exited with status {bus.returncode} during capture"
                        )
                    captures = list(work.glob("wayland-screenshot-*.png"))
                    if len(captures) != 1:
                        raise RuntimeError(
                            f"Expected one Weston capture, got {len(captures)}"
                        )
                    from PIL import Image

                    with Image.open(captures[0]) as image:
                        image.verify()
                        if image.size != (1280, 800):
                            raise RuntimeError(
                                f"Unexpected Weston capture size: {image.size}"
                            )
                finally:
                    stop_process(server)
            finally:
                stop_process(bus)
                if bus.stdout is not None:
                    bus.stdout.close()
                if bus.stderr is not None:
                    bus.stderr.close()
    print("Headless Weston capture succeeded; no repository screenshots were changed.")


def install_screenshots(staging, filenames, output_dir=None):
    output_dir = MEDIA if output_dir is None else output_dir
    backups = staging / "backups"
    backups.mkdir()
    for filename in filenames:
        if (output_dir / filename).exists():
            shutil.copy2(output_dir / filename, backups / filename)
    installed = []
    try:
        for filename in filenames:
            os.replace(staging / filename, output_dir / filename)
            installed.append(filename)
    except OSError:
        for filename in installed:
            if (backups / filename).exists():
                os.replace(backups / filename, output_dir / filename)
            else:
                (output_dir / filename).unlink()
        raise


BASE_SCREENSHOTS = (
    "main-window",
    "kernel",
    "new",
    "add",
    "extract",
    "information",
    "metadata",
    "change-commits",
    "join-commits",
    "remove-commits",
    "test",
    "benchmark",
    "settings",
    "about",
    "confirmation",
    "undo",
    "unsaved",
    "passwords",
    "unlock-commits",
    "error",
)

DIALOG_TABS = {
    "new": ("General", "Metadata", "Advanced", "Encryption", "Filters"),
    "add": (
        "Files",
        "Compression",
        "Metadata",
        "Advanced",
        "Unlock",
        "Encryption",
        "Filters",
    ),
    "extract": ("General", "Advanced", "Encryption", "Filter"),
    "settings": (
        "Appearance",
        "Compression",
        "Performance",
        "Advanced",
        "Encryption",
        "Filters",
    ),
}
CHANGE_ACTIONS = (
    "Encrypt",
    "Decrypt",
    "Change encryption",
    "Change Name / Description",
)


def screenshot_suffix(label):
    return re.sub(r"[^a-z0-9]+", "-", label.lower()).strip("-")


SCREENSHOTS = (
    BASE_SCREENSHOTS
    + tuple(
        f"{name}-{screenshot_suffix(tab)}"
        for name, tabs in DIALOG_TABS.items()
        for tab in tabs
    )
    + tuple(f"change-commits-{screenshot_suffix(action)}" for action in CHANGE_ACTIONS)
)


def check_screenshot_inventory(output_dir):
    expected = {f"zarg-{name}.png" for name in SCREENSHOTS}
    required = {f"zarg-{name}.png" for name in BASE_SCREENSHOTS}
    existing = {path.name for path in output_dir.glob("zarg-*.png")}
    if required - existing or existing - expected:
        raise RuntimeError(
            f"Screenshot inventory changed: missing={required - existing}, extra={existing - expected}"
        )
    return expected


def capture_tabs(driver, capture, name, title, tabs):
    for tab in tabs:
        driver.click(tab, frame=1, role="toggle button")
        capture(f"{name}-{screenshot_suffix(tab)}", title)


def capture_change_actions(driver, capture):
    for action in CHANGE_ACTIONS:
        driver.select_combo(0, action)
        capture(f"change-commits-{screenshot_suffix(action)}", "Change commits")


def parse_scene_windows(scene, pid):
    """Return compositor coordinates including the native window decorations."""
    header = re.compile(
        r"^\s*View \d+ \(role ([^,]+), PID (\d+), .*?"
        r"(?:top-level window '([^']*)'[^,]*|sub-surface),"
    )
    position = re.compile(r"^\s*position: \((-?\d+), (-?\d+)\) -> \((-?\d+), (-?\d+)\)")
    windows = []
    current = None
    view = None
    for line in scene.splitlines():
        if line.startswith("Layer "):
            current = None
        match = header.match(line)
        if match:
            role, process, title = match.groups()
            view = None
            if int(process) != pid:
                current = None
            elif role == "xdg_toplevel":
                current = {"title": title, "boxes": []}
                windows.append(current)
                view = current
            elif role == "wl_subsurface":
                view = current
            continue
        match = position.match(line)
        if match and view is not None:
            view["boxes"].append(tuple(map(int, match.groups())))
            view = None
    result = {}
    for window in windows:
        boxes = window["boxes"]
        if not boxes:
            raise RuntimeError(f"No geometry for window {window['title']!r}")
        if window["title"] in result:
            raise RuntimeError(f"Multiple windows have title {window['title']!r}")
        content = boxes[0]
        if content[0] < 0 or content[1] < 0 or content[2] > 1280 or content[3] > 800:
            raise RuntimeError(
                f"Window {window['title']!r} is outside the Weston output: {content}"
            )
        box = (
            max(0, min(item[0] for item in boxes)),
            max(0, min(item[1] for item in boxes)),
            min(1280, max(item[2] for item in boxes)),
            min(800, max(item[3] for item in boxes)),
        )
        result[window["title"]] = box
    return result


def scene_graph(env):
    process = subprocess.Popen(
        ["weston-debug", "scene-graph"],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        output, error = process.communicate(timeout=1)
        if process.returncode != 0 or "Weston scene graph" not in output:
            raise RuntimeError(f"Could not read Weston scene graph: {error.strip()}")
        return output
    except subprocess.TimeoutExpired:
        process.terminate()
        output, error = process.communicate(timeout=5)
        if "Weston scene graph" not in output:
            raise RuntimeError(f"Could not read Weston scene graph: {error.strip()}")
        return output


class Accessibility:
    def __init__(self, process):
        import gi

        gi.require_version("Atspi", "2.0")
        from gi.repository import Atspi

        self.atspi = Atspi
        self.process = process
        Atspi.init()

    def app(self):
        desktop = self.atspi.get_desktop(0)
        for index in range(desktop.get_child_count()):
            app = desktop.get_child_at_index(index)
            if app and app.get_process_id() == self.process.pid:
                return app
        return None

    def frames(self):
        app = self.app()
        if not app:
            return []
        frames = []
        for index in range(app.get_child_count()):
            child = app.get_child_at_index(index)
            if child is not None and child.get_role_name() == "frame":
                frames.append(child)
        return frames

    def walk(self, node):
        yield node
        for index in range(node.get_child_count()):
            child = node.get_child_at_index(index)
            if child:
                yield from self.walk(child)

    def wait(self, predicate, description, timeout=30):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                raise RuntimeError(f"zarg exited with status {self.process.returncode}")
            result = predicate()
            if result:
                return result
            time.sleep(0.1)
        raise RuntimeError(f"Timed out waiting for {description}")

    def frame(self, index):
        return self.wait(
            lambda: (frames[index] if len(frames := self.frames()) > index else None),
            f"accessible window {index}",
        )

    def find(self, name, frame=0, role=None):
        def find_node():
            frames = self.frames()
            if frame >= 0 and len(frames) <= frame:
                return None
            selected = frames[1:] if frame == -1 else [frames[frame]]
            for window in selected:
                for node in self.walk(window):
                    label = node.get_name() or ""
                    if (label == name or label.startswith(f"{name} Alt+")) and (
                        role is None or node.get_role_name() == role
                    ):
                        return node
            return None

        try:
            return self.wait(find_node, f"{name!r} in window {frame}")
        except RuntimeError as error:
            frames = self.frames()
            if not frames:
                raise RuntimeError(
                    f"{error}; zarg exposed no AT-SPI windows. Build the workspace "
                    "binaries with `cargo build --bin zarg --bin zarc` and retry."
                ) from error
            labels = []
            for window in frames:
                labels.append(
                    [
                        (node.get_name(), node.get_role_name())
                        for node in islice(self.walk(window), 35)
                    ]
                )
            raise RuntimeError(f"{error}; window controls: {labels}") from error

    def click(self, name, frame=0, role=None):
        node = self.find(name, frame, role)
        if not node.is_action() or node.get_n_actions() == 0:
            raise RuntimeError(f"{name!r} has no accessibility action")
        node = self.wait(
            lambda: (
                candidate
                if (candidate := self.find(name, frame, role))
                .get_state_set()
                .contains(self.atspi.StateType.ENABLED)
                else None
            ),
            f"{name!r} to become enabled",
        )
        if not node.do_action(0):
            raise RuntimeError(f"Accessibility action failed for {name!r}")
        time.sleep(0.2)

    def menu(self, menu, item):
        self.click(menu, role="button")
        self.click(item, role="button")

    def close_dialog(self, button="Cancel"):
        self.click(button, 1, "button")
        self.wait(lambda: len(self.frames()) == 1, "dialog to close")

    def set_first_entry(self, value):
        frame = self.frame(1)
        entry = next(
            (node for node in self.walk(frame) if node.get_role_name() == "entry"), None
        )
        if entry is None or not entry.get_editable_text_iface().set_text_contents(
            str(value)
        ):
            raise RuntimeError(
                "Could not set the extraction destination through AT-SPI"
            )
        self.wait(
            lambda: self.atspi.Text.get_text(entry, 0, -1) == str(value),
            "extraction destination to update",
        )

    def choose_existing_file_ask(self):
        frame = self.frame(1)
        combos = [
            node for node in self.walk(frame) if node.get_role_name() == "combo box"
        ]
        if len(combos) < 4 or not combos[-1].is_action() or not combos[-1].do_action(0):
            raise RuntimeError("Could not open the existing-file policy")
        self.click("Ask", 1)

    def select_combo(self, index, value):
        def combos():
            return [
                node
                for node in self.walk(self.frame(1))
                if node.get_role_name() == "combo box"
            ]

        def popup_open():
            return any(
                node.get_role_name() == "toggle button"
                and (node.get_name() or "") == value
                for node in self.walk(self.frame(1))
            )

        boxes = combos()
        if (
            len(boxes) <= index
            or not boxes[index].is_action()
            or not boxes[index].do_action(0)
        ):
            raise RuntimeError(f"Could not open combo box {index}")
        self.click(value, 1)
        # The accessibility action selects the value but leaves the egui
        # popup open; toggle the combo box shut before capturing.
        for _ in range(3):
            if not popup_open():
                return
            boxes = combos()
            if len(boxes) > index and boxes[index].is_action():
                boxes[index].do_action(0)
            time.sleep(0.2)
        self.wait(lambda: not popup_open(), f"combo box {index} popup to close")


def capture_window(work, staging, name, title, process, env):
    time.sleep(0.4)
    windows = parse_scene_windows(scene_graph(env), process.pid)
    matching = [
        (window_title, box)
        for window_title, box in windows.items()
        if title in window_title
    ]
    if len(matching) != 1:
        raise RuntimeError(
            f"Expected exactly one window containing {title!r}; got {list(windows)}"
        )
    target_title, target = matching[0]
    for window_title, box in windows.items():
        if window_title == target_title:
            break
        if (
            box[0] < target[2]
            and box[2] > target[0]
            and box[1] < target[3]
            and box[3] > target[1]
        ):
            raise RuntimeError(
                f"Window {target_title!r} is covered by {window_title!r}"
            )
    for previous in work.glob("wayland-screenshot-*.png"):
        previous.unlink()
    run("weston-screenshooter", env=env, cwd=work, timeout=15)
    captures = list(work.glob("wayland-screenshot-*.png"))
    if len(captures) != 1:
        raise RuntimeError(f"Expected one Weston capture, got {len(captures)}")
    from PIL import Image

    with Image.open(captures[0]) as image:
        if image.size != (1280, 800):
            raise RuntimeError(f"Unexpected Weston capture size: {image.size}")
        image.crop(target).save(staging / f"zarg-{name}.png")
    captures[0].unlink()
    print(f"Captured {name}", flush=True)


def trim_transparent_border(image):
    """Crop semi-transparent drop shadows added by desktop capture tools."""
    if image.mode != "RGBA":
        return image
    opaque = image.getchannel("A").point(lambda alpha: 255 if alpha == 255 else 0)
    box = opaque.getbbox()
    return image if box is None else image.crop(box)


def capture_active_window(work, staging, name, process, env):
    time.sleep(0.4)
    if process.poll() is not None:
        raise RuntimeError(f"zarg exited with status {process.returncode}")
    output = staging / f"zarg-{name}.png"
    command = session_capture_command(output)
    if command is None:
        raise RuntimeError(
            "No focused-window capture tool for the current desktop session"
        )
    run(*command, env=env, cwd=work, timeout=15)
    if not output.is_file():
        raise RuntimeError(f"The desktop capture produced no image for {name}")
    from PIL import Image

    with Image.open(output) as image:
        image.load()
        trimmed = trim_transparent_border(image)
        if trimmed.size[0] < 50 or trimmed.size[1] < 50:
            raise RuntimeError(
                f"Desktop capture for {name} is unusably small: {trimmed.size}"
            )
        trimmed.save(output)
    print(f"Captured {name}", flush=True)


def encrypted_fixture(archive, output, env):
    info = run(
        "zarc",
        "info",
        "--json",
        "--no-config",
        str(archive),
        env=env,
        stdout=subprocess.PIPE,
    )
    commits = json.loads(info.stdout)["commits"]
    if not commits:
        raise RuntimeError("History fixture has no commits to encrypt")
    first = commits[0]["id"]
    master, slave = pty.openpty()
    password = secrets.token_hex(16).encode()
    process = None
    try:
        process = subprocess.Popen(
            [
                "zarc",
                "encrypt",
                "--no-config",
                str(archive),
                "--from",
                first,
                "--to",
                first,
                "--encryption-scope",
                "data",
                "--output",
                str(output),
            ],
            env=env,
            stdin=slave,
            stdout=slave,
            stderr=slave,
            close_fds=True,
        )
        os.close(slave)
        slave = -1
        text = b""
        answered = 0
        deadline = time.monotonic() + 60
        while process.poll() is None and time.monotonic() < deadline:
            ready, _, _ = select.select([master], [], [], 0.1)
            if ready:
                try:
                    chunk = os.read(master, 4096)
                except OSError as error:
                    if process.poll() is not None:
                        break
                    raise error
                text += chunk
                prompts = len(re.findall(rb"(?i)password[^\r\n:]*:\s*", text))
                while answered < prompts:
                    os.write(master, password + b"\n")
                    answered += 1
        if process.poll() is None:
            raise RuntimeError("Timed out creating encrypted screenshot fixture")
        if process.returncode != 0 or not output.is_file() or answered == 0:
            details = (
                text.replace(password, b"[redacted]")
                .decode("utf-8", errors="replace")
                .strip()
            )
            raise RuntimeError(
                f"Could not encrypt screenshot fixture (exit {process.returncode}): {details}"
            )
    finally:
        if process is not None:
            stop_process(process)
        if slave >= 0:
            os.close(slave)
        os.close(master)


def automate(work, staging, mode="weston", show_stderr=False):
    archive = work / ARCHIVE.name
    env = os.environ.copy()
    process = None
    try:

        def launch(path):
            nonlocal process
            if process is not None:
                stop_process(process)
            process = subprocess.Popen(
                ["zarg", str(path)],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=None if show_stderr else subprocess.DEVNULL,
            )
            return Accessibility(process)

        def capture(name, title):
            if mode == "session":
                capture_active_window(work, staging, name, process, env)
            else:
                capture_window(work, staging, name, title, process, env)

        driver = launch(archive)
        driver.find("New", role="button")
        driver.find(str(archive), role="entry")
        capture("main-window", "ZAR Archive Manager")
        capture("kernel", "ZAR Archive Manager")

        for name, title, button in (
            ("new", "New archive", "New"),
            ("add", "Add to archive", "Add"),
            ("extract", "Extract", "Extract"),
            ("information", "Archive information", "Info"),
        ):
            driver.click(button, role="button")
            driver.frame(1)
            capture(name, title)
            if name in DIALOG_TABS:
                capture_tabs(
                    driver,
                    capture,
                    name,
                    title,
                    (
                        tab
                        for tab in DIALOG_TABS[name]
                        if (name, tab)
                        not in (("add", "Unlock"), ("extract", "Encryption"))
                    ),
                )
            driver.close_dialog("Close" if name == "information" else "Cancel")

        for name, title, item, close in (
            ("metadata", "Custom metadata", "Custom metadata", "Cancel"),
            ("change-commits", "Change commits", "Change commits", "Cancel"),
            ("join-commits", "Join commits", "Join commits", "Cancel"),
            ("remove-commits", "Remove commits", "Remove commits", "Cancel"),
            ("test", "Test archive", "Test archive", "Cancel"),
            ("benchmark", "Benchmark", "Benchmark", "Close"),
            ("settings", "Settings", "Settings...", "Close"),
        ):
            driver.menu("Tools", item)
            driver.frame(1)
            capture(name, title)
            if name == "change-commits":
                capture_change_actions(driver, capture)
            elif name == "settings":
                capture_tabs(driver, capture, name, title, DIALOG_TABS[name])
            driver.close_dialog(close)

        driver.menu("Help", "About zarg")
        driver.find("GitHub repository", role="link")
        capture("about", "ZAR Archive Manager")
        driver.click("Close", role="button")

        output = work / "extracted"
        output.mkdir()
        (output / "CHANGELOG.md").write_text(
            "existing screenshot fixture", encoding="utf-8"
        )
        driver.click("Extract", role="button")
        driver.set_first_entry(output)
        driver.choose_existing_file_ask()
        driver.click("Extract", 1, "button")
        driver.find("Yes to all", frame=-1, role="button")
        confirmation_frame = next(
            index
            for index, frame in enumerate(driver.frames()[1:], start=1)
            if any(node.get_name() == "Yes to all" for node in driver.walk(frame))
        )
        capture("confirmation", "Confirmation")
        driver.click("Cancel", confirmation_frame, "button")
        driver.wait(lambda: len(driver.frames()) == 1, "extraction to stop")

        filter_entry = driver.find("Focus filter (Ctrl+F)", role="entry")
        if not filter_entry.get_editable_text_iface().set_text_contents("README.md"):
            raise RuntimeError("Could not filter the disposable archive through AT-SPI")
        driver.wait(
            lambda: not any(
                node.get_name() == "CHANGELOG.md"
                for node in driver.walk(driver.frame(0))
            ),
            "archive filter to apply",
        )
        driver.menu("Edit", "Select all")
        driver.click("Remove", role="button")
        driver.menu("Edit", "Undo")
        driver.frame(1)
        capture("undo", "Undo")
        driver.close_dialog()
        driver.click("New", role="button")
        driver.find("Discard", frame=1, role="button")
        capture("unsaved", "Unsaved changes")
        driver.click("Discard", 1, "button")
        driver.find("General", frame=1, role="toggle button")
        driver.close_dialog()

        driver.menu("File", "Recent archives")
        driver.click(str(work / "encrypted.zar"), role="button")
        driver.find("Open", frame=1, role="button")
        capture("passwords", "Open encrypted archive")
        driver.click("Open", 1, "button")
        driver.wait(lambda: len(driver.frames()) == 1, "encrypted archive to open")
        for name, title, button, tab in (
            ("add", "Add to archive", "Add", "Unlock"),
            ("extract", "Extract", "Extract", "Encryption"),
        ):
            driver.click(button, role="button")
            driver.frame(1)
            capture_tabs(driver, capture, name, title, (tab,))
            driver.close_dialog()
        driver.menu("Tools", "Unlock commits")
        driver.frame(1)
        capture("unlock-commits", "Unlock commits")
        driver.close_dialog()

        driver.menu("File", "Recent archives")
        driver.click(str(work / "broken.zar"), role="button")
        driver.find("Close", frame=1, role="button")
        capture("error", "Operation error")

    finally:
        if process is not None:
            stop_process(process)


def prepare_fixtures(work, env):
    archive = work / ARCHIVE.name
    shutil.copyfile(ARCHIVE, archive)
    broken = work / "broken.zar"
    shutil.copyfile(archive, broken)
    with broken.open("r+b") as file:
        file.write(b"\0")
    settings = work / "config" / "zarg"
    settings.mkdir(parents=True)
    encrypted_fixture(archive, work / "encrypted.zar", env)
    (settings / "settings.conf").write_text(
        f"theme=dark\nrecent={work / 'encrypted.zar'}\nrecent={broken}\n",
        encoding="utf-8",
    )


def capture_and_install(work, env, mode, expected, output_dir):
    with tempfile.TemporaryDirectory(
        prefix=".zarg-screenshots-", dir=output_dir
    ) as directory:
        staging = Path(directory)
        run(
            sys.executable,
            __file__,
            "--automate",
            str(work),
            str(staging),
            mode,
            env=env,
        )
        actual = {path.name for path in staging.glob("zarg-*.png")}
        if actual != expected:
            raise RuntimeError(
                f"Incomplete capture: missing={expected - actual}, extra={actual - expected}"
            )
        install_screenshots(staging, sorted(expected), output_dir)


def main(output_dir=MEDIA, force_weston=False):
    if sys.platform != "linux":
        raise RuntimeError("Screenshot automation requires Linux")
    check_python_dependencies(atspi=True)
    mode = capture_backend(force_weston)
    programs = ["gdbus", "zarc", "zarg"]
    if mode == "weston":
        programs += ["dbus-daemon", "weston", "weston-debug", "weston-screenshooter"]
    for program in programs:
        if not shutil.which(program, path=executable_path()):
            raise RuntimeError(f"Missing required program: {program}")
    if not ARCHIVE.is_file():
        raise RuntimeError(f"Missing required archive: {ARCHIVE}")
    expected = check_screenshot_inventory(output_dir)

    with tempfile.TemporaryDirectory(prefix="zarg-screenshots-") as directory:
        work = Path(directory)
        if mode == "session":
            env = session_environment(work)
            prepare_fixtures(work, env)
            # Capture plain windows without the drop shadow or the pointer.
            (work / "config" / "spectaclerc").write_text(
                "[General]\nincludePointer=false\nincludeDecorations=true\n"
                "includeShadow=false\n\n[GuiConfig]\nincludePointer=false\n"
                "includeDecorations=true\nincludeShadow=false\n",
                encoding="utf-8",
            )
            previous = session_atspi(env)
            try:
                ensure_session_atspi_bus(env)
                capture_and_install(work, env, mode, expected, output_dir)
            finally:
                restore_atspi(env, previous)
        else:
            with tempfile.TemporaryDirectory(
                prefix="zarg-weston-", dir="/tmp"
            ) as runtime_dir:
                runtime = Path(runtime_dir)
                env = isolated_environment(work, runtime)
                prepare_fixtures(work, env)
                bus = start_session_bus(env)
                try:
                    enable_atspi(env)
                    server = start_weston(work, runtime, env)
                    try:
                        capture_and_install(work, env, mode, expected, output_dir)
                    finally:
                        stop_process(server)
                finally:
                    stop_process(bus)
                    if bus.stdout is not None:
                        bus.stdout.close()
                    if bus.stderr is not None:
                        bus.stderr.close()
    source = "the current desktop session" if mode == "session" else "headless Weston"
    print(f"Updated {len(expected)} screenshots in {output_dir} using {source}")


if __name__ == "__main__":
    try:
        arguments = sys.argv[1:]
        if arguments == ["--check-wayland"]:
            check_wayland()
        elif len(arguments) == 4 and arguments[0] == "--automate":
            automate(Path(arguments[1]), Path(arguments[2]), arguments[3])
        else:
            force_weston = "--weston" in arguments
            arguments = [item for item in arguments if item != "--weston"]
            if len(arguments) == 2 and arguments[0] == "--output-dir":
                main(Path(arguments[1]), force_weston)
            elif not arguments:
                main(force_weston=force_weston)
            else:
                raise ValueError(
                    "Usage: update_zarg_screenshots.py [--check-wayland | --weston] [--output-dir DIR]"
                )
    except (
        OSError,
        ValueError,
        RuntimeError,
        subprocess.CalledProcessError,
        subprocess.TimeoutExpired,
        EOFError,
    ) as error:
        print(f"Screenshot update failed: {error}", file=sys.stderr)
        sys.exit(1)
