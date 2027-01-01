"""Low-overhead Windows snapshots taken outside the timed frame intervals."""

import ctypes as ct
from ctypes import wintypes as win
import time


class Memory(ct.Structure):
    _fields_ = [("length", win.DWORD), ("load", win.DWORD)] + [
        (name, ct.c_uint64)
        for name in ("total", "available", "commit", "free_commit", "virtual", "free_virtual", "extra")
    ]


class Power(ct.Structure):
    _fields_ = [
        ("ac", ct.c_ubyte),
        ("battery", ct.c_ubyte),
        ("percent", ct.c_ubyte),
        ("saver", ct.c_ubyte),
        ("remaining", win.DWORD),
        ("capacity", win.DWORD),
    ]


class ProcessEntry(ct.Structure):
    # PROCESSENTRY32W fields up to and including the executable name.
    _fields_ = [
        ("size", win.DWORD),
        ("usage", win.DWORD),
        ("pid", win.DWORD),
        ("heap", ct.c_size_t),
        ("module", win.DWORD),
        ("threads", win.DWORD),
        ("parent", win.DWORD),
        ("priority", win.LONG),
        ("flags", win.DWORD),
        ("exe", win.WCHAR * 260),
    ]


def compiler_count(kernel):
    # Count build tools without retaining process names, IDs or command lines.
    kernel.CreateToolhelp32Snapshot.restype = win.HANDLE
    handle = win.HANDLE(kernel.CreateToolhelp32Snapshot(2, 0))  # TH32CS_SNAPPROCESS
    if handle.value == win.HANDLE(-1).value:
        raise ct.WinError(ct.get_last_error())
    try:
        entry = ProcessEntry()
        entry.size = ct.sizeof(entry)
        count = 0
        more = kernel.Process32FirstW(handle, ct.byref(entry))
        while more:
            count += entry.exe.lower() in ("rustc.exe", "link.exe", "lld-link.exe", "rust-lld.exe")
            more = kernel.Process32NextW(handle, ct.byref(entry))
        if ct.get_last_error() != 18:  # ERROR_NO_MORE_FILES
            raise ct.WinError(ct.get_last_error())
        return count
    finally:
        kernel.CloseHandle(handle)


def snapshot():
    kernel = ct.WinDLL("kernel32", use_last_error=True)
    mem = Memory()
    mem.length = ct.sizeof(mem)
    power = Power()
    idle, kernel_time, user = (ct.c_uint64() for _ in range(3))
    if not kernel.GlobalMemoryStatusEx(ct.byref(mem)) or not kernel.GetSystemPowerStatus(
        ct.byref(power)
    ):
        raise ct.WinError(ct.get_last_error())
    if not kernel.GetSystemTimes(ct.byref(idle), ct.byref(kernel_time), ct.byref(user)):
        raise ct.WinError(ct.get_last_error())
    return dict(
        utc_ns=time.time_ns(),
        mono_ns=time.monotonic_ns(),
        available_mib=mem.available // (1024**2),
        commit_headroom_mib=mem.free_commit // (1024**2),
        compilers=compiler_count(kernel),
        ac=power.ac,
        saver=power.saver,
        idle=idle.value,
        total=kernel_time.value + user.value,
    )


def busy(before, after):
    total = after["total"] - before["total"]
    if total <= 0:
        raise ValueError("invalid CPU clock")
    return 100 * (1 - (after["idle"] - before["idle"]) / total)
