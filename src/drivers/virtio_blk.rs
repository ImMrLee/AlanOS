//! virtio-blk 驱动（modern virtio-pci）：探测、队列初始化、读扇区。
//!
//! 目前只支持 modern 设备（device id 0x1042）。QEMU 测试时使用：
//! `-device virtio-blk-pci,drive=vd0,disable-legacy=on`

#![allow(unsafe_op_in_unsafe_fn)]

use core::ptr::addr_of_mut;

use super::pci::{self, Address};
use crate::{debug_puts, frame};

const VIRTIO_VENDOR: u16 = 0x1AF4;
const VIRTIO_BLK_MODERN: u16 = 0x1042;

const PCI_CAP_VENDOR: u8 = 0x09;
const CAP_COMMON: u8 = 1;
const CAP_NOTIFY: u8 = 2;
const CAP_DEVICE: u8 = 4;

// virtio_pci_common_cfg 偏移
const CFG_DEVICE_FEATURE_SELECT: u64 = 0x00;
const CFG_DEVICE_FEATURE: u64 = 0x04;
const CFG_DRIVER_FEATURE_SELECT: u64 = 0x08;
const CFG_DRIVER_FEATURE: u64 = 0x0C;
const CFG_DEVICE_STATUS: u64 = 0x14;
const CFG_QUEUE_SELECT: u64 = 0x16;
const CFG_QUEUE_SIZE: u64 = 0x18;
const CFG_QUEUE_ENABLE: u64 = 0x1C;
const CFG_QUEUE_NOTIFY_OFF: u64 = 0x1E;
const CFG_QUEUE_DESC: u64 = 0x20;
const CFG_QUEUE_DRIVER: u64 = 0x28;
const CFG_QUEUE_DEVICE: u64 = 0x30;

const STATUS_ACKNOWLEDGE: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_FEATURES_OK: u8 = 8;
const STATUS_DRIVER_OK: u8 = 4;

const FEATURE_VERSION_1: u64 = 1 << 32;
const DESC_F_NEXT: u16 = 1;
const DESC_F_WRITE: u16 = 2;

const QUEUE_SIZE: usize = 8;
const SECTOR_SIZE: usize = 512;

#[repr(C)]
#[derive(Clone, Copy)]
struct Desc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

#[derive(Clone, Copy)]
struct Cap {
    bar: u8,
    offset: u32,
    mult: u32,
}

unsafe fn r8(a: u64) -> u8 {
    (a as *const u8).read_volatile()
}

unsafe fn r16(a: u64) -> u16 {
    (a as *const u16).read_volatile()
}

unsafe fn r32(a: u64) -> u32 {
    (a as *const u32).read_volatile()
}

unsafe fn r64(a: u64) -> u64 {
    (a as *const u64).read_volatile()
}

unsafe fn w8(a: u64, v: u8) {
    (a as *mut u8).write_volatile(v)
}

unsafe fn w16(a: u64, v: u16) {
    (a as *mut u16).write_volatile(v)
}

unsafe fn w32(a: u64, v: u32) {
    (a as *mut u32).write_volatile(v)
}

unsafe fn w64(a: u64, v: u64) {
    (a as *mut u64).write_volatile(v)
}

/// 遍历 PCI capability 链表，找到指定类型的 virtio 配置区。
fn find_cap(addr: Address, want: u8) -> Option<Cap> {
    let status = addr.read16(0x06);
    if status & (1 << 4) == 0 {
        return None; // 没有 capability list
    }
    let mut ptr = addr.read8(0x34) & !3;
    for _ in 0..48 {
        if ptr == 0 {
            break;
        }
        let id = addr.read8(ptr);
        let next = addr.read8(ptr + 1) & !3;
        if id == PCI_CAP_VENDOR {
            let cfg_type = addr.read8(ptr + 3);
            if cfg_type == want {
                return Some(Cap {
                    bar: addr.read8(ptr + 4),
                    offset: addr.read32(ptr + 8),
                    mult: if want == CAP_NOTIFY {
                        addr.read32(ptr + 16)
                    } else {
                        0
                    },
                });
            }
        }
        ptr = next;
    }
    None
}

fn alloc_zeroed_page() -> Option<u64> {
    let pa = frame::alloc_frame()? as u64;
    unsafe { core::ptr::write_bytes(pa as *mut u8, 0, 4096) };
    Some(pa)
}

pub(crate) struct VirtioBlk {
    notify: u64,
    notify_off: u64,
    desc: u64,
    avail: u64,
    used: u64,
    req: u64,
    capacity: u64,
    queue_size: usize,
    last_used: u16,
}

pub(crate) fn probe() -> Option<VirtioBlk> {
    let dev = pci::find(VIRTIO_VENDOR, VIRTIO_BLK_MODERN)?;
    let common_cap = find_cap(dev.addr, CAP_COMMON)?;
    let notify_cap = find_cap(dev.addr, CAP_NOTIFY)?;
    let device_cap = find_cap(dev.addr, CAP_DEVICE)?;

    let common_phys = pci::bar(dev.addr, common_cap.bar)? + common_cap.offset as u64;
    let notify_phys = pci::bar(dev.addr, notify_cap.bar)? + notify_cap.offset as u64;
    let device_phys = pci::bar(dev.addr, device_cap.bar)? + device_cap.offset as u64;

    if common_phys >= (1u64 << 39) {
        debug_puts("virtio-blk: MMIO above 512GiB, using alias\r\n");
    }
    let common = crate::mm::map_mmio(common_phys)?;
    let notify = crate::mm::map_mmio(notify_phys)?;
    let device = crate::mm::map_mmio(device_phys)?;

    unsafe {
        // 复位，进入 ACK -> DRIVER
        w8(common + CFG_DEVICE_STATUS, 0);
        let mut spins = 0u64;
        while r8(common + CFG_DEVICE_STATUS) != 0 && spins < 1_000_000 {
            spins += 1;
            core::hint::spin_loop();
        }
        w8(common + CFG_DEVICE_STATUS, STATUS_ACKNOWLEDGE);
        w8(
            common + CFG_DEVICE_STATUS,
            STATUS_ACKNOWLEDGE | STATUS_DRIVER,
        );

        // 只协商 VIRTIO_F_VERSION_1（现代设备必须）
        w32(common + CFG_DEVICE_FEATURE_SELECT, 0);
        let lo = r32(common + CFG_DEVICE_FEATURE);
        w32(common + CFG_DEVICE_FEATURE_SELECT, 1);
        let hi = r32(common + CFG_DEVICE_FEATURE);
        let offered = ((hi as u64) << 32) | lo as u64;
        if offered & FEATURE_VERSION_1 == 0 {
            return None;
        }
        w32(common + CFG_DRIVER_FEATURE_SELECT, 0);
        w32(common + CFG_DRIVER_FEATURE, 0);
        w32(common + CFG_DRIVER_FEATURE_SELECT, 1);
        w32(
            common + CFG_DRIVER_FEATURE,
            (FEATURE_VERSION_1 >> 32) as u32,
        );
        w8(
            common + CFG_DEVICE_STATUS,
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK,
        );
        if r8(common + CFG_DEVICE_STATUS) & STATUS_FEATURES_OK == 0 {
            return None;
        }

        // 队列 0
        w16(common + CFG_QUEUE_SELECT, 0);
        let max = r16(common + CFG_QUEUE_SIZE) as usize;
        if max == 0 {
            return None;
        }
        let queue_size = QUEUE_SIZE.min(max);
        if !queue_size.is_power_of_two() {
            return None;
        }
        w16(common + CFG_QUEUE_SIZE, queue_size as u16);

        let desc = alloc_zeroed_page()?;
        let avail = alloc_zeroed_page()?;
        let used = alloc_zeroed_page()?;
        let req = alloc_zeroed_page()?;

        w64(common + CFG_QUEUE_DESC, desc);
        w64(common + CFG_QUEUE_DRIVER, avail);
        w64(common + CFG_QUEUE_DEVICE, used);
        w16(common + CFG_QUEUE_ENABLE, 1);

        let notify_off = r16(common + CFG_QUEUE_NOTIFY_OFF) as u64 * notify_cap.mult as u64;
        w8(
            common + CFG_DEVICE_STATUS,
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
        );

        let capacity = r64(device);

        Some(VirtioBlk {
            notify,
            notify_off,
            desc,
            avail,
            used,
            req,
            capacity,
            queue_size,
            last_used: 0,
        })
    }
}

impl VirtioBlk {
    pub(crate) fn capacity(&self) -> u64 {
        self.capacity
    }

    /// 提交一个扇区请求。写请求的数据由调用方先放进 req+512。
    fn submit(&mut self, sector: u64, write: bool) -> bool {
        unsafe {
            let req = self.req;
            // VIRTIO_BLK_T_IN = 0, VIRTIO_BLK_T_OUT = 1
            w32(req, if write { 1 } else { 0 });
            w32(req + 4, 0);
            w64(req + 8, sector);
            w8(req + 1024, 0xFF); // status 先置为错误

            let desc = self.desc as *mut Desc;
            desc.write(Desc {
                addr: req,
                len: 16,
                flags: DESC_F_NEXT,
                next: 1,
            });
            desc.add(1).write(Desc {
                addr: req + 512,
                len: SECTOR_SIZE as u32,
                flags: DESC_F_NEXT | if write { 0 } else { DESC_F_WRITE },
                next: 2,
            });
            desc.add(2).write(Desc {
                addr: req + 1024,
                len: 1,
                flags: DESC_F_WRITE,
                next: 0,
            });

            let idx = r16(self.avail + 2);
            let slot = (idx as usize) % self.queue_size;
            w16(self.avail + 4 + slot as u64 * 2, 0);
            w16(self.avail + 2, idx.wrapping_add(1));
            core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);

            w16(self.notify + self.notify_off, 0);

            let mut spins = 0u64;
            while r16(self.used + 2) == self.last_used {
                spins += 1;
                if spins > 50_000_000 {
                    return false;
                }
                core::hint::spin_loop();
            }
            self.last_used = self.last_used.wrapping_add(1);
            core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);

            r8(req + 1024) == 0
        }
    }

    pub(crate) fn read_sector(&mut self, sector: u64, out: &mut [u8; SECTOR_SIZE]) -> bool {
        if !self.submit(sector, false) {
            return false;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(
                (self.req + 512) as *const u8,
                out.as_mut_ptr(),
                SECTOR_SIZE,
            );
        }
        true
    }

    pub(crate) fn write_sector(&mut self, sector: u64, data: &[u8; SECTOR_SIZE]) -> bool {
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), (self.req + 512) as *mut u8, SECTOR_SIZE);
        }
        self.submit(sector, true)
    }
}

static mut BLK: Option<VirtioBlk> = None;

/// 探测并初始化第一个 virtio-blk 设备。
pub(crate) fn init() -> bool {
    match probe() {
        Some(blk) => {
            unsafe { *addr_of_mut!(BLK) = Some(blk) };
            true
        }
        None => false,
    }
}

pub(crate) fn capacity() -> u64 {
    unsafe {
        (*addr_of_mut!(BLK))
            .as_ref()
            .map_or(0, |blk| blk.capacity())
    }
}

pub(crate) fn read_sector(sector: u64, out: &mut [u8; SECTOR_SIZE]) -> bool {
    unsafe {
        (*addr_of_mut!(BLK))
            .as_mut()
            .is_some_and(|blk| blk.read_sector(sector, out))
    }
}

pub(crate) fn write_sector(sector: u64, data: &[u8; SECTOR_SIZE]) -> bool {
    unsafe {
        (*addr_of_mut!(BLK))
            .as_mut()
            .is_some_and(|blk| blk.write_sector(sector, data))
    }
}

/// 打印驱动状态，供启动日志使用。
pub(crate) fn debug_status() {
    if !init() {
        return;
    }
    debug_puts("virtio-blk: sectors=");
    crate::debug_u64(capacity());
    debug_puts("\r\n");
    let mut sector = [0u8; SECTOR_SIZE];
    if read_sector(0, &mut sector) {
        let magic = u32::from_le_bytes([sector[0], sector[1], sector[2], sector[3]]);
        debug_puts("virtio-blk: read0=");
        crate::debug_hex(magic as u64);
        debug_puts("\r\n");
    } else {
        debug_puts("virtio-blk: read failed\r\n");
    }
}
