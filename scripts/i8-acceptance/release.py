"""Windows only: the update and the way back with the released Alarm Server.

The database comes from i8_rollback_acceptance (rollback.ps1). Everything is in
a temporary folder and on the loopback; no Windows service is touched.
"""

import argparse
import ctypes
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess as sp
import sys
import tempfile
import time

from hosts import LOOPBACK, ROOT, console_pids

# banto-alarm-server-v0.3.0-alpha.12-windows-x86_64.exe of the release
NEW_SHA256 = "f158a4c33bca031d9d75b582d8ab57fa2bf6f8164dcfe0eb01a8b91e80d6ba75"
OLD, NEW = "0.3.0-alpha.11", "0.3.0-alpha.12"
# The reason for a refusal while a server uses the data folder.
BUSY = "別の警報サーバーが使っています（所有者: PID {}・"
ENV = {k: v for k, v in os.environ.items() if not k.upper().startswith("BANTO_")}


def expect(ok, what):
    if not ok:
        raise RuntimeError(what)


def digest(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


class Place:
    """One data folder and the executables that are run on it."""

    def __init__(self, root, facts):
        self.root, self.key = root, facts["key"]
        self.data = root / "data"
        self.data.mkdir()
        self.db = self.data / "alarm-server.db"
        shutil.copyfile(root / "before.db", self.db)
        with socket.socket() as sock:
            sock.bind((LOOPBACK, 0))
            self.port = sock.getsockname()[1]
        self.config = self.data / "banto-alarm-server.toml"
        self.config.write_text(f'listen = "{LOOPBACK}:{self.port}"\n'
                               f'hub_id = "{facts["hubId"]}"\n', encoding="utf-8")

    def args(self, exe, *command):
        return [exe, *command, "--config", self.config, "--data-dir", self.data,
                "--allow-unprotected-place"]

    def command(self, exe, *command, code=0):
        """Runs a command to its end; returns the output and the `key=` lines."""
        done = sp.run(self.args(exe, *command), cwd=self.root, env=ENV, timeout=60,
                      stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=sp.STDOUT)
        text = done.stdout.decode("utf-8", "replace")
        ok = done.returncode == 0 if code == 0 else done.returncode != 0
        expect(ok, f"{command} exited with {done.returncode}: {text}")
        keys = {}
        for line in text.splitlines():
            line = line.removeprefix("banto-alarm-server: ").removeprefix("check: ")
            name, sep, value = line.partition("=")
            if sep and " " not in name:
                keys[name] = value
        return text, keys

    def get(self, path):
        conn = http.client.HTTPConnection(LOOPBACK, self.port, timeout=5)
        try:
            conn.request("GET", path, headers={"Authorization": f"Bearer {self.key}"})
            response = conn.getresponse()
            body = response.read()
            expect(response.status == 200, f"{path}: {response.status}")
            return json.loads(body)
        finally:
            conn.close()

    def history(self):
        page = self.get("/api/v1/alarms/history?limit=1000")
        expect(page["next_before"] is None, "more than one page of history")
        return page["history_id"], {e["seq"]: e for e in page["events"]}


class Running:
    """A server in this private console, stopped by Ctrl-C."""

    def __init__(self, place, exe, version):
        self.place, self.exe, self.version = place, exe, version

    def __enter__(self):
        self.log = tempfile.TemporaryFile(dir=self.place.root)
        self.proc = sp.Popen(self.place.args(self.exe, "run"), cwd=self.place.root,
                             env=ENV, stdin=sp.DEVNULL, stdout=self.log, stderr=sp.STDOUT)
        try:
            deadline = time.monotonic() + 45
            while True:
                expect(self.proc.poll() is None, f"{self.version} exited: {self.output()}")
                try:
                    status = self.place.get("/api/v1/status")
                    break
                except OSError:
                    expect(time.monotonic() < deadline, f"{self.version} does not listen")
                    time.sleep(0.1)
            expect(status["version"] == self.version, f"unexpected {status['version']}")
        except BaseException:
            self.kill()
            raise
        return self

    def output(self):
        self.log.seek(0)
        return self.log.read().decode("utf-8", "replace")

    def kill(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()
        self.log.close()

    def __exit__(self, *_):
        try:
            # Never broadcast in a console with anything else in it.
            expect(console_pids() == {os.getpid(), self.proc.pid}, "a shared console")
            if not ctypes.windll.kernel32.GenerateConsoleCtrlEvent(signal.CTRL_C_EVENT, 0):
                raise ctypes.WinError()
            self.proc.wait(timeout=20)
            expect(self.proc.returncode == 0, f"stopped with {self.proc.returncode}")
        finally:
            self.kill()


def kept(events, before):
    """Every event from before the update, unchanged (columns may be added)."""
    return all(seq in events and event.items() <= events[seq].items()
               for seq, event in before.items())


def exercise(root, old, new):
    facts = json.loads((root / "before.json").read_text(encoding="utf-8"))
    first = facts["history"]
    place = Place(root, facts)

    with Running(place, old, OLD) as server:
        history_id, before = place.history()
        expect(history_id == first["history_id"], "another history")
        expect(kept(before, {e["seq"]: e for e in first["events"]}), "events lost")
        # Beside the running server: the check of the installer passes, the
        # others are refused because it runs, and none of them changes a thing.
        def untouched(what):
            now_id, events = place.history()
            expect(now_id == history_id and kept(events, before), f"{what} changed it")

        _, keys = place.command(new, "check")
        expect(keys["db-migration"].startswith("apply"), f"check: {keys}")
        untouched("check")
        for refused in (["backup"], ["restore", "--from", root / "before.db"]):
            text, _ = place.command(new, *refused, code=1)
            expect(BUSY.format(server.proc.pid) in text, f"refused for another reason: {text}")
            untouched(refused[0])
        # What happened meanwhile is kept too.
        _, before = place.history()
    print("PASS check beside the running server; backup and restore are refused", flush=True)

    _, keys = place.command(new, "check")
    state = keys["db-state"]
    _, keys = place.command(new, "backup")
    backup = Path(keys["backup-file"])
    expect(backup.is_file() and place.data in backup.parents, f"backup: {backup}")
    _, keys = place.command(new, "check", "--after-stop", state)
    expect(keys["db-state"] == state and keys["rollback"] == "exe-only", f"{keys}")
    print("PASS backup without a migration;", state, flush=True)

    with Running(place, new, NEW):
        same_id, events = place.history()
        expect(same_id == history_id and kept(events, before), "changed by the update")
    _, keys = place.command(new, "check", "--after-stop", state)
    expect(keys["db-state"] == "none" and keys["rollback"] == "restore"
           and keys["rollback-determined"] == "yes", f"{keys}")
    print("PASS update by the first start, same history; the way back is restore", flush=True)

    moved = digest(place.db)
    text, _ = place.command(old, "run", code=1)
    expect("migration 111" in text, f"refused for another reason: {text}")
    expect(digest(place.db) == moved, "the refused start changed the database")
    broken = root / "broken.db"
    broken.write_bytes(b"not a database")
    place.command(old, "restore", "--from", broken, code=1)
    expect(digest(place.db) == moved, "the refused restore changed the database")
    print("PASS the release before refuses the moved database and a broken backup", flush=True)

    source, ids = digest(backup), {history_id}
    for exe, version in ((old, OLD), (new, NEW)):
        place.command(exe, "restore", "--from", backup)
        expect(digest(backup) == source, "the backup changed")
        with Running(place, exe, version):
            restored_id, events = place.history()
            expect(restored_id not in ids, "restore kept the history id")
            expect(kept(events, before), "events lost by restore")
            ids.add(restored_id)
        print("PASS restore by", version, "with a new history id", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--new", type=Path, required=True, help="released alpha.12 exe")
    parser.add_argument("--old", type=Path, required=True, help="alpha.11 exe")
    parser.add_argument("--before", type=Path, required=True, help="alpha.11 checkout")
    parser.add_argument("--next", type=Path, required=True, help="alpha.12 checkout")
    parser.add_argument("--private-console", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    old, new = args.old.resolve(strict=True), args.new.resolve(strict=True)
    expect(digest(new) == NEW_SHA256, "not the released executable")
    if args.private_console:
        # A shell that ignores Ctrl-C passes that on, and the server never stops.
        if not ctypes.windll.kernel32.SetConsoleCtrlHandler(None, False):
            raise ctypes.WinError()
        signal.signal(signal.SIGINT, signal.SIG_IGN)
        expect(console_pids() == {os.getpid()}, "requires a private console")
        exercise(args.private_console, old, new)
        return 0
    with tempfile.TemporaryDirectory(prefix="i8-release-") as directory:
        runner = Path(__file__).with_name("rollback.ps1")
        made = sp.run(["pwsh", "-NoProfile", "-File", runner, "-Before", args.before,
                       "-Next", args.next], cwd=ROOT, env=dict(os.environ, I8_KEEP=directory),
                      stdout=sp.PIPE, stderr=sp.STDOUT)
        if made.returncode or not (Path(directory) / "before.json").is_file():
            sys.stdout.buffer.write(made.stdout)
            return 1
        startup = sp.STARTUPINFO()
        startup.dwFlags |= sp.STARTF_USESHOWWINDOW
        startup.wShowWindow = sp.SW_HIDE
        result = sp.run([sys.executable, __file__, *sys.argv[1:],
                         "--private-console", directory],
                        startupinfo=startup, creationflags=sp.CREATE_NEW_CONSOLE,
                        env=dict(os.environ, PYTHONIOENCODING="utf-8"),
                        stdout=sp.PIPE, stderr=sp.STDOUT)
        sys.stdout.buffer.write(result.stdout)
    if result.returncode == 0:
        print("PASS temporary data removed")
    return result.returncode


if __name__ == "__main__":
    if sys.platform != "win32":
        sys.exit("Requires Windows")
    sys.exit(main())
