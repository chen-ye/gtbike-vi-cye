#!/usr/bin/env python3
"""Build and validate Leonida road-meta.json from GTA VI road_nodes.rpf XML.

Matches every node in road-graph.json to GTA VI 1.0.2.1's
levels.rpf/levels/americas/road_nodes.rpf (b7602f9ff0471984.rpf) and writes a
compact, versioned road-meta.json with road classes, packed node flags, speed
limits (mph), lane counts, and road widths (decimeters).

Uses only the Python 3 standard library. Read-only on game files.
"""

from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

ROAD_NODES_RPF_NAME = "b7602f9ff0471984.rpf"
ROAD_META_VERSION = 1
ROAD_META_SOURCE = "levels.rpf/levels/americas/road_nodes.rpf (b7602f9ff0471984.rpf)"
CELL_SIZE_M = 4.0
MPS_TO_MPH = 2.23694
ARRAY_FIELDS = (
    "node_class",
    "node_flags",
    "node_speed_mph",
    "node_lanes",
    "node_width_dm",
)

# Output class enum (0..4 base schema; 5 preserves rail/Metrorail distinctly).
CLASSES: dict[str, str] = {
    "0": "paved",
    "1": "highway",
    "2": "dirt",
    "3": "tunnel",
    "4": "water",
    "5": "rail",
}

# Compact documented bitmask for node_flags.
FLAG_BITS: dict[str, int] = {
    "no_gps": 0x0001,            # raw node flag bit 0 (b[0]&0x01)
    "junction": 0x0002,          # raw node flag bit 4 (b[0]&0x10), degree >= 3
    "tunnel": 0x0004,            # raw node flag bit 5 (b[0]&0x20)
    "elevated": 0x0008,          # raw node flag bit 41 (b[5]&0x02), bridges/viaducts/upper decks
    "water": 0x0010,             # raw node flag bit 3 (b[0]&0x08), boat paths (0 in road-graph.json)
    "off_main_network": 0x0020,  # raw node flag bit 12 (b[1]&0x10), secondary/non-primary network
    "arterial": 0x0040,          # raw _0xBDA79497 == 1 (major arterial/Overseas Hwy vs 0=interstate)
    "service_or_alley": 0x0080,  # raw _0xBDA79497 in {9, 10} (parking/garage/alley/yard)
    "narrow_path": 0x0100,       # raw _0xBDA79497 == 12 (w_p50=1.60m boardwalk/foot/bike/ATV)
    "rough_surface": 0x0200,     # raw _0xBD3CA0C8 >= 3 (rural/dirt/mud/swamp roughness)
    "high_speed_strip": 0x0400,  # raw node flag bit 24 (b[3]&0x01), Gellhorn track/strip 70-100mph
    "rail": 0x0800,              # raw _0xBDA79497 == 11 (w=1.50m rail/Metrorail/shuttle)
    "named_street": 0x1000,      # raw _0xD2CFA3BC != 0
}

# Spot-check landmarks: (name, x, y, radius_m).
LANDMARKS: tuple[tuple[str, float, float, float], ...] = (
    ("Vice City Downtown", -514.6, -46.9, 600),
    ("Vice Beach", 1353.6, 888.8, 600),
    ("VCIA Airport", -2569.1, -768.6, 600),
    ("Grassrivers", -3600.7, -4429.9, 800),
    ("Mount Kalaga NP", -3572.2, 6615.2, 800),
    ("Leonida Keys", -2509.8, -5759.3, 600),
    ("Port Gellhorn", -6500.6, 3967.7, 600),
    ("Bluegrass", -2457.0, -2045.3, 600),
    ("Waning Sands", -359.1, 4614.9, 600),
    ("Ambrosia", -2852.5, 3901.0, 600),
    ("Port Vice City", 950.0, -500.0, 500),
)


class ScriptError(Exception):
    """User-facing CLI or validation error."""


def classify_node(fl: int, bda: int, bd3: int) -> int:
    if fl & (1 << 3):
        return 4  # water
    if bda == 11:
        return 5  # rail (checked before tunnel so underground Metrorail stays rail)
    if fl & (1 << 5):
        return 3  # tunnel
    if bda in (0, 1):
        return 1  # highway (interstate/expressway or major arterial)
    if bda == 5 or (bd3 >= 3 and bda not in (0, 1, 2, 3)):
        return 2  # dirt / off-road / rough unpaved
    return 0  # paved


def pack_flags(fl: int, bda: int, bd3: int, street: int) -> int:
    out = 0
    if fl & (1 << 0):
        out |= FLAG_BITS["no_gps"]
    if fl & (1 << 4):
        out |= FLAG_BITS["junction"]
    if fl & (1 << 5):
        out |= FLAG_BITS["tunnel"]
    if fl & (1 << 41):
        out |= FLAG_BITS["elevated"]
    if fl & (1 << 3):
        out |= FLAG_BITS["water"]
    if fl & (1 << 12):
        out |= FLAG_BITS["off_main_network"]
    if bda == 1:
        out |= FLAG_BITS["arterial"]
    if bda in (9, 10):
        out |= FLAG_BITS["service_or_alley"]
    if bda == 12:
        out |= FLAG_BITS["narrow_path"]
    if bd3 >= 3:
        out |= FLAG_BITS["rough_surface"]
    if fl & (1 << 24):
        out |= FLAG_BITS["high_speed_strip"]
    if bda == 11:
        out |= FLAG_BITS["rail"]
    if street != 0:
        out |= FLAG_BITS["named_street"]
    return out


VICERPF_RELEASES_URL = "https://github.com/0x000NULL/vicerpf/releases"


def default_map_dir() -> Path:
    return Path.home() / ".config" / "gtbikevi" / "leonida-map"


def locate_levels_rpf(game_dir: Path) -> Path | None:
    if not game_dir.is_dir():
        return None
    for candidate in (game_dir / "game" / "levels.rpf", game_dir / "levels.rpf"):
        if candidate.is_file():
            return candidate
    return None


def _americas_launcher_game_candidates() -> list[tuple[str, Path]]:
    local_app_data = os.environ.get("LOCALAPPDATA", "").strip()
    if not local_app_data:
        return []
    config_path = Path(local_app_data) / "AmericasLauncher" / "config.json"
    if not config_path.is_file():
        return []
    try:
        data = json.loads(config_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return []
    if not isinstance(data, dict):
        return []

    out: list[tuple[str, Path]] = []
    game_folder = data.get("GameFolder")
    if isinstance(game_folder, str) and game_folder.strip():
        out.append(("AmericasLauncher GameFolder", Path(game_folder.strip())))
    game_exe = data.get("GameExe")
    if isinstance(game_exe, str) and game_exe.strip():
        out.append(("AmericasLauncher GameExe parent", Path(game_exe.strip()).parent))
    return out


def resolve_game_dir(game_dir_arg: Path | None) -> Path:
    if game_dir_arg is not None:
        return game_dir_arg

    candidates: list[tuple[str, Path]] = []
    for env_name in ("GTAVI_DIR", "GTA6_DIR"):
        raw = os.environ.get(env_name, "").strip()
        if raw:
            candidates.append((env_name, Path(raw)))
    candidates.extend(_americas_launcher_game_candidates())

    for _label, path in candidates:
        if locate_levels_rpf(path) is not None:
            return path

    checked = (
        "; ".join(f"{label}={path}" for label, path in candidates)
        if candidates
        else "no GTAVI_DIR/GTA6_DIR set and no AmericasLauncher config.json found"
    )
    raise ScriptError(
        "Could not auto-detect GTA VI game directory containing game/levels.rpf or levels.rpf "
        f"(checked: {checked}). Pass --game-dir <path> or set GTAVI_DIR."
    )


def resolve_vicerpf(vicerpf_arg: str | None) -> str:
    if vicerpf_arg is not None:
        arg_path = Path(vicerpf_arg)
        if arg_path.is_file():
            return str(arg_path)
        found = shutil.which(vicerpf_arg)
        if found is not None:
            return found
        raise ScriptError(
            f"vicerpf executable not found: {vicerpf_arg!r}. "
            f"Install vicerpf from {VICERPF_RELEASES_URL} or pass --vicerpf <path>."
        )

    env_val = os.environ.get("VICERPF", "").strip()
    if env_val:
        env_path = Path(env_val)
        if env_path.is_file():
            return str(env_path)
        found = shutil.which(env_val)
        if found is not None:
            return found

    found = shutil.which("vicerpf")
    if found is not None:
        return found

    local_app_data = os.environ.get("LOCALAPPDATA", "").strip()
    if local_app_data:
        default_exe = Path(local_app_data) / "ViceHook" / "vicerpf" / "vicerpf.exe"
        if default_exe.is_file():
            return str(default_exe)

    raise ScriptError(
        "vicerpf executable not found (checked VICERPF, PATH, and "
        "%LOCALAPPDATA%\\ViceHook\\vicerpf\\vicerpf.exe). "
        f"Install vicerpf from {VICERPF_RELEASES_URL} or pass --vicerpf <path>."
    )


def locate_game_files(game_dir: Path) -> tuple[Path, Path | None]:
    if not game_dir.is_dir():
        raise ScriptError(f"Game directory does not exist: {game_dir}")

    levels_rpf = locate_levels_rpf(game_dir)
    if levels_rpf is None:
        raise ScriptError(
            f"Could not find levels.rpf under {game_dir} "
            "(checked game/levels.rpf and levels.rpf)."
        )

    levels_dir = levels_rpf.parent
    exe_candidate = levels_dir / "game_scarlett_master.exe"
    if exe_candidate.is_file():
        return levels_rpf, exe_candidate

    exes = sorted(levels_dir.glob("*.exe"))
    if len(exes) == 1:
        return levels_rpf, exes[0]
    return levels_rpf, None


def run_vicerpf(args: list[str]) -> None:
    try:
        subprocess.run(args, check=True)
    except subprocess.CalledProcessError as exc:
        raise ScriptError(
            f"vicerpf command failed with exit code {exc.returncode}: {' '.join(args)}"
        ) from exc
    except OSError as exc:
        raise ScriptError(f"Failed to execute vicerpf ({args[0]}): {exc}") from exc


def extract_road_nodes_xml(game_dir: Path, vicerpf_arg: str | None, work_dir: Path) -> Path:
    vicerpf = resolve_vicerpf(vicerpf_arg)
    levels_rpf, game_exe = locate_game_files(game_dir)

    rpf_out = work_dir / "rpf"
    xml_out = work_dir / "xml"
    exe_flags = ["--exe", str(game_exe)] if game_exe is not None else []

    print(f"Extracting {ROAD_NODES_RPF_NAME} from {levels_rpf}...")
    run_vicerpf(
        [
            vicerpf,
            "extract",
            str(levels_rpf),
            *exe_flags,
            "-p",
            f"*{ROAD_NODES_RPF_NAME}*",
            "-o",
            str(rpf_out),
        ]
    )

    matches = sorted(rpf_out.rglob(ROAD_NODES_RPF_NAME))
    if not matches:
        raise ScriptError(
            f"vicerpf extract did not produce {ROAD_NODES_RPF_NAME} under {rpf_out}."
        )
    extracted_rpf = matches[0]

    print(f"Converting {extracted_rpf.name} entries to XML...")
    run_vicerpf(
        [
            vicerpf,
            "convert",
            str(extracted_rpf),
            *exe_flags,
            "-o",
            str(xml_out),
        ]
    )
    return xml_out


def load_graph_nodes(graph_path: Path) -> list[list[float]]:
    if not graph_path.is_file():
        raise ScriptError(f"road-graph.json not found: {graph_path}")
    with graph_path.open(encoding="utf-8") as fh:
        rg = json.load(fh)
    try:
        nodes = rg["regions"]["main"]["nodes"]
    except (KeyError, TypeError) as exc:
        raise ScriptError(
            f"Invalid road-graph.json structure in {graph_path}: expected regions.main.nodes"
        ) from exc
    if not isinstance(nodes, list) or not nodes:
        raise ScriptError(f"road-graph.json contains no main region nodes: {graph_path}")
    return nodes


def parse_road_node_xmls(
    xml_dir: Path,
) -> tuple[
    list[tuple[float, float, float, int, int, int, float, int, int, int]],
    dict[tuple[int, int], list[float]],
]:
    if not xml_dir.is_dir():
        raise ScriptError(f"XML directory does not exist: {xml_dir}")
    xml_files = sorted(xml_dir.rglob("*.zmt.xml"))
    if not xml_files:
        raise ScriptError(f"No *.zmt.xml files found under {xml_dir}")
    print(f"Parsing {len(xml_files)} XML files from {xml_dir}...")

    rnodes: list[tuple[float, float, float, int, int, int, float, int, int, int]] = []
    # (area_id, node_id) -> [max_total_lanes, max_width_m, link_count]
    link_agg: dict[tuple[int, int], list[float]] = defaultdict(lambda: [0, 0.0, 0])

    for path in xml_files:
        root = ET.parse(path).getroot()
        ne = root.find("_0x2FEEA5D2")
        if ne is not None:
            for it in ne:
                pt = it.findtext("_0x0C928991")
                if pt is None:
                    continue
                xs, ys, zs = pt.split(",")
                x, y, z = float(xs), float(ys), float(zs)
                ae = it.find("_0x65F1B6A3")
                if ae is None:
                    continue
                aa_txt = ae.findtext("_0x9E70E58E")
                an_txt = ae.findtext("_0x3DBCF2F4")
                if aa_txt is None or an_txt is None:
                    continue
                aa = int(aa_txt)
                an = int(an_txt)
                fl = int.from_bytes(
                    bytes.fromhex(it.findtext("_0x4B621302", "0000000000000000").strip()),
                    "little",
                )
                spd = float(it.findtext("_0x3B407343", "0"))
                st = int(it.findtext("_0xD2CFA3BC", "0x00000000").strip(), 16)
                bda = int(it.findtext("_0xBDA79497", "0"))
                bd3 = int(it.findtext("_0xBD3CA0C8", "0"))
                rnodes.append((x, y, z, aa, an, fl, spd, st, bda, bd3))

        le = root.find("_0xD6353998")
        if le is not None:
            for it in le:
                ae = it.find("_0xA0227AD4")
                if ae is None:
                    continue
                aa_txt = ae.findtext("_0x9E70E58E")
                an_txt = ae.findtext("_0x3DBCF2F4")
                if aa_txt is None or an_txt is None:
                    continue
                aa = int(aa_txt)
                an = int(an_txt)
                l1 = int(it.findtext("_0x5E323133", "0"))
                l2 = int(it.findtext("_0xD85153A7", "0"))
                w_txt = it.findtext("_0x028EA656")
                w = float(w_txt) if w_txt is not None else 0.0
                agg = link_agg[(aa, an)]
                tot_l = l1 + l2
                if tot_l > agg[0]:
                    agg[0] = tot_l
                if w > agg[1]:
                    agg[1] = w
                agg[2] += 1

    print(f"Loaded {len(rnodes)} positioned nodes, {len(link_agg)} link sources")
    return rnodes, link_agg


def atomic_write_json(out_path: Path, payload: dict[str, object]) -> int:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(
        dir=str(out_path.parent),
        prefix=f".{out_path.name}.",
        suffix=".tmp",
    )
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(payload, fh, separators=(",", ":"))
        # Round-trip check before replacing the destination file.
        with tmp_path.open(encoding="utf-8") as fh:
            check = json.load(fh)
        expected_n = payload["node_count"]
        for field in ARRAY_FIELDS:
            if len(check[field]) != expected_n:
                raise ScriptError(f"Round-trip mismatch: {field} length != {expected_n}")
        os.replace(tmp_path, out_path)
    except BaseException:
        try:
            tmp_path.unlink(missing_ok=True)
        except OSError:
            pass
        raise
    return out_path.stat().st_size


def build_road_meta(xml_dir: Path, graph_path: Path, out_path: Path) -> None:
    rnodes, link_agg = parse_road_node_xmls(xml_dir)

    grid: dict[tuple[int, int], list[int]] = defaultdict(list)
    for i, rn in enumerate(rnodes):
        cell = (int(math.floor(rn[0] / CELL_SIZE_M)), int(math.floor(rn[1] / CELL_SIZE_M)))
        grid[cell].append(i)

    rg_nodes = load_graph_nodes(graph_path)
    n_rg = len(rg_nodes)
    print(f"Matching {n_rg} road-graph.json nodes...")

    node_class = [0] * n_rg
    node_flags = [0] * n_rg
    node_speed_mph = [0] * n_rg
    node_lanes = [0] * n_rg
    node_width_dm = [0] * n_rg

    max_dist = 0.0
    matched_exact = 0
    matched_05 = 0
    unmatched = 0

    class_counts: Counter[int] = Counter()
    flag_counts: Counter[str] = Counter()
    samples_by_class: dict[int, list[tuple[float, float, float, int, int, int, int, float, str]]] = (
        defaultdict(list)
    )

    for gi, g in enumerate(rg_nodes):
        gx, gy, gz = g[0], g[1], g[2]
        cx, cy = int(math.floor(gx / CELL_SIZE_M)), int(math.floor(gy / CELL_SIZE_M))
        best_i = -1
        best_d2 = 1e18
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                for ri in grid.get((cx + dx, cy + dy), ()):
                    rn = rnodes[ri]
                    d2 = (rn[0] - gx) ** 2 + (rn[1] - gy) ** 2 + (rn[2] - gz) ** 2
                    if d2 < best_d2:
                        best_d2 = d2
                        best_i = ri
        if best_i < 0:
            unmatched += 1
            continue

        d = math.sqrt(best_d2)
        if d > max_dist:
            max_dist = d
        if d <= 0.001:
            matched_exact += 1
        if d <= 0.5:
            matched_05 += 1

        x, y, z, aa, an, fl, spd, st, bda, bd3 = rnodes[best_i]
        cls = classify_node(fl, bda, bd3)
        pflags = pack_flags(fl, bda, bd3, st)
        spd_mph = int(round(spd * MPS_TO_MPH))
        agg = link_agg.get((aa, an), [0, 0.0, 0])
        lanes = int(agg[0])
        width_dm = int(round(agg[1] * 10.0))

        node_class[gi] = cls
        node_flags[gi] = pflags
        node_speed_mph[gi] = spd_mph
        node_lanes[gi] = lanes
        node_width_dm[gi] = width_dm

        class_counts[cls] += 1
        for name, bit in FLAG_BITS.items():
            if pflags & bit:
                flag_counts[name] += 1
        if len(samples_by_class[cls]) < 5:
            samples_by_class[cls].append(
                (
                    round(x, 1),
                    round(y, 1),
                    round(z, 1),
                    bda,
                    bd3,
                    spd_mph,
                    lanes,
                    round(agg[1], 2),
                    f"0x{pflags:04x}",
                )
            )

    if unmatched != 0:
        raise ScriptError(f"Unexpected unmatched nodes: {unmatched}")
    if max_dist >= 0.01:
        raise ScriptError(f"Unexpected max match distance: {max_dist:.6f}m (expected < 0.01m)")

    payload: dict[str, object] = {
        "version": ROAD_META_VERSION,
        "node_count": n_rg,
        "source": ROAD_META_SOURCE,
        "classes": CLASSES,
        "flag_bits": FLAG_BITS,
        "node_class": node_class,
        "node_flags": node_flags,
        "node_speed_mph": node_speed_mph,
        "node_lanes": node_lanes,
        "node_width_dm": node_width_dm,
    }

    size_bytes = atomic_write_json(out_path, payload)
    print(f"\nWrote {out_path} ({size_bytes:,} bytes / {size_bytes / 1024:.1f} KiB)")
    print(
        f"Match rate: <=0.001m: {matched_exact}/{n_rg} ({100 * matched_exact / n_rg:.2f}%), "
        f"<=0.5m: {matched_05}/{n_rg} ({100 * matched_05 / n_rg:.2f}%), "
        f"max_dist={max_dist:.6f}m, unmatched={unmatched}"
    )

    print("\n=== FINAL CLASS COUNTS ===")
    for k in sorted(CLASSES.keys(), key=int):
        ik = int(k)
        c = class_counts[ik]
        print(f"  {k} ({CLASSES[k]:8s}): {c:6d} ({100 * c / n_rg:5.2f}%)")

    print("\n=== FINAL FLAG COUNTS ===")
    for name, bit in FLAG_BITS.items():
        c = flag_counts[name]
        print(f"  0x{bit:04x} {name:18s}: {c:6d} ({100 * c / n_rg:5.2f}%)")

    print("\n=== SAMPLE COORDINATES PER CLASS ===")
    for k in sorted(CLASSES.keys(), key=int):
        ik = int(k)
        print(f"  Class {k} ({CLASSES[k]}):")
        for s in samples_by_class[ik]:
            print(
                f"    xyz=({s[0]:8.1f},{s[1]:8.1f},{s[2]:5.1f}) "
                f"bda={s[3]:2d} bd3={s[4]} spd={s[5]:3d}mph "
                f"lanes={s[6]} w={s[7]:.2f}m flags={s[8]}"
            )

    print(f"\nRound-trip verification PASSED (all 5 arrays have length {n_rg}).")


def validate_road_meta(meta_path: Path, graph_path: Path) -> None:
    if not meta_path.is_file():
        raise ScriptError(f"road-meta.json not found: {meta_path}")
    rg_nodes = load_graph_nodes(graph_path)
    with meta_path.open(encoding="utf-8") as fh:
        meta = json.load(fh)

    if not isinstance(meta, dict):
        raise ScriptError(f"Invalid road-meta.json: expected JSON object in {meta_path}")

    size_bytes = meta_path.stat().st_size
    n = len(rg_nodes)
    print(f"file size: {size_bytes:,} bytes ({size_bytes / 1024:.1f} KiB)")
    print("keys:", list(meta.keys()))

    required_keys = {"version", "node_count", "classes", "flag_bits", *ARRAY_FIELDS}
    missing = sorted(required_keys - set(meta.keys()))
    if missing:
        raise ScriptError(f"Missing required keys in road-meta.json: {missing}")

    version = meta["version"]
    node_count = meta["node_count"]
    classes = meta["classes"]
    flag_bits = meta["flag_bits"]
    print(f"version: {version} node_count: {node_count} rg_nodes: {n}")

    if version != ROAD_META_VERSION:
        raise ScriptError(f"Unsupported version {version!r} (expected {ROAD_META_VERSION})")
    if node_count != n:
        raise ScriptError(f"node_count mismatch: road-meta.json={node_count}, road-graph.json={n}")
    if classes != CLASSES:
        raise ScriptError(f"classes enum mismatch: got {classes!r}, expected {CLASSES!r}")
    if flag_bits != FLAG_BITS:
        raise ScriptError(f"flag_bits mismatch: got {flag_bits!r}, expected {FLAG_BITS!r}")

    valid_class_ids = {int(k) for k in classes}
    all_flag_mask = 0
    for bit in flag_bits.values():
        all_flag_mask |= bit

    for field in ARRAY_FIELDS:
        arr = meta[field]
        if not isinstance(arr, list) or len(arr) != n:
            actual = len(arr) if isinstance(arr, list) else type(arr).__name__
            raise ScriptError(f"{field} length mismatch: got {actual}, expected {n}")
        if not all(isinstance(v, int) and not isinstance(v, bool) and v >= 0 for v in arr):
            raise ScriptError(f"{field} contains non-integer or negative values")

    bad_classes = sorted({c for c in meta["node_class"] if c not in valid_class_ids})
    if bad_classes:
        raise ScriptError(f"node_class contains unknown class IDs: {bad_classes}")
    bad_flags = [f for f in meta["node_flags"] if f & ~all_flag_mask]
    if bad_flags:
        raise ScriptError(
            f"node_flags contains undocumented bits (example: 0x{bad_flags[0]:x})"
        )

    cc = Counter(meta["node_class"])
    print("\nCLASS COUNTS:")
    for k in sorted(classes.keys(), key=int):
        ik = int(k)
        c = cc[ik]
        print(f"  {k} ({classes[k]:8s}): {c:6d} ({100 * c / n:5.2f}%)")

    print("\nFLAG COUNTS:")
    for name, bit in flag_bits.items():
        c = sum(1 for f in meta["node_flags"] if f & bit)
        print(f"  0x{bit:04x} {name:18s}: {c:6d} ({100 * c / n:5.2f}%)")

    print(
        f"\nSPEED RANGE: {min(meta['node_speed_mph'])} .. {max(meta['node_speed_mph'])} mph"
    )
    print("LANES DIST:", dict(sorted(Counter(meta["node_lanes"]).items())))
    ws = sorted(meta["node_width_dm"])
    print(
        f"WIDTH_DM P10={ws[n // 10]} P50={ws[n // 2]} P90={ws[int(n * 0.9)]} MAX={ws[-1]}"
    )

    print("\nSAMPLE COORDS PER CLASS:")
    for k in sorted(classes.keys(), key=int):
        ik = int(k)
        idxs = [i for i, c in enumerate(meta["node_class"]) if c == ik][:4]
        print(f"  Class {k} ({classes[k]}):")
        for i in idxs:
            x, y, z, _ = rg_nodes[i]
            print(
                f"    idx={i:5d} xyz=({x:8.1f},{y:8.1f},{z:5.1f}) "
                f"spd={meta['node_speed_mph'][i]:3d}mph "
                f"lanes={meta['node_lanes'][i]} "
                f"w={meta['node_width_dm'][i] / 10:.1f}m "
                f"flags=0x{meta['node_flags'][i]:04x}"
            )

    print("\nLANDMARK CHECK:")
    for name, lx, ly, rad in LANDMARKS:
        c = Counter(
            meta["node_class"][i]
            for i, (x, y, _z, _extra) in enumerate(rg_nodes)
            if math.hypot(x - lx, y - ly) <= rad
        )
        tot = sum(c.values())
        if tot == 0:
            print(f"  {name:20s} (n={tot:4d}): (no nodes within {rad}m)")
            continue
        parts = "  ".join(
            f"{classes[str(k)]}:{v}({100 * v / tot:.0f}%)" for k, v in c.most_common()
        )
        print(f"  {name:20s} (n={tot:4d}): {parts}")

    print("\nJSON VALIDATION PASSED")


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    epilog = """\
examples:
  # Auto-detect GTA VI install (GTAVI_DIR / GTA6_DIR / AmericasLauncher) and vicerpf:
  uv run python scripts/build-road-meta.py --validate

  # Build from already-extracted *.zmt.xml files:
  uv run python scripts/build-road-meta.py --xml-dir path/to/road-nodes-xml --validate

  # Extract directly from an explicit GTA VI install and vicerpf (read-only on game dir):
  uv run python scripts/build-road-meta.py --game-dir "path/to/Grand Theft Auto VI" --vicerpf path/to/vicerpf.exe --validate

  # Validate an existing road-meta.json without rebuilding:
  uv run python scripts/build-road-meta.py --validate-only

  # Validate or write using custom paths:
  uv run python scripts/build-road-meta.py --map-dir path/to/leonida-map --validate-only
"""
    parser = argparse.ArgumentParser(
        description=(
            "Build and validate Leonida road-meta.json from GTA VI "
            "levels.rpf/levels/americas/road_nodes.rpf (b7602f9ff0471984.rpf)."
        ),
        epilog=epilog,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )

    source_group = parser.add_mutually_exclusive_group()
    source_group.add_argument(
        "--xml-dir",
        type=Path,
        help="Directory containing extracted road_nodes.rpf *.zmt.xml files (searched recursively).",
    )
    source_group.add_argument(
        "--game-dir",
        type=Path,
        help=(
            "GTA VI install directory (or its game/ subfolder) containing levels.rpf "
            "(defaults to GTAVI_DIR, GTA6_DIR, or AmericasLauncher config.json)."
        ),
    )

    parser.add_argument(
        "--vicerpf",
        help=(
            "Path to vicerpf executable used with --game-dir "
            "(defaults to VICERPF, vicerpf on PATH, or %%LOCALAPPDATA%%\\ViceHook\\vicerpf\\vicerpf.exe)."
        ),
    )
    parser.add_argument(
        "--map-dir",
        type=Path,
        default=default_map_dir(),
        help="Directory holding road-graph.json and road-meta.json (default: ~/.config/gtbikevi/leonida-map).",
    )
    parser.add_argument(
        "--graph",
        type=Path,
        help="Override path to road-graph.json (default: <map-dir>/road-graph.json).",
    )
    parser.add_argument(
        "--out",
        type=Path,
        help="Override path to road-meta.json (default: <map-dir>/road-meta.json).",
    )
    parser.add_argument(
        "--validate-only",
        action="store_true",
        help="Skip building and validate the existing road-meta.json against road-graph.json.",
    )
    parser.add_argument(
        "--validate",
        action="store_true",
        help="After building road-meta.json, run the full validation and landmark report.",
    )

    args = parser.parse_args(argv)
    if args.validate_only and (args.xml_dir is not None or args.game_dir is not None):
        parser.error("--validate-only cannot be combined with --xml-dir or --game-dir")
    return args


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    graph_path: Path = args.graph if args.graph is not None else args.map_dir / "road-graph.json"
    out_path: Path = args.out if args.out is not None else args.map_dir / "road-meta.json"

    try:
        if args.validate_only:
            validate_road_meta(out_path, graph_path)
            return 0

        if args.xml_dir is not None:
            build_road_meta(args.xml_dir, graph_path, out_path)
        else:
            game_dir = resolve_game_dir(args.game_dir)
            if args.game_dir is None:
                print(f"Auto-detected game directory: {game_dir}")
            with tempfile.TemporaryDirectory(prefix="gtbikevi-road-meta-") as tmp:
                xml_dir = extract_road_nodes_xml(game_dir, args.vicerpf, Path(tmp))
                build_road_meta(xml_dir, graph_path, out_path)

        if args.validate:
            print()
            validate_road_meta(out_path, graph_path)
        return 0
    except ScriptError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("\nInterrupted.", file=sys.stderr)
        return 130


if __name__ == "__main__":
    raise SystemExit(main())
