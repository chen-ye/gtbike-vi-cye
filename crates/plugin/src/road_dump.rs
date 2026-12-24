//! Opt-in, signature-guarded one-shot Leonida road-graph dumper for GTA VI (`1.0.2.1`).
//!
//! Triggered by hotkey `.` (`VK_OEM_PERIOD`, `0xBE`). Walks all `4,800` `CPathRegion*`
//! slots inside `CPathFind`, decodes verified node properties and directed adjacency links,
//! logs summary + raw hex verification samples to `ViceHook.log`, and atomically writes
//! `%USERPROFILE%\.config\gtbikevi\leonida-map\leonida-roads.bin` (`LNRD` v1).
//!
//! Every struct offset and byte signature below was verified directly from disassembly of
//! `game_scarlett_master.exe` (`1.0.2.1`, PE timestamp `1794606036`). All live memory reads
//! use SEH-safe `sys::memRead` with zero raw pointer dereferences.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use vicehook::sys;

pub const VK_OEM_PERIOD: u32 = 0xBE; // '.' — dump Leonida road graph to leonida-roads.bin

// Verified unique 32-byte signature for CPathFind::GetNode @ RVA 0x1490FE0 (1.0.2.1).
//   0F B7 C1                   movzx eax, cx
//   3D BF 12 00 00             cmp eax, 0x12BF
//   77 45                      ja fail
//   4C 8B 05 CF 78 55 09       mov r8, [rip+0x095578CF]  ; CPathFind* @ RVA 0xA9E88C0
//   89 C0                      mov eax, eax
//   49 8B 84 C0 30 0C 00 00    mov rax, [r8+rax*8+0xC30]
//   48 85 C0                   test rax, rax
//   74 2F                      je fail
pub const GET_NODE_SIG_RVA: usize = 0x149_0FE0;
pub const GET_NODE_SIG_BYTES: [u8; 32] = [
    0x0F, 0xB7, 0xC1, 0x3D, 0xBF, 0x12, 0x00, 0x00, 0x77, 0x45, 0x4C, 0x8B, 0x05, 0xCF, 0x78,
    0x55, 0x09, 0x89, 0xC0, 0x49, 0x8B, 0x84, 0xC0, 0x30, 0x0C, 0x00, 0x00, 0x48, 0x85, 0xC0,
    0x74, 0x2F,
];

// Verified unique 32-byte signature for CPathFind::GetLinkBetweenNodes @ RVA 0x4EB5520 (1.0.2.1).
// Locks CPathNode (+0x2C numLinks, +0x14 nodeId, +0x26 startLinkIdx i16) and link stride 0x20.
pub const GET_LINK_SIG_RVA: usize = 0x4EB_5520;
pub const GET_LINK_SIG_BYTES: [u8; 32] = [
    0x31, 0xC0, 0x48, 0x85, 0xD2, 0x74, 0x54, 0x4D, 0x85, 0xC0, 0x74, 0x4F, 0x44, 0x0F, 0xB6,
    0x4A, 0x2C, 0x31, 0xC0, 0x45, 0x85, 0xC9, 0x74, 0x43, 0x44, 0x0F, 0xB7, 0x52, 0x14, 0x0F,
    0xBF, 0x52,
];

// CPathFind singleton & region table layout
pub const RVA_CPATHFIND_PTR: usize = 0xA9E_88C0;
pub const CPATHFIND_OFF_REGIONS: usize = 0xC30;
pub const REGION_COUNT: usize = 4800; // 0x12C0, indices 0..=0x12BF

// CPathRegion layout
pub const REGION_HEADER_DUMP_LEN: usize = 128;
pub const REGION_OFF_NODES_PTR: usize = 0x00;
pub const REGION_OFF_NUM_NODES: usize = 0x08;
pub const REGION_OFF_LINKS_PTR: usize = 0x10;
pub const REGION_OFF_NUM_LINKS: usize = 0x18;
pub const REGION_OFF_AUX_COUNT: usize = 0x48;

// CPathNode layout (0x34 = 52 bytes)
pub const NODE_SIZE: usize = 0x34;
pub const NODE_OFF_POS: usize = 0x00;
pub const NODE_OFF_FLAGS: usize = 0x0C;
pub const NODE_OFF_ID: usize = 0x14;
pub const NODE_OFF_START_LINK: usize = 0x26; // i16 (movsx in 163/163 sites)
pub const NODE_OFF_ROAD_TYPE: usize = 0x2B; // u8: 0 = highway, 5 = off-road
pub const NODE_OFF_NUM_LINKS: usize = 0x2C; // u8
pub const NODE_OFF_DENSITY: usize = 0x2D; // u8
pub const NODE_OFF_DEAD_END: usize = 0x2E; // u8 (non-zero -> flag 0x20)

// CPathNodeLink layout (0x20 = 32 bytes)
pub const LINK_SIZE: usize = 0x20;
pub const LINK_OFF_TARGET_ID: usize = 0x04; // u32: (to_node_idx << 16) | to_region_idx
pub const LINK_OFF_LANE_WIDTH: usize = 0x08; // f32
pub const LINK_OFF_MEDIAN_WIDTH: usize = 0x0C; // f32
pub const LINK_OFF_FLAGS: usize = 0x14; // u32
pub const LINK_OFF_LANES_DIR2: usize = 0x1A; // u8
pub const LINK_OFF_LANES_DIR1: usize = 0x1B; // u8

// Binary format: LNRD v1
pub const MAGIC: [u8; 4] = *b"LNRD";
pub const FORMAT_VERSION: u32 = 1;
pub const HEADER_SIZE: usize = 16;
pub const PACKED_NODE_SIZE: usize = 16;
pub const PACKED_EDGE_SIZE: usize = 12;

const MAX_ABS_XY: f32 = 50_000.0;
const MAX_ABS_Z: f32 = 5_000.0;

/// Decoded `CPathNode` fields needed for graph export.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecodedNode {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub raw_flags: u32,
    pub node_id: u32,
    pub start_link_idx: i16,
    pub road_type: u8,
    pub num_links: u8,
    pub density: u8,
    pub dead_end: u8,
}

impl DecodedNode {
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < NODE_SIZE {
            return None;
        }
        Some(Self {
            x: read_f32(b, NODE_OFF_POS),
            y: read_f32(b, NODE_OFF_POS + 4),
            z: read_f32(b, NODE_OFF_POS + 8),
            raw_flags: read_u32(b, NODE_OFF_FLAGS),
            node_id: read_u32(b, NODE_OFF_ID),
            start_link_idx: read_i16(b, NODE_OFF_START_LINK),
            road_type: b[NODE_OFF_ROAD_TYPE],
            num_links: b[NODE_OFF_NUM_LINKS],
            density: b[NODE_OFF_DENSITY],
            dead_end: b[NODE_OFF_DEAD_END],
        })
    }

    pub fn has_valid_coords(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.z.is_finite()
            && self.x.abs() <= MAX_ABS_XY
            && self.y.abs() <= MAX_ABS_XY
            && self.z.abs() <= MAX_ABS_Z
    }

    /// Encode node properties matching `PATHFIND::GET_VEHICLE_NODE_PROPERTIES` (`0x4482EC0`):
    /// - bits 0..=15: GTA vehicle node property flags
    ///   - `0x0001`: off-road (`road_type == 5`)
    ///   - `0x0004`: no big vehicles (`raw_flags` bit 26)
    ///   - `0x0010`: tunnel/interior (`raw_flags` bit 5)
    ///   - `0x0020`: dead end (`dead_end != 0`)
    ///   - `0x0040`: highway (`road_type == 0`)
    ///   - `0x0080`: junction (`raw_flags` bit 4)
    ///   - `0x0200`: give way / traffic control (`raw_flags` bits 28..=30)
    ///   - `0x0400`: water (`raw_flags` bit 3)
    /// - bits 16..=23: `density`
    /// - bits 24..=31: `road_type`
    pub fn packed_flags(&self) -> u32 {
        let mut prop = 0u32;
        if self.road_type == 5 {
            prop |= 0x0001;
        }
        if (self.raw_flags & (1 << 26)) != 0 {
            prop |= 0x0004;
        }
        if (self.raw_flags & (1 << 5)) != 0 {
            prop |= 0x0010;
        }
        if self.dead_end != 0 {
            prop |= 0x0020;
        }
        if self.road_type == 0 {
            prop |= 0x0040;
        }
        if (self.raw_flags & (1 << 4)) != 0 {
            prop |= 0x0080;
        }
        if (self.raw_flags & 0x7000_0000) != 0 {
            prop |= 0x0200;
        }
        if (self.raw_flags & (1 << 3)) != 0 {
            prop |= 0x0400;
        }
        prop | ((self.density as u32) << 16) | ((self.road_type as u32) << 24)
    }
}

/// Decoded `CPathNodeLink` fields needed for graph export.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecodedLink {
    pub target_node_id: u32,
    pub lane_width: f32,
    pub median_width: f32,
    pub flags: u32,
    pub lanes_dir2: u8,
    pub lanes_dir1: u8,
}

impl DecodedLink {
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < LINK_SIZE {
            return None;
        }
        Some(Self {
            target_node_id: read_u32(b, LINK_OFF_TARGET_ID),
            lane_width: read_f32(b, LINK_OFF_LANE_WIDTH),
            median_width: read_f32(b, LINK_OFF_MEDIAN_WIDTH),
            flags: read_u32(b, LINK_OFF_FLAGS),
            lanes_dir2: b[LINK_OFF_LANES_DIR2],
            lanes_dir1: b[LINK_OFF_LANES_DIR1],
        })
    }

    pub fn packed_lanes(&self) -> u16 {
        (self.lanes_dir1 as u16) | ((self.lanes_dir2 as u16) << 8)
    }
}

/// Packed binary node record (`[f32 x, f32 y, f32 z, u32 flags]`, 16 bytes LE).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackedNode {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub flags: u32,
}

/// Packed binary directed edge record (`[u32 from_idx, u32 to_idx, u16 flags, u16 reserved]`, 12 bytes LE).
///
/// `reserved` stores `lanes_dir1` in the low byte (`0x00FF`) and `lanes_dir2` in the high byte (`0xFF00`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackedEdge {
    pub from_idx: u32,
    pub to_idx: u32,
    pub flags: u16,
    pub lanes: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoadGraph {
    pub nodes: Vec<PackedNode>,
    pub edges: Vec<PackedEdge>,
}

impl RoadGraph {
    pub fn to_bytes(&self) -> Result<Vec<u8>, io::Error> {
        let node_count = u32::try_from(self.nodes.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "node_count overflows u32"))?;
        let edge_count = u32::try_from(self.edges.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "edge_count overflows u32"))?;

        let total = HEADER_SIZE + self.nodes.len() * PACKED_NODE_SIZE + self.edges.len() * PACKED_EDGE_SIZE;
        let mut buf = Vec::with_capacity(total);
        buf.extend_from_slice(&MAGIC);
        buf.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        buf.extend_from_slice(&node_count.to_le_bytes());
        buf.extend_from_slice(&edge_count.to_le_bytes());

        for n in &self.nodes {
            buf.extend_from_slice(&n.x.to_le_bytes());
            buf.extend_from_slice(&n.y.to_le_bytes());
            buf.extend_from_slice(&n.z.to_le_bytes());
            buf.extend_from_slice(&n.flags.to_le_bytes());
        }
        for e in &self.edges {
            buf.extend_from_slice(&e.from_idx.to_le_bytes());
            buf.extend_from_slice(&e.to_idx.to_le_bytes());
            buf.extend_from_slice(&e.flags.to_le_bytes());
            buf.extend_from_slice(&e.lanes.to_le_bytes());
        }
        Ok(buf)
    }

    #[cfg(test)]
    pub fn from_bytes(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEADER_SIZE || buf[0..4] != MAGIC {
            return None;
        }
        if read_u32(buf, 4) != FORMAT_VERSION {
            return None;
        }
        let node_count = read_u32(buf, 8) as usize;
        let edge_count = read_u32(buf, 12) as usize;
        let expected = HEADER_SIZE
            .checked_add(node_count.checked_mul(PACKED_NODE_SIZE)?)?
            .checked_add(edge_count.checked_mul(PACKED_EDGE_SIZE)?)?;
        if buf.len() != expected {
            return None;
        }
        let mut off = HEADER_SIZE;
        let mut nodes = Vec::with_capacity(node_count);
        for _ in 0..node_count {
            nodes.push(PackedNode {
                x: read_f32(buf, off),
                y: read_f32(buf, off + 4),
                z: read_f32(buf, off + 8),
                flags: read_u32(buf, off + 12),
            });
            off += PACKED_NODE_SIZE;
        }
        let mut edges = Vec::with_capacity(edge_count);
        for _ in 0..edge_count {
            edges.push(PackedEdge {
                from_idx: read_u32(buf, off),
                to_idx: read_u32(buf, off + 4),
                flags: read_u16(buf, off + 8),
                lanes: read_u16(buf, off + 10),
            });
            off += PACKED_EDGE_SIZE;
        }
        Some(Self { nodes, edges })
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("bin.tmp");
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::rename(&tmp_path, path)
}

fn default_output_path() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(
        PathBuf::from(home)
            .join(".config")
            .join("gtbikevi")
            .join("leonida-map")
            .join("leonida-roads.bin"),
    )
}

fn read_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn read_i16(b: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([b[off], b[off + 1]])
}

fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn read_f32(b: &[u8], off: usize) -> f32 {
    f32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn mem_read_slice(addr: usize, buf: &mut [u8]) -> bool {
    if addr == 0 || buf.is_empty() {
        return false;
    }
    unsafe { sys::memRead(addr as *const core::ffi::c_void, buf.as_mut_ptr().cast(), buf.len()) != 0 }
}

fn mem_read_bytes<const N: usize>(addr: usize) -> Option<[u8; N]> {
    let mut buf = [0u8; N];
    mem_read_slice(addr, &mut buf).then_some(buf)
}

fn mem_read_usize(addr: usize) -> Option<usize> {
    mem_read_bytes::<8>(addr).map(|b| u64::from_le_bytes(b) as usize)
}

fn format_hex_dump(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        use core::fmt::Write;
        if i > 0 {
            out.push(' ');
        }
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

fn check_signatures(base: usize) -> Result<(), &'static str> {
    let get_node_ok = mem_read_bytes::<32>(base + GET_NODE_SIG_RVA)
        .is_some_and(|sig| sig == GET_NODE_SIG_BYTES);
    if !get_node_ok {
        return Err("CPathFind::GetNode signature mismatch @ 0x1490FE0");
    }
    let get_link_ok = mem_read_bytes::<32>(base + GET_LINK_SIG_RVA)
        .is_some_and(|sig| sig == GET_LINK_SIG_BYTES);
    if !get_link_ok {
        return Err("CPathFind::GetLinkBetweenNodes signature mismatch @ 0x4EB5520");
    }
    Ok(())
}

struct PendingEdge {
    from_idx: u32,
    target_node_id: u32,
    flags: u16,
    lanes: u16,
}

/// Execute the one-shot signature-guarded Leonida road-graph dump.
pub fn dump_leonida_roads() {
    let base = unsafe { sys::getGameBase() } as usize;
    if base == 0 {
        let msg = "GTBikeVI [ROADS]: failed (game base is 0)";
        vicehook::log(msg);
        vicehook::notify(msg);
        return;
    }
    if let Err(reason) = check_signatures(base) {
        let msg = format!("GTBikeVI [ROADS]: aborted ({reason})");
        vicehook::log(&msg);
        vicehook::notify("GTBikeVI [ROADS]: signature mismatch (see log)");
        return;
    }
    let Some(cpathfind) = mem_read_usize(base + RVA_CPATHFIND_PTR) else {
        let msg = "GTBikeVI [ROADS]: failed reading CPathFind* @ 0xA9E88C0";
        vicehook::log(msg);
        vicehook::notify(msg);
        return;
    };
    if cpathfind == 0 {
        let msg = "GTBikeVI [ROADS]: CPathFind* is null";
        vicehook::log(msg);
        vicehook::notify(msg);
        return;
    }

    let mut region_ptrs_raw = vec![0u8; REGION_COUNT * 8];
    if !mem_read_slice(cpathfind + CPATHFIND_OFF_REGIONS, &mut region_ptrs_raw) {
        let msg = "GTBikeVI [ROADS]: failed reading 4800-slot region table @ CPathFind+0xC30";
        vicehook::log(msg);
        vicehook::notify(msg);
        return;
    }

    let mut loaded_regions = 0usize;
    let mut dumped_region_headers = 0usize;
    let mut dumped_nodes_hex = 0usize;
    let mut dumped_links_hex = 0usize;
    let mut skipped_coords = 0usize;
    let mut id_mismatches = 0usize;
    let mut skipped_link_bounds = 0usize;
    let mut dropped_unresolved_edges = 0usize;

    let mut nodes: Vec<PackedNode> = Vec::new();
    let mut id_to_dense: HashMap<u32, u32> = HashMap::new();
    let mut pending_edges: Vec<PendingEdge> = Vec::new();

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    let mut node_buf: Vec<u8> = Vec::new();
    let mut link_buf: Vec<u8> = Vec::new();

    for region_idx in 0..REGION_COUNT {
        let rptr = u64::from_le_bytes([
            region_ptrs_raw[region_idx * 8],
            region_ptrs_raw[region_idx * 8 + 1],
            region_ptrs_raw[region_idx * 8 + 2],
            region_ptrs_raw[region_idx * 8 + 3],
            region_ptrs_raw[region_idx * 8 + 4],
            region_ptrs_raw[region_idx * 8 + 5],
            region_ptrs_raw[region_idx * 8 + 6],
            region_ptrs_raw[region_idx * 8 + 7],
        ]) as usize;
        if rptr == 0 {
            continue;
        }
        let Some(hdr) = mem_read_bytes::<REGION_HEADER_DUMP_LEN>(rptr) else {
            continue;
        };
        loaded_regions += 1;

        let nodes_ptr = u64::from_le_bytes([
            hdr[REGION_OFF_NODES_PTR],
            hdr[REGION_OFF_NODES_PTR + 1],
            hdr[REGION_OFF_NODES_PTR + 2],
            hdr[REGION_OFF_NODES_PTR + 3],
            hdr[REGION_OFF_NODES_PTR + 4],
            hdr[REGION_OFF_NODES_PTR + 5],
            hdr[REGION_OFF_NODES_PTR + 6],
            hdr[REGION_OFF_NODES_PTR + 7],
        ]) as usize;
        let num_nodes = read_u16(&hdr, REGION_OFF_NUM_NODES) as usize;
        let links_ptr = u64::from_le_bytes([
            hdr[REGION_OFF_LINKS_PTR],
            hdr[REGION_OFF_LINKS_PTR + 1],
            hdr[REGION_OFF_LINKS_PTR + 2],
            hdr[REGION_OFF_LINKS_PTR + 3],
            hdr[REGION_OFF_LINKS_PTR + 4],
            hdr[REGION_OFF_LINKS_PTR + 5],
            hdr[REGION_OFF_LINKS_PTR + 6],
            hdr[REGION_OFF_LINKS_PTR + 7],
        ]) as usize;
        let num_links = read_u16(&hdr, REGION_OFF_NUM_LINKS) as usize;
        let aux_count = read_u16(&hdr, REGION_OFF_AUX_COUNT);

        if dumped_region_headers < 2 {
            dumped_region_headers += 1;
            vicehook::log(&format!(
                "GTBikeVI [ROADS]: raw region[{region_idx}] ptr=0x{rptr:X} nodes=0x{nodes_ptr:X} ({num_nodes}) links=0x{links_ptr:X} ({num_links}) aux={aux_count} hdr[0..128]={}",
                format_hex_dump(&hdr)
            ));
        }

        if nodes_ptr == 0 || (num_nodes == 0 && aux_count == 0) || num_nodes == 0 {
            continue;
        }

        let nodes_byte_len = num_nodes * NODE_SIZE;
        node_buf.resize(nodes_byte_len, 0);
        if !mem_read_slice(nodes_ptr, &mut node_buf) {
            continue;
        }

        let links_valid = if links_ptr != 0 && num_links > 0 {
            let links_byte_len = num_links * LINK_SIZE;
            link_buf.resize(links_byte_len, 0);
            mem_read_slice(links_ptr, &mut link_buf)
        } else {
            false
        };

        for node_idx in 0..num_nodes {
            let slice = &node_buf[node_idx * NODE_SIZE..(node_idx + 1) * NODE_SIZE];
            if dumped_nodes_hex < 3 {
                dumped_nodes_hex += 1;
                vicehook::log(&format!(
                    "GTBikeVI [ROADS]: raw node[r={region_idx}, n={node_idx}] bytes[0..52]={}",
                    format_hex_dump(slice)
                ));
            }
            let Some(node) = DecodedNode::from_bytes(slice) else {
                continue;
            };
            if !node.has_valid_coords() {
                skipped_coords += 1;
                continue;
            }
            let expected_id = ((node_idx as u32) << 16) | (region_idx as u32);
            if node.node_id != expected_id {
                id_mismatches += 1;
            }
            let Ok(dense_idx) = u32::try_from(nodes.len()) else {
                break;
            };
            min_x = min_x.min(node.x);
            max_x = max_x.max(node.x);
            min_y = min_y.min(node.y);
            max_y = max_y.max(node.y);
            nodes.push(PackedNode {
                x: node.x,
                y: node.y,
                z: node.z,
                flags: node.packed_flags(),
            });
            id_to_dense.insert(expected_id, dense_idx);

            if links_valid && node.num_links > 0 {
                let start = node.start_link_idx as isize;
                for li in 0..node.num_links as isize {
                    let link_idx = start + li;
                    if link_idx < 0 || (link_idx as usize) >= num_links {
                        skipped_link_bounds += 1;
                        continue;
                    }
                    let lidx = link_idx as usize;
                    let lslice = &link_buf[lidx * LINK_SIZE..(lidx + 1) * LINK_SIZE];
                    if dumped_links_hex < 2 {
                        dumped_links_hex += 1;
                        vicehook::log(&format!(
                            "GTBikeVI [ROADS]: raw link[r={region_idx}, l={lidx}] bytes[0..32]={}",
                            format_hex_dump(lslice)
                        ));
                    }
                    if let Some(link) = DecodedLink::from_bytes(lslice) {
                        pending_edges.push(PendingEdge {
                            from_idx: dense_idx,
                            target_node_id: link.target_node_id,
                            flags: (link.flags & 0xFFFF) as u16,
                            lanes: link.packed_lanes(),
                        });
                    }
                }
            }
        }
    }

    let mut edges = Vec::with_capacity(pending_edges.len());
    for pe in pending_edges {
        if let Some(&to_idx) = id_to_dense.get(&pe.target_node_id) {
            edges.push(PackedEdge {
                from_idx: pe.from_idx,
                to_idx,
                flags: pe.flags,
                lanes: pe.lanes,
            });
        } else {
            dropped_unresolved_edges += 1;
        }
    }

    let (bx0, bx1, by0, by1) = if nodes.is_empty() {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        (min_x, max_x, min_y, max_y)
    };

    let Some(out_path) = default_output_path() else {
        let msg = "GTBikeVI [ROADS]: USERPROFILE/HOME unset; cannot determine output path";
        vicehook::log(msg);
        vicehook::notify(msg);
        return;
    };

    let graph = RoadGraph { nodes, edges };
    let serialized = match graph.to_bytes() {
        Ok(b) => b,
        Err(err) => {
            let msg = format!("GTBikeVI [ROADS]: encode failed: {err}");
            vicehook::log(&msg);
            vicehook::notify("GTBikeVI [ROADS]: encode failed (see log)");
            return;
        }
    };
    if let Err(err) = write_atomic(&out_path, &serialized) {
        let msg = format!("GTBikeVI [ROADS]: write {} failed: {err}", out_path.display());
        vicehook::log(&msg);
        vicehook::notify("GTBikeVI [ROADS]: write failed (see log)");
        return;
    }

    let summary = format!(
        "GTBikeVI [ROADS]: dumped {} nodes, {} edges from {}/{} regions (x={:.0}..{:.0}, y={:.0}..{:.0}) -> leonida-roads.bin",
        graph.nodes.len(),
        graph.edges.len(),
        loaded_regions,
        REGION_COUNT,
        bx0,
        bx1,
        by0,
        by1
    );
    vicehook::log(&summary);
    vicehook::log(&format!(
        "GTBikeVI [ROADS]: path={} bytes={} skipped_coords={} id_mismatches={} skipped_link_bounds={} dropped_unresolved_edges={}",
        out_path.display(),
        serialized.len(),
        skipped_coords,
        id_mismatches,
        skipped_link_bounds,
        dropped_unresolved_edges
    ));
    vicehook::notify(&summary);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_constants_have_expected_length() {
        assert_eq!(GET_NODE_SIG_BYTES.len(), 32);
        assert_eq!(GET_LINK_SIG_BYTES.len(), 32);
    }

    #[test]
    fn decoded_node_and_flags_match_disassembly() {
        let mut raw = [0u8; NODE_SIZE];
        raw[0..4].copy_from_slice(&123.5f32.to_le_bytes());
        raw[4..8].copy_from_slice(&(-456.25f32).to_le_bytes());
        raw[8..12].copy_from_slice(&12.0f32.to_le_bytes());
        let raw_flags: u32 = (1 << 26) | (1 << 5) | (1 << 4) | (1 << 29) | (1 << 3);
        raw[NODE_OFF_FLAGS..NODE_OFF_FLAGS + 4].copy_from_slice(&raw_flags.to_le_bytes());
        let node_id: u32 = (7 << 16) | 42;
        raw[NODE_OFF_ID..NODE_OFF_ID + 4].copy_from_slice(&node_id.to_le_bytes());
        raw[NODE_OFF_START_LINK..NODE_OFF_START_LINK + 2].copy_from_slice(&15i16.to_le_bytes());
        raw[NODE_OFF_ROAD_TYPE] = 5; // off-road -> 0x0001
        raw[NODE_OFF_NUM_LINKS] = 3;
        raw[NODE_OFF_DENSITY] = 9;
        raw[NODE_OFF_DEAD_END] = 1; // dead end -> 0x0020

        let node = DecodedNode::from_bytes(&raw).expect("decode node");
        assert_eq!((node.x, node.y, node.z), (123.5, -456.25, 12.0));
        assert!(node.has_valid_coords());
        assert_eq!(node.node_id, node_id);
        assert_eq!(node.start_link_idx, 15);
        assert_eq!(node.num_links, 3);
        let packed = node.packed_flags();
        assert_eq!(
            packed & 0xFFFF,
            0x0001 | 0x0004 | 0x0010 | 0x0020 | 0x0080 | 0x0200 | 0x0400
        );
        assert_eq!((packed >> 16) & 0xFF, 9);
        assert_eq!((packed >> 24) & 0xFF, 5);

        // Highway (road_type == 0) sets 0x0040
        raw[NODE_OFF_ROAD_TYPE] = 0;
        let hw = DecodedNode::from_bytes(&raw).expect("decode hw node");
        assert_eq!(hw.packed_flags() & 0x0041, 0x0040);

        // Non-finite coords are rejected
        raw[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(!DecodedNode::from_bytes(&raw).unwrap().has_valid_coords());
    }

    #[test]
    fn decoded_link_matches_disassembly() {
        let mut raw = [0u8; LINK_SIZE];
        let target: u32 = (99 << 16) | 123;
        raw[LINK_OFF_TARGET_ID..LINK_OFF_TARGET_ID + 4].copy_from_slice(&target.to_le_bytes());
        raw[LINK_OFF_LANE_WIDTH..LINK_OFF_LANE_WIDTH + 4].copy_from_slice(&3.5f32.to_le_bytes());
        raw[LINK_OFF_MEDIAN_WIDTH..LINK_OFF_MEDIAN_WIDTH + 4].copy_from_slice(&1.25f32.to_le_bytes());
        raw[LINK_OFF_FLAGS..LINK_OFF_FLAGS + 4].copy_from_slice(&0x60u32.to_le_bytes());
        raw[LINK_OFF_LANES_DIR2] = 2;
        raw[LINK_OFF_LANES_DIR1] = 3;

        let link = DecodedLink::from_bytes(&raw).expect("decode link");
        assert_eq!(link.target_node_id, target);
        assert_eq!(link.lane_width, 3.5);
        assert_eq!(link.median_width, 1.25);
        assert_eq!(link.flags, 0x60);
        assert_eq!(link.lanes_dir1, 3);
        assert_eq!(link.lanes_dir2, 2);
        assert_eq!(link.packed_lanes(), 0x0203);
    }

    #[test]
    fn binary_roundtrip_and_atomic_write() {
        let graph = RoadGraph {
            nodes: vec![
                PackedNode {
                    x: 100.0,
                    y: -200.5,
                    z: 10.25,
                    flags: 0x0509_0040,
                },
                PackedNode {
                    x: 120.0,
                    y: -180.0,
                    z: 11.0,
                    flags: 0x0004_0080,
                },
            ],
            edges: vec![
                PackedEdge {
                    from_idx: 0,
                    to_idx: 1,
                    flags: 0x0020,
                    lanes: 0x0202,
                },
                PackedEdge {
                    from_idx: 1,
                    to_idx: 0,
                    flags: 0x0040,
                    lanes: 0x0102,
                },
            ],
        };
        let bytes = graph.to_bytes().expect("serialize");
        assert_eq!(&bytes[0..4], b"LNRD");
        assert_eq!(bytes.len(), HEADER_SIZE + 2 * PACKED_NODE_SIZE + 2 * PACKED_EDGE_SIZE);

        let decoded = RoadGraph::from_bytes(&bytes).expect("deserialize");
        assert_eq!(decoded, graph);

        // Reject bad magic / truncated buffer
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(RoadGraph::from_bytes(&bad).is_none());
        assert!(RoadGraph::from_bytes(&bytes[..bytes.len() - 1]).is_none());

        // Atomic write smoke test in temp dir
        let dir = std::env::temp_dir().join(format!("gtbikevi-road-dump-test-{}", std::process::id()));
        let path = dir.join("leonida-roads.bin");
        write_atomic(&path, &bytes).expect("write_atomic");
        let read_back = fs::read(&path).expect("read back");
        assert_eq!(read_back, bytes);
        assert!(!path.with_extension("bin.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
