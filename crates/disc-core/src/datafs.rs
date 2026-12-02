//! ISO 9660 + Joliet (UCS-2 Level 3) data filesystem placed in the inner sectors of a disc image.
//!
//! Volume descriptors, path tables and directories sit from LBA 16 upward, and file extents
//! start at LBA >= `SYSTEM_HEAD_SECTORS` (512), rounded up to an ECC block boundary so another
//! writer can use the outer sectors for artwork.

use crate::ecma267::{ECC_BLOCK_SECTORS, SECTOR_BYTES};
use crate::iso9660::{SYSTEM_HEAD_SECTORS, SYSTEM_TAIL_SECTORS};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// ISO 9660 single-extent data length is u32, so files must be strictly below 4 GiB.
const MAX_FILE_BYTES: u64 = 1u64 << 32;
const ZERO_CHUNK_BYTES: usize = 4 << 20;
const READ_CHUNK_BYTES: usize = 1 << 20;

/// What the user added: a file, or a folder taken whole under its own name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataSource {
    pub path: String,
}

/// One file as it will sit on the disc.
#[derive(Clone, Debug)]
pub struct DataEntry {
    pub disc_path: String,
    pub source: PathBuf,
    pub size: u64,
}

/// Planned ISO 9660 + Joliet volume ready to be written into a disc image buffer.
#[derive(Clone, Debug)]
pub struct DataLayout {
    label: String,
    total_sectors: u32,
    end_sector: u32,
    content_bytes: u64,
    volume_time: IsoDateTime,
    files: Vec<PlannedFile>,
    primary: EncodedTree,
    joliet: EncodedTree,
}

impl DataLayout {
    /// First sector after everything this layout writes, rounded UP to a multiple of 16 (a DVD ECC block). Never less than SYSTEM_HEAD_SECTORS.
    pub fn end_sector(&self) -> u32 {
        self.end_sector
    }

    /// Total bytes of file content.
    pub fn content_bytes(&self) -> u64 {
        self.content_bytes
    }
}

#[derive(Clone, Debug)]
struct PlannedFile {
    disc_path: String,
    source: PathBuf,
    size: u64,
    lba: u32,
    mtime: IsoDateTime,
}

#[derive(Clone, Debug)]
struct EncodedTree {
    dirs: Vec<EncodedDir>,
    pt_order: Vec<PathTableEntry>,
    pt_bytes: u32,
    pt_sectors: u32,
    l_path_lba: u32,
    m_path_lba: u32,
}

#[derive(Clone, Debug)]
struct EncodedDir {
    parent: usize,
    children: Vec<EncodedChild>,
    sectors: u32,
    lba: u32,
}

#[derive(Clone, Debug)]
struct EncodedChild {
    name: Vec<u8>,
    kind: ChildKind,
}

#[derive(Clone, Copy, Debug)]
enum ChildKind {
    Dir(usize),
    File(usize),
}

#[derive(Clone, Debug)]
struct PathTableEntry {
    dir_idx: usize,
    parent_pt_num: u16,
    name: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct IsoDateTime {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    centis: u8,
}

impl IsoDateTime {
    fn now() -> Self {
        Self::from_system_time(SystemTime::now())
    }

    fn from_system_time(t: SystemTime) -> Self {
        let (total_secs, centis) = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => (d.as_secs() as i64, (d.subsec_millis() / 10) as u8),
            Err(e) => {
                let d = e.duration();
                let secs = d.as_secs() as i64;
                if d.subsec_nanos() == 0 {
                    (-secs, 0)
                } else {
                    (-secs - 1, ((1_000_000_000 - d.subsec_nanos()) / 10_000_000) as u8)
                }
            }
        };
        let days = total_secs.div_euclid(86_400);
        let sod = total_secs.rem_euclid(86_400) as u32;
        let (year, month, day) = civil_from_days(days);
        let hour = (sod / 3600) as u8;
        let minute = ((sod % 3600) / 60) as u8;
        let second = (sod % 60) as u8;
        Self { year, month, day, hour, minute, second, centis }
    }

    fn write_dir_record(&self, out: &mut [u8]) {
        out[0] = (self.year - 1900).clamp(0, 255) as u8;
        out[1] = self.month;
        out[2] = self.day;
        out[3] = self.hour;
        out[4] = self.minute;
        out[5] = self.second;
        out[6] = 0; // UTC
    }

    fn write_pvd_field(&self, out: &mut [u8]) {
        let y = self.year.clamp(0, 9999) as u32;
        let s = format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}{:02}",
            y, self.month, self.day, self.hour, self.minute, self.second, self.centis
        );
        out[..16].copy_from_slice(s.as_bytes());
        out[16] = 0; // UTC
    }
}

/// Howard Hinnant's civil-from-days algorithm (UTC, proleptic Gregorian).
fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u8, d as u8)
}

/// Expand sources: a file becomes one entry named by its file name; a folder is walked recursively and keeps its own name as the top directory. Hidden files (name starting with '.') are skipped. Two sources whose top-level names collide (case-insensitive) is an error in formal Chinese, e.g. "数据中有两个同名项目：{name}". A missing path is an error "找不到文件：{path}". A single file >= 4 GiB is an error "单个文件不能超过 4 GB：{name}". Symlinks are followed for files; do not follow symlinked directories.
pub fn collect(sources: &[DataSource]) -> Result<Vec<DataEntry>, String> {
    let mut entries = Vec::new();
    let mut seen_top: HashSet<String> = HashSet::new();

    for src in sources {
        let path = Path::new(&src.path);
        let sym_meta = fs::symlink_metadata(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("找不到文件：{}", src.path)
            } else {
                format!("无法读取文件信息：{}（{e}）", src.path)
            }
        })?;

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .ok_or_else(|| format!("无效的路径：{}", src.path))?;

        if name.starts_with('.') {
            continue;
        }

        let is_symlink = sym_meta.file_type().is_symlink();
        let target_meta = if is_symlink {
            fs::metadata(path).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    format!("找不到文件：{}", src.path)
                } else {
                    format!("无法读取文件信息：{}（{e}）", src.path)
                }
            })?
        } else {
            sym_meta
        };

        // Do not follow symlinked directories to avoid directory cycles.
        if is_symlink && target_meta.is_dir() {
            continue;
        }

        let top_key = name.to_lowercase();
        if !seen_top.insert(top_key) {
            return Err(format!("数据中有两个同名项目：{name}"));
        }

        if target_meta.is_dir() {
            walk_dir(path, &name, &mut entries)?;
        } else if target_meta.is_file() {
            let size = target_meta.len();
            if size >= MAX_FILE_BYTES {
                return Err(format!("单个文件不能超过 4 GB：{name}"));
            }
            entries.push(DataEntry { disc_path: name, source: path.to_path_buf(), size });
        }
    }

    Ok(entries)
}

fn walk_dir(dir: &Path, prefix: &str, out: &mut Vec<DataEntry>) -> Result<(), String> {
    let read_dir = fs::read_dir(dir)
        .map_err(|e| format!("无法读取目录：{}（{e}）", dir.display()))?;

    let mut children = Vec::new();
    for item in read_dir {
        let item = item.map_err(|e| format!("读取目录失败：{}（{e}）", dir.display()))?;
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        children.push((name, item.path()));
    }
    children.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, path) in children {
        let sym_meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("无法读取文件信息：{}（{e}）", path.display()))?;
        let is_symlink = sym_meta.file_type().is_symlink();
        let meta = if is_symlink {
            match fs::metadata(&path) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("无法读取文件信息：{}（{e}）", path.display())),
            }
        } else {
            sym_meta
        };

        let disc_path = format!("{prefix}/{name}");
        if meta.is_dir() {
            if !is_symlink {
                walk_dir(&path, &disc_path, out)?;
            }
        } else if meta.is_file() {
            let size = meta.len();
            if size >= MAX_FILE_BYTES {
                return Err(format!("单个文件不能超过 4 GB：{name}"));
            }
            out.push(DataEntry { disc_path, source: path, size });
        }
    }
    Ok(())
}

/// Logical directory tree built from user `disc_path`s before encoding into Primary and Joliet.
struct RawDir {
    subdirs: Vec<(String, usize)>,
    subdir_lookup: HashMap<String, usize>,
    files: Vec<(String, usize)>,
}

impl RawDir {
    fn new() -> Self {
        Self { subdirs: Vec::new(), subdir_lookup: HashMap::new(), files: Vec::new() }
    }
}

/// Lay the volume out. `total_sectors` is the whole disc's sector count (written as the volume space size, as write_volume does). Errors in Chinese if end_sector() > total_sectors - iso9660::SYSTEM_TAIL_SECTORS ("数据超出光盘容量").
pub fn plan(entries: Vec<DataEntry>, label: &str, total_sectors: u32) -> Result<DataLayout, String> {
    let volume_time = IsoDateTime::now();
    let mut raw_dirs = vec![RawDir::new()];
    let mut planned_files = Vec::with_capacity(entries.len());
    let mut content_bytes: u64 = 0;

    for entry in entries {
        if entry.size >= MAX_FILE_BYTES {
            let name = entry.disc_path.rsplit('/').next().unwrap_or(&entry.disc_path);
            return Err(format!("单个文件不能超过 4 GB：{name}"));
        }

        let parts: Vec<&str> = entry.disc_path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            return Err("无效的文件路径".into());
        }

        let mut dir_idx = 0usize;
        for &dir_name in &parts[..parts.len() - 1] {
            if let Some(&next) = raw_dirs[dir_idx].subdir_lookup.get(dir_name) {
                dir_idx = next;
            } else {
                let next = raw_dirs.len();
                raw_dirs.push(RawDir::new());
                raw_dirs[dir_idx].subdir_lookup.insert(dir_name.to_string(), next);
                raw_dirs[dir_idx].subdirs.push((dir_name.to_string(), next));
                dir_idx = next;
            }
        }

        let file_name = parts[parts.len() - 1].to_string();
        if raw_dirs[dir_idx].subdir_lookup.contains_key(&file_name) {
            return Err(format!("文件路径与目录冲突：{}", entry.disc_path));
        }

        let mtime = fs::metadata(&entry.source)
            .and_then(|m| m.modified())
            .map(IsoDateTime::from_system_time)
            .unwrap_or(volume_time);

        let file_idx = planned_files.len();
        content_bytes = content_bytes
            .checked_add(entry.size)
            .ok_or_else(|| "数据超出光盘容量".to_string())?;
        planned_files.push(PlannedFile {
            disc_path: entry.disc_path,
            source: entry.source,
            size: entry.size,
            lba: 0,
            mtime,
        });
        raw_dirs[dir_idx].files.push((file_name, file_idx));
    }

    // Check that no previously added file shares a name with a later-created directory.
    for dir in &raw_dirs {
        for (fname, fidx) in &dir.files {
            if dir.subdir_lookup.contains_key(fname) {
                return Err(format!("文件路径与目录冲突：{}", planned_files[*fidx].disc_path));
            }
        }
    }

    let mut primary = build_encoded_tree(&raw_dirs, false)?;
    let mut joliet = build_encoded_tree(&raw_dirs, true)?;

    // Place path tables and directory extents starting at LBA 19 (after PVD=16, SVD=17, VDST=18).
    let mut cursor: u64 = 19;

    primary.l_path_lba = checked_u32(cursor)?;
    cursor += primary.pt_sectors as u64;
    primary.m_path_lba = checked_u32(cursor)?;
    cursor += primary.pt_sectors as u64;

    joliet.l_path_lba = checked_u32(cursor)?;
    cursor += joliet.pt_sectors as u64;
    joliet.m_path_lba = checked_u32(cursor)?;
    cursor += joliet.pt_sectors as u64;

    for pt in &primary.pt_order {
        primary.dirs[pt.dir_idx].lba = checked_u32(cursor)?;
        cursor += primary.dirs[pt.dir_idx].sectors as u64;
    }
    for pt in &joliet.pt_order {
        joliet.dirs[pt.dir_idx].lba = checked_u32(cursor)?;
        cursor += joliet.dirs[pt.dir_idx].sectors as u64;
    }

    // File extents start at or after SYSTEM_HEAD_SECTORS so the inner system band stays intact.
    cursor = cursor.max(SYSTEM_HEAD_SECTORS as u64);
    for file in &mut planned_files {
        if file.size == 0 {
            file.lba = 0;
        } else {
            file.lba = checked_u32(cursor)?;
            cursor = cursor
                .checked_add(file.size.div_ceil(SECTOR_BYTES as u64))
                .ok_or_else(|| "数据超出光盘容量".to_string())?;
        }
    }

    let raw_end = cursor.max(SYSTEM_HEAD_SECTORS as u64);
    let ecc = ECC_BLOCK_SECTORS as u64;
    let end_sector_u64 = raw_end
        .checked_add(ecc - 1)
        .map(|v| (v / ecc) * ecc)
        .ok_or_else(|| "数据超出光盘容量".to_string())?;

    let max_end = (total_sectors as u64).saturating_sub(SYSTEM_TAIL_SECTORS as u64);
    if end_sector_u64 > max_end || end_sector_u64 > u32::MAX as u64 {
        return Err("数据超出光盘容量".into());
    }

    Ok(DataLayout {
        label: label.to_string(),
        total_sectors,
        end_sector: end_sector_u64 as u32,
        content_bytes,
        volume_time,
        files: planned_files,
        primary,
        joliet,
    })
}

fn checked_u32(v: u64) -> Result<u32, String> {
    u32::try_from(v).map_err(|_| "数据超出光盘容量".to_string())
}

fn build_encoded_tree(raw_dirs: &[RawDir], is_joliet: bool) -> Result<EncodedTree, String> {
    if raw_dirs.len() > u16::MAX as usize {
        return Err("目录数量超出光盘格式限制".into());
    }

    let mut dirs: Vec<EncodedDir> = (0..raw_dirs.len())
        .map(|_| EncodedDir { parent: 0, children: Vec::new(), sectors: 1, lba: 0 })
        .collect();

    for (dir_idx, raw) in raw_dirs.iter().enumerate() {
        let mut used: HashSet<String> = HashSet::new();
        let mut children = Vec::with_capacity(raw.subdirs.len() + raw.files.len());

        // Encode subdirectories first, then files; sort both together by identifier bytes below.
        let mut sorted_subdirs: Vec<&(String, usize)> = raw.subdirs.iter().collect();
        sorted_subdirs.sort_by(|a, b| a.0.cmp(&b.0));
        for (raw_name, child_idx) in sorted_subdirs {
            let encoded = if is_joliet {
                make_joliet_dir_name(raw_name, &mut used)
            } else {
                make_primary_dir_name(raw_name, &mut used)
            };
            dirs[*child_idx].parent = dir_idx;
            children.push(EncodedChild { name: encoded, kind: ChildKind::Dir(*child_idx) });
        }

        let mut sorted_files: Vec<&(String, usize)> = raw.files.iter().collect();
        sorted_files.sort_by(|a, b| a.0.cmp(&b.0));
        for (raw_name, file_idx) in sorted_files {
            let encoded = if is_joliet {
                make_joliet_file_name(raw_name, &mut used)
            } else {
                make_primary_file_name(raw_name, &mut used)
            };
            children.push(EncodedChild { name: encoded, kind: ChildKind::File(*file_idx) });
        }

        children.sort_by(|a, b| a.name.cmp(&b.name));
        let sectors = compute_dir_sectors(&children);
        dirs[dir_idx].children = children;
        dirs[dir_idx].sectors = sectors;
    }

    // BFS order satisfies ECMA-119 6.9.1: grouped by level, ascending parent PT index, then name.
    let mut pt_order = Vec::with_capacity(dirs.len());
    pt_order.push(PathTableEntry { dir_idx: 0, parent_pt_num: 1, name: vec![0] });
    let mut idx = 0usize;
    while idx < pt_order.len() {
        let parent_dir = pt_order[idx].dir_idx;
        let parent_pt_num = (idx + 1) as u16;
        for child in &dirs[parent_dir].children {
            if let ChildKind::Dir(child_dir) = child.kind {
                pt_order.push(PathTableEntry {
                    dir_idx: child_dir,
                    parent_pt_num,
                    name: child.name.clone(),
                });
            }
        }
        idx += 1;
    }

    let pt_bytes_u64: u64 = pt_order
        .iter()
        .map(|e| (8 + e.name.len() + (e.name.len() & 1)) as u64)
        .sum();
    let pt_bytes = checked_u32(pt_bytes_u64)?;
    let pt_sectors = checked_u32(pt_bytes_u64.div_ceil(SECTOR_BYTES as u64))?;

    Ok(EncodedTree {
        dirs,
        pt_order,
        pt_bytes,
        pt_sectors,
        l_path_lba: 0,
        m_path_lba: 0,
    })
}

fn dir_record_len(name_len: usize) -> usize {
    33 + name_len + usize::from(name_len.is_multiple_of(2))
}

fn compute_dir_sectors(children: &[EncodedChild]) -> u32 {
    let mut sectors = 1u32;
    // `.` (34 bytes) + `..` (34 bytes) always start at offset 0 of sector 0.
    let mut offset = 68usize;
    for child in children {
        let len = dir_record_len(child.name.len());
        if offset + len > SECTOR_BYTES {
            sectors += 1;
            offset = 0;
        }
        offset += len;
    }
    sectors
}

/// Fill `image[0 .. end_sector*2048]` (image is the start of the disc image, at least that long; zero it first in that range) with the volume descriptors, path tables, directories and file contents read from disk. `cancel` checked between files/chunks returns Err("已取消"). `progress(bytes_done, bytes_total)` called now and then.
pub fn write(
    layout: &DataLayout,
    image: &mut [u8],
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<(), String> {
    let end_bytes = (layout.end_sector as usize)
        .checked_mul(SECTOR_BYTES)
        .ok_or_else(|| "镜像缓冲区太小".to_string())?;
    if image.len() < end_bytes {
        return Err("镜像缓冲区太小".into());
    }

    let check_cancel = || -> Result<(), String> {
        if cancel.load(Ordering::Relaxed) {
            Err("已取消".into())
        } else {
            Ok(())
        }
    };

    check_cancel()?;

    // Zero the entire reserved data region in chunks so cancellation stays responsive.
    for chunk in image[..end_bytes].chunks_mut(ZERO_CHUNK_BYTES) {
        check_cancel()?;
        chunk.fill(0);
    }

    write_pvd(sector_mut(image, 16), layout);
    write_svd(sector_mut(image, 17), layout);
    write_terminator(sector_mut(image, 18));

    write_path_table(image, &layout.primary, false);
    write_path_table(image, &layout.primary, true);
    write_path_table(image, &layout.joliet, false);
    write_path_table(image, &layout.joliet, true);

    write_directories(image, &layout.primary, &layout.files, layout.volume_time);
    write_directories(image, &layout.joliet, &layout.files, layout.volume_time);

    let bytes_total = layout.content_bytes;
    let mut bytes_done = 0u64;
    progress(0, bytes_total);

    for file in &layout.files {
        check_cancel()?;
        if file.size == 0 {
            continue;
        }
        let mut src = File::open(&file.source)
            .map_err(|e| format!("无法打开文件：{}（{e}）", file.disc_path))?;
        let base_offset = file.lba as usize * SECTOR_BYTES;
        let mut written = 0usize;
        let total = file.size as usize;

        while written < total {
            check_cancel()?;
            let want = (total - written).min(READ_CHUNK_BYTES);
            let dst = &mut image[base_offset + written..base_offset + written + want];
            let n = src
                .read(dst)
                .map_err(|e| format!("读取文件失败：{}（{e}）", file.disc_path))?;
            if n == 0 {
                return Err(format!("读取文件失败（文件大小已变化）：{}", file.disc_path));
            }
            written += n;
            bytes_done += n as u64;
            progress(bytes_done, bytes_total);
        }
    }

    if bytes_total == 0 {
        progress(0, 0);
    }

    Ok(())
}

fn sector_mut(image: &mut [u8], lba: u32) -> &mut [u8] {
    let start = lba as usize * SECTOR_BYTES;
    &mut image[start..start + SECTOR_BYTES]
}

fn both_u16(b: &mut [u8], v: u16) {
    b[..2].copy_from_slice(&v.to_le_bytes());
    b[2..4].copy_from_slice(&v.to_be_bytes());
}

fn both_u32(b: &mut [u8], v: u32) {
    b[..4].copy_from_slice(&v.to_le_bytes());
    b[4..8].copy_from_slice(&v.to_be_bytes());
}

fn write_dir_record(
    b: &mut [u8],
    extent: u32,
    size: u32,
    dt: IsoDateTime,
    flags: u8,
    name: &[u8],
) -> usize {
    let len = dir_record_len(name.len());
    b[0] = len as u8;
    b[1] = 0;
    both_u32(&mut b[2..10], extent);
    both_u32(&mut b[10..18], size);
    dt.write_dir_record(&mut b[18..25]);
    b[25] = flags;
    b[26] = 0;
    b[27] = 0;
    both_u16(&mut b[28..32], 1);
    b[32] = name.len() as u8;
    b[33..33 + name.len()].copy_from_slice(name);
    if len > 33 + name.len() {
        b[33 + name.len()] = 0;
    }
    len
}

fn write_pvd(pvd: &mut [u8], layout: &DataLayout) {
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[8..40].fill(b' ');
    pvd[40..72].copy_from_slice(&primary_volume_label(&layout.label));
    both_u32(&mut pvd[80..88], layout.total_sectors);
    both_u16(&mut pvd[120..124], 1);
    both_u16(&mut pvd[124..128], 1);
    both_u16(&mut pvd[128..132], SECTOR_BYTES as u16);
    both_u32(&mut pvd[132..140], layout.primary.pt_bytes);
    pvd[140..144].copy_from_slice(&layout.primary.l_path_lba.to_le_bytes());
    pvd[148..152].copy_from_slice(&layout.primary.m_path_lba.to_be_bytes());

    let root = &layout.primary.dirs[0];
    write_dir_record(
        &mut pvd[156..190],
        root.lba,
        root.sectors * SECTOR_BYTES as u32,
        layout.volume_time,
        0x02,
        &[0],
    );

    pvd[190..813].fill(b' ');
    layout.volume_time.write_pvd_field(&mut pvd[813..830]);
    layout.volume_time.write_pvd_field(&mut pvd[830..847]);
    pvd[847..863].fill(b'0');
    pvd[863] = 0;
    pvd[864..880].fill(b'0');
    pvd[880] = 0;
    pvd[881] = 1;
}

fn write_svd(svd: &mut [u8], layout: &DataLayout) {
    svd[0] = 2;
    svd[1..6].copy_from_slice(b"CD001");
    svd[6] = 1;
    svd[7] = 0;
    fill_ucs2_spaces(&mut svd[8..40]);
    svd[40..72].copy_from_slice(&joliet_volume_label(&layout.label));
    both_u32(&mut svd[80..88], layout.total_sectors);
    // Joliet UCS-2 Level 3 escape sequence.
    svd[88..91].copy_from_slice(b"%/E");
    both_u16(&mut svd[120..124], 1);
    both_u16(&mut svd[124..128], 1);
    both_u16(&mut svd[128..132], SECTOR_BYTES as u16);
    both_u32(&mut svd[132..140], layout.joliet.pt_bytes);
    svd[140..144].copy_from_slice(&layout.joliet.l_path_lba.to_le_bytes());
    svd[148..152].copy_from_slice(&layout.joliet.m_path_lba.to_be_bytes());

    let root = &layout.joliet.dirs[0];
    write_dir_record(
        &mut svd[156..190],
        root.lba,
        root.sectors * SECTOR_BYTES as u32,
        layout.volume_time,
        0x02,
        &[0],
    );

    // Date/time fields are always ASCII digits even in Supplementary Volume Descriptors.
    layout.volume_time.write_pvd_field(&mut svd[813..830]);
    layout.volume_time.write_pvd_field(&mut svd[830..847]);
    svd[847..863].fill(b'0');
    svd[863] = 0;
    svd[864..880].fill(b'0');
    svd[880] = 0;
    svd[881] = 1;
}

fn write_terminator(term: &mut [u8]) {
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;
}

fn write_path_table(image: &mut [u8], tree: &EncodedTree, big_endian: bool) {
    let start_lba = if big_endian { tree.m_path_lba } else { tree.l_path_lba };
    let mut pos = start_lba as usize * SECTOR_BYTES;
    for entry in &tree.pt_order {
        let lba = tree.dirs[entry.dir_idx].lba;
        let len_di = entry.name.len();
        image[pos] = len_di as u8;
        image[pos + 1] = 0;
        if big_endian {
            image[pos + 2..pos + 6].copy_from_slice(&lba.to_be_bytes());
            image[pos + 6..pos + 8].copy_from_slice(&entry.parent_pt_num.to_be_bytes());
        } else {
            image[pos + 2..pos + 6].copy_from_slice(&lba.to_le_bytes());
            image[pos + 6..pos + 8].copy_from_slice(&entry.parent_pt_num.to_le_bytes());
        }
        image[pos + 8..pos + 8 + len_di].copy_from_slice(&entry.name);
        pos += 8 + len_di + (len_di & 1);
    }
}

fn write_directories(
    image: &mut [u8],
    tree: &EncodedTree,
    files: &[PlannedFile],
    volume_time: IsoDateTime,
) {
    for dir in &tree.dirs {
        let dir_size = dir.sectors * SECTOR_BYTES as u32;
        let parent = &tree.dirs[dir.parent];
        let parent_size = parent.sectors * SECTOR_BYTES as u32;

        let mut sec_idx = 0usize;
        let mut offset = 0usize;
        let base = dir.lba as usize * SECTOR_BYTES;

        offset += write_dir_record(
            &mut image[base + offset..],
            dir.lba,
            dir_size,
            volume_time,
            0x02,
            &[0],
        );
        offset += write_dir_record(
            &mut image[base + offset..],
            parent.lba,
            parent_size,
            volume_time,
            0x02,
            &[1],
        );

        for child in &dir.children {
            let rec_len = dir_record_len(child.name.len());
            if offset + rec_len > SECTOR_BYTES {
                sec_idx += 1;
                offset = 0;
            }
            let pos = base + sec_idx * SECTOR_BYTES + offset;
            match child.kind {
                ChildKind::Dir(child_idx) => {
                    let c = &tree.dirs[child_idx];
                    write_dir_record(
                        &mut image[pos..],
                        c.lba,
                        c.sectors * SECTOR_BYTES as u32,
                        volume_time,
                        0x02,
                        &child.name,
                    );
                }
                ChildKind::File(file_idx) => {
                    let f = &files[file_idx];
                    write_dir_record(
                        &mut image[pos..],
                        f.lba,
                        f.size as u32,
                        f.mtime,
                        0x00,
                        &child.name,
                    );
                }
            }
            offset += rec_len;
        }
    }
}

fn sanitize_d_char(c: char) -> char {
    if c.is_ascii_alphanumeric() {
        c.to_ascii_uppercase()
    } else {
        '_'
    }
}

fn sanitize_d_string(s: &str) -> String {
    s.chars().map(sanitize_d_char).collect()
}

fn primary_volume_label(label: &str) -> [u8; 32] {
    let mut out = [b' '; 32];
    let clean = sanitize_d_string(label);
    let n = clean.len().min(32);
    out[..n].copy_from_slice(&clean.as_bytes()[..n]);
    out
}

fn fill_ucs2_spaces(buf: &mut [u8]) {
    let (chunks, _) = buf.as_chunks_mut::<2>();
    for chunk in chunks {
        *chunk = [0x00, 0x20];
    }
}

fn joliet_volume_label(label: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    fill_ucs2_spaces(&mut out);
    for (i, c) in label.chars().take(16).enumerate() {
        let u = char_to_ucs2(c);
        out[i * 2..i * 2 + 2].copy_from_slice(&u.to_be_bytes());
    }
    out
}

fn char_to_ucs2(c: char) -> u16 {
    let code = c as u32;
    if !(0x20..=0xFFFF).contains(&code) {
        b'_' as u16
    } else {
        code as u16
    }
}

fn joliet_filename_unit(c: char) -> u16 {
    let code = c as u32;
    if !(0x20..=0xFFFF).contains(&code)
        || matches!(c, '*' | '/' | ':' | ';' | '?' | '\\')
    {
        b'_' as u16
    } else {
        code as u16
    }
}

fn make_primary_dir_name(raw: &str, used: &mut HashSet<String>) -> Vec<u8> {
    const MAX_LEN: usize = 30;
    let mut base = sanitize_d_string(raw);
    if base.is_empty() {
        base.push('_');
    }
    let first = base[..base.len().min(MAX_LEN)].to_string();
    if used.insert(first.clone()) {
        return first.into_bytes();
    }
    for n in 1usize.. {
        let tag = format!("_{n}");
        let keep = MAX_LEN.saturating_sub(tag.len());
        let cand = format!("{}{}", &base[..base.len().min(keep)], tag);
        if used.insert(cand.clone()) {
            return cand.into_bytes();
        }
    }
    unreachable!()
}

fn make_primary_file_name(raw: &str, used: &mut HashSet<String>) -> Vec<u8> {
    const MAX_TOTAL: usize = 30;
    const MAX_EXT: usize = 8;

    let (raw_stem, raw_ext) = match raw.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, e),
        _ => (raw, ""),
    };

    let mut base_stem = sanitize_d_string(raw_stem);
    if base_stem.is_empty() {
        base_stem.push('_');
    }
    let ext_full = sanitize_d_string(raw_ext);
    let ext = &ext_full[..ext_full.len().min(MAX_EXT)];

    // Budget for NAME inside "NAME.EXT;1" (dot + ext + ";1" takes ext.len() + 3 bytes).
    let max_stem = MAX_TOTAL - (ext.len() + 3);

    let format_key = |stem: &str| -> String {
        if ext.is_empty() {
            stem.to_string()
        } else {
            format!("{stem}.{ext}")
        }
    };

    let first_stem = &base_stem[..base_stem.len().min(max_stem)];
    if used.insert(format_key(first_stem)) {
        return format!("{first_stem}.{ext};1").into_bytes();
    }

    for n in 1usize.. {
        let tag = format!("_{n}");
        let keep = max_stem.saturating_sub(tag.len());
        let stem = format!("{}{}", &base_stem[..base_stem.len().min(keep)], tag);
        if used.insert(format_key(&stem)) {
            return format!("{stem}.{ext};1").into_bytes();
        }
    }
    unreachable!()
}

fn ucs2_casefold_key(units: &[u16]) -> String {
    let mut s = String::with_capacity(units.len());
    for &u in units {
        if let Some(c) = char::from_u32(u as u32) {
            for lc in c.to_lowercase() {
                s.push(lc);
            }
        } else {
            s.push('_');
        }
    }
    s
}

fn ucs2_to_be_bytes(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len() * 2);
    for &u in units {
        out.extend_from_slice(&u.to_be_bytes());
    }
    out
}

fn make_joliet_dir_name(raw: &str, used: &mut HashSet<String>) -> Vec<u8> {
    const MAX_UNITS: usize = 64;
    let mut units: Vec<u16> = raw.chars().map(joliet_filename_unit).collect();
    if units.is_empty() {
        units.push(b'_' as u16);
    }

    let first = &units[..units.len().min(MAX_UNITS)];
    if used.insert(ucs2_casefold_key(first)) {
        return ucs2_to_be_bytes(first);
    }

    for n in 1usize.. {
        let tag: Vec<u16> = format!("_{n}").encode_utf16().collect();
        let keep = MAX_UNITS.saturating_sub(tag.len());
        let mut cand = Vec::with_capacity(keep.min(units.len()) + tag.len());
        cand.extend_from_slice(&units[..units.len().min(keep)]);
        cand.extend_from_slice(&tag);
        if used.insert(ucs2_casefold_key(&cand)) {
            return ucs2_to_be_bytes(&cand);
        }
    }
    unreachable!()
}

fn make_joliet_file_name(raw: &str, used: &mut HashSet<String>) -> Vec<u8> {
    // 62 UCS-2 units + ";1" (2 units) = 64 UCS-2 units (128 bytes), the Joliet BP 33 maximum.
    const MAX_NAME_UNITS: usize = 62;
    let mut units: Vec<u16> = raw.chars().map(joliet_filename_unit).collect();
    if units.is_empty() {
        units.push(b'_' as u16);
    }

    let dot = b'.' as u16;
    let (base_stem, ext_with_dot): (&[u16], &[u16]) = match units.iter().rposition(|&u| u == dot) {
        Some(pos) if pos > 0 && pos + 1 < units.len() && (units.len() - pos) < MAX_NAME_UNITS => {
            (&units[..pos], &units[pos..])
        }
        _ => (&units[..], &[]),
    };

    let max_stem = MAX_NAME_UNITS - ext_with_dot.len();
    let mut cand = Vec::with_capacity(MAX_NAME_UNITS + 2);
    cand.extend_from_slice(&base_stem[..base_stem.len().min(max_stem)]);
    cand.extend_from_slice(ext_with_dot);

    if used.insert(ucs2_casefold_key(&cand)) {
        cand.push(b';' as u16);
        cand.push(b'1' as u16);
        return ucs2_to_be_bytes(&cand);
    }

    for n in 1usize.. {
        let tag: Vec<u16> = format!("_{n}").encode_utf16().collect();
        let keep = max_stem.saturating_sub(tag.len());
        cand.clear();
        cand.extend_from_slice(&base_stem[..base_stem.len().min(keep)]);
        cand.extend_from_slice(&tag);
        cand.extend_from_slice(ext_with_dot);
        if used.insert(ucs2_casefold_key(&cand)) {
            cand.push(b';' as u16);
            cand.push(b'1' as u16);
            return ucs2_to_be_bytes(&cand);
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::AtomicU64;

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("discratcher-datafs-{}-{}-{}", tag, std::process::id(), id));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn read_le_u16(b: &[u8]) -> u16 {
        u16::from_le_bytes(b[..2].try_into().unwrap())
    }

    fn read_be_u16(b: &[u8]) -> u16 {
        u16::from_be_bytes(b[..2].try_into().unwrap())
    }

    fn read_le_u32(b: &[u8]) -> u32 {
        u32::from_le_bytes(b[..4].try_into().unwrap())
    }

    fn read_be_u32(b: &[u8]) -> u32 {
        u32::from_be_bytes(b[..4].try_into().unwrap())
    }

    fn assert_both_u16(b: &[u8], expected: u16, ctx: &str) {
        assert_eq!(read_le_u16(&b[..2]), expected, "{ctx} LE");
        assert_eq!(read_be_u16(&b[2..4]), expected, "{ctx} BE");
    }

    fn assert_both_u32(b: &[u8], expected: u32, ctx: &str) {
        assert_eq!(read_le_u32(&b[..4]), expected, "{ctx} LE");
        assert_eq!(read_be_u32(&b[4..8]), expected, "{ctx} BE");
    }

    fn decode_ucs2_be(b: &[u8]) -> String {
        let (chunks, rem) = b.as_chunks::<2>();
        assert!(rem.is_empty(), "UCS-2 byte length must be even");
        let units: Vec<u16> = chunks.iter().map(|c| u16::from_be_bytes(*c)).collect();
        String::from_utf16(&units).unwrap()
    }

    #[derive(Debug, Clone)]
    struct ParsedFile {
        lba: u32,
        size: u32,
    }

    fn parse_tree(
        image: &[u8],
        root_lba: u32,
        root_size: u32,
        is_joliet: bool,
    ) -> BTreeMap<String, ParsedFile> {
        let mut out = BTreeMap::new();
        walk_parsed_dir(image, root_lba, root_size, root_lba, "", is_joliet, &mut out);
        out
    }

    fn walk_parsed_dir(
        image: &[u8],
        dir_lba: u32,
        dir_size: u32,
        expected_parent_lba: u32,
        prefix: &str,
        is_joliet: bool,
        out: &mut BTreeMap<String, ParsedFile>,
    ) {
        assert_eq!(dir_size as usize % SECTOR_BYTES, 0);
        let sectors = dir_size as usize / SECTOR_BYTES;
        let mut rec_index = 0usize;
        let mut prev_name: Option<Vec<u8>> = None;

        for s in 0..sectors {
            let sec_start = (dir_lba as usize + s) * SECTOR_BYTES;
            let sec = &image[sec_start..sec_start + SECTOR_BYTES];
            let mut off = 0usize;
            while off < SECTOR_BYTES {
                let len = sec[off] as usize;
                if len == 0 {
                    assert!(sec[off..].iter().all(|&b| b == 0), "non-zero trailing bytes in dir sector");
                    break;
                }
                assert!(off + len <= SECTOR_BYTES, "dir record crossed sector boundary");
                let rec = &sec[off..off + len];
                let extent_le = read_le_u32(&rec[2..6]);
                let extent_be = read_be_u32(&rec[6..10]);
                assert_eq!(extent_le, extent_be, "extent LE/BE mismatch");
                let size_le = read_le_u32(&rec[10..14]);
                let size_be = read_be_u32(&rec[14..18]);
                assert_eq!(size_le, size_be, "size LE/BE mismatch");
                assert_both_u16(&rec[28..32], 1, "volume seq");
                let flags = rec[25];
                let name_len = rec[32] as usize;
                assert_eq!(len, dir_record_len(name_len), "record length mismatch");
                let name_bytes = &rec[33..33 + name_len];

                if rec_index == 0 {
                    assert_eq!(name_bytes, &[0], "first record must be '.'");
                    assert_eq!(extent_le, dir_lba);
                    assert_eq!(size_le, dir_size);
                    assert_eq!(flags & 0x02, 0x02);
                } else if rec_index == 1 {
                    assert_eq!(name_bytes, &[1], "second record must be '..'");
                    assert_eq!(extent_le, expected_parent_lba);
                    assert_eq!(flags & 0x02, 0x02);
                } else {
                    if let Some(prev) = &prev_name {
                        assert!(
                            prev.as_slice() < name_bytes,
                            "records not strictly sorted: {prev:?} >= {name_bytes:?}"
                        );
                    }
                    prev_name = Some(name_bytes.to_vec());

                    let decoded = if is_joliet {
                        decode_ucs2_be(name_bytes)
                    } else {
                        std::str::from_utf8(name_bytes).unwrap().to_string()
                    };
                    let is_dir = (flags & 0x02) != 0;
                    if is_dir {
                        let sub_path = if prefix.is_empty() {
                            decoded
                        } else {
                            format!("{prefix}/{decoded}")
                        };
                        walk_parsed_dir(image, extent_le, size_le, dir_lba, &sub_path, is_joliet, out);
                    } else {
                        assert!(decoded.ends_with(";1"), "file missing ;1: {decoded}");
                        let clean = decoded.strip_suffix(";1").unwrap();
                        let full = if prefix.is_empty() {
                            clean.to_string()
                        } else {
                            format!("{prefix}/{clean}")
                        };
                        out.insert(full, ParsedFile { lba: extent_le, size: size_le });
                    }
                }
                rec_index += 1;
                off += len;
            }
        }
        assert!(rec_index >= 2, "directory must have '.' and '..'");
    }

    fn verify_path_tables(image: &[u8], pt_bytes: u32, l_lba: u32, m_lba: u32, root_lba: u32) {
        let l_start = l_lba as usize * SECTOR_BYTES;
        let m_start = m_lba as usize * SECTOR_BYTES;
        let l_slice = &image[l_start..l_start + pt_bytes as usize];
        let m_slice = &image[m_start..m_start + pt_bytes as usize];

        let mut pos = 0usize;
        let mut count = 0u16;
        let mut prev_parent = 0u16;
        while pos < pt_bytes as usize {
            let len_di = l_slice[pos] as usize;
            assert_eq!(len_di, m_slice[pos] as usize);
            assert_eq!(l_slice[pos + 1], 0);
            assert_eq!(m_slice[pos + 1], 0);

            let lba_l = read_le_u32(&l_slice[pos + 2..pos + 6]);
            let lba_m = read_be_u32(&m_slice[pos + 2..pos + 6]);
            assert_eq!(lba_l, lba_m, "L and M path table LBA mismatch");

            let par_l = read_le_u16(&l_slice[pos + 6..pos + 8]);
            let par_m = read_be_u16(&m_slice[pos + 6..pos + 8]);
            assert_eq!(par_l, par_m, "L and M path table parent mismatch");

            assert_eq!(
                &l_slice[pos + 8..pos + 8 + len_di],
                &m_slice[pos + 8..pos + 8 + len_di],
                "L and M path table name mismatch"
            );

            count += 1;
            if count == 1 {
                assert_eq!(lba_l, root_lba);
                assert_eq!(par_l, 1);
                assert_eq!(&l_slice[pos + 8..pos + 9], &[0]);
            } else {
                assert!(par_l >= prev_parent, "path table parents not non-decreasing");
                assert!(par_l < count, "parent must precede child in path table");
            }
            prev_parent = par_l;
            pos += 8 + len_di + (len_di & 1);
        }
        assert_eq!(pos, pt_bytes as usize);
    }

    #[test]
    fn roundtrip_parse_pvd_svd_trees_and_file_bytes() {
        let tmp = TempDir::new("roundtrip");
        let music_dir = tmp.path.join("音乐");
        fs::create_dir_all(&music_dir).unwrap();
        let song_bytes = b"FLAC-like payload with Chinese path and binary \x00\xff\x7f bytes".to_vec();
        fs::write(music_dir.join("第一首.mp3"), &song_bytes).unwrap();
        fs::write(music_dir.join("第二首.mp3"), b"second song data").unwrap();
        fs::write(music_dir.join(".DS_Store"), b"hidden").unwrap();

        // Hidden directory should also be skipped.
        let hidden_dir = music_dir.join(".hidden_sub");
        fs::create_dir_all(&hidden_dir).unwrap();
        fs::write(hidden_dir.join("secret.txt"), b"nope").unwrap();

        // Non-BMP emoji, no-extension file, empty file, and very long filename.
        let top_file = tmp.path.join("README");
        fs::write(&top_file, b"hello readme").unwrap();

        let misc_dir = tmp.path.join("misc");
        fs::create_dir_all(&misc_dir).unwrap();
        fs::write(misc_dir.join("empty.bin"), b"").unwrap();
        fs::write(misc_dir.join("🎵emoji.txt"), b"emoji content").unwrap();
        let long_a = format!("{}_a.flac", "a".repeat(70));
        let long_b = format!("{}_b.flac", "a".repeat(70));
        fs::write(misc_dir.join(&long_a), b"long A").unwrap();
        fs::write(misc_dir.join(&long_b), b"long B").unwrap();

        // Deep hierarchy (> 8 levels) plus a multi-sector directory (> 50 files).
        let mut deep = misc_dir.clone();
        for lvl in 1..=10 {
            deep = deep.join(format!("L{lvl:02}"));
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("bottom.txt"), b"depth ten ok").unwrap();

        let many_dir = tmp.path.join("many");
        fs::create_dir_all(&many_dir).unwrap();
        for i in 0..60 {
            fs::write(
                many_dir.join(format!("item_{i:03}_with_a_fairly_long_file_name.dat")),
                format!("payload-{i}"),
            )
            .unwrap();
        }

        let sources = vec![
            DataSource { path: music_dir.to_string_lossy().into_owned() },
            DataSource { path: top_file.to_string_lossy().into_owned() },
            DataSource { path: misc_dir.to_string_lossy().into_owned() },
            DataSource { path: many_dir.to_string_lossy().into_owned() },
        ];
        let entries = collect(&sources).unwrap();
        assert!(!entries.iter().any(|e| e.disc_path.contains(".DS_Store")));
        assert!(!entries.iter().any(|e| e.disc_path.contains(".hidden_sub")));

        let total_sectors = 4096u32;
        let label = "音乐光盘2026";
        let layout = plan(entries.clone(), label, total_sectors).unwrap();
        assert!(layout.end_sector() >= SYSTEM_HEAD_SECTORS as u32);
        assert_eq!(layout.end_sector() % 16, 0);
        let expected_bytes: u64 = entries.iter().map(|e| e.size).sum();
        assert_eq!(layout.content_bytes(), expected_bytes);

        // Pre-fill buffer with non-zero sentinel to verify write() zeroes 0..end_sector*2048.
        let mut image = vec![0xAAu8; layout.end_sector() as usize * SECTOR_BYTES];
        let cancel = AtomicBool::new(false);
        let progress_calls = AtomicU64::new(0);
        let last_done = AtomicU64::new(0);
        write(&layout, &mut image, &cancel, &|done, total| {
            assert_eq!(total, expected_bytes);
            assert!(done <= total);
            progress_calls.fetch_add(1, Ordering::Relaxed);
            last_done.store(done, Ordering::Relaxed);
        })
        .unwrap();
        assert!(progress_calls.load(Ordering::Relaxed) >= 2);
        assert_eq!(last_done.load(Ordering::Relaxed), expected_bytes);

        // LBA 0..16 must be zero.
        assert!(image[..16 * SECTOR_BYTES].iter().all(|&b| b == 0));

        // Check PVD at LBA 16.
        let pvd = &image[16 * SECTOR_BYTES..17 * SECTOR_BYTES];
        assert_eq!(pvd[0], 1);
        assert_eq!(&pvd[1..6], b"CD001");
        assert_eq!(pvd[6], 1);
        assert_eq!(std::str::from_utf8(&pvd[40..72]).unwrap().trim_end(), "____2026");
        assert_both_u32(&pvd[80..88], total_sectors, "PVD volume space");
        assert_both_u16(&pvd[120..124], 1, "PVD set size");
        assert_both_u16(&pvd[124..128], 1, "PVD seq");
        assert_both_u16(&pvd[128..132], 2048, "PVD block size");
        assert_eq!(pvd[881], 1);

        let p_pt_bytes = read_le_u32(&pvd[132..136]);
        assert_both_u32(&pvd[132..140], p_pt_bytes, "PVD pt bytes");
        let p_l_lba = read_le_u32(&pvd[140..144]);
        let p_m_lba = read_be_u32(&pvd[148..152]);
        let p_root_lba = read_le_u32(&pvd[158..162]);
        let p_root_size = read_le_u32(&pvd[166..170]);
        verify_path_tables(&image, p_pt_bytes, p_l_lba, p_m_lba, p_root_lba);

        // Check SVD at LBA 17.
        let svd = &image[17 * SECTOR_BYTES..18 * SECTOR_BYTES];
        assert_eq!(svd[0], 2);
        assert_eq!(&svd[1..6], b"CD001");
        assert_eq!(svd[6], 1);
        assert_eq!(&svd[88..91], b"%/E");
        assert_eq!(decode_ucs2_be(&svd[40..72]).trim_end(), label);
        assert_both_u32(&svd[80..88], total_sectors, "SVD volume space");
        assert_eq!(svd[881], 1);

        let j_pt_bytes = read_le_u32(&svd[132..136]);
        assert_both_u32(&svd[132..140], j_pt_bytes, "SVD pt bytes");
        let j_l_lba = read_le_u32(&svd[140..144]);
        let j_m_lba = read_be_u32(&svd[148..152]);
        let j_root_lba = read_le_u32(&svd[158..162]);
        let j_root_size = read_le_u32(&svd[166..170]);
        verify_path_tables(&image, j_pt_bytes, j_l_lba, j_m_lba, j_root_lba);

        // Check Terminator at LBA 18.
        let term = &image[18 * SECTOR_BYTES..19 * SECTOR_BYTES];
        assert_eq!(term[0], 255);
        assert_eq!(&term[1..6], b"CD001");
        assert_eq!(term[6], 1);
        assert!(term[7..].iter().all(|&b| b == 0));

        // Walk both trees.
        let p_files = parse_tree(&image, p_root_lba, p_root_size, false);
        let j_files = parse_tree(&image, j_root_lba, j_root_size, true);
        assert_eq!(p_files.len(), entries.len());
        assert_eq!(j_files.len(), entries.len());

        // Primary and Joliet trees must point to the exact same set of file extents.
        let mut p_extents: Vec<(u32, u32)> = p_files.values().map(|f| (f.lba, f.size)).collect();
        let mut j_extents: Vec<(u32, u32)> = j_files.values().map(|f| (f.lba, f.size)).collect();
        p_extents.sort();
        j_extents.sort();
        assert_eq!(p_extents, j_extents);
        for &(lba, size) in &j_extents {
            if size > 0 {
                assert!(lba >= SYSTEM_HEAD_SECTORS as u32, "file extent below head: {lba}");
            }
        }

        // Verify Chinese names and contents in Joliet.
        let song = &j_files["音乐/第一首.mp3"];
        assert_eq!(song.size as usize, song_bytes.len());
        let start = song.lba as usize * SECTOR_BYTES;
        assert_eq!(&image[start..start + song.size as usize], song_bytes.as_slice());

        // Verify non-BMP emoji was replaced with '_'.
        let emoji = &j_files["misc/_emoji.txt"];
        let start = emoji.lba as usize * SECTOR_BYTES;
        assert_eq!(&image[start..start + emoji.size as usize], b"emoji content");

        // Verify empty file, no-extension file, and deep path.
        assert_eq!(j_files["misc/empty.bin"].size, 0);
        let readme = &j_files["README"];
        let start = readme.lba as usize * SECTOR_BYTES;
        assert_eq!(&image[start..start + readme.size as usize], b"hello readme");

        let deep_f = &j_files["misc/L01/L02/L03/L04/L05/L06/L07/L08/L09/L10/bottom.txt"];
        let start = deep_f.lba as usize * SECTOR_BYTES;
        assert_eq!(&image[start..start + deep_f.size as usize], b"depth ten ok");

        // Verify truncated long names kept their .flac extension and stayed distinct.
        let flacs: Vec<&String> = j_files.keys().filter(|k| k.starts_with("misc/") && k.ends_with(".flac")).collect();
        assert_eq!(flacs.len(), 2);
        for name in flacs {
            let base = name.strip_prefix("misc/").unwrap();
            assert!(base.encode_utf16().count() <= 62);
        }

        // Verify multi-sector directory actually spanned multiple sectors.
        assert!(layout.joliet.dirs.iter().any(|d| d.sectors > 1));
        assert!(layout.primary.dirs.iter().any(|d| d.sectors > 1));
    }

    #[test]
    fn collect_rejects_top_level_case_insensitive_collision() {
        let tmp = TempDir::new("collision");
        let a = tmp.path.join("dir_a");
        let b = tmp.path.join("dir_b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let f1 = a.join("Track.mp3");
        let f2 = b.join("track.mp3");
        fs::write(&f1, b"1").unwrap();
        fs::write(&f2, b"2").unwrap();

        let err = collect(&[
            DataSource { path: f1.to_string_lossy().into_owned() },
            DataSource { path: f2.to_string_lossy().into_owned() },
        ])
        .unwrap_err();
        assert!(err.contains("同名项目"), "unexpected error: {err}");
    }

    #[test]
    fn collect_rejects_missing_path() {
        let err = collect(&[DataSource { path: "/nonexistent/path/for/discratcher_test.bin".into() }])
            .unwrap_err();
        assert!(err.contains("找不到文件"), "unexpected error: {err}");
    }

    #[test]
    fn collect_rejects_file_at_or_above_4gib_sparse() {
        let tmp = TempDir::new("sparse4g");
        let huge = tmp.path.join("huge.bin");
        let f = File::create(&huge).unwrap();
        f.set_len(MAX_FILE_BYTES).unwrap();
        drop(f);

        let err = collect(&[DataSource { path: huge.to_string_lossy().into_owned() }]).unwrap_err();
        assert!(err.contains("不能超过 4 GB"), "unexpected error: {err}");
    }

    #[test]
    fn plan_rejects_over_capacity() {
        let tmp = TempDir::new("overcap");
        let f = tmp.path.join("data.bin");
        fs::write(&f, vec![1u8; 32 * SECTOR_BYTES]).unwrap();
        let entries = collect(&[DataSource { path: f.to_string_lossy().into_owned() }]).unwrap();

        // 512 head + 32 file = 544 end_sector; with 272 tail, total must be >= 816.
        let err = plan(entries.clone(), "TEST", 800).unwrap_err();
        assert_eq!(err, "数据超出光盘容量");

        let ok = plan(entries, "TEST", 816).unwrap();
        assert_eq!(ok.end_sector(), 544);
    }

    #[test]
    fn write_honors_cancellation() {
        let tmp = TempDir::new("cancel");
        let f = tmp.path.join("a.bin");
        fs::write(&f, vec![7u8; 4096]).unwrap();
        let entries = collect(&[DataSource { path: f.to_string_lossy().into_owned() }]).unwrap();
        let layout = plan(entries, "CANCEL", 2048).unwrap();
        let mut image = vec![0u8; layout.end_sector() as usize * SECTOR_BYTES];
        let cancel = AtomicBool::new(true);
        let err = write(&layout, &mut image, &cancel, &|_, _| {}).unwrap_err();
        assert_eq!(err, "已取消");
    }

    #[cfg(unix)]
    #[test]
    fn collect_follows_file_symlinks_but_skips_dir_symlinks() {
        use std::os::unix::fs::symlink;
        let tmp = TempDir::new("symlinks");
        let target_file = tmp.path.join("real.txt");
        fs::write(&target_file, b"linked bytes").unwrap();

        let folder = tmp.path.join("bundle");
        fs::create_dir_all(&folder).unwrap();
        symlink(&target_file, folder.join("alias.txt")).unwrap();
        // Self-referencing directory symlink must be ignored rather than recursing infinitely.
        symlink(&folder, folder.join("loop_dir")).unwrap();

        let entries = collect(&[DataSource { path: folder.to_string_lossy().into_owned() }]).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].disc_path, "bundle/alias.txt");
        assert_eq!(entries[0].size, 12);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn macos_hdiutil_mounts_and_reads_chinese_files() {
        use std::process::Command;

        let tmp = TempDir::new("hdiutil");
        let music = tmp.path.join("音乐");
        fs::create_dir_all(&music).unwrap();
        let song1 = b"first track bytes \x01\x02\x03\x04".repeat(500);
        let song2 = "第二首中文内容测试\n".repeat(200).into_bytes();
        fs::write(music.join("第一首.mp3"), &song1).unwrap();
        fs::write(music.join("第二首 现场版.flac"), &song2).unwrap();

        let mut deep = music.join("子目录");
        for i in 1..=9 {
            deep = deep.join(format!("层{i}"));
        }
        fs::create_dir_all(&deep).unwrap();
        let deep_bytes = b"deep nested file content".to_vec();
        fs::write(deep.join("深层文件.txt"), &deep_bytes).unwrap();
        fs::write(music.join("空文件.txt"), b"").unwrap();

        let root_note = tmp.path.join("说明.txt");
        let note_bytes = "光盘根目录说明文档".as_bytes().to_vec();
        fs::write(&root_note, &note_bytes).unwrap();

        let sources = vec![
            DataSource { path: music.to_string_lossy().into_owned() },
            DataSource { path: root_note.to_string_lossy().into_owned() },
        ];
        let entries = collect(&sources).unwrap();
        let total_sectors = 4096u32; // 8 MiB image
        let layout = plan(entries, "测试光盘", total_sectors).unwrap();

        let mut image = vec![0u8; total_sectors as usize * SECTOR_BYTES];
        let cancel = AtomicBool::new(false);
        write(&layout, &mut image, &cancel, &|_, _| {}).unwrap();

        let iso_path = tmp.path.join("test_datafs.iso");
        fs::write(&iso_path, &image).unwrap();

        let attach = Command::new("hdiutil")
            .args(["attach", "-nobrowse", "-readonly"])
            .arg(&iso_path)
            .output()
            .expect("failed to run hdiutil attach");
        let stdout = String::from_utf8_lossy(&attach.stdout);
        let stderr = String::from_utf8_lossy(&attach.stderr);
        println!("hdiutil attach stdout:\n{stdout}");
        if !stderr.is_empty() {
            println!("hdiutil attach stderr:\n{stderr}");
        }
        assert!(attach.status.success(), "hdiutil attach failed: {stderr}");

        // Parse mount point (last tab-separated column starting with /Volumes/).
        let mount_point = stdout
            .lines()
            .filter_map(|line| line.split('\t').next_back().map(str::trim))
            .find(|col| col.starts_with("/Volumes/"))
            .expect("could not find mount point in hdiutil output")
            .to_string();
        println!("mounted at: {mount_point}");

        struct DetachGuard(String);
        impl Drop for DetachGuard {
            fn drop(&mut self) {
                let out = Command::new("hdiutil")
                    .args(["detach", &self.0])
                    .output();
                if let Ok(o) = out {
                    println!("hdiutil detach stdout:\n{}", String::from_utf8_lossy(&o.stdout));
                }
            }
        }
        let _guard = DetachGuard(mount_point.clone());

        let mnt = Path::new(&mount_point);
        let mut root_names: Vec<String> = fs::read_dir(mnt)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        root_names.sort();
        println!("root entries: {root_names:?}");
        assert_eq!(root_names, vec!["说明.txt", "音乐"]);

        let mut music_names: Vec<String> = fs::read_dir(mnt.join("音乐"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        music_names.sort();
        println!("music entries: {music_names:?}");
        let mut expected_music = vec!["子目录", "第一首.mp3", "第二首 现场版.flac", "空文件.txt"];
        expected_music.sort();
        assert_eq!(music_names, expected_music);

        assert_eq!(fs::read(mnt.join("说明.txt")).unwrap(), note_bytes);
        assert_eq!(fs::read(mnt.join("音乐/第一首.mp3")).unwrap(), song1);
        assert_eq!(fs::read(mnt.join("音乐/第二首 现场版.flac")).unwrap(), song2);
        assert_eq!(fs::read(mnt.join("音乐/空文件.txt")).unwrap(), b"");

        let mut mounted_deep = mnt.join("音乐/子目录");
        for i in 1..=9 {
            mounted_deep = mounted_deep.join(format!("层{i}"));
        }
        assert_eq!(fs::read(mounted_deep.join("深层文件.txt")).unwrap(), deep_bytes);
    }
}
