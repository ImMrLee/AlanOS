#![allow(dead_code)]

use core::ffi::c_void;

pub type EfiStatus = usize;
pub type EfiHandle = *mut c_void;
pub const EFI_SUCCESS: EfiStatus = 0;

pub const EFI_LOADER_DATA: u32 = 2;

#[repr(C)]
pub struct EfiTableHeader {
    pub signature: u64,
    pub revision: u32,
    pub header_size: u32,
    pub crc32: u32,
    pub reserved: u32,
}

#[repr(C)]
pub struct EfiGuid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// EFI_GRAPHICS_OUTPUT_PROTOCOL 的 GUID
pub const GOP_GUID: EfiGuid = EfiGuid {
    data1: 0x9042_a9de,
    data2: 0x23dc,
    data3: 0x4a38,
    data4: [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a],
};

pub type EfiGetMemoryMap = unsafe extern "efiapi" fn(
    *mut usize,
    *mut EfiMemoryDescriptor,
    *mut usize,
    *mut usize,
    *mut u32,
) -> EfiStatus;
pub type EfiAllocatePool = unsafe extern "efiapi" fn(u32, usize, *mut *mut c_void) -> EfiStatus;
pub type EfiStall = unsafe extern "efiapi" fn(usize) -> EfiStatus;
pub type EfiSetWatchdogTimer = unsafe extern "efiapi" fn(usize, u64, usize, *mut u16) -> EfiStatus;
pub type EfiLocateProtocol =
    unsafe extern "efiapi" fn(*const EfiGuid, *mut c_void, *mut *mut c_void) -> EfiStatus;
pub type EfiAllocatePages = unsafe extern "efiapi" fn(u32, u32, usize, *mut u64) -> EfiStatus;
pub type EfiExitBootServices = unsafe extern "efiapi" fn(EfiHandle, usize) -> EfiStatus;

#[repr(C)]
pub struct EfiSystemTable {
    pub hdr: EfiTableHeader,
    pub firmware_vendor: *mut u16,
    pub firmware_revision: u32,
    pub console_in_handle: EfiHandle,
    pub con_in: *mut c_void,
    pub console_out_handle: EfiHandle,
    pub con_out: *mut EfiSimpleTextOutputProtocol,
    pub standard_error_handle: EfiHandle,
    pub std_err: *mut EfiSimpleTextOutputProtocol,
    pub runtime_services: *mut c_void,
    pub boot_services: *mut EfiBootServices,
    pub number_of_table_entries: usize,
    pub configuration_table: *mut c_void,
}

#[repr(C)]
pub struct EfiSimpleTextOutputProtocol {
    pub reset: unsafe extern "efiapi" fn(*mut Self, bool) -> EfiStatus,
    pub output_string: unsafe extern "efiapi" fn(*mut Self, *const u16) -> EfiStatus,
    pub test_string: unsafe extern "efiapi" fn(*mut Self, *const u16) -> EfiStatus,
    pub query_mode:
        unsafe extern "efiapi" fn(*mut Self, usize, *mut usize, *mut usize) -> EfiStatus,
    pub set_mode: unsafe extern "efiapi" fn(*mut Self, usize) -> EfiStatus,
    pub set_attribute: unsafe extern "efiapi" fn(*mut Self, usize) -> EfiStatus,
    pub clear_screen: unsafe extern "efiapi" fn(*mut Self) -> EfiStatus,
    pub set_cursor_position: unsafe extern "efiapi" fn(*mut Self, usize, usize) -> EfiStatus,
    pub enable_cursor: unsafe extern "efiapi" fn(*mut Self, bool) -> EfiStatus,
    pub mode: *mut EfiSimpleTextOutputMode,
}

#[repr(C)]
pub struct EfiSimpleTextOutputMode {
    pub max_mode: i32,
    pub mode: i32,
    pub attribute: i32,
    pub cursor_column: i32,
    pub cursor_row: i32,
    pub cursor_visible: u8,
}

#[repr(C)]
pub struct EfiMemoryDescriptor {
    pub type_: u32,
    pub pad: u32,
    pub physical_start: u64,
    pub virtual_start: u64,
    pub number_of_pages: u64,
    pub attribute: u64,
}

/// 只声明到 LocateProtocol 为止，后面的字段用不上；
/// 函数在结构体里的顺序与 UEFI 规范严格一致，不能调换。
#[repr(C)]
pub struct EfiBootServices {
    pub hdr: EfiTableHeader,
    pub raise_tpl: usize,
    pub restore_tpl: usize,
    pub allocate_pages: EfiAllocatePages,
    pub free_pages: usize,
    pub get_memory_map: EfiGetMemoryMap,
    pub allocate_pool: EfiAllocatePool,
    pub free_pool: usize,
    pub create_event: usize,
    pub set_timer: usize,
    pub wait_for_event: usize,
    pub signal_event: usize,
    pub close_event: usize,
    pub check_event: usize,
    pub install_protocol_interface: usize,
    pub reinstall_protocol_interface: usize,
    pub uninstall_protocol_interface: usize,
    pub handle_protocol: usize,
    pub reserved: usize,
    pub register_protocol_notify: usize,
    pub locate_handle: usize,
    pub locate_device_path: usize,
    pub install_configuration_table: usize,
    pub load_image: usize,
    pub start_image: usize,
    pub exit: usize,
    pub unload_image: usize,
    pub exit_boot_services: EfiExitBootServices,
    pub get_next_monotonic_count: usize,
    pub stall: EfiStall,
    pub set_watchdog_timer: EfiSetWatchdogTimer,
    pub connect_controller: usize,
    pub disconnect_controller: usize,
    pub open_protocol: usize,
    pub close_protocol: usize,
    pub open_protocol_information: usize,
    pub protocols_per_handle: usize,
    pub locate_handle_buffer: usize,
    pub locate_protocol: EfiLocateProtocol,
}

#[repr(C)]
pub struct EfiGraphicsOutputProtocol {
    pub query_mode: usize,
    pub set_mode: usize,
    pub blt: usize,
    pub mode: *mut EfiGraphicsOutputProtocolMode,
}

#[repr(C)]
pub struct EfiGraphicsOutputProtocolMode {
    pub max_mode: u32,
    pub mode: u32,
    pub info: *mut EfiGraphicsOutputModeInformation,
    pub size_of_info: usize,
    pub frame_buffer_base: u64,
    pub frame_buffer_size: usize,
}

#[repr(C)]
pub struct EfiGraphicsOutputModeInformation {
    pub version: u32,
    pub horizontal_resolution: u32,
    pub vertical_resolution: u32,
    pub pixel_format: u32,
    pub pixel_information: [u32; 4],
    pub pixels_per_scan_line: u32,
}

/// 向固件控制台打印一行（UEFI 用 UTF-16，换行必须是 \r\n）
pub fn print(st: *mut EfiSystemTable, s: &str) {
    let mut buf = [0u16; 256];
    let mut n = 0usize;
    for c in s.encode_utf16() {
        if n + 1 >= buf.len() {
            break;
        }
        buf[n] = c;
        n += 1;
    }
    buf[n] = 0;

    unsafe {
        let con_out = (*st).con_out;
        ((*con_out).output_string)(con_out, buf.as_ptr());
    }
}
