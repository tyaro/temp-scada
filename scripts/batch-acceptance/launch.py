"""Hub を別のコンソールで起動し、標準入力の 1 行で Ctrl+C を送って止める。"""
import subprocess, sys, ctypes
ctypes.windll.kernel32.SetConsoleCtrlHandler(None, False)
exe, log, helper = sys.argv[1:4]
si = subprocess.STARTUPINFO(); si.dwFlags = subprocess.STARTF_USESHOWWINDOW
with open(log, "ab") as f:
    p = subprocess.Popen([exe], stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=si)
print(p.pid, flush=True)
sys.stdin.readline()
if p.poll() is None:
    subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", helper, "-TargetPid", str(p.pid)], creationflags=subprocess.CREATE_NO_WINDOW, timeout=30)
    try: p.wait(timeout=30)
    except subprocess.TimeoutExpired: p.kill(); p.wait(); print("killed", flush=True); sys.exit(9)
print("exit", p.returncode, flush=True)
