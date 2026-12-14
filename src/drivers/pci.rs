//! PCI 配置空间访问。

#![allow(unsafe_op_in_unsafe_fn)]

use crate::arch::{inl, outl};

const CONFIG_ADDRESS: u16 = 0xCF8;
const CONFIG_DATA: u16 = 0xCFC;

/// 一个 PCI 功能（bus/slot/function）。
#[derive(Clone, Copy)]
pub(crate) struct Address {
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
}

impl Address {
    fn config(self, offset: u8) -> u32 {
        0x8000_0000
            | ((self.bus as u32) << 16)
            | ((self.slot as u32) << 11)
            | ((self.func as u32) << 8)
            | ((offset as u32) & 0xFC)
    }

    pub(crate) fn read32(self, offset: u8) -> u32 {
        unsafe {
            outl(CONFIG_ADDRESS, self.config(offset));
            inl(CONFIG_DATA)
        }
    }

    pub(crate) fn read16(self, offset: u8) -> u16 {
        (self.read32(offset & !3) >> ((offset & 2) * 8)) as u16
    }

    pub(crate) fn read8(self, offset: u8) -> u8 {
        (self.read32(offset & !3) >> ((offset & 3) * 8)) as u8
    }
}

pub(crate) struct Device {
    pub addr: Address,
}

/// 扫描前 8 条总线，查找指定 vendor/device。
pub(crate) fn find(vendor: u16, device: u16) -> Option<Device> {
    for bus in 0..=8u8 {
        for slot in 0..32u8 {
            let base = Address { bus, slot, func: 0 };
            if base.read32(0) == 0xFFFF_FFFF {
                continue;
            }
            let multifunction = base.read8(0x0E) & 0x80 != 0;
            let funcs = if multifunction { 8 } else { 1 };
            for func in 0..funcs {
                let addr = Address { bus, slot, func };
                let id = addr.read32(0);
                if id == 0xFFFF_FFFF {
                    continue;
                }
                let v = (id & 0xFFFF) as u16;
                let d = (id >> 16) as u16;
                if v == vendor && d == device {
                    return Some(Device { addr });
                }
            }
        }
    }
    None
}

/// 读取一个 memory BAR 的基址，I/O BAR 或未分配时返回 None。
pub(crate) fn bar(addr: Address, index: u8) -> Option<u64> {
    let offset = 0x10 + index * 4;
    let lo = addr.read32(offset);
    if lo == 0 || lo & 1 == 1 {
        return None;
    }
    let mut base = (lo & !0xF) as u64;
    // bits 2:1 == 10 表示 64 位 BAR
    if (lo >> 1) & 3 == 2 {
        base |= (addr.read32(offset + 4) as u64) << 32;
    }
    if base == 0 { None } else { Some(base) }
}
