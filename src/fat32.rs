//! FAT32 读写驱动。
//!
//! 从 virtio-blk 磁盘读 MBR 分区表，解析 BPB，挂载到 `/disk`。
//! 支持 8.3 短文件名和 VFAT 长文件名，读取、写入、创建、删除、mkdir。
//!
//! `FileId` 编码为 `(目录首簇 << 32) | 目录项下标`，根目录用最高位标记。
//! 写入时只更新目录项，所以已经打开的 fd 不会因为文件变大而失效。

#![allow(unsafe_op_in_unsafe_fn)]

use core::ptr::{addr_of, addr_of_mut};

use shared::NAME_MAX;

use crate::vfs::{FileId, FileSystem, Stat};
use crate::virtio_blk;

const SECTOR: usize = 512;
const ENTRY: usize = 32;
const ENTRIES_PER_SECTOR: usize = SECTOR / ENTRY;

const EOC: u32 = 0x0FFF_FFFF;
const EOC_MIN: u32 = 0x0FFF_FFF8;
const BAD_CLUSTER: u32 = 0x0FFF_FFF7;

const ATTR_VOLUME: u8 = 0x08;
const ATTR_DIR: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;
const ATTR_LFN: u8 = 0x0F;

/// 新建目录项使用的固定时间：2020-01-01 00:00
const FAT_DATE: u16 = 0x5021;

/// 根目录的 FileId 最高位
const ROOT_MARK: u64 = 1 << 63;

#[derive(Clone, Copy)]
struct Info {
    spc: u32,       // sectors per cluster
    fat_start: u64, // FAT 表起始 LBA
    data_start: u64,
    fsinfo: u64, // FSInfo 扇区 LBA
    root: u32,
    clusters: u32,
}

const EMPTY: Info = Info {
    spc: 0,
    fat_start: 0,
    data_start: 0,
    fsinfo: 0,
    root: 0,
    clusters: 0,
};

static mut INFO: Info = EMPTY;
static mut MOUNTED: bool = false;
static mut NEXT_FREE: u32 = 2;
/// FSInfo 里的空闲簇计数，0xFFFF_FFFF 表示未知
static mut FREE_COUNT: u32 = u32::MAX;

fn info() -> Info {
    unsafe { core::ptr::read(addr_of!(INFO)) }
}

pub fn mounted() -> bool {
    unsafe { core::ptr::read(addr_of!(MOUNTED)) }
}

fn read_sector(lba: u64, buf: &mut [u8; SECTOR]) -> Option<()> {
    if virtio_blk::read_sector(lba, buf) {
        Some(())
    } else {
        None
    }
}

fn write_sector(lba: u64, buf: &[u8; SECTOR]) -> Option<()> {
    if virtio_blk::write_sector(lba, buf) {
        Some(())
    } else {
        None
    }
}

fn le16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn le32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn put16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

fn put32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// 探测磁盘上的 FAT32 分区，成功时保存挂载信息。
pub fn init() -> bool {
    let Some(candidate) = probe() else {
        return false;
    };
    unsafe {
        core::ptr::write(addr_of_mut!(INFO), candidate);
        core::ptr::write(addr_of_mut!(MOUNTED), true);
        core::ptr::write(addr_of_mut!(NEXT_FREE), 2);
        let free = fsinfo_free(candidate).unwrap_or(u32::MAX);
        core::ptr::write(addr_of_mut!(FREE_COUNT), free);
    }
    true
}

fn probe() -> Option<Info> {
    let mut mbr = [0u8; SECTOR];
    read_sector(0, &mut mbr)?;
    if mbr[510] != 0x55 || mbr[511] != 0xAA {
        return None;
    }

    let mut lba = 0u64;
    for i in 0..4 {
        let e = 0x1BE + i * 16;
        let ty = mbr[e + 4];
        if ty == 0x0B || ty == 0x0C {
            lba = le32(&mbr, e + 8) as u64;
            break;
        }
    }
    parse_bpb(lba)
}

fn parse_bpb(lba: u64) -> Option<Info> {
    let mut s = [0u8; SECTOR];
    read_sector(lba, &mut s)?;
    if s[510] != 0x55 || s[511] != 0xAA {
        return None;
    }
    if le16(&s, 0x0B) != SECTOR as u16 {
        return None;
    }
    let spc = s[0x0D] as u32;
    if spc == 0 || !spc.is_power_of_two() {
        return None;
    }
    let reserved = le16(&s, 0x0E) as u64;
    let fats = s[0x10] as u64;
    let mut total = le32(&s, 0x20) as u64;
    let fat_size = le32(&s, 0x24) as u64;
    let fsinfo_sector = le16(&s, 0x30) as u64;
    let root = le32(&s, 0x2C);
    if reserved == 0 || fats == 0 || fat_size == 0 || root < 2 {
        return None;
    }
    if total == 0 {
        total = le16(&s, 0x13) as u64;
    }
    let meta = reserved + fats * fat_size;
    if total <= meta {
        return None;
    }
    let clusters = ((total - meta) / spc as u64) as u32;
    if clusters == 0 {
        return None;
    }
    Some(Info {
        spc,
        fat_start: lba + reserved,
        data_start: lba + meta,
        fsinfo: if fsinfo_sector < reserved {
            lba + fsinfo_sector
        } else {
            0
        },
        root,
        clusters,
    })
}

fn cluster_sector(info: &Info, cluster: u32, sector: u32) -> u64 {
    info.data_start + ((cluster as u64 - 2) * info.spc as u64) + sector as u64
}

fn fsinfo_free(info: Info) -> Option<u32> {
    if info.fsinfo == 0 {
        return None;
    }
    let mut buf = [0u8; SECTOR];
    read_sector(info.fsinfo, &mut buf)?;
    if le32(&buf, 0) != 0x4161_5252 || le32(&buf, 484) != 0x6141_7272 {
        return None;
    }
    let free = le32(&buf, 488);
    if free <= info.clusters + 2 {
        Some(free)
    } else {
        None
    }
}

fn fsinfo_update(info: Info, delta: i32) -> Option<()> {
    let current = unsafe { core::ptr::read(addr_of!(FREE_COUNT)) };
    if current == u32::MAX {
        return Some(());
    }
    let new = if delta < 0 {
        current.saturating_sub((-delta) as u32)
    } else {
        current.saturating_add(delta as u32)
    };
    if info.fsinfo != 0 {
        let mut buf = [0u8; SECTOR];
        read_sector(info.fsinfo, &mut buf)?;
        put32(&mut buf, 488, new);
        put32(&mut buf, 492, unsafe {
            core::ptr::read(addr_of!(NEXT_FREE))
        });
        write_sector(info.fsinfo, &buf)?;
    }
    unsafe { core::ptr::write(addr_of_mut!(FREE_COUNT), new) };
    Some(())
}

fn valid_cluster(info: &Info, cluster: u32) -> bool {
    cluster >= 2 && cluster < info.clusters + 2
}

fn entries_per_cluster(info: &Info) -> u32 {
    info.spc * ENTRIES_PER_SECTOR as u32
}

// ---------------- FAT 表 ----------------

fn fat_read(info: &Info, cluster: u32) -> Option<u32> {
    let offset = cluster as u64 * 4;
    let sector = info.fat_start + offset / SECTOR as u64;
    let idx = (offset % SECTOR as u64) as usize;
    let mut buf = [0u8; SECTOR];
    read_sector(sector, &mut buf)?;
    Some(le32(&buf, idx) & 0x0FFF_FFFF)
}

fn fat_write(info: &Info, cluster: u32, value: u32) -> Option<()> {
    let offset = cluster as u64 * 4;
    let sector = info.fat_start + offset / SECTOR as u64;
    let idx = (offset % SECTOR as u64) as usize;
    let mut buf = [0u8; SECTOR];
    read_sector(sector, &mut buf)?;
    let old = le32(&buf, idx);
    let new = (old & 0xF000_0000) | (value & 0x0FFF_FFFF);
    put32(&mut buf, idx, new);
    write_sector(sector, &buf)
}

/// 簇链的下一个簇；EOC、空闲、坏簇都返回 None。
fn fat_next(info: &Info, cluster: u32) -> Option<u32> {
    let next = fat_read(info, cluster)?;
    if next == BAD_CLUSTER || !(2..EOC_MIN).contains(&next) {
        None
    } else {
        Some(next)
    }
}

fn zero_cluster(info: &Info, cluster: u32) -> Option<()> {
    let zero = [0u8; SECTOR];
    for sector in 0..info.spc {
        write_sector(cluster_sector(info, cluster, sector), &zero)?;
    }
    Some(())
}

fn alloc_cluster(info: &Info, link: Option<u32>) -> Option<u32> {
    let mut cluster = unsafe { core::ptr::read(addr_of!(NEXT_FREE)) };
    if !valid_cluster(info, cluster) {
        cluster = 2;
    }
    for _ in 0..info.clusters {
        if fat_read(info, cluster) == Some(0) {
            zero_cluster(info, cluster)?;
            fat_write(info, cluster, EOC)?;
            if let Some(prev) = link {
                fat_write(info, prev, cluster)?;
            }
            let next = if cluster + 1 >= info.clusters + 2 {
                2
            } else {
                cluster + 1
            };
            unsafe { core::ptr::write(addr_of_mut!(NEXT_FREE), next) };
            let _ = fsinfo_update(*info, -1);
            return Some(cluster);
        }
        cluster = if cluster + 1 >= info.clusters + 2 {
            2
        } else {
            cluster + 1
        };
    }
    None
}

fn chain_len(info: &Info, first: u32) -> usize {
    let mut len = 0usize;
    let mut cluster = first;
    while valid_cluster(info, cluster) && len <= info.clusters as usize {
        len += 1;
        match fat_next(info, cluster) {
            Some(next) => cluster = next,
            None => break,
        }
    }
    len
}

fn last_cluster(info: &Info, first: u32) -> Option<u32> {
    let mut cluster = first;
    if !valid_cluster(info, cluster) {
        return None;
    }
    let mut guard = info.clusters + 1;
    while guard > 0 {
        guard -= 1;
        match fat_next(info, cluster) {
            Some(next) => cluster = next,
            None => return Some(cluster),
        }
    }
    Some(cluster)
}

fn free_chain(info: &Info, first: u32) -> Option<()> {
    let mut cluster = first;
    let mut guard = info.clusters + 1;
    let mut freed = 0i32;
    while valid_cluster(info, cluster) && guard > 0 {
        guard -= 1;
        let next = fat_read(info, cluster);
        fat_write(info, cluster, 0)?;
        freed += 1;
        match next {
            Some(n) if valid_cluster(info, n) => cluster = n,
            _ => break,
        }
    }
    if freed > 0 {
        let _ = fsinfo_update(*info, freed);
    }
    Some(())
}

// ---------------- 目录项 ----------------

#[derive(Clone, Copy)]
struct Raw {
    attr: u8,
    cluster: u32,
}

fn make_id(dir_cluster: u32, index: u32) -> FileId {
    ((dir_cluster as u64) << 32) | index as u64
}

fn decode_id(id: FileId) -> (u32, u32) {
    ((id >> 32) as u32, id as u32)
}

fn root_id(info: &Info) -> FileId {
    ROOT_MARK | info.root as u64
}

fn entry_cluster(entry: &[u8; ENTRY]) -> u32 {
    ((le16(entry, 20) as u32) << 16) | le16(entry, 26) as u32
}

fn set_entry_cluster(entry: &mut [u8; ENTRY], cluster: u32) {
    put16(entry, 20, (cluster >> 16) as u16);
    put16(entry, 26, cluster as u16);
}

fn entry_size(entry: &[u8; ENTRY]) -> u32 {
    le32(entry, 28)
}

fn set_entry_size(entry: &mut [u8; ENTRY], size: u32) {
    put32(entry, 28, size);
}

fn read_entry_at(info: &Info, dir_cluster: u32, index: u32) -> Option<[u8; ENTRY]> {
    let per = entries_per_cluster(info);
    let mut cluster = dir_cluster;
    let mut idx = index;
    let mut guard = info.clusters + 1;
    while idx >= per {
        cluster = fat_next(info, cluster)?;
        idx -= per;
        guard -= 1;
        if guard == 0 {
            return None;
        }
    }
    let sector = (idx as usize / ENTRIES_PER_SECTOR) as u32;
    let off = (idx as usize % ENTRIES_PER_SECTOR) * ENTRY;
    let mut buf = [0u8; SECTOR];
    read_sector(cluster_sector(info, cluster, sector), &mut buf)?;
    let mut entry = [0u8; ENTRY];
    entry.copy_from_slice(&buf[off..off + ENTRY]);
    Some(entry)
}

fn write_entry_at(info: &Info, dir_cluster: u32, index: u32, entry: &[u8; ENTRY]) -> Option<()> {
    let per = entries_per_cluster(info);
    let mut cluster = dir_cluster;
    let mut idx = index;
    let mut guard = info.clusters + 1;
    while idx >= per {
        cluster = fat_next(info, cluster)?;
        idx -= per;
        guard -= 1;
        if guard == 0 {
            return None;
        }
    }
    let sector = (idx as usize / ENTRIES_PER_SECTOR) as u32;
    let off = (idx as usize % ENTRIES_PER_SECTOR) * ENTRY;
    let mut buf = [0u8; SECTOR];
    read_sector(cluster_sector(info, cluster, sector), &mut buf)?;
    buf[off..off + ENTRY].copy_from_slice(entry);
    write_sector(cluster_sector(info, cluster, sector), &buf)
}

/// 目录里第一个未使用项的下标；没有 0 结束标记时返回当前容量。
fn dir_end_index(info: &Info, dir_cluster: u32) -> Option<u32> {
    let mut cluster = dir_cluster;
    let mut index = 0u32;
    let mut guard = info.clusters + 1;
    while valid_cluster(info, cluster) && guard > 0 {
        guard -= 1;
        for sector in 0..info.spc {
            let mut buf = [0u8; SECTOR];
            read_sector(cluster_sector(info, cluster, sector), &mut buf)?;
            for entry in buf.as_chunks::<ENTRY>().0 {
                if entry[0] == 0 {
                    return Some(index);
                }
                index += 1;
            }
        }
        match fat_next(info, cluster) {
            Some(next) => cluster = next,
            None => return Some(index),
        }
    }
    Some(index)
}

fn ensure_dir_capacity(info: &Info, dir_cluster: u32, needed: u32) -> Option<()> {
    let per = entries_per_cluster(info);
    let mut capacity = (chain_len(info, dir_cluster) as u32) * per;
    if capacity >= needed {
        return Some(());
    }
    let mut last = last_cluster(info, dir_cluster)?;
    while capacity < needed {
        last = alloc_cluster(info, Some(last))?;
        capacity += per;
    }
    Some(())
}

fn name_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn parse_lfn(entry: &[u8], buf: &mut [u8; NAME_MAX], len: &mut usize, active: &mut bool) {
    const OFFSETS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
    let seq = (entry[0] & 0x1F) as usize;
    if seq == 0 || seq > 20 {
        *active = false;
        *len = 0;
        return;
    }
    let base = (seq - 1) * 13;
    if entry[0] & 0x40 != 0 {
        buf.fill(0);
        *len = 0;
    }
    *active = true;
    for (k, off) in OFFSETS.iter().enumerate() {
        let ch = le16(entry, *off);
        let idx = base + k;
        if idx >= NAME_MAX || ch == 0 || ch == 0xFFFF {
            continue;
        }
        buf[idx] = if (0x20..0x7F).contains(&ch) {
            ch as u8
        } else {
            b'?'
        };
        if idx + 1 > *len {
            *len = idx + 1;
        }
    }
}

fn short_name(entry: &[u8], out: &mut [u8; NAME_MAX]) -> usize {
    let nt = entry[12];
    let mut n = 0usize;
    for &c in &entry[..8] {
        if c == b' ' || n >= NAME_MAX {
            break;
        }
        out[n] = if nt & 0x08 != 0 {
            c.to_ascii_lowercase()
        } else {
            c
        };
        n += 1;
    }
    let mut ext = [0u8; 3];
    let mut ext_len = 0usize;
    for &c in &entry[8..11] {
        if c == b' ' {
            break;
        }
        ext[ext_len] = c;
        ext_len += 1;
    }
    if ext_len > 0 && n + 1 + ext_len <= NAME_MAX {
        out[n] = b'.';
        n += 1;
        for c in &ext[..ext_len] {
            out[n] = if nt & 0x10 != 0 {
                c.to_ascii_lowercase()
            } else {
                *c
            };
            n += 1;
        }
    }
    n
}

/// 遍历目录项。回调收到 (目录项下标, 显示名, 8.3 名, 原始信息)。
fn scan_dir<F>(info: &Info, dir_cluster: u32, f: &mut F) -> Result<bool, ()>
where
    F: FnMut(u32, &[u8], &[u8], &Raw) -> bool,
{
    let mut cluster = dir_cluster;
    let mut index = 0u32;
    let mut lfn = [0u8; NAME_MAX];
    let mut lfn_len = 0usize;
    let mut lfn_active = false;
    let mut guard = info.clusters + 1;

    while valid_cluster(info, cluster) && guard > 0 {
        guard -= 1;
        for sector in 0..info.spc {
            let mut buf = [0u8; SECTOR];
            read_sector(cluster_sector(info, cluster, sector), &mut buf).ok_or(())?;
            for entry in buf.as_chunks::<ENTRY>().0 {
                if entry[0] == 0 {
                    return Ok(false);
                }
                if entry[0] == 0xE5 {
                    lfn_active = false;
                    lfn_len = 0;
                    index += 1;
                    continue;
                }
                let attr = entry[11];
                if attr == ATTR_LFN {
                    parse_lfn(entry, &mut lfn, &mut lfn_len, &mut lfn_active);
                    index += 1;
                    continue;
                }
                if attr & ATTR_VOLUME != 0 || entry[0] == b'.' {
                    lfn_active = false;
                    lfn_len = 0;
                    index += 1;
                    continue;
                }

                let mut short = [0u8; NAME_MAX];
                let short_len = short_name(entry, &mut short);
                let raw = Raw {
                    attr,
                    cluster: entry_cluster(entry),
                };
                let stop = if lfn_active && lfn_len > 0 {
                    f(index, &lfn[..lfn_len], &short[..short_len], &raw)
                } else {
                    f(index, &short[..short_len], &short[..short_len], &raw)
                };
                lfn_active = false;
                lfn_len = 0;
                index += 1;
                if stop {
                    return Ok(true);
                }
            }
        }
        match fat_next(info, cluster) {
            Some(next) => cluster = next,
            None => return Ok(false),
        }
    }
    Ok(false)
}

fn find_entry(info: &Info, dir: u32, name: &[u8]) -> Option<(u32, Raw)> {
    let mut found = None;
    let _ = scan_dir(info, dir, &mut |index, display, short, raw| {
        if name_eq(display, name) || name_eq(short, name) {
            found = Some((index, *raw));
            true
        } else {
            false
        }
    });
    found
}

fn dir_cluster_of(info: &Info, id: FileId) -> Option<u32> {
    if id & ROOT_MARK != 0 {
        return Some(info.root);
    }
    let (dir, index) = decode_id(id);
    let entry = read_entry_at(info, dir, index)?;
    if entry[11] & ATTR_DIR == 0 {
        return None;
    }
    Some(entry_cluster(&entry))
}

fn lookup_path(info: &Info, path: &[u8]) -> Option<FileId> {
    let mut dir = info.root;
    let mut result = root_id(info);
    let mut i = 0usize;
    let mut seen = false;

    while i < path.len() {
        while i < path.len() && path[i] == b'/' {
            i += 1;
        }
        let start = i;
        while i < path.len() && path[i] != b'/' {
            i += 1;
        }
        if start == i {
            break;
        }
        let (index, raw) = find_entry(info, dir, &path[start..i])?;
        result = make_id(dir, index);
        seen = true;
        if raw.attr & ATTR_DIR != 0 {
            dir = raw.cluster;
        } else if path[i..].iter().any(|&c| c != b'/') {
            return None;
        }
    }
    if seen {
        Some(result)
    } else {
        Some(root_id(info))
    }
}

fn stat_id(info: &Info, id: FileId) -> Option<Stat> {
    if id & ROOT_MARK != 0 {
        return Some(Stat {
            is_dir: true,
            size: 0,
        });
    }
    let (dir, index) = decode_id(id);
    let entry = read_entry_at(info, dir, index)?;
    Some(Stat {
        is_dir: entry[11] & ATTR_DIR != 0,
        size: entry_size(&entry) as usize,
    })
}

fn read_file(info: &Info, id: FileId, offset: usize, buf: &mut [u8]) -> Option<usize> {
    if id & ROOT_MARK != 0 {
        return None;
    }
    let (dir, index) = decode_id(id);
    let entry = read_entry_at(info, dir, index)?;
    if entry[11] & ATTR_DIR != 0 {
        return None;
    }
    let size = entry_size(&entry) as usize;
    if offset >= size {
        return Some(0);
    }
    let want = (size - offset).min(buf.len());
    if want == 0 {
        return Some(0);
    }
    let cluster_size = info.spc as usize * SECTOR;
    let mut cluster = entry_cluster(&entry);
    if !valid_cluster(info, cluster) {
        return None;
    }
    let mut skip = offset / cluster_size;
    while skip > 0 {
        cluster = fat_next(info, cluster)?;
        skip -= 1;
    }

    let mut pos = offset % cluster_size;
    let mut done = 0usize;
    let mut guard = info.clusters + 1;
    while done < want && guard > 0 {
        guard -= 1;
        let remain = cluster_size - pos;
        let n = remain.min(want - done);
        let mut inner = 0usize;
        while inner < n {
            let abs = pos + inner;
            let sector = (abs / SECTOR) as u32;
            let in_sector = abs % SECTOR;
            let mut sec = [0u8; SECTOR];
            read_sector(cluster_sector(info, cluster, sector), &mut sec)?;
            let chunk = (SECTOR - in_sector).min(n - inner);
            buf[done + inner..done + inner + chunk]
                .copy_from_slice(&sec[in_sector..in_sector + chunk]);
            inner += chunk;
        }
        done += n;
        pos += n;
        if pos >= cluster_size {
            pos = 0;
            match fat_next(info, cluster) {
                Some(next) => cluster = next,
                None => break,
            }
        }
    }
    Some(done)
}

fn read_dir(info: &Info, id: FileId, index: usize, buf: &mut [u8]) -> Result<Option<usize>, ()> {
    let cluster = dir_cluster_of(info, id).ok_or(())?;
    let mut seen = 0usize;
    let mut out = None;
    scan_dir(info, cluster, &mut |_, display, _, _| {
        if seen == index {
            let n = display.len().min(buf.len());
            buf[..n].copy_from_slice(&display[..n]);
            out = Some(n);
            true
        } else {
            seen += 1;
            false
        }
    })?;
    Ok(out)
}

// ---------------- 写入 ----------------

fn split_parent(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut end = path.len();
    while end > 0 && path[end - 1] == b'/' {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    let path = &path[..end];
    let slash = path.iter().rposition(|&c| c == b'/');
    Some(match slash {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => (&path[..0], path),
    })
}

fn sanitize(c: u8) -> u8 {
    let c = c.to_ascii_uppercase();
    if c.is_ascii_alphanumeric() || b"$%'-_@~`!(){}^#&".contains(&c) {
        c
    } else {
        b'_'
    }
}

fn make_short(name: &[u8], tag: u8, out: &mut [u8; 11]) {
    out.fill(b' ');
    let dot = name.iter().rposition(|&c| c == b'.');
    let (base_src, ext_src) = match dot {
        Some(i) => (&name[..i], &name[i + 1..]),
        None => (name, &name[..0]),
    };

    let mut base = [b' '; 8];
    let mut base_len = 0usize;
    for &c in base_src {
        if base_len >= 8 {
            break;
        }
        base[base_len] = sanitize(c);
        base_len += 1;
    }
    let mut ext = [b' '; 3];
    for (i, &c) in ext_src.iter().enumerate() {
        if i >= 3 {
            break;
        }
        ext[i] = sanitize(c);
    }
    if base_len == 0 {
        base[0] = b'F';
        base_len = 1;
    }
    if tag > 0 {
        let pos = base_len.min(6);
        base[pos] = b'~';
        base[pos + 1] = b'0' + tag;
        for slot in base.iter_mut().skip(pos + 2) {
            *slot = b' ';
        }
    }
    out[..8].copy_from_slice(&base);
    out[8..].copy_from_slice(&ext);
}

fn short_exists(info: &Info, dir: u32, short: &[u8; 11]) -> bool {
    let mut exists = false;
    let _ = scan_raw(info, dir, &mut |entry| {
        if entry[11] != ATTR_LFN && &entry[..11] == short {
            exists = true;
            true
        } else {
            false
        }
    });
    exists
}

fn scan_raw<F>(info: &Info, dir: u32, f: &mut F) -> Result<bool, ()>
where
    F: FnMut(&[u8; ENTRY]) -> bool,
{
    let mut cluster = dir;
    let mut guard = info.clusters + 1;
    while valid_cluster(info, cluster) && guard > 0 {
        guard -= 1;
        for sector in 0..info.spc {
            let mut buf = [0u8; SECTOR];
            read_sector(cluster_sector(info, cluster, sector), &mut buf).ok_or(())?;
            for entry in buf.as_chunks::<ENTRY>().0 {
                if entry[0] == 0 {
                    return Ok(false);
                }
                if entry[0] == 0xE5 {
                    continue;
                }
                if f(entry) {
                    return Ok(true);
                }
            }
        }
        match fat_next(info, cluster) {
            Some(next) => cluster = next,
            None => return Ok(false),
        }
    }
    Ok(false)
}

fn lfn_checksum(short: &[u8; 11]) -> u8 {
    let mut sum = 0u8;
    for &b in short {
        sum = ((sum & 1) << 7).wrapping_add(sum >> 1).wrapping_add(b);
    }
    sum
}

/// 生成 LFN 目录项，按磁盘顺序（序号从高到低）返回数量。
fn build_lfn(name: &[u8], short: &[u8; 11], out: &mut [[u8; ENTRY]; 3]) -> usize {
    const OFFSETS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
    let count = name.len().div_ceil(13);
    let checksum = lfn_checksum(short);
    for (slot, seq) in (1..=count).rev().enumerate() {
        let mut entry = [0u8; ENTRY];
        entry[0] = seq as u8 | if seq == count { 0x40 } else { 0 };
        entry[11] = ATTR_LFN;
        entry[13] = checksum;
        for (k, off) in OFFSETS.iter().enumerate() {
            let idx = (seq - 1) * 13 + k;
            let ch = if idx < name.len() {
                name[idx] as u16
            } else if idx == name.len() {
                0
            } else {
                0xFFFF
            };
            put16(&mut entry, *off, ch);
        }
        out[slot] = entry;
    }
    count
}

fn write_short_entry(
    info: &Info,
    dir: u32,
    index: u32,
    short: &[u8; 11],
    cluster: u32,
    size: u32,
    is_dir: bool,
) -> Option<()> {
    let mut entry = [0u8; ENTRY];
    entry[..11].copy_from_slice(short);
    entry[11] = if is_dir { ATTR_DIR } else { ATTR_ARCHIVE };
    put16(&mut entry, 16, FAT_DATE);
    put16(&mut entry, 18, FAT_DATE);
    put16(&mut entry, 24, FAT_DATE);
    set_entry_cluster(&mut entry, cluster);
    set_entry_size(&mut entry, size);
    write_entry_at(info, dir, index, &entry)
}

fn init_dir(info: &Info, cluster: u32, parent: u32, parent_is_root: bool) -> Option<()> {
    let mut dot = [0u8; ENTRY];
    dot[0] = b'.';
    for b in dot.iter_mut().take(11).skip(1) {
        *b = b' ';
    }
    dot[11] = ATTR_DIR;
    put16(&mut dot, 16, FAT_DATE);
    put16(&mut dot, 18, FAT_DATE);
    put16(&mut dot, 24, FAT_DATE);
    set_entry_cluster(&mut dot, cluster);

    let mut dotdot = [0u8; ENTRY];
    dotdot[0] = b'.';
    dotdot[1] = b'.';
    for b in dotdot.iter_mut().take(11).skip(2) {
        *b = b' ';
    }
    dotdot[11] = ATTR_DIR;
    put16(&mut dotdot, 16, FAT_DATE);
    put16(&mut dotdot, 18, FAT_DATE);
    put16(&mut dotdot, 24, FAT_DATE);
    set_entry_cluster(&mut dotdot, if parent_is_root { 0 } else { parent });

    write_entry_at(info, cluster, 0, &dot)?;
    write_entry_at(info, cluster, 1, &dotdot)
}

fn create_entry(info: &Info, path: &[u8], is_dir: bool) -> Option<FileId> {
    let (parent_path, name) = split_parent(path)?;
    if name.is_empty() || name.len() > NAME_MAX || name == b"." || name == b".." {
        return None;
    }

    let parent = lookup_path(info, parent_path)?;
    let dir = dir_cluster_of(info, parent)?;
    if find_entry(info, dir, name).is_some() {
        return None;
    }

    let mut short = [0u8; 11];
    make_short(name, 0, &mut short);
    if short_exists(info, dir, &short) {
        let mut unique = false;
        for tag in 1..=9u8 {
            make_short(name, tag, &mut short);
            if !short_exists(info, dir, &short) {
                unique = true;
                break;
            }
        }
        if !unique {
            return None;
        }
    }

    let mut lfn = [[0u8; ENTRY]; 3];
    let lfn_count = build_lfn(name, &short, &mut lfn);
    let need = lfn_count as u32 + 1;
    let index = dir_end_index(info, dir)?;
    ensure_dir_capacity(info, dir, index + need + 1)?;

    for (offset, entry) in lfn.iter().take(lfn_count).enumerate() {
        write_entry_at(info, dir, index + offset as u32, entry)?;
    }

    let mut cluster = 0u32;
    if is_dir {
        cluster = alloc_cluster(info, None)?;
        init_dir(info, cluster, dir, dir == info.root)?;
    }
    write_short_entry(info, dir, index + need - 1, &short, cluster, 0, is_dir)?;

    let end = [0u8; ENTRY];
    write_entry_at(info, dir, index + need, &end)?;
    Some(make_id(dir, index + need - 1))
}

fn write_file(info: &Info, id: FileId, offset: usize, buf: &[u8]) -> Option<usize> {
    if buf.is_empty() || id & ROOT_MARK != 0 {
        return Some(0);
    }
    let (dir, index) = decode_id(id);
    let mut entry = read_entry_at(info, dir, index)?;
    if entry[11] & ATTR_DIR != 0 {
        return None;
    }
    let old_size = entry_size(&entry) as usize;
    let end = offset.checked_add(buf.len())?;
    let cluster_size = info.spc as usize * SECTOR;
    let needed = end.div_ceil(cluster_size);

    let mut cluster = entry_cluster(&entry);
    if needed > 0 {
        if !valid_cluster(info, cluster) {
            cluster = alloc_cluster(info, None)?;
        }
        let mut last = cluster;
        let mut count = 1usize;
        while let Some(next) = fat_next(info, last) {
            last = next;
            count += 1;
            if count > info.clusters as usize {
                return None;
            }
        }
        while count < needed {
            last = alloc_cluster(info, Some(last))?;
            count += 1;
        }
    }

    // 写数据：逐扇区读-改-写
    let mut pos = offset % cluster_size;
    let mut current = cluster;
    let mut skip = offset / cluster_size;
    while skip > 0 {
        current = fat_next(info, current)?;
        skip -= 1;
    }
    let mut done = 0usize;
    while done < buf.len() {
        let sector = (pos / SECTOR) as u32;
        let in_sector = pos % SECTOR;
        let mut sec = [0u8; SECTOR];
        read_sector(cluster_sector(info, current, sector), &mut sec)?;
        let n = (SECTOR - in_sector).min(buf.len() - done);
        sec[in_sector..in_sector + n].copy_from_slice(&buf[done..done + n]);
        write_sector(cluster_sector(info, current, sector), &sec)?;
        done += n;
        pos += n;
        if pos >= cluster_size && done < buf.len() {
            pos = 0;
            current = fat_next(info, current)?;
        }
    }

    set_entry_cluster(&mut entry, cluster);
    set_entry_size(&mut entry, old_size.max(end) as u32);
    write_entry_at(info, dir, index, &entry)?;
    Some(buf.len())
}

fn truncate_file(info: &Info, id: FileId) -> bool {
    if id & ROOT_MARK != 0 {
        return false;
    }
    let (dir, index) = decode_id(id);
    let Some(mut entry) = read_entry_at(info, dir, index) else {
        return false;
    };
    if entry[11] & ATTR_DIR != 0 {
        return false;
    }
    let cluster = entry_cluster(&entry);
    if valid_cluster(info, cluster) && free_chain(info, cluster).is_none() {
        return false;
    }
    set_entry_cluster(&mut entry, 0);
    set_entry_size(&mut entry, 0);
    write_entry_at(info, dir, index, &entry).is_some()
}

fn remove_entry(info: &Info, path: &[u8]) -> bool {
    let Some((parent_path, name)) = split_parent(path) else {
        return false;
    };
    let Some(parent) = lookup_path(info, parent_path) else {
        return false;
    };
    let Some(dir) = dir_cluster_of(info, parent) else {
        return false;
    };
    let Some((index, raw)) = find_entry(info, dir, name) else {
        return false;
    };

    if raw.attr & ATTR_DIR != 0 {
        let mut any = false;
        let _ = scan_dir(info, raw.cluster, &mut |_, _, _, _| {
            any = true;
            true
        });
        if any {
            return false;
        }
    }
    if valid_cluster(info, raw.cluster) && free_chain(info, raw.cluster).is_none() {
        return false;
    }

    // 先把紧挨着的 LFN 项标成已删除
    for k in (0..index).rev() {
        let Some(mut entry) = read_entry_at(info, dir, k) else {
            break;
        };
        if entry[11] != ATTR_LFN {
            break;
        }
        entry[0] = 0xE5;
        if write_entry_at(info, dir, k, &entry).is_none() {
            return false;
        }
    }

    let Some(mut entry) = read_entry_at(info, dir, index) else {
        return false;
    };
    entry[0] = 0xE5;
    write_entry_at(info, dir, index, &entry).is_some()
}

pub struct Fat32;

pub static FAT32: Fat32 = Fat32;

impl FileSystem for Fat32 {
    fn lookup(&self, path: &[u8]) -> Option<FileId> {
        if !mounted() {
            return None;
        }
        lookup_path(&info(), path)
    }

    fn create(&self, path: &[u8], dir: bool) -> Option<FileId> {
        if !mounted() {
            return None;
        }
        create_entry(&info(), path, dir)
    }

    fn stat(&self, id: FileId) -> Option<Stat> {
        if !mounted() {
            return None;
        }
        stat_id(&info(), id)
    }

    fn read(&self, id: FileId, offset: usize, buf: &mut [u8]) -> Option<usize> {
        if !mounted() {
            return None;
        }
        read_file(&info(), id, offset, buf)
    }

    fn write(&self, id: FileId, offset: usize, buf: &[u8]) -> Option<usize> {
        if !mounted() {
            return None;
        }
        write_file(&info(), id, offset, buf)
    }

    fn truncate(&self, id: FileId) -> bool {
        if !mounted() {
            return false;
        }
        truncate_file(&info(), id)
    }

    fn readdir(&self, id: FileId, index: usize, buf: &mut [u8]) -> Result<Option<usize>, ()> {
        if !mounted() {
            return Err(());
        }
        read_dir(&info(), id, index, buf)
    }

    fn unlink(&self, path: &[u8]) -> bool {
        if !mounted() {
            return false;
        }
        remove_entry(&info(), path)
    }

    fn mkdir(&self, path: &[u8]) -> bool {
        if !mounted() {
            return false;
        }
        create_entry(&info(), path, true).is_some()
    }
}
