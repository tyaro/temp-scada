"""Windows-only, keyless smoke test of the two industrial console hosts."""

import ctypes
import hashlib
import http.client
import json
import os
from pathlib import Path
import signal
import socket
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
IND = Path(os.environ.get("I8_INDUSTRIAL", ROOT.parent / "banto-industrial")).resolve()
TARGET = ROOT / "target" / "i8-hosts"
REV = "e9429228c5a0dcf433c9955a5a1474aba5cbbc2c"  # v0.3.0-alpha.12
HOSTS = ("banto-hub", "banto-alarm-server")
LOOPBACK = "127.0.0.1"


def build():
    def git(*args):
        return sp.check_output(["git", "-C", IND, *args]).strip()

    if git("rev-parse", "HEAD").decode() != REV or git("status", "--porcelain"):
        raise RuntimeError(f"Expected clean banto-industrial {REV}")
    args = ["cargo", "build", "--manifest-path", IND / "Cargo.toml",
            "--locked", "--offline", "--target-dir", TARGET, "-j", "4"]
    for host in HOSTS:
        args.extend(["-p", host + "-host", "--bin", host])
    sp.run(args, cwd=ROOT, env=dict(os.environ, CARGO_PROFILE_DEV_DEBUG="0"), check=True)


def console_pids():
    ids = (ctypes.c_ulong * 16)()
    count = ctypes.windll.kernel32.GetConsoleProcessList(ids, len(ids))
    if not 0 < count <= len(ids):
        raise RuntimeError("Cannot verify dedicated test console")
    return set(ids[:count])


def check_listeners(children, ports):
    # Query only the two processes just launched, before making any request.
    script = """
    $ErrorActionPreference = 'Stop'
    Get-NetTCPConnection -State Listen -OwningProcess %d,%d |
        ForEach-Object { "$($_.OwningProcess) $($_.LocalAddress) $($_.LocalPort)" }
    """ % tuple(p.pid for p in children)
    actual = sp.check_output(["pwsh", "-NoProfile", "-Command", script],
                             text=True, timeout=20).splitlines()
    expected = [f"{p.pid} {LOOPBACK} {port}" for p, port in zip(children, ports)]
    if sorted(actual) != sorted(expected) or any(p.poll() is not None for p in children):
        raise RuntimeError("Unexpected host listener or process exit")


def probe(port, expected):
    conn = http.client.HTTPConnection(LOOPBACK, port, timeout=5)
    try:
        conn.request("GET", "/api/v1/status")
        response = conn.getresponse()
        if response.status != expected:
            raise RuntimeError(f"Unexpected status {response.status} on {port}")
        if expected == 200:
            status = json.load(response)
            if status["engine"]["state"] != "not_applied" or not status["version"]:
                raise RuntimeError("Expected a fresh, unconfigured Alarm Server")
            print("Alarm Server version", status["version"])
    finally:
        conn.close()


def run_hosts(root):
    if console_pids() != {os.getpid()}:
        raise RuntimeError("Requires a private console")
    with socket.socket() as hub, socket.socket() as alarm:
        for sock in (hub, alarm):
            sock.bind((LOOPBACK, 0))
        ports = [sock.getsockname()[1] for sock in (hub, alarm)]
    data = root / "alarm"
    data.mkdir()
    config = data / "banto-alarm-server.toml"
    config.write_text(f'listen = "{LOOPBACK}:{ports[1]}"\n', encoding="utf-8")
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("BANTO_")}
    env.update(BANTO_HUB_ROOT=str(root / "hub"), BANTO_HUB_PROFILE="i8",
               BANTO_BIND=LOOPBACK, PORT=str(ports[0]))
    # The console-only development option is for this empty, keyless DB only.
    args = [[], ["run", "--config", config, "--data-dir", data, "--allow-unprotected-place"]]
    children = []
    try:
        for host, options in zip(HOSTS, args):
            exe = TARGET / "debug" / (host + ".exe")
            with exe.open("rb") as f:
                print(host, hashlib.file_digest(f, "sha256").hexdigest())
            children.append(sp.Popen([exe, *options], cwd=root, env=env,
                                     stdout=sp.DEVNULL, stderr=sp.DEVNULL))
        dbs = [root / "hub/profiles/i8/config/banto-hub.sqlite3", data / "alarm-server.db"]
        deadline = time.monotonic() + 45
        while not all(db.is_file() for db in dbs):
            for name, proc in zip(HOSTS, children):
                if proc.poll() is not None:
                    raise RuntimeError(f"{name} exited with {proc.returncode}")
            if time.monotonic() > deadline:
                raise RuntimeError("Missing temporary host databases")
            time.sleep(0.2)
        for attempt in range(10):
            try:
                check_listeners(children, ports)
                break
            except (sp.CalledProcessError, RuntimeError):
                if attempt == 9 or any(p.poll() is not None for p in children):
                    raise
                time.sleep(0.5)
        probe(ports[0], 401)
        probe(ports[1], 200)
        print("PASS loopback listeners, separate databases, Hub 401 and Alarm 200", flush=True)
        probe_env = dict(env, I8_ALARM_PID=str(children[1].pid), I8_ALARM_PORT=str(ports[1]))
        runner = Path(__file__).with_name("run.ps1")
        report = sp.check_output(["pwsh", "-NoProfile", "-File", runner,
                                  "-Industrial", IND, "-HostProbe"],
                                 cwd=ROOT, env=probe_env)
        if b"1 passed" not in report:
            raise RuntimeError("SCADA probe did not run")
        print("PASS SCADA alarm_key_invalid, no current mirror")
        check_listeners(children, ports)
    finally:
        try:
            # Rust console hosts wait for Ctrl-C. Never broadcast in a shared console.
            if children and console_pids() == {os.getpid(), *(p.pid for p in children)}:
                signal.signal(signal.SIGINT, signal.SIG_IGN)
                if not ctypes.windll.kernel32.GenerateConsoleCtrlEvent(signal.CTRL_C_EVENT, 0):
                    raise ctypes.WinError()
                for p in children:
                    p.wait(timeout=20)
        finally:
            for p in children:
                if p.poll() is None:
                    p.kill()
                    p.wait()
    if any(p.returncode != 0 for p in children):
        raise RuntimeError("Console hosts did not shut down cleanly")


if __name__ == "__main__":
    if sys.platform != "win32":
        sys.exit("Requires Windows")
    if sys.argv[1:] == ["--private-console"]:
        # A shell that ignores Ctrl-C passes that on, and the hosts never stop.
        if not ctypes.windll.kernel32.SetConsoleCtrlHandler(None, False):
            raise ctypes.WinError()
        with tempfile.TemporaryDirectory(prefix="i8-hosts-") as directory:
            run_hosts(Path(directory))
        print("PASS both hosts exited normally and temporary data removed")
    elif len(sys.argv) == 1:
        build()
        startup = sp.STARTUPINFO()
        startup.dwFlags |= sp.STARTF_USESHOWWINDOW
        startup.wShowWindow = sp.SW_HIDE
        result = sp.run([sys.executable, __file__, "--private-console"],
                        startupinfo=startup, creationflags=sp.CREATE_NEW_CONSOLE,
                        stdout=sp.PIPE, stderr=sp.STDOUT)
        sys.stdout.buffer.write(result.stdout)
        sys.exit(result.returncode)
    else:
        sys.exit("Usage: python scripts/i8-acceptance/hosts.py")
