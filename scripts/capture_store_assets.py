#!/usr/bin/env python3
"""Capture actual RepoTicker Linux windows using a disposable Git workspace."""

import argparse
import ctypes
from datetime import datetime, timedelta, timezone
from io import BytesIO
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib
from PIL import ImageGrab


WATCHER = "org.kde.StatusNotifierWatcher"
ITEM = "org.kde.StatusNotifierItem"
APP_ID = "com.morozhenko.repoticker"

FIXTURE = [
    ("Atlas-Web", "main", "behind", "Add keyboard navigation for the project index"),
    ("FieldNotes", "main", "dirty", "Draft the November field guide"),
    ("Harbor-Docs", "main", "clean", "Document the new offline onboarding flow"),
    ("Northstar-UI", "nav", "ahead", "Keep tab labels readable on small screens"),
    ("Spruce-API", "dev", "diverged", "Record structured request validation outcomes"),
    ("Workshop", "prototype", "local", "Sketch the parts inventory workflow"),
]


class StatusNotifierWatcher(dbus.service.Object):
    """Provide the normal Linux tray activation seam on a private session bus."""

    def __init__(self, bus):
        self.items = []
        self.name = dbus.service.BusName(WATCHER, bus, do_not_queue=True)
        super().__init__(self.name, "/StatusNotifierWatcher")

    @dbus.service.method(WATCHER, in_signature="s", sender_keyword="sender")
    def RegisterStatusNotifierItem(self, service, sender=None):
        target = (sender, service) if service.startswith("/") else (service, "/StatusNotifierItem")
        self.items.append(target)

    @dbus.service.method(WATCHER, in_signature="s")
    def RegisterStatusNotifierHost(self, _service):
        pass

    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="ss", out_signature="v")
    def Get(self, interface, name):
        return self.GetAll(interface)[name]

    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        if interface != WATCHER:
            raise dbus.exceptions.DBusException("Unrecognized interface")
        return {
            "IsStatusNotifierHostRegistered": dbus.Boolean(True),
            "ProtocolVersion": dbus.Int32(0),
            "RegisteredStatusNotifierItems": dbus.Array(
                [str(service) + str(path) for service, path in self.items], signature="s"
            ),
        }


def git(folder, *command, dates=None):
    capture_env = {
        **os.environ,
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_AUTHOR_NAME": "Workspace Fixture",
        "GIT_AUTHOR_EMAIL": "archive@example.invalid",
        "GIT_COMMITTER_NAME": "Workspace Fixture",
        "GIT_COMMITTER_EMAIL": "archive@example.invalid",
    }
    if dates:
        capture_env.update(GIT_AUTHOR_DATE=dates, GIT_COMMITTER_DATE=dates)
    return subprocess.check_output(
        ["git", "-C", str(folder), *command], env=capture_env, text=True, stderr=subprocess.PIPE,
    ).strip()


def put_commit(folder, date, message, filename="CHANGELOG.md"):
    with (folder / filename).open("a", encoding="utf-8") as handle:
        handle.write(message + "\n")
    git(folder, "add", filename)
    git(folder, "commit", "-qm", message, dates=date.isoformat())


def make_workspace(home):
    roots = home / "Projects"
    roots.mkdir()
    remotes = home / "LocalRemotes"
    remotes.mkdir()
    base_date = datetime(2026, 9, 8, 10, 0, tzinfo=timezone.utc)
    roster = {}
    for index, (name, branch, state, message) in enumerate(FIXTURE):
        initial = home / "seed"
        initial.mkdir(exist_ok=True)
        seed = initial / name
        seed.mkdir()
        date = base_date + timedelta(days=index * 4)
        git(seed, "init", "--quiet", "--initial-branch", branch)
        put_commit(seed, date, f"Start the {name} workspace", "README.md")
        put_commit(seed, date + timedelta(days=14), "Record the October milestone")
        bare = remotes / f"{name}.git"
        git(home, "clone", "-q", "--bare", str(seed), str(bare))
        local = roots / name
        git(home, "clone", "-q", str(bare), str(local))
        if state in {"ahead", "diverged"}:
            put_commit(local, date + timedelta(days=35), message)
        if state in {"behind", "diverged"}:
            put_commit(seed, date + timedelta(days=40), "Publish the next team checkpoint")
            git(seed, "push", "-q", str(bare), branch)
            git(local, "fetch", "-q")
        if state == "dirty":
            (local / "README.md").write_text(message + "\n", encoding="utf-8")
        if state == "local":
            git(local, "remote", "remove", "origin")
        roster[name] = (local, state)
    return roots, roster


def snapshot_workspace(roster):
    return {
        name: (git(local, "symbolic-ref", "--short", "HEAD"), git(local, "rev-parse", "HEAD"),
               git(local, "diff", "--no-ext-diff"))
        for name, (local, _) in roster.items()
    }


def verify_workspace(roster, initial=None, synced=False, fetched=False, atlas_synced=False):
    current = snapshot_workspace(roster)
    expected_counts = {"behind": "0\t1", "ahead": "1\t0", "diverged": "1\t1",
                       "clean": "0\t0", "dirty": "0\t0"}
    for name, (local, state) in roster.items():
        assert bool(git(local, "status", "--porcelain")) == (state == "dirty")
        if initial:
            branch, head, changes = initial[name]
            assert current[name][0] == branch and current[name][2] == changes
            if not ((synced or atlas_synced) and state == "behind"):
                assert current[name][1] == head
        if state == "local":
            result = subprocess.run(
                ["git", "-C", str(local), "rev-parse", "@{upstream}"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            assert result.returncode != 0
            continue
        expected = "0\t0" if synced and state in {"ahead", "behind"} else expected_counts[state]
        if fetched and state == "behind" and not synced:
            expected = "0\t0" if atlas_synced else "0\t2"
        assert git(local, "rev-list", "--left-right", "--count", "HEAD...@{upstream}") == expected


def publish_atlas_update(home):
    seed = home / "seed" / "Atlas-Web"
    put_commit(seed, datetime(2026, 11, 6, 10, 0, tzinfo=timezone.utc), "Improve keyboard focus on article links")
    git(seed, "push", "-q", str(home / "LocalRemotes" / "Atlas-Web.git"), "main")


def await_state(condition, failure, process):
    context = GLib.MainContext.default()
    deadline = time.monotonic() + 16
    while time.monotonic() < deadline:
        while context.pending():
            context.iteration(False)
        if process.poll() is not None:
            raise RuntimeError(f"RepoTicker exited with {process.returncode}")
        value = condition()
        if value:
            return value
        time.sleep(0.10)
    raise RuntimeError(failure)


def mapped_window(title):
    result = subprocess.run(["xwininfo", "-name", title], capture_output=True, text=True, check=False)
    if result.returncode or "Map State: IsViewable" not in result.stdout:
        return None
    values = {}
    for key in ("Absolute upper-left X", "Absolute upper-left Y", "Width", "Height"):
        values[key] = int(re.search(rf"{key}:\s*(-?\d+)", result.stdout)[1])
    return values["Absolute upper-left X"], values["Absolute upper-left Y"], values["Width"], values["Height"]


def capture_window(rect):
    x, y, width, height = rect
    return ImageGrab.grab(bbox=(x, y, x + width, y + height))


def position_card():
    result = subprocess.run(["xwininfo", "-name", "RepoTicker"], capture_output=True, text=True, check=True)
    window = int(re.search(r"Window id: (0x[0-9a-f]+)", result.stdout)[1], 16)
    xlib = ctypes.CDLL("libX11.so.6")
    xlib.XOpenDisplay.argtypes = [ctypes.c_char_p]
    xlib.XOpenDisplay.restype = ctypes.c_void_p
    xlib.XMoveWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int]
    xlib.XCloseDisplay.argtypes = [ctypes.c_void_p]
    display = xlib.XOpenDisplay(None)
    if not display:
        raise RuntimeError("Cannot access the isolated X11 display")
    try:
        xlib.XMoveWindow(display, window, 590, 445)
    finally:
        xlib.XCloseDisplay(display)


def ocr_image(image):
    buffer = BytesIO()
    image.resize((image.width * 2, image.height * 2)).save(buffer, format="PNG")
    return subprocess.check_output(
        ["tesseract", "stdin", "stdout", "--psm", "11"],
        input=buffer.getvalue(), stderr=subprocess.DEVNULL, timeout=5,
    ).decode(errors="replace").lower()


def ocr(rect):
    return ocr_image(capture_window(rect))


def repoticker_card(process, locale):
    def ready():
        rect = mapped_window("RepoTicker")
        if not rect or min(rect[:2]) < 100 or rect[2] < 350 or rect[3] < 100:
            return None
        if not sync_has_count(capture_window(rect), locale):
            return None
        if locale == "en":
            text = ocr(rect)
            if not all(word in text for word in ("fetch", "runners", "tasks")):
                return None
        return rect
    return await_state(ready, "The native tray card did not render", process)


def save(output, image, filename):
    target = output / f"{filename}.png"
    staging = target.with_suffix(".tmp.png")
    image.save(staging, format="PNG")
    staging.replace(target)
    print(target.name, flush=True)


def click(ui, rect, x, y):
    ui.click(rect[0] + x, rect[1] + y)
    ui.moveTo(rect[0] - 25, max(10, rect[1] - 25))


def repository_menu(rect, locale):
    frame = capture_window(rect)
    sample_x = 35 if locale == "ar" else frame.width - 126
    menu_area = frame.crop((sample_x, 68, sample_x + 45, 98)).convert("L")
    white = sum(menu_area.histogram()[248:])
    return frame if white > menu_area.width * menu_area.height * 0.62 else None


def sync_has_count(card, locale):
    left = 205 if locale == "ar" else 115
    for y in range(card.height - 70, card.height - 42):
        for x in range(left, left + 70):
            red, green, blue = card.getpixel((x, y))
            if green - red > 25 and green - blue > 12:
                return True
    return False


def updates_rendered(rect, locale, eligible):
    card = capture_window(rect)
    if "atlas" not in ocr_image(card.crop((0, 4, card.width, 38))):
        return None
    colors = card.crop((10, 10, card.width - 11, 150))
    for row in (17, 44, 77, 120):
        red, green, blue = colors.getpixel((115, row))
        if blue - red > 12 and blue - green > 4:
            return None
    button_x = 208 if locale == "ar" else 115
    # Released light theme uses distinct enabled and disabled button fills.
    expected_fill = (250, 251, 252) if eligible else (241, 242, 243)
    if card.getpixel((button_x, card.height - 55)) != expected_fill:
        return None
    return card if sync_has_count(card, locale) == eligible else None


def run_capture(binary, locale, output, include_repository_sync=False):
    import pyautogui as ui

    DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus()
    watcher = StatusNotifierWatcher(bus)
    with tempfile.TemporaryDirectory(prefix="repoticker-store-") as directory:
        home = Path(directory)
        roots, roster = make_workspace(home)
        initial = snapshot_workspace(roster)
        verify_workspace(roster)
        config = home / "config" / APP_ID
        config.mkdir(parents=True)
        (config / "config.json").write_text(
            json.dumps({"roots": [str(roots)], "language": locale, "ci_notification_mode": "off"}),
            encoding="utf-8",
        )
        output.mkdir(parents=True, exist_ok=True)
        session = home / "runtime"
        session.mkdir(mode=0o700)
        env = {
            "PATH": os.environ["PATH"], "DISPLAY": os.environ["DISPLAY"],
            "XAUTHORITY": os.environ["XAUTHORITY"],
            "DBUS_SESSION_BUS_ADDRESS": os.environ["DBUS_SESSION_BUS_ADDRESS"],
            "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={session / 'no-system-bus'}",
            "HOME": str(home), "XDG_CONFIG_HOME": str(home / "config"),
            "XDG_CACHE_HOME": str(home / "cache"), "XDG_DATA_HOME": str(home / "data"),
            "XDG_STATE_HOME": str(home / "state"), "XDG_RUNTIME_DIR": str(session),
            "XDG_SESSION_TYPE": "x11", "GDK_BACKEND": "x11", "GTK_THEME": "Adwaita",
            "XDG_CURRENT_DESKTOP": "KDE", "LC_ALL": "C.UTF-8",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
            "WEBKIT_DISABLE_DMABUF_RENDERER": "1", "WEBKIT_DISABLE_COMPOSITING_MODE": "1",
            "NO_AT_BRIDGE": "1", "GTK_USE_PORTAL": "0",
        }
        with subprocess.Popen([str(binary)], env=env, stdout=subprocess.DEVNULL) as process:
            try:
                service, path = await_state(
                    lambda: watcher.items[0] if watcher.items else None, "No tray item registered", process,
                )
                tray = bus.get_object(service, path, introspect=False)
                tray.get_dbus_method("Activate", ITEM)(dbus.Int32(800), dbus.Int32(900))
                await_state(lambda: mapped_window("RepoTicker"), "No native card window mapped", process)
                position_card()
                compact = repoticker_card(process, locale)
                save(output, capture_window(compact), "03-tray-overview")
                click(ui, compact, 241 if locale != "ar" else 148, compact[3] - 46)

                def list_ready():
                    rect = mapped_window("RepoTicker")
                    return rect if rect and rect[3] > 260 and "fieldnotes" in ocr(rect) else None

                expanded = await_state(list_ready, "Repository states did not render", process)
                save(output, capture_window(expanded), "01-repository-states")
                click(ui, expanded, 352 if locale != "ar" else 37, 59)

                menu_image = await_state(lambda: repository_menu(expanded, locale),
                                         "Repository actions did not render", process)
                save(output, menu_image, "02-repository-actions")
                ui.press("escape")
                publish_atlas_update(home)
                click(ui, expanded, 55 if locale != "ar" else 335, expanded[3] - 46)

                def fetched():
                    try:
                        verify_workspace(roster, initial, fetched=True)
                    except AssertionError:
                        return False
                    return updates_rendered(expanded, locale, eligible=True)

                fetched_image = await_state(
                    fetched, "Fetch did not update Atlas-Web while preserving the working tree", process,
                )
                save(output, fetched_image, "04-after-fetch")
                if include_repository_sync:
                    click(ui, expanded, 352 if locale != "ar" else 37, 27)
                    await_state(lambda: repository_menu(expanded, locale),
                                "Atlas-Web actions did not render", process)
                    click(ui, expanded, 286 if locale != "ar" else 90, 72)

                    def atlas_updated():
                        try:
                            verify_workspace(roster, initial, fetched=True, atlas_synced=True)
                        except AssertionError:
                            return None
                        return updates_rendered(expanded, locale, eligible=True)

                    single_image = await_state(
                        atlas_updated, "Safe Sync did not update only Atlas-Web", process,
                    )
                    save(output, single_image, "06-after-repository-sync")

                click(ui, expanded, 145 if locale != "ar" else 245, expanded[3] - 46)

                def synced():
                    try:
                        verify_workspace(roster, initial, synced=True)
                    except AssertionError:
                        return False
                    return True

                synced_image = await_state(
                    lambda: synced() and updates_rendered(expanded, locale, eligible=False),
                    "Safe Sync did not complete and refresh the eligible local operations", process,
                )
                save(output, synced_image, "05-after-safe-sync")
            except Exception:
                ImageGrab.grab().save(output / ".diagnostic-display.png")
                raise
            finally:
                if process.poll() is None:
                    process.terminate()
                process.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--locale", default="en")
    parser.add_argument("--include-repository-sync", action="store_true",
                        help="After Fetch, also capture Safe Sync on Atlas-Web alone")
    args = parser.parse_args()
    run_capture(args.binary.resolve(), args.locale, args.output.resolve(), args.include_repository_sync)


if __name__ == "__main__":
    main()
