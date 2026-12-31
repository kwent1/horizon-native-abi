"""Launch one offscreen client per invocation and count all descendants using a Windows job."""
import argparse
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time


def process_counter():
    """The driver joins before starting Horizon. Count children even if they exit immediately."""
    win = ctypes.WinDLL("kernel32", use_last_error=True)
    win.CreateJobObjectW.restype = wintypes.HANDLE
    win.GetCurrentProcess.restype = wintypes.HANDLE
    win.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    win.QueryInformationJobObject.argtypes = [
        wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p,
    ]
    job = win.CreateJobObjectW(None, None)
    if not job or not win.AssignProcessToJobObject(job, win.GetCurrentProcess()):
        raise ctypes.WinError(ctypes.get_last_error())
    # JOBOBJECT_BASIC_LIMIT_INFORMATION on x64. The driver and client exhaust
    # the two slots. No descendant can execute, even by absolute path.
    if ctypes.sizeof(ctypes.c_void_p) != 8:
        raise RuntimeError("use 64-bit Python")
    limits = (wintypes.DWORD * 16)()
    limits[4] = 8  # JOB_OBJECT_LIMIT_ACTIVE_PROCESS
    limits[10] = 2
    win.SetInformationJobObject.argtypes = [
        wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD,
    ]
    if not win.SetInformationJobObject(job, 2, limits, ctypes.sizeof(limits)):
        raise ctypes.WinError(ctypes.get_last_error())

    def count():
        # JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, TotalProcesses at byte 36.
        info = (wintypes.DWORD * 12)()
        if not win.QueryInformationJobObject(job, 1, info, ctypes.sizeof(info), None):
            raise ctypes.WinError(ctypes.get_last_error())
        return info[9] - 1, info[11]  # exclude driver, count limit terminations
    return count


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("package", type=Path)
    parser.add_argument("resources", type=Path)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("--build", required=True)
    parser.add_argument("--refusal")
    parser.add_argument("--disabled", action="store_true")
    args = parser.parse_args()
    root = args.scratch.resolve()
    root.mkdir(parents=True)
    package = root / "package"
    shutil.copytree(args.package, package)
    exe = args.exe.resolve()
    dll = package / "mod.dll"
    before = digest(dll)
    cmd = [str(exe), "--resources", str(args.resources.resolve()), "--game-dir", str(root / "game"),
           "--offscreen", "--frames", "5", "--width", "640", "--height", "360",
           "--smoke-report", str(root / "smoke.json")]
    (root / "game").mkdir()
    env = {k: os.environ[k] for k in ("SystemRoot", "WINDIR", "SystemDrive", "ComSpec",
                                       "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE") if k in os.environ}
    env.update(PATH=os.path.join(env["SystemRoot"], "System32"),
               HORIZON_LAUNCHER_NO_SELF_UPDATE="1", HORIZON_NO_AUDIO="1")
    for key in ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME",
                "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "USERPROFILE", "CARGO_HOME", "RUSTUP_HOME"):
        path = root / key
        path.mkdir()
        env[key] = str(path)
    if not args.disabled:
        env["HORIZON_EXPERIMENTAL_NATIVE_C"] = str(package)
    for tool in ("rustc.exe", "cargo.exe", "rustup.exe"):
        if any((p / tool).exists() for p in [exe.parent, root, Path(env["PATH"])]):
            raise RuntimeError(f"{tool} available")
    count = process_counter()
    start = time.perf_counter_ns()
    # CREATE_NO_WINDOW allocates a private console helper. Detach instead, while
    # keeping stdout and stderr in the trace.
    detached_process = 0x00000008
    with (root / "client.log").open("wb") as output:
        result = subprocess.run(cmd, env=env, cwd=root, stdout=output, stderr=subprocess.STDOUT,
                                timeout=240, creationflags=detached_process)
    elapsed = (time.perf_counter_ns() - start) / 1e6
    text = (root / "client.log").read_text(encoding="utf-8", errors="replace")
    total, refused = count()
    stats = dict(command=cmd, build=args.build, exe_sha256=digest(exe), before=before,
                 after=digest(dll), processes_including_game=total, job_limit_terminations=refused,
                 job_active_limit_including_driver=2, exit=result.returncode,
                 path=env["PATH"], wall_ms=elapsed, rust_tools_found=False,
                 trace=[s for s in text.splitlines() if "native-c" in s or "HUD_PROBE" in s])
    (root / "run.json").write_text(json.dumps(stats, indent=2), encoding="utf-8")
    print(json.dumps(stats))
    if stats["after"] != before or total - refused != 1:
        raise RuntimeError("changed DLL or additional process")
    if args.refusal:
        if result.returncode != 1 or args.refusal not in text or "HUD_PROBE" in text:
            raise RuntimeError("wrong refusal")
    elif result.returncode or "mod hud_probe content not loaded" in text or ("HUD_PROBE" in text if args.disabled else (
            text.count("HUD_PROBE") != 1 or "HUD_PROBE client_setup hud_mode=AllVisible" not in text
            or f"native-c build={args.build} " not in text
            or not re.search(r"native-c client_setup status=0 first_us=\d+", text))):
        raise RuntimeError("unexpected client result")


if __name__ == "__main__":
    main()
