#!/usr/bin/env python3
"""ViceHook 0.33.0 development helper CLI (Python 3 stdlib only).

Automates non-destructive inspection, control-pipe commands, plugin hot-reload,
overlay/frame PNG capture (with pure-stdlib RGBA8 alpha cropping), HUD mode
sweeps via the GTBikeVI bridge HTTP API, ffmpeg window capture, and safe
ViceHook.ini patching on Windows.
"""

from __future__ import annotations

import argparse
import configparser
import ctypes
import difflib
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import Any

# Win32 constants
GENERIC_READ = 0x80000000
GENERIC_WRITE = 0x40000000
OPEN_EXISTING = 3
INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value
ERROR_FILE_NOT_FOUND = 2
ERROR_ACCESS_DENIED = 5
ERROR_PIPE_BUSY = 231
ERROR_BROKEN_PIPE = 109
ERROR_MORE_DATA = 234
PIPE_MAX_LINE_BYTES = 4096

DEFAULT_PIPE_NAME = "ViceHook"
DEFAULT_BRIDGE_URL = "http://127.0.0.1:47612"
VICEHOOK_DLL = "ViceHook.dll"
VICEHOOK_INI = "ViceHook.ini"
VICEHOOK_LOG = "ViceHook.log"
VICECONSOLE_RUN = "ViceConsole.run"
VICECONSOLE_LOG = "ViceConsole.log"
VICEOVERLAY_PNG = "ViceOverlay.png"
VICEFRAME_PNG = "ViceFrame.png"
PLUGIN_ASI = "GTBikeVI.asi"

# Process names used by VODKA / related GTA VI runners
RUNNER_EXES = (
    "larp.exe",
    "victory.exe",
    "vodka.exe",
    "vodka-continued.exe",
    "darner.exe",
)

# DXGI_FORMAT values relevant to ViceHook present.cpp frameshot diagnostics
DXGI_FORMAT_NAMES = {
    10: "DXGI_FORMAT_R16G16B16A16_FLOAT (HDR)",
    24: "DXGI_FORMAT_R10G10B10A2_UNORM",
    28: "DXGI_FORMAT_R8G8B8A8_UNORM",
    29: "DXGI_FORMAT_R8G8B8A8_UNORM_SRGB",
    87: "DXGI_FORMAT_B8G8R8A8_UNORM",
    91: "DXGI_FORMAT_B8G8R8A8_UNORM_SRGB",
}

# GTBikeVI hud_mode enum mapping (crates/protocol/src/lib.rs)
HUD_MODES: dict[str, tuple[int, str]] = {
    "full": (0, "full"),
    "0": (0, "full"),
    "comp": (1, "compact"),
    "compact": (1, "compact"),
    "1": (1, "compact"),
    "min": (2, "minimal"),
    "minimal": (2, "minimal"),
    "2": (2, "minimal"),
    "off": (3, "off"),
    "3": (3, "off"),
}

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent


class DevToolError(RuntimeError):
    """Structured error carrying a process exit code."""

    def __init__(self, message: str, exit_code: int = 1, details: dict[str, Any] | None = None):
        super().__init__(message)
        self.exit_code = exit_code
        self.details = details or {}


# ---------------------------------------------------------------------------
# Mods folder discovery (mirrors crates/bridge/src/plugin_deploy.rs)
# ---------------------------------------------------------------------------


def _expand_path(raw: str) -> Path:
    return Path(os.path.expandvars(os.path.expanduser(raw.strip())))


def _norm_key(p: Path) -> str:
    s = str(p).replace("/", "\\").rstrip("\\")
    if not s:
        s = str(p)
    return s.lower() if os.name == "nt" else s


def _push_unique(out: list[Path], path: Path) -> None:
    if not str(path).strip():
        return
    key = _norm_key(path)
    if not any(_norm_key(existing) == key for existing in out):
        out.append(path)


def _read_json_mods_dirs(
    out: list[Path],
    app_data: str | None,
    local_app_data: str | None,
) -> None:
    if app_data and app_data.strip():
        cfg = Path(app_data.strip()) / "app.skuza.vodka" / "launcher-config.json"
        try:
            data = json.loads(cfg.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            data = None
        if isinstance(data, dict):
            paths = data.get("paths")
            if isinstance(paths, dict):
                mods_dir = paths.get("modsDir")
                if isinstance(mods_dir, str) and mods_dir.strip():
                    _push_unique(out, _expand_path(mods_dir))
                larp_exe = paths.get("larpExe")
                if isinstance(larp_exe, str) and larp_exe.strip():
                    parent = _expand_path(larp_exe).parent
                    if str(parent).strip():
                        _push_unique(out, parent / "mods")

    if local_app_data and local_app_data.strip():
        cfg = Path(local_app_data.strip()) / "AmericasLauncher" / "config.json"
        try:
            data = json.loads(cfg.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            data = None
        if isinstance(data, dict):
            for key in ("VodkaInstallDir", "VodkaRoot"):
                val = data.get(key)
                if isinstance(val, str) and val.strip():
                    _push_unique(out, _expand_path(val) / "mods")


def candidate_mods_dirs(
    override_dir: str | Path | None = None,
    larp_mods_dir: str | None = None,
    app_data: str | None = None,
    local_app_data: str | None = None,
) -> list[Path]:
    """Return candidate VODKA mods directories in modern-first priority order."""
    out: list[Path] = []
    if override_dir is not None and str(override_dir).strip():
        _push_unique(out, _expand_path(str(override_dir)))
    if larp_mods_dir and larp_mods_dir.strip():
        _push_unique(out, _expand_path(larp_mods_dir))
    _read_json_mods_dirs(out, app_data, local_app_data)
    if local_app_data and local_app_data.strip():
        base = Path(local_app_data.strip())
        for rel in (
            ("vodka-continued", "mods"),
            ("vodka", "mods"),
            ("victory", "mods"),
            ("darner", "mods"),
            ("larp", "mods"),
            # Legacy fallback, always last.
            ("AmericasLauncher", "sources", "vodka", "target", "release", "mods"),
        ):
            _push_unique(out, base.joinpath(*rel))
    return out


def discover_mods_dir(
    override_dir: str | Path | None = None,
    larp_mods_dir: str | None = None,
    app_data: str | None = None,
    local_app_data: str | None = None,
) -> tuple[Path | None, list[Path]]:
    """Select the active VODKA mods directory and return all existing candidates."""
    if override_dir is not None and str(override_dir).strip():
        explicit = _expand_path(str(override_dir))
        all_cands = candidate_mods_dirs(
            explicit,
            larp_mods_dir if larp_mods_dir is not None else os.environ.get("LARP_MODS_DIR"),
            app_data if app_data is not None else os.environ.get("APPDATA"),
            local_app_data if local_app_data is not None else os.environ.get("LOCALAPPDATA"),
        )
        return explicit, [p for p in all_cands if p.is_dir()]

    all_cands = candidate_mods_dirs(
        None,
        larp_mods_dir if larp_mods_dir is not None else os.environ.get("LARP_MODS_DIR"),
        app_data if app_data is not None else os.environ.get("APPDATA"),
        local_app_data if local_app_data is not None else os.environ.get("LOCALAPPDATA"),
    )
    existing = [p for p in all_cands if p.is_dir()]
    if not existing:
        return None, []
    with_vh = [p for p in existing if (p / VICEHOOK_DLL).is_file()]
    if with_vh:
        best = with_vh[0]
        best_mtime: float | None = None
        for idx, d in enumerate(with_vh):
            log_file = d / VICEHOOK_LOG
            try:
                mtime = log_file.stat().st_mtime
            except OSError:
                mtime = None
            if idx == 0:
                best, best_mtime = d, mtime
            elif mtime is not None and (best_mtime is None or mtime > best_mtime):
                best, best_mtime = d, mtime
        return best, existing
    return existing[0], existing


# ---------------------------------------------------------------------------
# ViceHook.ini parsing & comment-preserving patcher
# ---------------------------------------------------------------------------


def _parse_bool_flag(raw: str | None) -> bool:
    if raw is None:
        return False
    val = raw.strip().lower()
    return val in ("1", "true", "yes", "on")


def parse_vicehook_ini(path: Path) -> dict[str, Any]:
    """Read ViceHook.ini settings without modifying the file."""
    info: dict[str, Any] = {
        "exists": False,
        "path": str(path),
        "pipe_on": False,
        "pipe_name": DEFAULT_PIPE_NAME,
        "overlay_in_frame": False,
        "sections": {},
    }
    if not path.is_file():
        return info
    raw = path.read_text(encoding="utf-8-sig", errors="replace")
    parser = configparser.ConfigParser(
        interpolation=None,
        comment_prefixes=(";", "#"),
        inline_comment_prefixes=(";",),
        strict=False,
    )
    parser.read_string(raw)
    sections = {sec.lower(): {k.lower(): v.strip() for k, v in parser.items(sec)} for sec in parser.sections()}
    pipe_sec = sections.get("pipe", {})
    overlay_sec = sections.get("overlay", {})
    info["exists"] = True
    info["pipe_on"] = _parse_bool_flag(pipe_sec.get("on"))
    pipe_name = pipe_sec.get("name", "").strip()
    info["pipe_name"] = pipe_name or DEFAULT_PIPE_NAME
    info["overlay_in_frame"] = _parse_bool_flag(overlay_sec.get("in_frame"))
    info["sections"] = sections
    return info


_SECTION_RE = re.compile(r"^(\s*)\[([^\]]+)\](\s*(?:[;#].*)?)$")
_KEYVAL_RE = re.compile(r"^(\s*)([^=\s;#][^=]*?)(\s*=\s*)([^;#\r\n]*?)(\s*(?:[;#].*)?)$")


def patch_vicehook_ini_text(text: str, updates: dict[tuple[str, str], str]) -> str:
    """Update INI keys while preserving all comments, ordering, spacing, and EOL style."""
    if not updates:
        return text

    bom = ""
    if text.startswith("\ufeff"):
        bom = "\ufeff"
        text = text[1:]

    newline = "\r\n" if "\r\n" in text else "\n"
    ends_with_nl = text.endswith("\n") or text.endswith("\r\n")
    lines = text.splitlines() if text else []

    pending: dict[tuple[str, str], tuple[str, str, str]] = {
        (sec.lower(), key.lower()): (sec, key, val) for (sec, key), val in updates.items()
    }

    # First pass: map sections -> (header_idx, end_idx_exclusive, last_content_idx)
    def scan_sections(cur_lines: list[str]) -> dict[str, tuple[int, int, int]]:
        bounds: dict[str, tuple[int, int, int]] = {}
        cur_name: str | None = None
        cur_start = 0
        cur_last_content = 0
        for idx, line in enumerate(cur_lines):
            m = _SECTION_RE.match(line)
            if m:
                if cur_name is not None:
                    bounds[cur_name] = (cur_start, idx, cur_last_content)
                cur_name = m.group(2).strip().lower()
                cur_start = idx
                cur_last_content = idx
            elif cur_name is not None and line.strip():
                cur_last_content = idx
        if cur_name is not None:
            bounds[cur_name] = (cur_start, len(cur_lines), cur_last_content)
        return bounds

    # Update existing keys in place.
    cur_sec: str | None = None
    for idx, line in enumerate(lines):
        ms = _SECTION_RE.match(line)
        if ms:
            cur_sec = ms.group(2).strip().lower()
            continue
        if cur_sec is None:
            continue
        mk = _KEYVAL_RE.match(line)
        if not mk:
            continue
        key_lower = mk.group(2).strip().lower()
        target = (cur_sec, key_lower)
        if target in pending:
            _, _, new_val = pending.pop(target)
            indent, key_orig, sep, _old_val, tail = mk.groups()
            # Keep trailing space before inline comment if one existed.
            if tail and not tail.startswith((" ", "\t")):
                tail = " " + tail
            lines[idx] = f"{indent}{key_orig}{sep}{new_val}{tail}"

    # Insert missing keys into existing sections, preserving order.
    if pending:
        to_insert_by_sec: dict[str, list[tuple[str, str]]] = {}
        remaining: list[tuple[str, str, str]] = []
        bounds = scan_sections(lines)
        for (_sec_l, _key_l), (sec, key, val) in pending.items():
            if sec.lower() in bounds:
                to_insert_by_sec.setdefault(sec.lower(), []).append((key, val))
            else:
                remaining.append((sec, key, val))

        # Apply insertions from bottom section to top so indices remain valid.
        for sec_l in sorted(to_insert_by_sec.keys(), key=lambda s: bounds[s][0], reverse=True):
            _, _, last_content_idx = bounds[sec_l]
            insert_at = last_content_idx + 1
            new_entries = [f"{k} = {v}" for k, v in to_insert_by_sec[sec_l]]
            lines[insert_at:insert_at] = new_entries

        # Append missing sections.
        by_new_sec: dict[str, tuple[str, list[tuple[str, str]]]] = {}
        for sec, key, val in remaining:
            entry = by_new_sec.setdefault(sec.lower(), (sec, []))
            entry[1].append((key, val))
        for sec, kvs in by_new_sec.values():
            if lines and lines[-1].strip():
                lines.append("")
            lines.append(f"[{sec}]")
            for k, v in kvs:
                lines.append(f"{k} = {v}")

    result = newline.join(lines)
    if lines and (ends_with_nl or not text):
        result += newline
    return bom + result


def write_atomic_bytes(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=str(path.parent))
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp_path, path)
    except Exception:
        try:
            tmp_path.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


# ---------------------------------------------------------------------------
# Pipe transport (\\.\pipe\ViceHook via Win32 WaitNamedPipeW + CreateFileW)
# ---------------------------------------------------------------------------


def normalize_pipe_path(pipe_name: str) -> str:
    name = pipe_name.strip() or DEFAULT_PIPE_NAME
    if name.startswith("\\\\.\\pipe\\"):
        return name
    return r"\\.\pipe" + "\\" + name


def resolve_pipe_name(explicit_name: str | None, ini_info: dict[str, Any] | None) -> str:
    if explicit_name and explicit_name.strip():
        return explicit_name.strip()
    if ini_info and isinstance(ini_info.get("pipe_name"), str) and ini_info["pipe_name"].strip():
        return ini_info["pipe_name"].strip()
    return DEFAULT_PIPE_NAME


def is_pipe_present(pipe_name: str) -> bool:
    """Check pipe existence without opening a client connection."""
    target = normalize_pipe_path(pipe_name).rsplit("\\", 1)[-1].lower()
    if os.name != "nt":
        return False
    try:
        entries = os.listdir(r"\\.\pipe")
    except OSError:
        return False
    return any(entry.lower() == target for entry in entries)


def parse_pipe_reply(raw: str) -> dict[str, Any]:
    """Parse one JSON reply line from ViceHook's control pipe."""
    line = raw.strip()
    if not line:
        raise DevToolError("Empty reply from ViceHook pipe", exit_code=2)
    try:
        obj = json.loads(line)
    except ValueError as exc:
        raise DevToolError(
            f"Malformed JSON reply from ViceHook pipe: {line[:200]}",
            exit_code=2,
            details={"raw": line[:400], "error": str(exc)},
        ) from exc
    if not isinstance(obj, dict):
        raise DevToolError(
            f"Unexpected JSON type from ViceHook pipe: {type(obj).__name__}",
            exit_code=2,
            details={"raw": line[:400]},
        )
    if "ok" not in obj or not isinstance(obj["ok"], bool):
        raise DevToolError(
            f"ViceHook pipe reply missing boolean 'ok' field: {line[:200]}",
            exit_code=2,
            details={"raw": line[:400]},
        )
    lines = obj.get("lines", [])
    if not isinstance(lines, list):
        raise DevToolError(
            f"ViceHook pipe reply has non-list 'lines' field: {line[:200]}",
            exit_code=2,
            details={"raw": line[:400]},
        )
    return {
        "ok": obj["ok"],
        "lines": [str(item) for item in lines],
    }


def _win32_open_pipe(pipe_path: str, timeout_s: float) -> tuple[Any, int]:
    """Open a Windows named pipe with bounded WaitNamedPipeW + CreateFileW timeout."""
    from ctypes import wintypes

    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.WaitNamedPipeW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD]
    k32.WaitNamedPipeW.restype = wintypes.BOOL
    k32.CreateFileW.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        ctypes.c_void_p,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.HANDLE,
    ]
    k32.CreateFileW.restype = wintypes.HANDLE

    deadline = time.monotonic() + max(0.05, timeout_s)
    last_err = ERROR_FILE_NOT_FOUND
    while True:
        handle = k32.CreateFileW(
            pipe_path,
            GENERIC_READ | GENERIC_WRITE,
            0,
            None,
            OPEN_EXISTING,
            0,
            None,
        )
        if handle and handle != INVALID_HANDLE_VALUE:
            return handle, 0

        last_err = ctypes.get_last_error()
        if last_err == ERROR_FILE_NOT_FOUND:
            return None, last_err
        if last_err == ERROR_ACCESS_DENIED:
            return None, last_err
        if last_err != ERROR_PIPE_BUSY:
            return None, last_err

        remaining_ms = int((deadline - time.monotonic()) * 1000)
        if remaining_ms <= 0:
            return None, ERROR_PIPE_BUSY
        wait_ms = min(remaining_ms, 500)
        k32.WaitNamedPipeW(pipe_path, wait_ms)
        if time.monotonic() >= deadline:
            return None, ERROR_PIPE_BUSY


def pipe_send_command(
    command: str,
    pipe_name: str = DEFAULT_PIPE_NAME,
    connect_timeout_s: float = 3.0,
    read_timeout_s: float = 15.0,
) -> dict[str, Any]:
    """Send a single console command line over \\\\.\\pipe\\<pipe_name> and parse JSON reply."""
    if os.name != "nt":
        raise DevToolError("Windows named pipes are only supported on Windows.", exit_code=2)

    encoded = (command.rstrip("\r\n") + "\n").encode("utf-8")
    if len(encoded) - 1 > PIPE_MAX_LINE_BYTES:
        raise DevToolError(
            f"Command exceeds ViceHook pipe limit of {PIPE_MAX_LINE_BYTES} bytes.",
            exit_code=2,
        )

    from ctypes import wintypes

    pipe_path = normalize_pipe_path(pipe_name)
    handle, err = _win32_open_pipe(pipe_path, connect_timeout_s)
    if handle is None:
        if err == ERROR_FILE_NOT_FOUND:
            msg = (
                f"Pipe {pipe_path} not found. Is the game running with ViceHook.ini [pipe] on = 1?"
            )
        elif err == ERROR_PIPE_BUSY:
            msg = f"Pipe {pipe_path} is busy (single client instance in use)."
        elif err == ERROR_ACCESS_DENIED:
            msg = f"Access denied opening {pipe_path} (owner-only DACL or busy instance)."
        else:
            msg = f"Failed to open {pipe_path} (Win32 error {err})."
        raise DevToolError(msg, exit_code=2, details={"win32_error": err, "pipe_path": pipe_path})

    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.WriteFile.argtypes = [
        wintypes.HANDLE,
        ctypes.c_void_p,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
        ctypes.c_void_p,
    ]
    k32.WriteFile.restype = wintypes.BOOL
    k32.ReadFile.argtypes = [
        wintypes.HANDLE,
        ctypes.c_void_p,
        wintypes.DWORD,
        ctypes.POINTER(wintypes.DWORD),
        ctypes.c_void_p,
    ]
    k32.ReadFile.restype = wintypes.BOOL
    k32.CancelIoEx.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
    k32.CancelIoEx.restype = wintypes.BOOL
    k32.CloseHandle.argtypes = [wintypes.HANDLE]
    k32.CloseHandle.restype = wintypes.BOOL

    closed = threading.Event()

    def close_once() -> None:
        if not closed.is_set():
            closed.set()
            k32.CloseHandle(wintypes.HANDLE(handle))

    try:
        written = wintypes.DWORD(0)
        ok_w = k32.WriteFile(
            wintypes.HANDLE(handle),
            encoded,
            len(encoded),
            ctypes.byref(written),
            None,
        )
        if not ok_w or written.value != len(encoded):
            w_err = ctypes.get_last_error()
            raise DevToolError(
                f"WriteFile failed on {pipe_path} (Win32 error {w_err}).",
                exit_code=2,
                details={"win32_error": w_err},
            )

        result_box: dict[str, Any] = {}

        def reader() -> None:
            buf = bytearray()
            chunk = ctypes.create_string_buffer(4096)
            read_n = wintypes.DWORD(0)
            while True:
                ok_r = k32.ReadFile(
                    wintypes.HANDLE(handle),
                    chunk,
                    len(chunk),
                    ctypes.byref(read_n),
                    None,
                )
                if not ok_r:
                    r_err = ctypes.get_last_error()
                    if r_err not in (0, ERROR_BROKEN_PIPE):
                        result_box["err"] = r_err
                    break
                if read_n.value == 0:
                    break
                buf.extend(chunk.raw[: read_n.value])
                if b"\n" in buf:
                    break
            result_box["raw"] = bytes(buf).split(b"\n", 1)[0].decode("utf-8", errors="replace")

        t = threading.Thread(target=reader, daemon=True)
        t.start()
        t.join(max(0.1, read_timeout_s))
        if t.is_alive():
            k32.CancelIoEx(wintypes.HANDLE(handle), None)
            close_once()
            t.join(0.25)
            raise DevToolError(
                f"Timed out waiting {read_timeout_s:.1f}s for reply from {pipe_path}.",
                exit_code=2,
                details={"pipe_path": pipe_path, "command": command},
            )

        raw_line = result_box.get("raw", "")
        if not raw_line and "err" in result_box:
            raise DevToolError(
                f"ReadFile failed on {pipe_path} (Win32 error {result_box['err']}).",
                exit_code=2,
                details={"win32_error": result_box["err"]},
            )
        parsed = parse_pipe_reply(raw_line)
        parsed["transport"] = "pipe"
        parsed["pipe_path"] = pipe_path
        return parsed
    finally:
        close_once()


def file_fallback_send_command(
    mods_dir: Path,
    command: str,
    timeout_s: float = 5.0,
) -> dict[str, Any]:
    """Write a command to ViceConsole.run and tail ViceConsole.log for output."""
    log_path = mods_dir / VICECONSOLE_LOG
    run_path = mods_dir / VICECONSOLE_RUN
    start_pos = log_path.stat().st_size if log_path.is_file() else 0

    payload = (command.rstrip("\r\n") + "\n").encode("utf-8")
    write_atomic_bytes(run_path, payload)

    deadline = time.monotonic() + max(0.2, timeout_s)
    collected: list[str] = []
    pos = start_pos
    last_growth = time.monotonic()
    while time.monotonic() < deadline:
        if log_path.is_file():
            size = log_path.stat().st_size
            if size < pos:
                pos = 0
            if size > pos:
                with log_path.open("rb") as f:
                    f.seek(pos)
                    data = f.read()
                cut = data.rfind(b"\n")
                if cut >= 0:
                    pos += cut + 1
                    lines = data[:cut].decode("utf-8", errors="replace").splitlines()
                    collected.extend(lines)
                    last_growth = time.monotonic()
        if collected and (time.monotonic() - last_growth) >= 0.4:
            break
        time.sleep(0.1)

    if not collected:
        raise DevToolError(
            f"Wrote command to {run_path}, but no new lines appeared in {log_path} within {timeout_s:.1f}s.",
            exit_code=2,
            details={"run_path": str(run_path), "log_path": str(log_path)},
        )
    return {
        "ok": True,
        "lines": collected,
        "transport": "file_fallback",
        "run_path": str(run_path),
        "log_path": str(log_path),
    }


def send_command(
    command: str,
    mods_dir: Path | None,
    pipe_name: str,
    fallback_file: bool = False,
    connect_timeout_s: float = 3.0,
    read_timeout_s: float = 15.0,
) -> dict[str, Any]:
    """Send a console command via pipe, with optional or busy/denied file fallback."""
    if fallback_file:
        if mods_dir is None:
            raise DevToolError("Cannot use --fallback-file without a discovered mods_dir.", exit_code=2)
        return file_fallback_send_command(mods_dir, command, timeout_s=min(read_timeout_s, 10.0))

    try:
        return pipe_send_command(
            command,
            pipe_name=pipe_name,
            connect_timeout_s=connect_timeout_s,
            read_timeout_s=read_timeout_s,
        )
    except DevToolError as exc:
        win_err = exc.details.get("win32_error")
        if win_err in (ERROR_PIPE_BUSY, ERROR_ACCESS_DENIED) and mods_dir is not None:
            res = file_fallback_send_command(mods_dir, command, timeout_s=min(read_timeout_s, 8.0))
            res["fallback_reason"] = str(exc)
            return res
        raise


# ---------------------------------------------------------------------------
# Win32 process & window inspection (strictly read-only, zero focus steal)
# ---------------------------------------------------------------------------


def find_runner_processes() -> list[dict[str, Any]]:
    """Return running VODKA/runner processes using tasklist CSV output."""
    if os.name != "nt":
        return []
    try:
        proc = subprocess.run(
            ["tasklist", "/FO", "CSV", "/NH"],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    found: list[dict[str, Any]] = []
    targets = {exe.lower() for exe in RUNNER_EXES}
    for line in proc.stdout.splitlines():
        m = re.match(r'^"([^"]+)","(\d+)"', line.strip())
        if not m:
            continue
        name, pid_s = m.group(1), m.group(2)
        if name.lower() in targets:
            found.append({"name": name, "pid": int(pid_s)})
    return found


def _set_dpi_aware_once() -> None:
    if os.name != "nt":
        return
    try:
        u = ctypes.windll.user32
        # DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
        u.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    except (AttributeError, OSError):
        try:
            ctypes.windll.user32.SetProcessDPIAware()
        except (AttributeError, OSError):
            pass


def inspect_windows(pids: set[int] | None = None) -> list[dict[str, Any]]:
    """Enumerate sgaWindowClass and ViceHookOverlay windows without stealing focus."""
    if os.name != "nt":
        return []
    from ctypes import wintypes

    _set_dpi_aware_once()
    u = ctypes.windll.user32
    windows: list[dict[str, Any]] = []
    target_classes = {"sgawindowclass", "vicehookoverlay"}
    pid_set = pids or set()

    enum_proc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

    def callback(hwnd: int, _lparam: int) -> bool:
        pid = wintypes.DWORD(0)
        u.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        cls_buf = ctypes.create_unicode_buffer(256)
        u.GetClassNameW(hwnd, cls_buf, len(cls_buf))
        cls_name = cls_buf.value
        match_class = cls_name.lower() in target_classes
        match_pid = pid.value in pid_set
        if not (match_class or (match_pid and u.IsWindowVisible(hwnd))):
            return True

        title_buf = ctypes.create_unicode_buffer(512)
        u.GetWindowTextW(hwnd, title_buf, len(title_buf))

        win_r = wintypes.RECT()
        u.GetWindowRect(hwnd, ctypes.byref(win_r))

        cli_r = wintypes.RECT()
        u.GetClientRect(hwnd, ctypes.byref(cli_r))
        tl = wintypes.POINT(cli_r.left, cli_r.top)
        br = wintypes.POINT(cli_r.right, cli_r.bottom)
        u.ClientToScreen(hwnd, ctypes.byref(tl))
        u.ClientToScreen(hwnd, ctypes.byref(br))

        windows.append(
            {
                "hwnd": int(hwnd),
                "hwnd_hex": f"0x{int(hwnd):X}",
                "pid": int(pid.value),
                "class_name": cls_name,
                "title": title_buf.value,
                "visible": bool(u.IsWindowVisible(hwnd)),
                "minimized": bool(u.IsIconic(hwnd)),
                "window_rect": [win_r.left, win_r.top, win_r.right, win_r.bottom],
                "client_rect": [tl.x, tl.y, br.x, br.y],
                "width": max(0, br.x - tl.x),
                "height": max(0, br.y - tl.y),
            }
        )
        return True

    u.EnumWindows(enum_proc(callback), 0)
    return windows


def pick_target_window(windows: list[dict[str, Any]], target: str) -> dict[str, Any] | None:
    if target == "overlay":
        matches = [w for w in windows if w["class_name"].lower() == "vicehookoverlay"]
        return matches[0] if matches else None
    # game
    sga = [w for w in windows if w["class_name"].lower() == "sgawindowclass"]
    if sga:
        return max(sga, key=lambda w: w["width"] * w["height"])
    fallback = [
        w
        for w in windows
        if w["visible"] and w["class_name"].lower() not in ("vicehookoverlay", "consolewindowclass")
    ]
    return max(fallback, key=lambda w: w["width"] * w["height"]) if fallback else None


# ---------------------------------------------------------------------------
# Pure-stdlib 8-bit RGBA PNG decoder, encoder, and alpha-bbox cropper
# ---------------------------------------------------------------------------


def _paeth_predictor(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def _png_chunk(chunk_type: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(chunk_type)
    crc = zlib.crc32(data, crc) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + chunk_type + data + struct.pack(">I", crc)


def decode_png_rgba8(data: bytes) -> tuple[int, int, bytes]:
    """Decode a non-interlaced 8-bit RGBA PNG into (width, height, raw_rgba_bytes)."""
    if len(data) < 8 or data[:8] != PNG_SIGNATURE:
        raise DevToolError("Invalid PNG signature.")

    pos = 8
    ihdr: tuple[int, int, int, int, int, int, int] | None = None
    idat_parts: list[bytes] = []
    saw_iend = False

    while pos + 8 <= len(data):
        length = struct.unpack_from(">I", data, pos)[0]
        ctype = data[pos + 4 : pos + 8]
        chunk_start = pos + 8
        chunk_end = chunk_start + length
        crc_end = chunk_end + 4
        if crc_end > len(data):
            raise DevToolError("Truncated PNG chunk.")
        cdata = data[chunk_start:chunk_end]
        pos = crc_end
        if ctype == b"IHDR":
            if length != 13:
                raise DevToolError("Invalid PNG IHDR chunk length.")
            ihdr = struct.unpack(">IIBBBBB", cdata)
        elif ctype == b"IDAT":
            idat_parts.append(cdata)
        elif ctype == b"IEND":
            saw_iend = True
            break

    if ihdr is None or not idat_parts or not saw_iend:
        raise DevToolError("Incomplete PNG data (missing IHDR, IDAT, or IEND).")

    width, height, bit_depth, color_type, compression, filter_method, interlace = ihdr
    if width <= 0 or height <= 0:
        raise DevToolError(f"Invalid PNG dimensions: {width}x{height}.")
    if bit_depth != 8 or color_type != 6:
        raise DevToolError(
            f"Unsupported PNG format (bit_depth={bit_depth}, color_type={color_type}); expected 8-bit RGBA (8, 6)."
        )
    if compression != 0 or filter_method != 0 or interlace != 0:
        raise DevToolError(
            f"Unsupported PNG encoding (compression={compression}, filter={filter_method}, interlace={interlace})."
        )

    raw = zlib.decompress(b"".join(idat_parts))
    bpp = 4
    stride = width * bpp
    expected = height * (stride + 1)
    if len(raw) != expected:
        raise DevToolError(f"Decompressed PNG size mismatch: got {len(raw)}, expected {expected}.")

    out = bytearray(height * stride)
    prev_row = bytes(stride)
    in_off = 0
    for y in range(height):
        flt = raw[in_off]
        in_off += 1
        scan = raw[in_off : in_off + stride]
        in_off += stride
        row = bytearray(stride)

        if flt == 0:  # None
            row[:] = scan
        elif flt == 1:  # Sub
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                row[x] = (scan[x] + left) & 0xFF
        elif flt == 2:  # Up
            for x in range(stride):
                row[x] = (scan[x] + prev_row[x]) & 0xFF
        elif flt == 3:  # Average
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                up = prev_row[x]
                row[x] = (scan[x] + ((left + up) >> 1)) & 0xFF
        elif flt == 4:  # Paeth
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                up = prev_row[x]
                up_left = prev_row[x - bpp] if x >= bpp else 0
                row[x] = (scan[x] + _paeth_predictor(left, up, up_left)) & 0xFF
        else:
            raise DevToolError(f"Unsupported PNG scanline filter type: {flt}.")

        out[y * stride : (y + 1) * stride] = row
        prev_row = bytes(row)

    return width, height, bytes(out)


def encode_png_rgba8(width: int, height: int, rgba: bytes, compress_level: int = 6) -> bytes:
    """Encode raw 8-bit RGBA pixels into a PNG byte string (filter 0 = None)."""
    stride = width * 4
    if len(rgba) != height * stride:
        raise DevToolError(
            f"RGBA buffer length mismatch: got {len(rgba)}, expected {height * stride}."
        )
    raw = bytearray(height * (stride + 1))
    dst = 0
    for y in range(height):
        raw[dst] = 0
        dst += 1
        src = y * stride
        raw[dst : dst + stride] = rgba[src : src + stride]
        dst += stride
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=compress_level)
    return PNG_SIGNATURE + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"IDAT", idat) + _png_chunk(b"IEND", b"")


def find_alpha_bbox(
    width: int,
    height: int,
    rgba: bytes,
    alpha_threshold: int = 0,
) -> tuple[int, int, int, int] | None:
    """Return inclusive-exclusive (left, top, right, bottom) bbox of pixels with alpha > threshold."""
    stride = width * 4
    min_x = width
    min_y = height
    max_x = -1
    max_y = -1
    for y in range(height):
        row_off = y * stride
        alpha_slice = rgba[row_off + 3 : row_off + stride : 4]
        # Fast skip fully transparent rows
        if alpha_threshold == 0 and not any(alpha_slice):
            continue
        for x, a in enumerate(alpha_slice):
            if a > alpha_threshold:
                if x < min_x:
                    min_x = x
                if x > max_x:
                    max_x = x
                if y < min_y:
                    min_y = y
                if y > max_y:
                    max_y = y
    if max_x < 0:
        return None
    return (min_x, min_y, max_x + 1, max_y + 1)


def crop_transparent_rgba8(
    width: int,
    height: int,
    rgba: bytes,
    pad: int = 0,
    alpha_threshold: int = 0,
) -> tuple[int, int, bytes, tuple[int, int, int, int] | None]:
    """Crop transparent margins from an RGBA8 buffer, preserving pad pixels around content."""
    bbox = find_alpha_bbox(width, height, rgba, alpha_threshold=alpha_threshold)
    if bbox is None:
        return width, height, rgba, None
    pad = max(0, int(pad))
    left = max(0, bbox[0] - pad)
    top = max(0, bbox[1] - pad)
    right = min(width, bbox[2] + pad)
    bottom = min(height, bbox[3] + pad)
    cw = right - left
    ch = bottom - top
    stride = width * 4
    out = bytearray(cw * ch * 4)
    c_stride = cw * 4
    for y in range(ch):
        src_off = (top + y) * stride + left * 4
        dst_off = y * c_stride
        out[dst_off : dst_off + c_stride] = rgba[src_off : src_off + c_stride]
    return cw, ch, bytes(out), (left, top, right, bottom)


def crop_png_bytes(data: bytes, pad: int = 0) -> tuple[bytes, dict[str, Any]]:
    """Decode RGBA8 PNG bytes, crop transparent margins, and re-encode."""
    w, h, rgba = decode_png_rgba8(data)
    cw, ch, cropped, bbox = crop_transparent_rgba8(w, h, rgba, pad=pad)
    if bbox is None:
        return data, {
            "cropped": False,
            "empty_overlay": True,
            "source_size": [w, h],
            "output_size": [w, h],
            "bbox": None,
        }
    return encode_png_rgba8(cw, ch, cropped), {
        "cropped": True,
        "empty_overlay": False,
        "source_size": [w, h],
        "output_size": [cw, ch],
        "bbox": list(bbox),
        "pad": max(0, int(pad)),
    }


# ---------------------------------------------------------------------------
# ffmpeg detection & capture command builder
# ---------------------------------------------------------------------------


def inspect_ffmpeg() -> dict[str, Any]:
    path = shutil.which("ffmpeg")
    info: dict[str, Any] = {
        "available": bool(path),
        "path": path,
        "gfxcapture": False,
        "ddagrab": False,
    }
    if not path:
        return info
    try:
        proc = subprocess.run(
            [path, "-hide_banner", "-filters"],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
        out = proc.stdout + "\n" + proc.stderr
        info["gfxcapture"] = bool(re.search(r"\bgfxcapture\b", out))
        info["ddagrab"] = bool(re.search(r"\bddagrab\b", out))
    except (OSError, subprocess.SubprocessError):
        pass
    return info


def parse_crop_insets(spec: str | None) -> tuple[int, int, int, int] | None:
    if not spec:
        return None
    parts = [p.strip() for p in spec.split(":")]
    if len(parts) != 4:
        raise DevToolError(f"Invalid --crop '{spec}'; expected L:T:R:B integers.")
    try:
        vals = tuple(int(p) for p in parts)
    except ValueError as exc:
        raise DevToolError(f"Invalid --crop '{spec}'; values must be integers.") from exc
    if any(v < 0 for v in vals):
        raise DevToolError(f"Invalid --crop '{spec}'; values must be >= 0.")
    return vals  # type: ignore[return-value]


def build_ffmpeg_capture_cmd(
    ffmpeg_path: str,
    source: str,
    out_path: str | Path,
    hwnd: int | None = None,
    rect: tuple[int, int, int, int] | None = None,
    crop_insets: tuple[int, int, int, int] | None = None,
    output_idx: int = 0,
) -> list[str]:
    """Build a single-frame ffmpeg capture command for gfxcapture or ddagrab."""
    out_s = str(out_path)
    if source == "gfxcapture":
        if not hwnd:
            raise DevToolError("gfxcapture requires a valid window HWND.")
        opts = [
            f"hwnd={hwnd}",
            "display_border=false",
            "capture_border=false",
            "capture_cursor=false",
            "output_fmt=8bit",
        ]
        if crop_insets is not None:
            l, t, r, b = crop_insets
            opts.extend(
                [
                    f"crop_left={l}",
                    f"crop_top={t}",
                    f"crop_right={r}",
                    f"crop_bottom={b}",
                ]
            )
        filter_expr = "gfxcapture=" + ":".join(opts)
        return [
            ffmpeg_path,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            filter_expr,
            "-vf",
            "hwdownload,format=bgra",
            "-frames:v",
            "1",
            out_s,
        ]
    if source == "ddagrab":
        if rect is None:
            raise DevToolError("ddagrab requires a window client/screen rect.")
        rl, rt, rr, rb = rect
        l, t, r, b = crop_insets if crop_insets is not None else (0, 0, 0, 0)
        ox = rl + l
        oy = rt + t
        width = (rr - rl) - l - r
        height = (rb - rt) - t - b
        if width <= 0 or height <= 0:
            raise DevToolError(
                f"Invalid ddagrab capture dimensions {width}x{height} from rect={rect} crop={crop_insets}."
            )
        opts = [
            f"output_idx={int(output_idx)}",
            "draw_mouse=false",
            "output_fmt=8bit",
            "allow_fallback=true",
            f"offset_x={ox}",
            f"offset_y={oy}",
            f"video_size={width}x{height}",
        ]
        filter_expr = "ddagrab=" + ":".join(opts)
        return [
            ffmpeg_path,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            filter_expr,
            "-vf",
            "hwdownload,format=bgra",
            "-frames:v",
            "1",
            out_s,
        ]
    raise DevToolError(f"Unsupported ffmpeg capture source: {source}")


# ---------------------------------------------------------------------------
# GTBikeVI bridge HTTP helpers
# ---------------------------------------------------------------------------


def bridge_get_state(bridge_url: str, timeout_s: float = 2.0) -> dict[str, Any]:
    url = bridge_url.rstrip("/") + "/api/state"
    req = urllib.request.Request(url, method="GET")
    try:
        with urllib.request.urlopen(req, timeout=timeout_s) as resp:
            payload = json.loads(resp.read().decode("utf-8", errors="replace"))
    except (urllib.error.URLError, TimeoutError, ValueError, OSError) as exc:
        return {"url": bridge_url, "reachable": False, "error": str(exc)}
    return {
        "url": bridge_url,
        "reachable": True,
        "game_state": payload.get("game_state"),
        "hud_mode": payload.get("hud_mode"),
        "show_hud": payload.get("show_hud"),
        "on_bike": payload.get("on_bike"),
    }


def bridge_set_hud_mode(bridge_url: str, mode_id: int, timeout_s: float = 3.0) -> dict[str, Any]:
    url = bridge_url.rstrip("/") + "/api/action"
    body = json.dumps({"action": "set_hud_mode", "arg": int(mode_id)}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=body,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout_s) as resp:
            return json.loads(resp.read().decode("utf-8", errors="replace"))
    except (urllib.error.URLError, TimeoutError, ValueError, OSError) as exc:
        raise DevToolError(f"Failed to POST {url}: {exc}", exit_code=1) from exc


# ---------------------------------------------------------------------------
# File wait & log tail helpers
# ---------------------------------------------------------------------------


def _default_temp_dir() -> Path:
    base = Path(os.environ.get("TEMP") or os.environ.get("TMP") or tempfile.gettempdir())
    preferred = base / "opencode"
    preferred.mkdir(parents=True, exist_ok=True)
    return preferred


def _file_sig(path: Path) -> tuple[bool, int, int]:
    try:
        st = path.stat()
        return (True, st.st_mtime_ns, st.st_size)
    except OSError:
        return (False, 0, 0)


def _read_new_log_lines(log_path: Path, start_pos: int) -> list[str]:
    if not log_path.is_file():
        return []
    try:
        size = log_path.stat().st_size
        pos = 0 if size < start_pos else start_pos
        with log_path.open("rb") as f:
            f.seek(pos)
            data = f.read()
    except OSError:
        return []
    return data.decode("utf-8", errors="replace").splitlines()


def _wait_for_updated_png(
    src_path: Path,
    prior_sig: tuple[bool, int, int],
    timeout_s: float,
    log_path: Path | None = None,
    log_start: int = 0,
    abort_re: re.Pattern[str] | None = None,
) -> tuple[bool, str | None]:
    """Wait until src_path updates relative to prior_sig and stabilizes."""
    deadline = time.monotonic() + max(0.5, timeout_s)
    seen_sig: tuple[bool, int, int] | None = None
    stable_since = 0.0
    while time.monotonic() < deadline:
        if abort_re is not None and log_path is not None:
            for line in _read_new_log_lines(log_path, log_start):
                if abort_re.search(line):
                    return False, line

        cur = _file_sig(src_path)
        if cur[0] and cur[2] > 0 and cur != prior_sig:
            if cur == seen_sig:
                if (time.monotonic() - stable_since) >= 0.15:
                    return True, None
            else:
                seen_sig = cur
                stable_since = time.monotonic()
        time.sleep(0.08)
    return False, None


# ---------------------------------------------------------------------------
# Subcommand implementations
# ---------------------------------------------------------------------------


@dataclass
class Ctx:
    mods_dir: Path | None
    candidates: list[Path]
    ini: dict[str, Any]
    pipe_name: str
    fallback_file: bool
    as_json: bool


def build_ctx(args: argparse.Namespace) -> Ctx:
    mods_dir, cands = discover_mods_dir(override_dir=getattr(args, "mods_dir", None))
    ini = (
        parse_vicehook_ini(mods_dir / VICEHOOK_INI)
        if mods_dir is not None
        else {
            "exists": False,
            "path": None,
            "pipe_on": False,
            "pipe_name": DEFAULT_PIPE_NAME,
            "overlay_in_frame": False,
            "sections": {},
        }
    )
    pipe_name = resolve_pipe_name(getattr(args, "pipe_name", None), ini)
    return Ctx(
        mods_dir=mods_dir,
        candidates=cands,
        ini=ini,
        pipe_name=pipe_name,
        fallback_file=bool(getattr(args, "fallback_file", False)),
        as_json=bool(getattr(args, "json", False)),
    )


def _emit(payload: dict[str, Any], as_json: bool, text_lines: list[str]) -> None:
    if as_json:
        print(json.dumps(payload, indent=2))
    else:
        for line in text_lines:
            print(line)


def cmd_status(args: argparse.Namespace, ctx: Ctx) -> int:
    vh_dll = ctx.mods_dir / VICEHOOK_DLL if ctx.mods_dir else None
    asi_path = ctx.mods_dir / PLUGIN_ASI if ctx.mods_dir else None
    pipe_open = is_pipe_present(ctx.pipe_name)
    procs = find_runner_processes()
    pid_set = {p["pid"] for p in procs}
    windows = inspect_windows(pid_set)
    sga = pick_target_window(windows, "game")
    ovl = pick_target_window(windows, "overlay")
    ffmpeg = inspect_ffmpeg()
    bridge = bridge_get_state(args.bridge_url)

    payload = {
        "mods_dir": str(ctx.mods_dir) if ctx.mods_dir else None,
        "candidates": [str(p) for p in ctx.candidates],
        "vicehook_present": bool(vh_dll and vh_dll.is_file()),
        "vicehook_dll": str(vh_dll) if vh_dll else None,
        "gtbikevi_asi_present": bool(asi_path and asi_path.is_file()),
        "ini": {
            "exists": ctx.ini["exists"],
            "path": ctx.ini["path"],
            "pipe_on": ctx.ini["pipe_on"],
            "pipe_name": ctx.ini["pipe_name"],
            "overlay_in_frame": ctx.ini["overlay_in_frame"],
        },
        "pipe": {
            "name": ctx.pipe_name,
            "path": normalize_pipe_path(ctx.pipe_name),
            "open": pipe_open,
        },
        "processes": procs,
        "windows": {
            "game": sga,
            "overlay": ovl,
            "all": windows,
        },
        "ffmpeg": ffmpeg,
        "bridge": bridge,
    }

    proc_summary = ", ".join(f"{p['name']}({p['pid']})" for p in procs) or "(none)"
    game_summary = (
        f"{sga['class_name']} {sga['hwnd_hex']} {sga['width']}x{sga['height']} "
        f"client={sga['client_rect']} min={sga['minimized']}"
        if sga
        else "(not found)"
    )
    ovl_summary = (
        f"{ovl['class_name']} {ovl['hwnd_hex']} {ovl['width']}x{ovl['height']} "
        f"client={ovl['client_rect']} vis={ovl['visible']}"
        if ovl
        else "(not found)"
    )
    lines = [
        f"mods_dir:          {payload['mods_dir'] or '(not found)'}",
        f"ViceHook.dll:      {'present' if payload['vicehook_present'] else 'MISSING'}",
        f"GTBikeVI.asi:      {'present' if payload['gtbikevi_asi_present'] else 'MISSING'}",
        f"ViceHook.ini:      {'exists' if ctx.ini['exists'] else 'MISSING'} "
        f"(pipe.on={ctx.ini['pipe_on']}, pipe.name={ctx.ini['pipe_name']}, overlay.in_frame={ctx.ini['overlay_in_frame']})",
        f"pipe_open:         {pipe_open} ({normalize_pipe_path(ctx.pipe_name)})",
        f"runner processes:  {proc_summary}",
        f"game window:       {game_summary}",
        f"overlay window:    {ovl_summary}",
        f"ffmpeg:            {ffmpeg['path'] or '(not found)'} "
        f"(gfxcapture={ffmpeg['gfxcapture']}, ddagrab={ffmpeg['ddagrab']})",
        f"bridge:            {'reachable' if bridge['reachable'] else 'offline'} "
        f"({bridge['url']})"
        + (
            f" state={bridge.get('game_state')} hud_mode={bridge.get('hud_mode')} on_bike={bridge.get('on_bike')}"
            if bridge["reachable"]
            else f" err={bridge.get('error')}"
        ),
    ]
    _emit(payload, ctx.as_json, lines)
    return 0


def cmd_exec(args: argparse.Namespace, ctx: Ctx) -> int:
    command = " ".join(args.command).strip()
    if not command:
        raise DevToolError("Empty command.", exit_code=2)
    res = send_command(
        command,
        mods_dir=ctx.mods_dir,
        pipe_name=ctx.pipe_name,
        fallback_file=ctx.fallback_file,
        read_timeout_s=args.timeout,
    )
    lines = res["lines"] if res["lines"] else [f"(ok={res['ok']}, no output)"]
    if res.get("transport") == "file_fallback" and not ctx.as_json:
        lines = [f"[transport=file_fallback]"] + lines
    _emit(res, ctx.as_json, lines)
    return 0 if res["ok"] else 1


def _resolve_default_plugin_dll(explicit_dll: str | None) -> Path:
    if explicit_dll:
        p = _expand_path(explicit_dll)
        if not p.is_file():
            raise DevToolError(f"Plugin DLL not found: {p}", exit_code=2)
        return p
    for cand in (
        REPO_ROOT / "target" / "release" / "gtbikevi_plugin.dll",
        REPO_ROOT / "target" / "release" / PLUGIN_ASI,
    ):
        if cand.is_file():
            return cand
    raise DevToolError(
        "Could not find target/release/gtbikevi_plugin.dll or GTBikeVI.asi; pass --dll PATH.",
        exit_code=2,
    )


def cmd_reload(args: argparse.Namespace, ctx: Ctx) -> int:
    deployed: dict[str, Any] | None = None
    if args.deploy:
        if ctx.mods_dir is None:
            raise DevToolError("Could not auto-detect mods_dir for --deploy.", exit_code=2)
        src = _resolve_default_plugin_dll(args.dll)
        dest = ctx.mods_dir / PLUGIN_ASI
        src_bytes = src.read_bytes()
        src_sha = hashlib.sha256(src_bytes).hexdigest()
        write_atomic_bytes(dest, src_bytes)
        dst_sha = sha256_file(dest)
        if dst_sha != src_sha:
            raise DevToolError(
                f"SHA-256 mismatch after copying {src} -> {dest} ({src_sha} != {dst_sha})",
                exit_code=1,
            )
        deployed = {
            "source": str(src),
            "dest": str(dest),
            "bytes": len(src_bytes),
            "sha256": dst_sha,
        }

    res = send_command(
        "reload",
        mods_dir=ctx.mods_dir,
        pipe_name=ctx.pipe_name,
        fallback_file=ctx.fallback_file,
        read_timeout_s=args.timeout,
    )
    payload = {"ok": res["ok"], "deployed": deployed, "reply": res}
    text_lines: list[str] = []
    if deployed:
        text_lines.append(
            f"deployed {deployed['source']} -> {deployed['dest']} ({deployed['bytes']} B, sha256={deployed['sha256'][:16]}...)"
        )
    text_lines.extend(res["lines"] or [f"reload ok={res['ok']}"])
    _emit(payload, ctx.as_json, text_lines)
    return 0 if res["ok"] else 1


def run_overlayshot(
    ctx: Ctx,
    out_path: Path,
    crop: bool = False,
    pad: int = 0,
    timeout_s: float = 6.0,
) -> dict[str, Any]:
    if ctx.mods_dir is None:
        raise DevToolError("Could not auto-detect mods_dir (needed for ViceOverlay.png).", exit_code=2)
    src = ctx.mods_dir / VICEOVERLAY_PNG
    log_path = ctx.mods_dir / VICEHOOK_LOG
    prior_sig = _file_sig(src)
    log_start = log_path.stat().st_size if log_path.is_file() else 0

    reply = send_command(
        "overlayshot",
        mods_dir=ctx.mods_dir,
        pipe_name=ctx.pipe_name,
        fallback_file=ctx.fallback_file,
        read_timeout_s=min(timeout_s + 5.0, 15.0),
    )
    if not reply["ok"]:
        raise DevToolError(
            f"overlayshot command failed: {'; '.join(reply['lines'])}",
            exit_code=1,
            details={"reply": reply},
        )

    ok, _ = _wait_for_updated_png(src, prior_sig, timeout_s=timeout_s, log_path=log_path, log_start=log_start)
    if not ok:
        new_lines = [l for l in _read_new_log_lines(log_path, log_start) if "overlay" in l.lower()]
        hint = (
            "No new ViceOverlay.png was written. The overlay may be hidden, the game minimized/paused, "
            "or no overlay frame was painted during the wait window."
        )
        if new_lines:
            hint += " Log: " + " | ".join(new_lines[-3:])
        raise DevToolError(hint, exit_code=1, details={"source": str(src), "log_hints": new_lines[-5:]})

    out_path.parent.mkdir(parents=True, exist_ok=True)
    raw = src.read_bytes()
    crop_info: dict[str, Any] = {"cropped": False}
    if crop:
        out_bytes, crop_info = crop_png_bytes(raw, pad=pad)
        write_atomic_bytes(out_path, out_bytes)
    else:
        w, h, _ = decode_png_rgba8(raw)
        crop_info = {"cropped": False, "source_size": [w, h], "output_size": [w, h]}
        write_atomic_bytes(out_path, raw)

    return {
        "ok": True,
        "source": str(src),
        "out": str(out_path),
        "bytes": out_path.stat().st_size,
        **crop_info,
        "reply": reply,
    }


def cmd_overlayshot(args: argparse.Namespace, ctx: Ctx) -> int:
    out_path = _expand_path(args.out) if args.out else _default_temp_dir() / "gtbikevi-overlay.png"
    res = run_overlayshot(ctx, out_path, crop=args.crop, pad=args.pad, timeout_s=args.timeout)
    lines = [f"saved overlayshot -> {res['out']} ({res['bytes']} B)"]
    if res.get("empty_overlay"):
        lines.append("warning: overlay image is fully transparent (HUD/overlay may be hidden).")
    elif res.get("cropped"):
        lines.append(
            f"cropped {res['source_size'][0]}x{res['source_size'][1]} -> "
            f"{res['output_size'][0]}x{res['output_size'][1]} bbox={res['bbox']} pad={res['pad']}"
        )
    _emit(res, ctx.as_json, lines)
    return 0


def cmd_frameshot(args: argparse.Namespace, ctx: Ctx) -> int:
    if ctx.mods_dir is None:
        raise DevToolError("Could not auto-detect mods_dir (needed for ViceFrame.png).", exit_code=2)
    out_path = _expand_path(args.out) if args.out else _default_temp_dir() / "gtbikevi-frame.png"
    src = ctx.mods_dir / VICEFRAME_PNG
    log_path = ctx.mods_dir / VICEHOOK_LOG
    prior_sig = _file_sig(src)
    log_start = log_path.stat().st_size if log_path.is_file() else 0

    warnings: list[str] = []
    if not ctx.ini["overlay_in_frame"]:
        warnings.append(
            "ViceHook.ini [overlay] in_frame is 0; the HUD overlay will NOT be composited into ViceFrame.png. "
            "Run `configure-ini --enable-in-frame --apply` and restart the game to include the overlay."
        )

    reply = send_command(
        "frameshot",
        mods_dir=ctx.mods_dir,
        pipe_name=ctx.pipe_name,
        fallback_file=ctx.fallback_file,
        read_timeout_s=min(args.timeout + 5.0, 15.0),
    )
    if not reply["ok"]:
        raise DevToolError(
            f"frameshot command failed: {'; '.join(reply['lines'])}",
            exit_code=1,
            details={"reply": reply, "warnings": warnings},
        )

    abort_re = re.compile(r"frame:.*not saved", re.IGNORECASE)
    ok, fail_line = _wait_for_updated_png(
        src,
        prior_sig,
        timeout_s=args.timeout,
        log_path=log_path,
        log_start=log_start,
        abort_re=abort_re,
    )
    if not ok:
        fmt_match = re.search(r"back buffer format\s+(\d+)", fail_line or "")
        if fmt_match:
            fmt_id = int(fmt_match.group(1))
            fmt_name = DXGI_FORMAT_NAMES.get(fmt_id, f"DXGI_FORMAT({fmt_id})")
            if fmt_id == 10:
                msg = (
                    f"frameshot failed because the swapchain is {fmt_name}. "
                    "ViceHook only reads back B8G8R8A8/R8G8B8A8/R10G10B10A2 back buffers. "
                    "Use `overlayshot --crop` for HUD captures, or `ffmpeg-capture --source ddagrab` for HDR desktop frames."
                )
            else:
                msg = f"frameshot failed on unsupported swapchain format {fmt_name}: {fail_line}"
        elif fail_line:
            msg = f"frameshot failed: {fail_line}"
        else:
            msg = (
                f"Timed out waiting {args.timeout:.1f}s for {src}. "
                "The game may be minimized/paused, not presenting through dxgi.dll, or using HDR R16G16B16A16_FLOAT."
            )
        raise DevToolError(msg, exit_code=1, details={"warnings": warnings, "log_line": fail_line})

    out_path.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, out_path)
    payload = {
        "ok": True,
        "source": str(src),
        "out": str(out_path),
        "bytes": out_path.stat().st_size,
        "warnings": warnings,
        "reply": reply,
    }
    lines = [f"saved frameshot -> {out_path} ({payload['bytes']} B)"] + [f"warning: {w}" for w in warnings]
    _emit(payload, ctx.as_json, lines)
    return 0


def cmd_capture_hud(args: argparse.Namespace, ctx: Ctx) -> int:
    raw_modes = [m.strip().lower() for m in args.modes.split(",") if m.strip()]
    if not raw_modes:
        raise DevToolError("No HUD modes specified.", exit_code=2)
    resolved_modes: list[tuple[int, str]] = []
    for m in raw_modes:
        if m not in HUD_MODES:
            raise DevToolError(f"Unknown HUD mode '{m}'; expected one of: full, comp/compact, min/minimal, off.", exit_code=2)
        resolved_modes.append(HUD_MODES[m])

    out_dir = _expand_path(args.out_dir) if args.out_dir else _default_temp_dir()
    out_dir.mkdir(parents=True, exist_ok=True)

    state = bridge_get_state(args.bridge_url)
    if not state["reachable"]:
        raise DevToolError(
            f"GTBikeVI bridge not reachable at {args.bridge_url}: {state.get('error')}",
            exit_code=1,
        )
    orig_mode_str = str(state.get("hud_mode") or "").lower()
    orig_mode = HUD_MODES.get(orig_mode_str)

    captures: list[dict[str, Any]] = []
    restored = False
    try:
        for mode_id, mode_name in resolved_modes:
            bridge_set_hud_mode(args.bridge_url, mode_id)
            if args.delay > 0:
                time.sleep(args.delay)
            out_path = out_dir / f"hud-{mode_name}.png"
            shot = run_overlayshot(ctx, out_path, crop=args.crop, pad=args.pad, timeout_s=args.timeout)
            captures.append({"mode": mode_name, "mode_id": mode_id, **shot})
    finally:
        if args.restore and orig_mode is not None:
            try:
                bridge_set_hud_mode(args.bridge_url, orig_mode[0])
                restored = True
            except DevToolError:
                restored = False

    payload = {
        "ok": True,
        "bridge_url": args.bridge_url,
        "original_mode": orig_mode[1] if orig_mode else None,
        "restored": restored,
        "captures": captures,
    }
    lines = [
        f"captured {len(captures)} HUD mode(s) into {out_dir}"
        + (f" (restored {orig_mode[1]})" if restored and orig_mode else "")
    ]
    for c in captures:
        size_s = f"{c['output_size'][0]}x{c['output_size'][1]}" if c.get("output_size") else "?"
        lines.append(f"  {c['mode']} (arg={c['mode_id']}): {c['out']} ({size_s}, {c['bytes']} B)")
    _emit(payload, ctx.as_json, lines)
    return 0


def cmd_ffmpeg_capture(args: argparse.Namespace, ctx: Ctx) -> int:
    ff = inspect_ffmpeg()
    if not ff["available"] or not ff["path"]:
        raise DevToolError("ffmpeg not found on PATH.", exit_code=2)
    if args.source == "gfxcapture" and not ff["gfxcapture"]:
        raise DevToolError("Installed ffmpeg lacks the gfxcapture filter.", exit_code=2)
    if args.source == "ddagrab" and not ff["ddagrab"]:
        raise DevToolError("Installed ffmpeg lacks the ddagrab filter.", exit_code=2)

    procs = find_runner_processes()
    windows = inspect_windows({p["pid"] for p in procs})
    win = pick_target_window(windows, args.target)
    if win is None:
        raise DevToolError(
            f"Target window '{args.target}' not found (sgaWindowClass / ViceHookOverlay).",
            exit_code=1,
        )

    warnings: list[str] = []
    if args.source == "gfxcapture" and args.target == "game" and not ctx.ini["overlay_in_frame"]:
        warnings.append(
            "Capturing 'game' with gfxcapture while ViceHook.ini [overlay] in_frame=0 will NOT show the HUD overlay. "
            "Enable in_frame=1 and restart, or capture '--target overlay' / use 'overlayshot'."
        )

    crop_insets = parse_crop_insets(args.crop)
    out_path = _expand_path(args.out) if args.out else _default_temp_dir() / f"gtbikevi-{args.source}-{args.target}.png"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    rect = tuple(win["client_rect"])
    cmd = build_ffmpeg_capture_cmd(
        ff["path"],
        source=args.source,
        out_path=out_path,
        hwnd=win["hwnd"],
        rect=rect,  # type: ignore[arg-type]
        crop_insets=crop_insets,
        output_idx=args.output_idx,
    )

    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=args.timeout, check=False)
    except subprocess.TimeoutExpired as exc:
        raise DevToolError(f"ffmpeg timed out after {args.timeout:.1f}s.", exit_code=1) from exc
    if proc.returncode != 0 or not out_path.is_file():
        raise DevToolError(
            f"ffmpeg failed (exit {proc.returncode}): {(proc.stderr or proc.stdout).strip()}",
            exit_code=1,
            details={"cmd": cmd, "warnings": warnings},
        )

    payload = {
        "ok": True,
        "source": args.source,
        "target": args.target,
        "hwnd": win["hwnd_hex"],
        "out": str(out_path),
        "bytes": out_path.stat().st_size,
        "warnings": warnings,
        "cmd": cmd,
    }
    lines = [f"saved ffmpeg capture -> {out_path} ({payload['bytes']} B)"] + [f"warning: {w}" for w in warnings]
    _emit(payload, ctx.as_json, lines)
    return 0


def cmd_configure_ini(args: argparse.Namespace, ctx: Ctx) -> int:
    if ctx.mods_dir is None:
        raise DevToolError("Could not auto-detect mods_dir for ViceHook.ini.", exit_code=2)
    ini_path = ctx.mods_dir / VICEHOOK_INI
    old_text = ini_path.read_text(encoding="utf-8", errors="replace") if ini_path.is_file() else ""

    updates: dict[tuple[str, str], str] = {}
    if args.enable_in_frame:
        updates[("overlay", "in_frame")] = "1"
        updates[("pipe", "on")] = "1"
    elif args.disable_in_frame:
        updates[("overlay", "in_frame")] = "0"
    else:
        # Show current status + planned enable preview when no toggle is specified.
        updates[("overlay", "in_frame")] = "1"
        updates[("pipe", "on")] = "1"

    new_text = patch_vicehook_ini_text(old_text, updates)
    diff = "".join(
        difflib.unified_diff(
            old_text.splitlines(keepends=True),
            new_text.splitlines(keepends=True),
            fromfile=str(ini_path),
            tofile=f"{ini_path} (proposed)",
        )
    )
    changed = new_text != old_text
    applied = False
    dry_run = not args.apply
    if not dry_run and changed:
        write_atomic_bytes(ini_path, new_text.encode("utf-8"))
        applied = True

    reminder = "Restart the game for [overlay] in_frame (and [pipe] on) changes to take effect."
    payload = {
        "ok": True,
        "path": str(ini_path),
        "exists": ini_path.is_file(),
        "dry_run": dry_run,
        "changed": changed,
        "applied": applied,
        "updates": {f"{s}.{k}": v for (s, k), v in updates.items()},
        "diff": diff,
        "reminder": reminder,
    }
    lines = [
        f"ViceHook.ini: {ini_path} ({'dry-run' if dry_run else ('applied' if applied else 'unchanged')})",
    ]
    if diff:
        lines.append(diff.rstrip("\r\n"))
    else:
        lines.append("No changes needed.")
    lines.append(f"Reminder: {reminder}")
    _emit(payload, ctx.as_json, lines)
    return 0


# ---------------------------------------------------------------------------
# Argument parser
# ---------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--mods-dir", default=argparse.SUPPRESS, help="Explicit VODKA mods directory override.")
    common.add_argument("--pipe-name", default=argparse.SUPPRESS, help="Named pipe name (default from ViceHook.ini or 'ViceHook').")
    common.add_argument("--fallback-file", action="store_true", default=argparse.SUPPRESS, help="Use ViceConsole.run + ViceConsole.log instead of pipe.")
    common.add_argument("--json", action="store_true", default=argparse.SUPPRESS, help="Emit structured JSON output.")

    parser = argparse.ArgumentParser(
        prog="vicehook-dev.py",
        description="ViceHook 0.33.0 automation CLI (pipe commands, hot-reload, overlay/frame capture, ffmpeg, ini).",
        parents=[common],
    )
    parser.set_defaults(mods_dir=None, pipe_name=None, fallback_file=False, json=False)

    sub = parser.add_subparsers(dest="subcommand", required=True)

    p_status = sub.add_parser("status", parents=[common], help="Read-only status check of mods, pipe, windows, ffmpeg, and bridge.")
    p_status.add_argument("--bridge-url", default=DEFAULT_BRIDGE_URL, help=f"GTBikeVI bridge URL (default: {DEFAULT_BRIDGE_URL}).")
    p_status.set_defaults(func=cmd_status)

    p_cmd = sub.add_parser("cmd", parents=[common], help="Send a console command line over \\\\.\\pipe\\ViceHook.")
    p_cmd.add_argument("--timeout", type=float, default=15.0, help="Reply timeout in seconds (default: 15).")
    p_cmd.add_argument("command", nargs=argparse.REMAINDER, help="ViceConsole command line.")
    p_cmd.set_defaults(func=cmd_exec)

    p_reload = sub.add_parser("reload", parents=[common], help="Optionally deploy GTBikeVI.asi and send reload.")
    p_reload.add_argument("--deploy", action="store_true", help="Copy plugin DLL to <mods_dir>\\GTBikeVI.asi before reload (SHA-256 verified).")
    p_reload.add_argument("--dll", default=None, help="Explicit plugin DLL/ASI path for --deploy.")
    p_reload.add_argument("--timeout", type=float, default=20.0, help="Pipe reply timeout in seconds (default: 20).")
    p_reload.set_defaults(func=cmd_reload)

    p_ovl = sub.add_parser("overlayshot", parents=[common], help="Capture ViceOverlay.png and optionally crop transparent margins.")
    p_ovl.add_argument("--out", default=None, help="Output PNG path (default: %%TEMP%%\\opencode\\gtbikevi-overlay.png).")
    p_ovl.add_argument("--crop", action="store_true", help="Crop transparent margins around non-transparent pixels.")
    p_ovl.add_argument("--pad", type=int, default=0, help="Padding pixels kept around cropped bbox (default: 0).")
    p_ovl.add_argument("--timeout", type=float, default=6.0, help="Wait timeout in seconds (default: 6).")
    p_ovl.set_defaults(func=cmd_overlayshot)

    p_frm = sub.add_parser("frameshot", parents=[common], help="Capture ViceFrame.png (warns on in_frame=0 and HDR format 10).")
    p_frm.add_argument("--out", default=None, help="Output PNG path (default: %%TEMP%%\\opencode\\gtbikevi-frame.png).")
    p_frm.add_argument("--timeout", type=float, default=8.0, help="Wait timeout in seconds (default: 8).")
    p_frm.set_defaults(func=cmd_frameshot)

    p_hud = sub.add_parser("capture-hud", parents=[common], help="Sweep GTBikeVI HUD modes via bridge HTTP API and overlayshot each.")
    p_hud.add_argument("--modes", default="full,comp,min", help="Comma-separated HUD modes (default: full,comp,min).")
    p_hud.add_argument("--out-dir", default=None, help="Output directory (default: %%TEMP%%\\opencode).")
    p_hud.add_argument("--crop", action="store_true", help="Crop transparent margins on each capture.")
    p_hud.add_argument("--pad", type=int, default=0, help="Padding pixels around cropped bbox (default: 0).")
    p_hud.add_argument("--bridge-url", default=DEFAULT_BRIDGE_URL, help=f"GTBikeVI bridge URL (default: {DEFAULT_BRIDGE_URL}).")
    p_hud.add_argument("--delay", type=float, default=0.6, help="Seconds to wait after switching mode (default: 0.6).")
    p_hud.add_argument("--timeout", type=float, default=6.0, help="Overlayshot timeout per mode in seconds (default: 6).")
    p_hud.add_argument("--restore", action=argparse.BooleanOptionalAction, default=True, help="Restore original HUD mode afterward (default: true).")
    p_hud.set_defaults(func=cmd_capture_hud)

    p_ff = sub.add_parser("ffmpeg-capture", parents=[common], help="Capture a single PNG frame via ffmpeg gfxcapture or ddagrab.")
    p_ff.add_argument("--source", choices=("ddagrab", "gfxcapture"), default="gfxcapture", help="ffmpeg capture filter.")
    p_ff.add_argument("--target", choices=("game", "overlay"), default="game", help="Target window class (sgaWindowClass or ViceHookOverlay).")
    p_ff.add_argument("--out", default=None, help="Output PNG path.")
    p_ff.add_argument("--crop", default=None, help="Pixel inset crop as L:T:R:B.")
    p_ff.add_argument("--output-idx", type=int, default=0, help="Monitor output index for ddagrab (default: 0).")
    p_ff.add_argument("--timeout", type=float, default=15.0, help="ffmpeg timeout in seconds (default: 15).")
    p_ff.set_defaults(func=cmd_ffmpeg_capture)

    p_ini = sub.add_parser("configure-ini", parents=[common], help="Preview (default --dry-run) or update ViceHook.ini.")
    grp = p_ini.add_mutually_exclusive_group()
    grp.add_argument("--enable-in-frame", action="store_true", help="Set [overlay] in_frame = 1 and [pipe] on = 1.")
    grp.add_argument("--disable-in-frame", action="store_true", help="Set [overlay] in_frame = 0.")
    mode_grp = p_ini.add_mutually_exclusive_group()
    mode_grp.add_argument("--dry-run", action="store_true", default=True, help="Show diff without modifying disk (default).")
    mode_grp.add_argument("--apply", action="store_true", default=False, help="Atomically write updated ViceHook.ini.")
    p_ini.set_defaults(func=cmd_configure_ini)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        ctx = build_ctx(args)
        return int(args.func(args, ctx))
    except DevToolError as exc:
        if getattr(args, "json", False):
            print(json.dumps({"ok": False, "error": str(exc), **exc.details}, indent=2))
        else:
            print(f"error: {exc}", file=sys.stderr)
        return exc.exit_code


if __name__ == "__main__":
    sys.exit(main())
