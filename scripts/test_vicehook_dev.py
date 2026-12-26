#!/usr/bin/env python3
"""Unit tests for scripts/vicehook-dev.py (Python 3 stdlib unittest)."""

from __future__ import annotations

import importlib.util
import os
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

SCRIPT_PATH = Path(__file__).resolve().parent / "vicehook-dev.py"


def _load_module():
    spec = importlib.util.spec_from_file_location("vicehook_dev", SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules["vicehook_dev"] = mod
    spec.loader.exec_module(mod)
    return mod


vh = _load_module()


def _encode_png_with_filter(width: int, height: int, rgba: bytes, filter_type: int) -> bytes:
    """Encode an 8-bit RGBA PNG using a specific PNG scanline filter (0..4)."""
    bpp = 4
    stride = width * bpp
    raw = bytearray()
    prev = bytes(stride)
    for y in range(height):
        row = rgba[y * stride : (y + 1) * stride]
        raw.append(filter_type)
        if filter_type == 0:  # None
            raw.extend(row)
        elif filter_type == 1:  # Sub
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                raw.append((row[x] - left) & 0xFF)
        elif filter_type == 2:  # Up
            for x in range(stride):
                raw.append((row[x] - prev[x]) & 0xFF)
        elif filter_type == 3:  # Average
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                up = prev[x]
                raw.append((row[x] - ((left + up) >> 1)) & 0xFF)
        elif filter_type == 4:  # Paeth
            for x in range(stride):
                left = row[x - bpp] if x >= bpp else 0
                up = prev[x]
                up_left = prev[x - bpp] if x >= bpp else 0
                raw.append((row[x] - vh._paeth_predictor(left, up, up_left)) & 0xFF)
        else:
            raise ValueError(filter_type)
        prev = row

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return vh.PNG_SIGNATURE + vh._png_chunk(b"IHDR", ihdr) + vh._png_chunk(b"IDAT", idat) + vh._png_chunk(b"IEND", b"")


def _make_test_rgba(width: int, height: int, box: tuple[int, int, int, int]) -> bytes:
    """Create RGBA8 buffer transparent outside `box` and patterned inside."""
    l, t, r, b = box
    buf = bytearray(width * height * 4)
    for y in range(t, b):
        for x in range(l, r):
            off = (y * width + x) * 4
            buf[off] = (x * 37 + y * 11) & 0xFF
            buf[off + 1] = (x * 13 + y * 53) & 0xFF
            buf[off + 2] = (x * 7 + y * 97 + 42) & 0xFF
            buf[off + 3] = 200 if (x + y) % 2 == 0 else 255
    return bytes(buf)


class TestViceHookIni(unittest.TestCase):
    def test_parse_missing_ini_returns_defaults(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            info = vh.parse_vicehook_ini(Path(tmp) / "ViceHook.ini")
            self.assertFalse(info["exists"])
            self.assertFalse(info["pipe_on"])
            self.assertEqual(info["pipe_name"], "ViceHook")
            self.assertFalse(info["overlay_in_frame"])

    def test_parse_and_patch_preserves_comments_order_and_crlf(self) -> None:
        original = (
            "; Top comment\r\n"
            "[pipe]\r\n"
            "on = 0 ; enable pipe\r\n"
            "name = CustomPipe\r\n"
            "\r\n"
            "[updates]\r\n"
            "check=1\r\n"
        )
        with tempfile.TemporaryDirectory() as tmp:
            ini = Path(tmp) / "ViceHook.ini"
            ini.write_bytes(original.encode("utf-8"))
            parsed = vh.parse_vicehook_ini(ini)
            self.assertTrue(parsed["exists"])
            self.assertFalse(parsed["pipe_on"])
            self.assertEqual(parsed["pipe_name"], "CustomPipe")
            self.assertFalse(parsed["overlay_in_frame"])

        patched = vh.patch_vicehook_ini_text(
            original,
            {("overlay", "in_frame"): "1", ("pipe", "on"): "1"},
        )
        self.assertIn("; Top comment\r\n", patched)
        self.assertIn("on = 1 ; enable pipe\r\n", patched)
        self.assertIn("name = CustomPipe\r\n", patched)
        self.assertIn("[updates]\r\ncheck=1\r\n", patched)
        self.assertIn("[overlay]\r\nin_frame = 1\r\n", patched)
        # Idempotent second patch
        self.assertEqual(
            vh.patch_vicehook_ini_text(patched, {("overlay", "in_frame"): "1", ("pipe", "on"): "1"}),
            patched,
        )

    def test_patch_inserts_into_existing_section_and_disables_in_frame(self) -> None:
        original = "[overlay]\nalpha = 255\n\n[pipe]\non = 1\n"
        enabled = vh.patch_vicehook_ini_text(original, {("overlay", "in_frame"): "1"})
        self.assertEqual(enabled, "[overlay]\nalpha = 255\nin_frame = 1\n\n[pipe]\non = 1\n")
        disabled = vh.patch_vicehook_ini_text(enabled, {("overlay", "in_frame"): "0"})
        self.assertEqual(disabled, "[overlay]\nalpha = 255\nin_frame = 0\n\n[pipe]\non = 1\n")

    def test_patch_empty_ini(self) -> None:
        patched = vh.patch_vicehook_ini_text("", {("overlay", "in_frame"): "1", ("pipe", "on"): "1"})
        self.assertIn("[overlay]\nin_frame = 1", patched)
        self.assertIn("[pipe]\non = 1", patched)


class TestPipeReplyParsing(unittest.TestCase):
    def test_valid_ok_and_error_replies(self) -> None:
        r1 = vh.parse_pipe_reply('{"ok":true,"lines":["mods folder: C:\\\\mods","log: x"]}\n')
        self.assertTrue(r1["ok"])
        self.assertEqual(r1["lines"], ["mods folder: C:\\mods", "log: x"])

        r2 = vh.parse_pipe_reply('{"ok":false,"lines":["no native FOO"]}')
        self.assertFalse(r2["ok"])
        self.assertEqual(r2["lines"], ["no native FOO"])

    def test_invalid_replies_raise_dev_tool_error(self) -> None:
        for bad in (
            "",
            "   \n",
            "not json",
            '["array"]',
            '{"lines":["missing ok"]}',
            '{"ok":"yes","lines":[]}',
            '{"ok":true,"lines":"not a list"}',
        ):
            with self.assertRaises(vh.DevToolError):
                vh.parse_pipe_reply(bad)


class TestPngCropAndFilters(unittest.TestCase):
    def test_all_five_png_filters_round_trip_and_crop_pixels(self) -> None:
        width, height = 24, 18
        box = (5, 3, 17, 13)  # inclusive-exclusive
        rgba = _make_test_rgba(width, height, box)

        for flt in (0, 1, 2, 3, 4):
            with self.subTest(filter_type=flt):
                encoded = _encode_png_with_filter(width, height, rgba, flt)
                dw, dh, decoded = vh.decode_png_rgba8(encoded)
                self.assertEqual((dw, dh), (width, height))
                self.assertEqual(decoded, rgba)

                cropped_bytes, info = vh.crop_png_bytes(encoded, pad=2)
                self.assertTrue(info["cropped"])
                self.assertFalse(info["empty_overlay"])
                self.assertEqual(info["bbox"], [3, 1, 19, 15])
                self.assertEqual(info["output_size"], [16, 14])

                cw, ch, cropped_rgba = vh.decode_png_rgba8(cropped_bytes)
                self.assertEqual((cw, ch), (16, 14))
                # Verify every single pixel matches the exact region in the original image.
                for y in range(ch):
                    src_off = ((1 + y) * width + 3) * 4
                    dst_off = y * cw * 4
                    self.assertEqual(
                        cropped_rgba[dst_off : dst_off + cw * 4],
                        rgba[src_off : src_off + cw * 4],
                    )

    def test_crop_padding_clamps_to_bounds(self) -> None:
        rgba = _make_test_rgba(10, 8, (1, 1, 9, 7))
        png = _encode_png_with_filter(10, 8, rgba, 4)
        _, info = vh.crop_png_bytes(png, pad=50)
        self.assertEqual(info["bbox"], [0, 0, 10, 8])
        self.assertEqual(info["output_size"], [10, 8])

    def test_fully_transparent_image_reported_empty(self) -> None:
        rgba = bytes(12 * 10 * 4)
        png = _encode_png_with_filter(12, 10, rgba, 0)
        out_bytes, info = vh.crop_png_bytes(png, pad=4)
        self.assertFalse(info["cropped"])
        self.assertTrue(info["empty_overlay"])
        self.assertEqual(out_bytes, png)


class TestFfmpegCmdBuilder(unittest.TestCase):
    def test_gfxcapture_command_disables_border_and_applies_insets(self) -> None:
        cmd = vh.build_ffmpeg_capture_cmd(
            "ffmpeg.exe",
            source="gfxcapture",
            out_path="out.png",
            hwnd=123456,
            crop_insets=(10, 20, 30, 40),
        )
        self.assertEqual(cmd[0], "ffmpeg.exe")
        self.assertIn("lavfi", cmd)
        idx = cmd.index("-i")
        fexpr = cmd[idx + 1]
        self.assertIn("gfxcapture=", fexpr)
        self.assertIn("hwnd=123456", fexpr)
        self.assertIn("display_border=false", fexpr)
        self.assertIn("capture_border=false", fexpr)
        self.assertIn("crop_left=10", fexpr)
        self.assertIn("crop_top=20", fexpr)
        self.assertIn("crop_right=30", fexpr)
        self.assertIn("crop_bottom=40", fexpr)
        self.assertIn("hwdownload,format=bgra", cmd)
        self.assertEqual(cmd[-1], "out.png")

    def test_ddagrab_command_computes_rect_and_crop(self) -> None:
        cmd = vh.build_ffmpeg_capture_cmd(
            "ffmpeg.exe",
            source="ddagrab",
            out_path="desk.png",
            rect=(100, 50, 1380, 770),
            crop_insets=(10, 20, 30, 40),
            output_idx=1,
        )
        idx = cmd.index("-i")
        fexpr = cmd[idx + 1]
        self.assertIn("ddagrab=", fexpr)
        self.assertIn("output_idx=1", fexpr)
        self.assertIn("offset_x=110", fexpr)
        self.assertIn("offset_y=70", fexpr)
        self.assertIn("video_size=1240x660", fexpr)
        self.assertIn("draw_mouse=false", fexpr)
        self.assertIn("hwdownload,format=bgra", cmd)
        self.assertEqual(cmd[-1], "desk.png")

    def test_ddagrab_rejects_inverted_crop(self) -> None:
        with self.assertRaises(vh.DevToolError):
            vh.build_ffmpeg_capture_cmd(
                "ffmpeg.exe",
                source="ddagrab",
                out_path="bad.png",
                rect=(0, 0, 100, 100),
                crop_insets=(60, 0, 60, 0),
            )

    def test_parse_crop_insets_validation(self) -> None:
        self.assertEqual(vh.parse_crop_insets("1:2:3:4"), (1, 2, 3, 4))
        self.assertIsNone(vh.parse_crop_insets(None))
        for bad in ("1:2:3", "a:b:c:d", "-1:0:0:0"):
            with self.assertRaises(vh.DevToolError):
                vh.parse_crop_insets(bad)


class TestModsDiscovery(unittest.TestCase):
    def test_modern_first_priority_and_log_recency(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            vc = root / "vodka-continued" / "mods"
            vp = root / "vodka" / "mods"
            leg = root / "AmericasLauncher" / "sources" / "vodka" / "target" / "release" / "mods"
            for d in (vc, vp, leg):
                d.mkdir(parents=True)

            # Without ViceHook.dll, vodka-continued wins.
            picked, _ = vh.discover_mods_dir(override_dir=None, larp_mods_dir="", app_data="", local_app_data=str(root))
            self.assertEqual(picked, vc)

            # With ViceHook.dll in vodka and legacy, newer ViceHook.log wins.
            (vp / "ViceHook.dll").write_bytes(b"vh")
            (leg / "ViceHook.dll").write_bytes(b"vh")
            old_log = leg / "ViceHook.log"
            new_log = vp / "ViceHook.log"
            old_log.write_text("old", encoding="utf-8")
            new_log.write_text("new", encoding="utf-8")
            os.utime(old_log, (1_700_000_000, 1_700_000_000))
            os.utime(new_log, (1_700_010_000, 1_700_010_000))

            picked, _ = vh.discover_mods_dir(override_dir=None, larp_mods_dir="", app_data="", local_app_data=str(root))
            self.assertEqual(picked, vp)

            # Explicit override always wins.
            explicit = root / "override"
            picked, _ = vh.discover_mods_dir(override_dir=explicit, larp_mods_dir=str(vc), app_data="", local_app_data=str(root))
            self.assertEqual(picked, explicit)


class TestCliHelpSmoke(unittest.TestCase):
    def test_all_subcommands_help_exit_zero(self) -> None:
        subcommands = [
            [],
            ["status"],
            ["cmd"],
            ["reload"],
            ["overlayshot"],
            ["frameshot"],
            ["capture-hud"],
            ["ffmpeg-capture"],
            ["configure-ini"],
        ]
        for args in subcommands:
            with self.subTest(args=args):
                proc = subprocess.run(
                    [sys.executable, str(SCRIPT_PATH), *args, "--help"],
                    capture_output=True,
                    text=True,
                    timeout=10,
                    check=False,
                )
                self.assertEqual(proc.returncode, 0, msg=proc.stderr)
                self.assertIn("usage:", proc.stdout.lower())


if __name__ == "__main__":
    unittest.main()
