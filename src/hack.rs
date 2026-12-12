#![allow(dead_code, non_snake_case)]

use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsString;
use std::ffi::c_void;
use std::fs::{File, OpenOptions, create_dir_all, remove_file};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{CloseHandle, LPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW,
    HBITMAP, HDC, HGDIOBJ, ReleaseDC,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Diagnostics::ToolHelp::Process32NextW;
use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, EnumWindows, GetIconInfo, GetSystemMetrics, GetWindowThreadProcessId, ICONINFO,
    IsWindowVisible, SM_CXSCREEN, SM_CYSCREEN,
};
use windows::Win32::{
    Foundation::{HANDLE, HWND},
    System::{
        Diagnostics::{
            Debug::{ReadProcessMemory, WriteProcessMemory},
            ToolHelp::{
                CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW,
                PROCESSENTRY32W, Process32FirstW, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32,
                TH32CS_SNAPPROCESS,
            },
        },
        Memory::{
            MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
            PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
            PAGE_WRITECOPY, VirtualQueryEx,
        },
        Threading::{
            OpenProcess, PROCESS_ALL_ACCESS, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ,
            PROCESS_VM_WRITE, QueryFullProcessImageNameW,
        },
    },
    UI::WindowsAndMessaging::{GetWindowInfo, WINDOWINFO},
};
use windows::core::{BOOL, PCWSTR, PWSTR};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub icon: Option<ProcessIcon>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn get_window_info(window_handle: Option<HWND>) -> Option<WINDOWINFO> {
    let mut window_info = WINDOWINFO {
        cbSize: std::mem::size_of::<WINDOWINFO>() as u32, // 重要: 初始化 cbSize
        ..Default::default()
    };

    if unsafe { GetWindowInfo(window_handle?, &mut window_info) }.is_ok() {
        Some(window_info) // 成功返回结构体
    } else {
        None // 失败返回 None
    }
}

pub fn get_screen_size() -> Option<(u32, u32)> {
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    (width > 0 && height > 0).then_some((width as u32, height as u32))
}

/// 通过进程名来查找进程pid
pub fn find_pid_by_name(name: &str) -> Option<u32> {
    enumerate_processes(false)
        .into_iter()
        .find(|process| process.name.eq_ignore_ascii_case(name))
        .map(|process| process.pid)
}

pub fn list_processes() -> Vec<ProcessInfo> {
    enumerate_processes(true)
}

fn enumerate_processes(include_icons: bool) -> Vec<ProcessInfo> {
    let mut processes = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return processes;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let exe = OsString::from_wide(
                    &entry.szExeFile[..entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)],
                )
                .to_string_lossy()
                .to_string();

                processes.push(ProcessInfo {
                    pid: entry.th32ProcessID,
                    name: exe,
                    icon: include_icons
                        .then(|| process_icon(entry.th32ProcessID))
                        .flatten(),
                });

                if !Process32NextW(snapshot, &mut entry).is_ok() {
                    break;
                }
            }
        }

        let _ = CloseHandle(snapshot);
    }
    processes.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.pid.cmp(&right.pid))
    });
    processes
}

fn process_icon(pid: u32) -> Option<ProcessIcon> {
    let path = process_image_path(pid)?;
    let key = OsString::from_wide(
        &path[..path
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(path.len())],
    )
    .to_string_lossy()
    .to_string();
    static CACHE: OnceLock<Mutex<HashMap<String, Option<ProcessIcon>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(cache) = cache.lock()
        && let Some(icon) = cache.get(&key)
    {
        return icon.clone();
    }
    let icon = icon_for_path(&path);
    if let Ok(mut cache) = cache.lock() {
        cache.insert(key, icon.clone());
    }
    icon
}

fn process_image_path(pid: u32) -> Option<Vec<u16>> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .or_else(|_| OpenProcess(PROCESS_QUERY_INFORMATION, false, pid))
            .ok()?;
        let mut buffer = vec![0u16; 32_768];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        buffer.truncate(size as usize);
        buffer.push(0);
        Some(buffer)
    }
}

fn icon_for_path(path: &[u16]) -> Option<ProcessIcon> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let result = SHGetFileInfoW(
            PCWSTR(path.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if result == 0 || info.hIcon.0.is_null() {
            return None;
        }
        let icon = icon_to_rgba(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        icon
    }
}

unsafe fn icon_to_rgba(
    icon: windows::Win32::UI::WindowsAndMessaging::HICON,
) -> Option<ProcessIcon> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let result = (|| {
            let color_handle = (!info.hbmColor.0.is_null()).then_some(info.hbmColor);
            let mask_handle = (!info.hbmMask.0.is_null()).then_some(info.hbmMask);
            let size_handle = color_handle.or(mask_handle)?;
            let mut bitmap = BITMAP::default();
            if GetObjectW(
                HGDIOBJ(size_handle.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bitmap as *mut _ as *mut c_void),
            ) == 0
            {
                return None;
            }
            let width = u32::try_from(bitmap.bmWidth).ok()?;
            let height = u32::try_from(bitmap.bmHeight).ok()?;
            if width == 0 || height == 0 {
                return None;
            }
            let dc = GetDC(None);
            if dc.0.is_null() {
                return None;
            }
            let color = color_handle
                .and_then(|bitmap| bitmap_pixels(dc, bitmap, width, height))
                .unwrap_or_else(|| vec![0; width as usize * height as usize * 4]);
            let mask = mask_handle
                .and_then(|bitmap| bitmap_pixels(dc, bitmap, width, height))
                .unwrap_or_default();
            let _ = ReleaseDC(None, dc);

            let mut rgba = vec![0u8; color.len()];
            for (index, destination) in rgba.chunks_exact_mut(4).enumerate() {
                let source = index * 4;
                let mask_opaque = mask.get(source).is_none_or(|mask_value| *mask_value < 128);
                let alpha = if color[source + 3] != 0 {
                    color[source + 3]
                } else if mask_opaque {
                    255
                } else {
                    0
                };
                destination.copy_from_slice(&[
                    color[source + 2],
                    color[source + 1],
                    color[source],
                    alpha,
                ]);
            }
            Some(ProcessIcon {
                width,
                height,
                rgba,
            })
        })();
        if !info.hbmColor.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
        }
        if !info.hbmMask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
        }
        result
    }
}

unsafe fn bitmap_pixels(dc: HDC, bitmap: HBITMAP, width: u32, height: u32) -> Option<Vec<u8>> {
    unsafe {
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of_val(&info.bmiHeader) as u32;
        info.bmiHeader.biWidth = width as i32;
        info.bmiHeader.biHeight = -(height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height,
            Some(pixels.as_mut_ptr() as *mut c_void),
            &mut info,
            DIB_RGB_COLORS,
        );
        (rows == height as i32).then_some(pixels)
    }
}

// /// 通过进程名获取PID 这个太慢了不建议使用
// pub fn find_pid_by_name(process_name: &str) -> Option<u32> {
//     let mut system = System::new_all();
//     system.refresh_all();
//
//     for (pid, process) in system.processes() {
//         if process.name().to_ascii_lowercase().to_str()? == process_name.to_lowercase() {
//             return Some(pid.as_u32());
//         }
//     }
//     None
// }

/// 通过进程pid获取进程句柄
pub fn get_process_handle(pid: u32) -> Option<usize> {
    unsafe {
        let specific_access =
            PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION;

        OpenProcess(PROCESS_ALL_ACCESS, false, pid)
            .or_else(|_| OpenProcess(specific_access, false, pid))
            .ok()
            .map(|handle| handle.0 as usize)
    }
}

/// 通过进程pid查找主窗口句柄
pub fn find_winhwnd_by_pid(pid: u32) -> Option<HWND> {
    find_all_hwnds_by_pid(pid).into_iter().next()
}

struct EnumContext {
    target_pid: u32,
    result: Vec<HWND>,
}

/// 通过进程pid查找全部窗口
pub fn find_all_hwnds_by_pid(pid: u32) -> Vec<HWND> {
    let mut ctx = EnumContext {
        target_pid: pid,
        result: Vec::new(),
    };

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumContext) };

        let mut window_pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut window_pid));
        }

        if window_pid == ctx.target_pid && unsafe { IsWindowVisible(hwnd) }.as_bool()
        // && GetWindow(hwnd, GW_OWNER).0 == 0
        {
            ctx.result.push(hwnd);
        }

        BOOL(1)
    }

    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
    }

    ctx.result
}

#[derive(Clone, Debug)]
pub struct ModuleInfo {
    pub name: String,
    pub base: usize,
    pub size: usize,
}

fn enumerate_modules(pid: u32) -> Vec<ModuleInfo> {
    let mut modules = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid)
        else {
            return modules;
        };
        let mut entry = MODULEENTRY32W {
            dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        if Module32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let name = OsString::from_wide(
                    &entry.szModule[..entry.szModule.iter().position(|&c| c == 0).unwrap_or(0)],
                )
                .to_string_lossy()
                .to_string();
                modules.push(ModuleInfo {
                    name,
                    base: entry.modBaseAddr as usize,
                    size: entry.modBaseSize as usize,
                });
                if !Module32NextW(snapshot, &mut entry).is_ok() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    modules
}

pub fn get_module_info(pid: u32, module_name: &str) -> Option<ModuleInfo> {
    enumerate_modules(pid)
        .into_iter()
        .find(|module| module.name.eq_ignore_ascii_case(module_name))
}

/// 获取指定进程中的模块基地址。
pub fn get_module_base_address(pid: u32, module_name: &str) -> Option<usize> {
    get_module_info(pid, module_name).map(|module| module.base)
}

#[derive(Serialize)]
struct MemoryReadResult {
    address: usize,
    bytes: Vec<u8>, // 转为字符串
    value: Vec<String>,
}

pub fn read_memory(process_handle: HANDLE, address: usize, size: Option<usize>) -> Option<String> {
    unsafe {
        // 默认读取 4 字节
        let size = size.unwrap_or(4);

        // 创建一个大小为 size 的 buffer，动态分配内存
        let mut buffer: Vec<u8> = vec![0; size];

        let mut bytes_read = 0;
        let result = ReadProcessMemory(
            process_handle,
            address as *const _,
            buffer.as_mut_ptr() as *mut _,
            size,
            Some(&mut bytes_read),
        );

        if result.is_ok() && bytes_read == size {
            // 如果读取了预期的字节数，返回字节数据
            let data = MemoryReadResult {
                address,
                bytes: buffer, // 直接存储字节数据
                value: [].to_vec(),
            };

            // 将结果序列化为 JSON 字符串
            Some(serde_json::to_string(&data).unwrap())
        } else {
            None
        }
    }
}

fn resolve_memory_chain_address(
    process_handle: HANDLE,
    base_address: usize,
    offsets: &[usize],
) -> Result<usize, String> {
    if offsets.is_empty() {
        return Ok(base_address);
    }

    let mut address = base_address;

    for (index, &offset) in offsets[..offsets.len() - 1].iter().enumerate() {
        let pointer_address = address
            .checked_add(offset)
            .ok_or_else(|| format!("第 {index} 层偏移地址溢出"))?;
        let mut pointer = 0usize;
        let mut bytes_read = 0usize;

        unsafe {
            ReadProcessMemory(
                process_handle,
                pointer_address as *const _,
                &mut pointer as *mut _ as *mut _,
                std::mem::size_of::<usize>(),
                Some(&mut bytes_read),
            )
            .map_err(|error| format!("读取第 {index} 层指针失败: {error}"))?;
        }

        if bytes_read != std::mem::size_of::<usize>() {
            return Err(format!(
                "读取第 {index} 层指针不完整: {bytes_read}/{}",
                std::mem::size_of::<usize>()
            ));
        }

        if pointer == 0 {
            return Err(format!("第 {index} 层指针为空"));
        }

        address = pointer;
    }

    address
        .checked_add(*offsets.last().unwrap())
        .ok_or_else(|| "最终偏移地址溢出".to_string())
}

// 读取内存+多层偏移
pub fn read_memory_chain(
    process_handle: HANDLE,
    base_address: usize,
    offsets: &[usize],
    size: Option<usize>,
) -> Option<String> {
    let (address, bytes) =
        read_memory_chain_bytes(process_handle, base_address, offsets, size).ok()?;
    let data = MemoryReadResult {
        address,
        bytes,
        value: Vec::new(),
    };
    serde_json::to_string(&data).ok()
}

pub fn read_memory_chain_bytes(
    process_handle: HANDLE,
    base_address: usize,
    offsets: &[usize],
    size: Option<usize>,
) -> Result<(usize, Vec<u8>), String> {
    if offsets.is_empty() {
        return Err("偏移链不能为空".to_string());
    }

    let size = size.unwrap_or(4);
    if size == 0 {
        return Err("读取长度不能为 0".to_string());
    }
    let final_address = resolve_memory_chain_address(process_handle, base_address, offsets)?;
    let mut buffer = vec![0u8; size];
    let mut bytes_read = 0usize;

    unsafe {
        ReadProcessMemory(
            process_handle,
            final_address as *const _,
            buffer.as_mut_ptr() as *mut _,
            size,
            Some(&mut bytes_read),
        )
        .map_err(|error| format!("ReadProcessMemory 失败: {error}"))?;
    }

    if bytes_read != size {
        return Err(format!("读取不完整: {bytes_read}/{size} 字节"));
    }

    Ok((final_address, buffer))
}

#[derive(Clone, Debug)]
pub struct MatrixCandidate {
    pub module: String,
    pub module_offset: usize,
    pub absolute_base: usize,
    pub offsets: Vec<usize>,
    pub matrix_address: usize,
    pub layout: MatrixLayout,
    pub layout_mask: u8,
    pub score: f32,
    pub camera_error: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatrixLayout {
    Horizontal,
    Vertical,
}

impl MatrixLayout {
    pub const ALL: u8 = 0b11;

    fn bit(self) -> u8 {
        match self {
            Self::Horizontal => 0b01,
            Self::Vertical => 0b10,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenQuadrant {
    LeftTop,
    RightTop,
    RightBottom,
    LeftBottom,
}

#[derive(Clone, Debug)]
pub struct TargetCoordinateCandidate {
    pub address: usize,
    pub coordinate: [f32; 3],
    pub distance: f32,
}

#[derive(Clone, Debug)]
pub enum TargetCoordinateRegion {
    Radius { center: [f32; 2], radius: f32 },
    Polygon { points: Vec<[f32; 2]> },
}

const MATRIX_BYTES: usize = std::mem::size_of::<f32>() * 16;
pub const MATRIX_LOOKUP_CANCELLED: &str = "矩阵查找已停止";
const MATRIX_SCAN_CHUNK: usize = 64 * 1024;
const MATRIX_SCAN_OVERLAP: usize = MATRIX_BYTES - 4;
const MATRIX_SCAN_LIMIT: usize = 256 * 1024 * 1024;
const UNKNOWN_FLOAT_SCAN_CHUNK: usize = 1024 * 1024;
static UNKNOWN_FLOAT_SCAN_FILE_ID: AtomicU64 = AtomicU64::new(1);

struct UnknownFloatRegion {
    base: usize,
    length: usize,
    snapshot_offset: u64,
    active: Option<Vec<u64>>,
}

pub struct UnknownFloatScan {
    pid: u32,
    handle: HANDLE,
    regions: Vec<UnknownFloatRegion>,
    candidate_count: usize,
    snapshot: Option<File>,
    snapshot_path: PathBuf,
    cancel: std::sync::Arc<AtomicBool>,
}

impl Drop for UnknownFloatScan {
    fn drop(&mut self) {
        self.snapshot.take();
        let _ = remove_file(&self.snapshot_path);
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

fn read_process_bytes(handle: HANDLE, address: usize, size: usize) -> Result<Vec<u8>, String> {
    if size == 0 {
        return Err("读取长度不能为 0".to_string());
    }
    let mut buffer = vec![0u8; size];
    let mut bytes_read = 0usize;
    unsafe {
        ReadProcessMemory(
            handle,
            address as *const _,
            buffer.as_mut_ptr() as *mut _,
            size,
            Some(&mut bytes_read),
        )
        .map_err(|error| format!("ReadProcessMemory 失败: {error}"))?;
    }
    if bytes_read != size {
        return Err(format!("读取不完整: {bytes_read}/{size} 字节"));
    }
    Ok(buffer)
}

fn create_unknown_float_snapshot(pid: u32) -> Result<(File, PathBuf), String> {
    let directory = PathBuf::from(r"D:\.Temp\HackStudio");
    create_dir_all(&directory).map_err(|error| format!("创建矩阵扫描临时目录失败：{error}"))?;
    for _ in 0..100 {
        let id = UNKNOWN_FLOAT_SCAN_FILE_ID.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!("matrix-unknown-{pid}-{id}.bin"));
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("创建矩阵扫描快照失败：{error}")),
        }
    }
    Err("无法分配矩阵扫描快照文件".to_owned())
}

fn full_float_mask(float_count: usize) -> Vec<u64> {
    let mut mask = vec![u64::MAX; float_count.div_ceil(64)];
    let remaining = float_count % 64;
    if remaining != 0 {
        if let Some(last) = mask.last_mut() {
            *last = (1u64 << remaining) - 1;
        }
    }
    mask
}

fn float_mask_contains(mask: &[u64], index: usize) -> bool {
    mask.get(index / 64)
        .is_some_and(|word| word & (1u64 << (index % 64)) != 0)
}

fn float_mask_set(mask: &mut [u64], index: usize) {
    if let Some(word) = mask.get_mut(index / 64) {
        *word |= 1u64 << (index % 64);
    }
}

fn float_mask_clear_range(mask: &mut [u64], start: usize, count: usize) {
    for index in start..start.saturating_add(count) {
        if let Some(word) = mask.get_mut(index / 64) {
            *word &= !(1u64 << (index % 64));
        }
    }
}

fn float_mask_range_has_values(mask: &[u64], start: usize, count: usize) -> bool {
    if count == 0 {
        return false;
    }
    let end = start.saturating_add(count);
    let first_word = start / 64;
    let last_word = end.saturating_sub(1) / 64;
    (first_word..=last_word).any(|index| mask.get(index).is_some_and(|word| *word != 0))
}

fn float_mask_count(mask: &[u64]) -> usize {
    mask.iter().map(|word| word.count_ones() as usize).sum()
}

fn point_in_polygon(point: [f32; 2], polygon: &[[f32; 2]]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = polygon[polygon.len() - 1];
    for &current in polygon {
        let crosses_y = (current[1] > point[1]) != (previous[1] > point[1]);
        if crosses_y {
            let intersection_x = (previous[0] - current[0]) * (point[1] - current[1])
                / (previous[1] - current[1])
                + current[0];
            if point[0] < intersection_x {
                inside = !inside;
            }
        }
        previous = current;
    }
    inside
}

impl UnknownFloatScan {
    pub fn scan(
        pid: u32,
        cancel: std::sync::Arc<AtomicBool>,
        mut report_count: impl FnMut(usize),
    ) -> Result<Self, String> {
        if cancel.load(Ordering::Acquire) {
            return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
        }
        let handle =
            HANDLE(get_process_handle(pid).ok_or_else(|| format!("无法打开进程 {pid}"))? as *mut _);
        let (mut snapshot, snapshot_path) = match create_unknown_float_snapshot(pid) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(error);
            }
        };

        let result = (|| {
            let mut regions = Vec::new();
            let mut candidate_count = 0usize;
            let mut snapshot_offset = 0u64;
            let mut scanned_bytes = 0usize;
            let mut next_report = 64 * 1024 * 1024;
            let mut cursor = 0x10000usize;

            loop {
                if cancel.load(Ordering::Acquire) {
                    return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
                }
                let mut info = MEMORY_BASIC_INFORMATION::default();
                let queried = unsafe {
                    VirtualQueryEx(
                        handle,
                        Some(cursor as *const _),
                        &mut info,
                        std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                    )
                };
                if queried == 0 {
                    break;
                }

                let region_base = info.BaseAddress as usize;
                let region_end = region_base.saturating_add(info.RegionSize);
                if info.State == MEM_COMMIT && readable_protection(info.Protect.0) {
                    let mut address = cursor.max(region_base);
                    let misalignment = address % 4;
                    if misalignment != 0 {
                        address = address.saturating_add(4 - misalignment);
                    }
                    while address.saturating_add(4) <= region_end {
                        if cancel.load(Ordering::Acquire) {
                            return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
                        }
                        let available = region_end.saturating_sub(address);
                        let length = available.min(UNKNOWN_FLOAT_SCAN_CHUNK) & !3;
                        if length < 4 {
                            break;
                        }
                        if let Ok(bytes) = read_process_bytes(handle, address, length) {
                            regions
                                .try_reserve(1)
                                .map_err(|error| format!("未知初始值扫描占用过多内存：{error}"))?;
                            snapshot
                                .write_all(&bytes)
                                .map_err(|error| format!("保存浮点地址快照失败：{error}"))?;
                            regions.push(UnknownFloatRegion {
                                base: address,
                                length,
                                snapshot_offset,
                                active: None,
                            });
                            snapshot_offset = snapshot_offset
                                .checked_add(length as u64)
                                .ok_or_else(|| "浮点地址快照过大".to_owned())?;
                            candidate_count = candidate_count.saturating_add(length / 4);
                        }
                        address = address.saturating_add(length);
                        scanned_bytes = scanned_bytes.saturating_add(length);
                        if scanned_bytes >= next_report {
                            report_count(candidate_count);
                            next_report = scanned_bytes.saturating_add(64 * 1024 * 1024);
                        }
                    }
                }
                if region_end <= cursor {
                    break;
                }
                cursor = region_end;
            }

            snapshot
                .flush()
                .map_err(|error| format!("写入浮点地址快照失败：{error}"))?;
            if candidate_count == 0 {
                return Err("进程中没有可扫描的浮点地址".to_owned());
            }
            report_count(candidate_count);
            Ok((regions, candidate_count))
        })();

        match result {
            Ok((regions, candidate_count)) => Ok(Self {
                pid,
                handle,
                regions,
                candidate_count,
                snapshot: Some(snapshot),
                snapshot_path,
                cancel,
            }),
            Err(error) => {
                drop(snapshot);
                let _ = remove_file(snapshot_path);
                unsafe {
                    let _ = CloseHandle(handle);
                }
                Err(error)
            }
        }
    }

    pub fn candidate_count(&self) -> usize {
        self.candidate_count
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    pub fn search_target_coordinates(
        &mut self,
        region: &TargetCoordinateRegion,
    ) -> Result<Vec<TargetCoordinateCandidate>, String> {
        const TARGET_CANDIDATE_LIMIT: usize = 20_000;
        if self.is_cancelled() {
            return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
        }
        let centroid = match region {
            TargetCoordinateRegion::Radius { center, .. } => *center,
            TargetCoordinateRegion::Polygon { points } if points.len() >= 3 => {
                let count = points.len() as f32;
                [
                    points.iter().map(|point| point[0]).sum::<f32>() / count,
                    points.iter().map(|point| point[1]).sum::<f32>() / count,
                ]
            }
            TargetCoordinateRegion::Polygon { .. } => {
                return Err("轨迹围圈至少需要 3 个点".to_owned());
            }
        };

        let handle = self.handle;
        let mut candidates = Vec::new();
        for region_data in &self.regions {
            if self.cancel.load(Ordering::Acquire) {
                return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
            }
            for chunk_start in (0..region_data.length).step_by(UNKNOWN_FLOAT_SCAN_CHUNK) {
                if self.cancel.load(Ordering::Acquire) {
                    return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
                }
                let prefix_len = (region_data.length - chunk_start).min(UNKNOWN_FLOAT_SCAN_CHUNK);
                let read_len = (prefix_len + 8).min(region_data.length - chunk_start);
                let Ok(bytes) =
                    read_process_bytes(handle, region_data.base + chunk_start, read_len)
                else {
                    continue;
                };
                for offset in (0..prefix_len).step_by(4) {
                    if offset + 12 > bytes.len() {
                        break;
                    }
                    let float_index = (chunk_start + offset) / 4;
                    if region_data
                        .active
                        .as_ref()
                        .is_some_and(|mask| !float_mask_contains(mask, float_index))
                    {
                        continue;
                    }
                    let coordinate = [
                        f32::from_le_bytes([
                            bytes[offset],
                            bytes[offset + 1],
                            bytes[offset + 2],
                            bytes[offset + 3],
                        ]),
                        f32::from_le_bytes([
                            bytes[offset + 4],
                            bytes[offset + 5],
                            bytes[offset + 6],
                            bytes[offset + 7],
                        ]),
                        f32::from_le_bytes([
                            bytes[offset + 8],
                            bytes[offset + 9],
                            bytes[offset + 10],
                            bytes[offset + 11],
                        ]),
                    ];
                    if coordinate
                        .iter()
                        .any(|value| !value.is_finite() || value.abs() > 100_000_000.0)
                    {
                        continue;
                    }
                    let point = [coordinate[0], coordinate[1]];
                    let matches = match region {
                        TargetCoordinateRegion::Radius { center, radius } => {
                            (point[0] - center[0]).hypot(point[1] - center[1]) <= *radius
                        }
                        TargetCoordinateRegion::Polygon { points } => {
                            point_in_polygon(point, points)
                        }
                    };
                    if matches {
                        candidates.push(TargetCoordinateCandidate {
                            address: region_data.base + chunk_start + offset,
                            coordinate,
                            distance: (point[0] - centroid[0]).hypot(point[1] - centroid[1]),
                        });
                        if candidates.len() >= TARGET_CANDIDATE_LIMIT {
                            break;
                        }
                    }
                }
                if candidates.len() >= TARGET_CANDIDATE_LIMIT {
                    break;
                }
            }
            if candidates.len() >= TARGET_CANDIDATE_LIMIT {
                break;
            }
        }
        candidates.sort_by(|left, right| left.distance.total_cmp(&right.distance));
        candidates.dedup_by_key(|candidate| candidate.address);
        if candidates.is_empty() {
            return Err("没有找到位于指定区域内的坐标地址".to_owned());
        }
        Ok(candidates)
    }

    pub fn snapshot_current_values(&mut self) -> Result<usize, String> {
        self.refresh_active_snapshot()?;
        Ok(self.candidate_count)
    }

    fn refresh_active_snapshot(&mut self) -> Result<(), String> {
        let handle = self.handle;
        let snapshot = self
            .snapshot
            .as_mut()
            .ok_or_else(|| "浮点地址快照已关闭".to_owned())?;
        let mut active_count = 0usize;

        for region in &mut self.regions {
            let float_count = region.length / 4;
            let mut active = region
                .active
                .take()
                .unwrap_or_else(|| full_float_mask(float_count));
            for chunk_start in (0..region.length).step_by(UNKNOWN_FLOAT_SCAN_CHUNK) {
                let length = (region.length - chunk_start).min(UNKNOWN_FLOAT_SCAN_CHUNK) & !3;
                let first_float = chunk_start / 4;
                let float_count = length / 4;
                if !float_mask_range_has_values(&active, first_float, float_count) {
                    continue;
                }
                let Ok(bytes) = read_process_bytes(handle, region.base + chunk_start, length)
                else {
                    float_mask_clear_range(&mut active, first_float, float_count);
                    continue;
                };
                let offset = region.snapshot_offset + chunk_start as u64;
                snapshot
                    .seek(SeekFrom::Start(offset))
                    .and_then(|_| snapshot.write_all(&bytes))
                    .map_err(|error| format!("更新浮点地址快照失败：{error}"))?;
            }
            active_count = active_count.saturating_add(float_mask_count(&active));
            region.active = Some(active);
        }

        self.candidate_count = active_count;
        if active_count == 0 {
            return Err("没有可继续筛选的浮点地址".to_owned());
        }
        Ok(())
    }

    fn filter_values(&mut self, sample_ms: u64, retain_changed: bool) -> Result<usize, String> {
        if self.is_cancelled() {
            return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
        }
        if self.candidate_count == 0 {
            return Err("没有候选浮点地址".to_owned());
        }
        std::thread::sleep(std::time::Duration::from_millis(sample_ms));
        if self.is_cancelled() {
            return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
        }

        let handle = self.handle;
        let snapshot = self
            .snapshot
            .as_mut()
            .ok_or_else(|| "浮点地址快照已关闭".to_owned())?;
        let mut active_count = 0usize;

        for region in &mut self.regions {
            if self.cancel.load(Ordering::Acquire) {
                return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
            }
            let float_count = region.length / 4;
            let active = region
                .active
                .take()
                .unwrap_or_else(|| full_float_mask(float_count));
            let mut next_active = vec![0u64; active.len()];
            for chunk_start in (0..region.length).step_by(UNKNOWN_FLOAT_SCAN_CHUNK) {
                if self.cancel.load(Ordering::Acquire) {
                    return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
                }
                let length = (region.length - chunk_start).min(UNKNOWN_FLOAT_SCAN_CHUNK) & !3;
                let first_float = chunk_start / 4;
                let chunk_float_count = length / 4;
                if !float_mask_range_has_values(&active, first_float, chunk_float_count) {
                    continue;
                }

                let mut before = vec![0u8; length];
                let offset = region.snapshot_offset + chunk_start as u64;
                snapshot
                    .seek(SeekFrom::Start(offset))
                    .and_then(|_| snapshot.read_exact(&mut before))
                    .map_err(|error| format!("读取浮点地址快照失败：{error}"))?;
                let Ok(current) = read_process_bytes(handle, region.base + chunk_start, length)
                else {
                    continue;
                };
                for index in 0..chunk_float_count {
                    let float_index = first_float + index;
                    if !float_mask_contains(&active, float_index) {
                        continue;
                    }
                    let byte_index = index * 4;
                    let changed =
                        before[byte_index..byte_index + 4] != current[byte_index..byte_index + 4];
                    if changed == retain_changed {
                        float_mask_set(&mut next_active, float_index);
                    }
                }
                snapshot
                    .seek(SeekFrom::Start(offset))
                    .and_then(|_| snapshot.write_all(&current))
                    .map_err(|error| format!("更新浮点地址快照失败：{error}"))?;
            }
            active_count = active_count.saturating_add(float_mask_count(&next_active));
            region.active = Some(next_active);
        }
        snapshot
            .flush()
            .map_err(|error| format!("写入浮点地址快照失败：{error}"))?;
        self.candidate_count = active_count;
        if active_count == 0 {
            return Err(if retain_changed {
                "转动视角后没有浮点地址发生变化".to_owned()
            } else {
                "停止转动后没有保持不变的浮点地址".to_owned()
            });
        }
        Ok(active_count)
    }

    pub fn filter_changed_values(&mut self, sample_ms: u64) -> Result<usize, String> {
        self.filter_values(sample_ms, true)
    }

    pub fn filter_unchanged_values(&mut self, sample_ms: u64) -> Result<usize, String> {
        self.filter_values(sample_ms, false)
    }

    fn read_matrix_snapshot(&mut self, address: usize) -> Option<Vec<u8>> {
        let index = self
            .regions
            .partition_point(|region| region.base <= address)
            .checked_sub(1)?;
        let region = self.regions.get(index)?;
        let relative = address.checked_sub(region.base)?;
        if relative.checked_add(MATRIX_BYTES)? <= region.length {
            let file_offset = region.snapshot_offset.checked_add(relative as u64)?;
            let mut bytes = vec![0u8; MATRIX_BYTES];
            let snapshot = self.snapshot.as_mut()?;
            snapshot.seek(SeekFrom::Start(file_offset)).ok()?;
            snapshot.read_exact(&mut bytes).ok()?;
            Some(bytes)
        } else {
            read_process_bytes(self.handle, address, MATRIX_BYTES).ok()
        }
    }

    pub fn matrix_candidates(
        &mut self,
        player_position: [f32; 3],
    ) -> Result<Vec<MatrixCandidate>, String> {
        if self.is_cancelled() {
            return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
        }
        if self.candidate_count == 0 {
            return Err("没有候选浮点地址".to_owned());
        }
        let mut base_ranges = Vec::<(usize, usize)>::new();
        for region in &self.regions {
            if self.cancel.load(Ordering::Acquire) {
                return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
            }
            let float_count = region.length / 4;
            for index in 0..float_count {
                if index % 262_144 == 0 && self.cancel.load(Ordering::Acquire) {
                    return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
                }
                let active = region
                    .active
                    .as_ref()
                    .is_none_or(|mask| float_mask_contains(mask, index));
                if active {
                    let address = region.base + index * 4;
                    let start = address.saturating_sub(MATRIX_BYTES - 4);
                    if let Some((_, end)) = base_ranges.last_mut()
                        && start <= end.saturating_add(4)
                    {
                        *end = (*end).max(address);
                    } else {
                        base_ranges.push((start, address));
                    }
                }
            }
        }

        let modules = enumerate_modules(self.pid);
        let mut candidates = Vec::new();
        for (start, end) in base_ranges {
            if self.cancel.load(Ordering::Acquire) {
                return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
            }
            let mut address = start;
            let mut candidate_index = 0usize;
            while address <= end {
                if candidate_index % 256 == 0 && self.cancel.load(Ordering::Acquire) {
                    return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
                }
                if let Some(bytes) = self.read_matrix_snapshot(address)
                    && let Some(matrix) = matrix_values(&bytes)
                    && let Some((layout, score)) = preferred_matrix_layout(&matrix)
                {
                    let camera_error = matrix_camera_error(&matrix, player_position);
                    let module = modules.iter().find(|module| {
                        address >= module.base
                            && address.saturating_add(MATRIX_BYTES)
                                <= module.base.saturating_add(module.size)
                    });
                    let (module_name, module_base) = module
                        .map(|module| (module.name.clone(), module.base))
                        .unwrap_or_else(|| ("进程内存".to_owned(), address));
                    candidates.push(MatrixCandidate {
                        module: module_name,
                        module_offset: address.saturating_sub(module_base),
                        absolute_base: address,
                        offsets: Vec::new(),
                        matrix_address: address,
                        layout,
                        layout_mask: MatrixLayout::ALL,
                        score,
                        camera_error: camera_error.is_finite().then_some(camera_error),
                    });
                }
                match address.checked_add(4) {
                    Some(next) => address = next,
                    None => break,
                }
                candidate_index = candidate_index.saturating_add(1);
            }
        }
        candidates.sort_by(|left, right| {
            left.camera_error
                .unwrap_or(f32::INFINITY)
                .total_cmp(&right.camera_error.unwrap_or(f32::INFINITY))
                .then_with(|| left.score.total_cmp(&right.score))
        });
        candidates.dedup_by_key(|candidate| candidate.matrix_address);
        if candidates.is_empty() {
            return Err("浮点地址筛选后没有找到符合玩家坐标的 4×4 矩阵".to_owned());
        }
        Ok(candidates)
    }
}

fn matrix_values(bytes: &[u8]) -> Option<[f32; 16]> {
    if bytes.len() < MATRIX_BYTES {
        return None;
    }
    let mut values = [0.0f32; 16];
    for (index, value) in values.iter_mut().enumerate() {
        let start = index * 4;
        *value = f32::from_le_bytes([
            bytes[start],
            bytes[start + 1],
            bytes[start + 2],
            bytes[start + 3],
        ]);
    }
    values
        .iter()
        .all(|value| value.is_finite())
        .then_some(values)
}

fn vector_length(value: [f32; 3]) -> f32 {
    value[0].hypot(value[1]).hypot(value[2])
}

fn dot3(left: [f32; 3], right: [f32; 3]) -> f32 {
    left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
}

fn orthonormal_score(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    (vector_length(a) - 1.0).abs()
        + (vector_length(b) - 1.0).abs()
        + (vector_length(c) - 1.0).abs()
        + dot3(a, b).abs()
        + dot3(a, c).abs()
        + dot3(b, c).abs()
}

fn matrix_layout_scores(matrix: &[f32; 16]) -> Option<(f32, f32)> {
    if matrix
        .iter()
        .any(|value| !value.is_finite() || value.abs() > 10_000_000.0)
    {
        return None;
    }
    let vertical_score = orthonormal_score(
        [matrix[0], matrix[1], matrix[2]],
        [matrix[4], matrix[5], matrix[6]],
        [matrix[8], matrix[9], matrix[10]],
    ) + vector_length([matrix[12], matrix[13], matrix[14]])
        + (matrix[15] - 1.0).abs();
    let horizontal_score = orthonormal_score(
        [matrix[0], matrix[4], matrix[8]],
        [matrix[1], matrix[5], matrix[9]],
        [matrix[2], matrix[6], matrix[10]],
    ) + vector_length([matrix[3], matrix[7], matrix[11]])
        + (matrix[15] - 1.0).abs();
    Some((horizontal_score, vertical_score))
}

fn preferred_matrix_layout(matrix: &[f32; 16]) -> Option<(MatrixLayout, f32)> {
    let (horizontal, vertical) = matrix_layout_scores(matrix)?;
    if horizontal <= vertical {
        Some((MatrixLayout::Horizontal, horizontal))
    } else {
        Some((MatrixLayout::Vertical, vertical))
    }
}

fn view_matrix_score(matrix: &[f32; 16]) -> Option<f32> {
    let (horizontal, vertical) = matrix_layout_scores(matrix)?;
    let mut score = horizontal.min(vertical);
    if !score.is_finite() || score > 0.35 {
        return None;
    }
    let row_translation = vector_length([matrix[3], matrix[7], matrix[11]]);
    let column_translation = vector_length([matrix[12], matrix[13], matrix[14]]);
    if row_translation.max(column_translation) < 0.01 {
        score += 0.05;
    }
    Some(score)
}

fn row_camera_position(matrix: &[f32; 16]) -> [f32; 3] {
    [
        -(matrix[0] * matrix[3] + matrix[4] * matrix[7] + matrix[8] * matrix[11]),
        -(matrix[1] * matrix[3] + matrix[5] * matrix[7] + matrix[9] * matrix[11]),
        -(matrix[2] * matrix[3] + matrix[6] * matrix[7] + matrix[10] * matrix[11]),
    ]
}

fn column_camera_position(matrix: &[f32; 16]) -> [f32; 3] {
    [
        -(matrix[0] * matrix[12] + matrix[4] * matrix[13] + matrix[8] * matrix[14]),
        -(matrix[1] * matrix[12] + matrix[5] * matrix[13] + matrix[9] * matrix[14]),
        -(matrix[2] * matrix[12] + matrix[6] * matrix[13] + matrix[10] * matrix[14]),
    ]
}

fn horizontal_distance(left: [f32; 3], right: [f32; 3]) -> f32 {
    (left[0] - right[0]).hypot(left[1] - right[1])
}

fn matrix_camera_error(matrix: &[f32; 16], player_position: [f32; 3]) -> f32 {
    horizontal_distance(row_camera_position(matrix), player_position).min(horizontal_distance(
        column_camera_position(matrix),
        player_position,
    ))
}

fn candidate_is_better(
    candidate: &MatrixCandidate,
    best: &MatrixCandidate,
    player_position: Option<[f32; 3]>,
) -> bool {
    if player_position.is_none() {
        return candidate.score < best.score;
    }
    let candidate_error = candidate.camera_error.unwrap_or(f32::INFINITY);
    let best_error = best.camera_error.unwrap_or(f32::INFINITY);
    candidate_error < best_error - 0.0001
        || ((candidate_error - best_error).abs() <= 0.0001 && candidate.score < best.score)
}

fn readable_protection(protection: u32) -> bool {
    let page_noaccess = PAGE_NOACCESS.0;
    let page_guard = PAGE_GUARD.0;
    if protection & (page_noaccess | page_guard) != 0 {
        return false;
    }
    let readable = PAGE_READONLY.0
        | PAGE_READWRITE.0
        | PAGE_WRITECOPY.0
        | PAGE_EXECUTE_READ.0
        | PAGE_EXECUTE_READWRITE.0
        | PAGE_EXECUTE_WRITECOPY.0;
    protection & readable != 0
}

fn scan_matrix_region(
    handle: HANDLE,
    start: usize,
    end: usize,
    module: &ModuleInfo,
    player_position: Option<[f32; 3]>,
    candidates: &mut Vec<MatrixCandidate>,
    scanned: &mut usize,
) {
    if end <= start || *scanned >= MATRIX_SCAN_LIMIT {
        return;
    }
    let mut address = start;
    while address.saturating_add(MATRIX_BYTES) <= end && *scanned < MATRIX_SCAN_LIMIT {
        let remaining = (end - address).min(MATRIX_SCAN_CHUNK);
        let read_size = remaining.max(MATRIX_BYTES);
        let Ok(bytes) = read_process_bytes(handle, address, read_size) else {
            address = address.saturating_add(MATRIX_SCAN_CHUNK);
            continue;
        };
        let mut offset = 0usize;
        while offset + MATRIX_BYTES <= bytes.len() {
            let mut matrix = [0.0f32; 16];
            for (index, value) in matrix.iter_mut().enumerate() {
                let byte_index = offset + index * 4;
                *value = f32::from_le_bytes([
                    bytes[byte_index],
                    bytes[byte_index + 1],
                    bytes[byte_index + 2],
                    bytes[byte_index + 3],
                ]);
            }
            if matrix.iter().all(|value| value.is_finite())
                && let Some((layout, score)) = preferred_matrix_layout(&matrix)
            {
                let camera_error =
                    player_position.map(|position| matrix_camera_error(&matrix, position));
                let camera_error = camera_error.filter(|error| error.is_finite());
                let matrix_address = address + offset;
                let candidate = MatrixCandidate {
                    module: module.name.clone(),
                    module_offset: matrix_address.saturating_sub(module.base),
                    absolute_base: matrix_address,
                    offsets: Vec::new(),
                    matrix_address,
                    layout,
                    layout_mask: MatrixLayout::ALL,
                    score,
                    camera_error,
                };
                if !candidates
                    .iter()
                    .any(|current| current.matrix_address == candidate.matrix_address)
                {
                    candidates.push(candidate);
                    if candidates.len() > 5000 {
                        candidates.sort_by(|left, right| {
                            left.camera_error
                                .unwrap_or(f32::INFINITY)
                                .total_cmp(&right.camera_error.unwrap_or(f32::INFINITY))
                                .then_with(|| left.score.total_cmp(&right.score))
                        });
                        candidates.truncate(2000);
                    }
                }
            }
            offset += 4;
        }
        *scanned = scanned.saturating_add(read_size);
        let step = read_size.saturating_sub(MATRIX_SCAN_OVERLAP).max(4);
        let step = step - step % 4;
        address = address.saturating_add(step);
    }
}

fn scan_module_for_matrix(
    handle: HANDLE,
    module: &ModuleInfo,
    player_position: Option<[f32; 3]>,
    candidates: &mut Vec<MatrixCandidate>,
    scanned: &mut usize,
) {
    let module_end = module.base.saturating_add(module.size);
    let mut cursor = module.base;
    while cursor < module_end && *scanned < MATRIX_SCAN_LIMIT {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        let queried = unsafe {
            VirtualQueryEx(
                handle,
                Some(cursor as *const _),
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if queried == 0 {
            break;
        }
        let region_base = info.BaseAddress as usize;
        let region_end = region_base.saturating_add(info.RegionSize);
        if info.State == MEM_COMMIT && readable_protection(info.Protect.0) {
            let start = region_base.max(module.base);
            let end = region_end.min(module_end);
            scan_matrix_region(
                handle,
                start,
                end,
                module,
                player_position,
                candidates,
                scanned,
            );
        }
        if region_end <= cursor {
            break;
        }
        cursor = region_end;
    }
}

pub fn collect_view_matrices(
    pid: u32,
    player_position: Option<[f32; 3]>,
) -> Result<Vec<MatrixCandidate>, String> {
    let handle =
        HANDLE(get_process_handle(pid).ok_or_else(|| format!("无法打开进程 {pid}"))? as *mut _);
    let mut modules = enumerate_modules(pid);
    if modules.is_empty() {
        let _ = unsafe { CloseHandle(handle) };
        return Err(format!("进程 {pid} 没有可扫描模块"));
    }
    modules.sort_by_key(|module| {
        let name = module.name.to_ascii_lowercase();
        if name == "engine.dll" {
            0
        } else if name.ends_with(".exe") {
            1
        } else if matches!(name.as_str(), "client.dll" | "server.dll") {
            2
        } else {
            3
        }
    });
    let mut candidates = Vec::new();
    let mut scanned = 0usize;
    for module in &modules {
        scan_module_for_matrix(
            handle,
            module,
            player_position,
            &mut candidates,
            &mut scanned,
        );
        if scanned >= MATRIX_SCAN_LIMIT {
            break;
        }
    }
    let _ = unsafe { CloseHandle(handle) };
    candidates.sort_by(|left, right| {
        left.camera_error
            .unwrap_or(f32::INFINITY)
            .total_cmp(&right.camera_error.unwrap_or(f32::INFINITY))
            .then_with(|| left.score.total_cmp(&right.score))
    });
    candidates.dedup_by_key(|candidate| candidate.matrix_address);
    if candidates.is_empty() {
        if player_position.is_some() {
            Err("没有找到与自身坐标一致的相机矩阵".to_owned())
        } else {
            Err("没有找到符合视角矩阵特征的 4×4 f32 数据".to_owned())
        }
    } else {
        Ok(candidates)
    }
}

pub fn find_view_matrix(
    pid: u32,
    player_position: Option<[f32; 3]>,
) -> Result<MatrixCandidate, String> {
    collect_view_matrices(pid, player_position)?
        .into_iter()
        .next()
        .ok_or_else(|| "没有找到相机矩阵".to_owned())
}

pub fn begin_matrix_calibration(
    pid: u32,
    player_position: [f32; 3],
    rotate_ms: u64,
) -> Result<Vec<MatrixCandidate>, String> {
    let candidates = collect_view_matrices(pid, Some(player_position))?;
    filter_rotating_matrix_candidates(pid, &candidates, player_position, rotate_ms)
}

fn filter_matrix_candidates_by_value_change(
    pid: u32,
    candidates: &[MatrixCandidate],
    player_position: [f32; 3],
    sample_ms: u64,
    retain_changed: bool,
) -> Result<Vec<MatrixCandidate>, String> {
    if candidates.is_empty() {
        return Err("没有候选矩阵地址".to_owned());
    }
    let handle =
        HANDLE(get_process_handle(pid).ok_or_else(|| format!("无法打开进程 {pid}"))? as *mut _);
    let result = (|| {
        let before = candidates
            .iter()
            .filter_map(|candidate| {
                read_process_bytes(handle, candidate.matrix_address, MATRIX_BYTES)
                    .ok()
                    .map(|bytes| (candidate.clone(), bytes))
            })
            .collect::<Vec<_>>();
        if before.is_empty() {
            return Err("候选矩阵地址均无法读取".to_owned());
        }
        std::thread::sleep(std::time::Duration::from_millis(sample_ms));
        let mut filtered = Vec::new();
        for (candidate, before_bytes) in before {
            let Ok(after) = read_process_bytes(handle, candidate.matrix_address, MATRIX_BYTES)
            else {
                continue;
            };
            let changed = before_bytes != after;
            if changed != retain_changed {
                continue;
            }
            let Some(matrix) = matrix_values(&after) else {
                continue;
            };
            let Some((layout, score)) = preferred_matrix_layout(&matrix) else {
                continue;
            };
            let camera_error = matrix_camera_error(&matrix, player_position);
            let mut candidate = candidate;
            candidate.layout = layout;
            candidate.layout_mask = MatrixLayout::ALL;
            candidate.score = score;
            candidate.camera_error = camera_error.is_finite().then_some(camera_error);
            filtered.push(candidate);
        }
        if filtered.is_empty() {
            return Err(if retain_changed {
                "转动视角后没有找到变化的矩阵地址".to_owned()
            } else {
                "停止转动后没有找到稳定的矩阵地址".to_owned()
            });
        }
        filtered.sort_by(|left, right| {
            left.camera_error
                .unwrap_or(f32::INFINITY)
                .total_cmp(&right.camera_error.unwrap_or(f32::INFINITY))
                .then_with(|| left.score.total_cmp(&right.score))
        });
        Ok(filtered)
    })();
    let _ = unsafe { CloseHandle(handle) };
    result
}

pub fn filter_rotating_matrix_candidates(
    pid: u32,
    candidates: &[MatrixCandidate],
    player_position: [f32; 3],
    rotate_ms: u64,
) -> Result<Vec<MatrixCandidate>, String> {
    filter_matrix_candidates_by_value_change(pid, candidates, player_position, rotate_ms, true)
}

pub fn filter_stable_matrix_candidates(
    pid: u32,
    candidates: &[MatrixCandidate],
    player_position: [f32; 3],
    stable_ms: u64,
) -> Result<Vec<MatrixCandidate>, String> {
    filter_matrix_candidates_by_value_change(pid, candidates, player_position, stable_ms, false)
}

fn screen_in_quadrant(
    screen_x: f32,
    screen_y: f32,
    width: f32,
    height: f32,
    quadrant: ScreenQuadrant,
) -> bool {
    if !screen_x.is_finite()
        || !screen_y.is_finite()
        || screen_x <= 0.0
        || screen_y <= 0.0
        || screen_x >= width
        || screen_y >= height
    {
        return false;
    }
    let center_x = width / 2.0;
    let center_y = height / 2.0;
    match quadrant {
        ScreenQuadrant::LeftTop => screen_x < center_x && screen_y < center_y,
        ScreenQuadrant::RightTop => screen_x > center_x && screen_y < center_y,
        ScreenQuadrant::RightBottom => screen_x > center_x && screen_y > center_y,
        ScreenQuadrant::LeftBottom => screen_x < center_x && screen_y > center_y,
    }
}

fn matching_layouts_in_quadrant(
    matrix: &[f32; 16],
    world_position: [f32; 3],
    width: f32,
    height: f32,
    layout_mask: u8,
    quadrant: ScreenQuadrant,
) -> Vec<MatrixLayout> {
    [MatrixLayout::Horizontal, MatrixLayout::Vertical]
        .into_iter()
        .filter(|layout| layout_mask & layout.bit() != 0)
        .filter(|layout| {
            world_to_screen_for_layout(world_position, *matrix, width, height, *layout).is_some_and(
                |[screen_x, screen_y]| {
                    screen_in_quadrant(screen_x, screen_y, width, height, quadrant)
                },
            )
        })
        .collect()
}

pub fn filter_matrix_candidates(
    pid: u32,
    candidates: &[MatrixCandidate],
    original_position: [f32; 3],
    expected_quadrant: ScreenQuadrant,
    cancel: &AtomicBool,
) -> Result<Vec<MatrixCandidate>, String> {
    if candidates.is_empty() {
        return Err("没有候选矩阵地址".to_owned());
    }
    let handle =
        HANDLE(get_process_handle(pid).ok_or_else(|| format!("无法打开进程 {pid}"))? as *mut _);
    let result = (|| {
        let hwnd =
            find_winhwnd_by_pid(pid).ok_or_else(|| format!("进程 {pid} 没有可见游戏窗口"))?;
        let info = get_window_info(Some(hwnd)).ok_or_else(|| "读取游戏窗口信息失败".to_owned())?;
        let width = (info.rcClient.right - info.rcClient.left).max(1) as f32;
        let height = (info.rcClient.bottom - info.rcClient.top).max(1) as f32;
        let mut remaining = Vec::new();
        for (index, candidate) in candidates.iter().enumerate() {
            if index % 256 == 0 && cancel.load(Ordering::Acquire) {
                return Err(MATRIX_LOOKUP_CANCELLED.to_owned());
            }
            let Ok(bytes) = read_process_bytes(handle, candidate.matrix_address, MATRIX_BYTES)
            else {
                continue;
            };
            let Some(matrix) = matrix_values(&bytes) else {
                continue;
            };
            for layout in matching_layouts_in_quadrant(
                &matrix,
                original_position,
                width,
                height,
                candidate.layout_mask,
                expected_quadrant,
            ) {
                let mut candidate = candidate.clone();
                candidate.layout = layout;
                candidate.layout_mask = layout.bit();
                remaining.push(candidate);
            }
        }
        if remaining.is_empty() {
            Err("该视角位置没有筛出矩阵地址".to_owned())
        } else {
            Ok(remaining)
        }
    })();
    let _ = unsafe { CloseHandle(handle) };
    result
}

pub fn filter_matrix_candidates_in_game_window(
    pid: u32,
    candidates: &[MatrixCandidate],
    original_position: [f32; 3],
    current_position: [f32; 3],
) -> Result<Vec<MatrixCandidate>, String> {
    if candidates.is_empty() {
        return Err("没有候选矩阵地址".to_owned());
    }
    let handle =
        HANDLE(get_process_handle(pid).ok_or_else(|| format!("无法打开进程 {pid}"))? as *mut _);
    let result = (|| {
        let hwnd =
            find_winhwnd_by_pid(pid).ok_or_else(|| format!("进程 {pid} 没有可见游戏窗口"))?;
        let info = get_window_info(Some(hwnd)).ok_or_else(|| "读取游戏窗口信息失败".to_owned())?;
        let width = (info.rcClient.right - info.rcClient.left).max(1) as f32;
        let height = (info.rcClient.bottom - info.rcClient.top).max(1) as f32;
        let mut visible = Vec::new();
        for candidate in candidates {
            let Ok(bytes) = read_process_bytes(handle, candidate.matrix_address, MATRIX_BYTES)
            else {
                continue;
            };
            let Some(matrix) = matrix_values(&bytes) else {
                continue;
            };
            let Some(score) = view_matrix_score(&matrix) else {
                continue;
            };
            let camera_error = matrix_camera_error(&matrix, current_position);
            if !camera_error.is_finite() || camera_error > 5.0 {
                continue;
            }
            let Some([screen_x, screen_y]) =
                world_to_screen(original_position, matrix, width, height)
            else {
                continue;
            };
            if screen_x.is_finite()
                && screen_y.is_finite()
                && (0.0..=width).contains(&screen_x)
                && (0.0..=height).contains(&screen_y)
            {
                let mut candidate = candidate.clone();
                candidate.score = score;
                candidate.camera_error = Some(camera_error);
                visible.push(candidate);
            }
        }
        visible.sort_by(|left, right| {
            left.camera_error
                .unwrap_or(f32::INFINITY)
                .total_cmp(&right.camera_error.unwrap_or(f32::INFINITY))
                .then_with(|| left.score.total_cmp(&right.score))
        });
        if visible.is_empty() {
            Err("原站立坐标没有投影到当前游戏窗口内".to_owned())
        } else {
            Ok(visible)
        }
    })();
    let _ = unsafe { CloseHandle(handle) };
    result
}

pub fn project_matrix_candidate(
    pid: u32,
    candidate: &MatrixCandidate,
    world_position: [f32; 3],
) -> Result<(f32, f32, f32, f32), String> {
    let handle =
        HANDLE(get_process_handle(pid).ok_or_else(|| format!("无法打开进程 {pid}"))? as *mut _);
    let result = (|| {
        let bytes = read_process_bytes(handle, candidate.matrix_address, MATRIX_BYTES)?;
        let matrix = matrix_values(&bytes).ok_or_else(|| "矩阵数据不是有效浮点数".to_owned())?;
        let hwnd =
            find_winhwnd_by_pid(pid).ok_or_else(|| format!("进程 {pid} 没有可见游戏窗口"))?;
        let info = get_window_info(Some(hwnd)).ok_or_else(|| "读取游戏窗口信息失败".to_owned())?;
        let width = (info.rcClient.right - info.rcClient.left).max(1) as f32;
        let height = (info.rcClient.bottom - info.rcClient.top).max(1) as f32;
        let [screen_x, screen_y] =
            world_to_screen_for_layout(world_position, matrix, width, height, candidate.layout)
                .ok_or_else(|| "原始站立点不在当前相机前方".to_owned())?;
        let (screen_width, screen_height) =
            get_screen_size().ok_or_else(|| "读取桌面尺寸失败".to_owned())?;
        Ok((
            info.rcClient.left as f32 + screen_x,
            info.rcClient.top as f32 + screen_y,
            screen_width as f32,
            screen_height as f32,
        ))
    })();
    let _ = unsafe { CloseHandle(handle) };
    result
}

pub fn matrix_candidate_signature(pid: u32, candidates: &[MatrixCandidate]) -> Vec<u8> {
    let Some(handle) = get_process_handle(pid).map(|handle| HANDLE(handle as *mut _)) else {
        return Vec::new();
    };
    let mut signature = Vec::with_capacity(candidates.len() * MATRIX_BYTES);
    for candidate in candidates {
        if let Ok(bytes) = read_process_bytes(handle, candidate.matrix_address, MATRIX_BYTES) {
            signature.extend_from_slice(&bytes);
        }
    }
    let _ = unsafe { CloseHandle(handle) };
    signature
}

pub fn finish_matrix_calibration(
    pid: u32,
    mut candidate: MatrixCandidate,
    original_position: [f32; 3],
    current_position: [f32; 3],
    expected_screen: (f32, f32),
) -> Result<MatrixCandidate, String> {
    if horizontal_distance(original_position, current_position) < 1.0 {
        return Err("请先移动到新的位置，再把准星对准最初站立点".to_owned());
    }
    let handle =
        HANDLE(get_process_handle(pid).ok_or_else(|| format!("无法打开进程 {pid}"))? as *mut _);
    let result = (|| {
        let bytes = read_process_bytes(handle, candidate.matrix_address, MATRIX_BYTES)?;
        let matrix = matrix_values(&bytes).ok_or_else(|| "矩阵数据不是有效浮点数".to_owned())?;
        let score =
            view_matrix_score(&matrix).ok_or_else(|| "矩阵已不符合视角矩阵特征".to_owned())?;
        let camera_error = matrix_camera_error(&matrix, current_position);
        if camera_error > 5.0 {
            return Err("矩阵反推的摄像机位置与当前位置不一致".to_owned());
        }
        let hwnd =
            find_winhwnd_by_pid(pid).ok_or_else(|| format!("进程 {pid} 没有可见游戏窗口"))?;
        let info = get_window_info(Some(hwnd)).ok_or_else(|| "读取游戏窗口信息失败".to_owned())?;
        let width = (info.rcClient.right - info.rcClient.left).max(1) as f32;
        let height = (info.rcClient.bottom - info.rcClient.top).max(1) as f32;
        let [screen_x, screen_y] = world_to_screen(original_position, matrix, width, height)
            .ok_or_else(|| "最初站立点不在当前相机前方".to_owned())?;
        let expected_x = width * expected_screen.0;
        let expected_y = height * expected_screen.1;
        if (screen_x - expected_x).abs() > width * 0.08
            || (screen_y - expected_y).abs() > height * 0.08
        {
            return Err("最初站立点还没有对准所选屏幕位置，请调整视角后重试".to_owned());
        }
        candidate.score = score;
        candidate.camera_error = Some(camera_error);
        Ok(candidate)
    })();
    let _ = unsafe { CloseHandle(handle) };
    result
}

// pub fn read_memory_u32(process_handle: HANDLE, address: usize, size: Option<usize>) -> Option<String> {
//     unsafe {
//         // 默认读取 4 字节
//         let size = size.unwrap_or(4);

//         // 创建一个大小为 size 的 buffer，动态分配内存
//         let mut buffer: Vec<u8> = vec![0; size];

//         let mut bytes_read = 0;
//         let result = ReadProcessMemory(
//             process_handle,
//             address as *const _,
//             buffer.as_mut_ptr() as *mut _,
//             size,
//             Some(&mut bytes_read),
//         );

//         if result.is_ok() && bytes_read == size {
//             // 如果读取了预期的字节数，进行处理
//             let data = if size == 4 {
//                 // 如果只读取了 4 字节，解释为一个 u32
//                 let value = u32::from_le_bytes(buffer.try_into().unwrap()); // 处理为 u32
//                 MemoryReadResult { address, value }
//             } else {
//                 // 如果读取了其他字节，假设是字节数据（可以根据需求进一步解析）
//                 let value = buffer.iter().map(|&byte| byte as u32).collect::<Vec<u32>>();
//                 MemoryReadResult { address, value }
//             };

//             Some(serde_json::to_string(&data).unwrap())
//         } else {
//             None
//         }
//     }
// }

// pub fn read_memory_f32(process_handle: HANDLE, address: usize, size: Option<usize>) -> Option<String> {
//     unsafe {
//         // 默认读取 4 字节
//         let size = size.unwrap_or(4);

//         // 创建一个大小为 size 的 buffer，动态分配内存
//         let mut buffer: Vec<u8> = vec![0; size];

//         let mut bytes_read = 0;
//         let result = ReadProcessMemory(
//             process_handle,
//             address as *const _,
//             buffer.as_mut_ptr() as *mut _,
//             size,
//             Some(&mut bytes_read),
//         );

//         if result.is_ok() && bytes_read == size {
//             // 如果读取了预期的字节数，进行处理
//             let data = if size == 4 {
//                 // 如果只读取了 4 字节，解释为一个 f32
//                 let value = f32::from_le_bytes(buffer.try_into().unwrap()); // 处理为 f32
//                 MemoryReadResult { address, value }
//             } else {
//                 // 如果读取了其他字节，假设是字节数据（可以根据需求进一步解析）
//                 let value = buffer.iter().map(|&byte| byte as f32).collect::<Vec<f32>>();
//                 MemoryReadResult { address, value }
//             };

//             Some(serde_json::to_string(&data).unwrap())
//         } else {
//             None
//         }
//     }
// }

pub fn write_memory_bytes(
    process_handle: HANDLE,
    address: usize,
    bytes: &[u8],
) -> Result<usize, String> {
    if bytes.is_empty() {
        return Err("写入数据不能为空".to_string());
    }

    let mut bytes_written = 0usize;
    unsafe {
        WriteProcessMemory(
            process_handle,
            address as *mut _,
            bytes.as_ptr() as *const _,
            bytes.len(),
            Some(&mut bytes_written),
        )
        .map_err(|error| format!("WriteProcessMemory 失败: {error}"))?;
    }

    if bytes_written != bytes.len() {
        return Err(format!("写入不完整: {bytes_written}/{} 字节", bytes.len()));
    }

    Ok(bytes_written)
}

pub fn write_memory_chain(
    process_handle: HANDLE,
    base_address: usize,
    offsets: &[usize],
    bytes: &[u8],
) -> Result<(usize, usize), String> {
    let address = resolve_memory_chain_address(process_handle, base_address, offsets)?;
    let bytes_written = write_memory_bytes(process_handle, address, bytes)?;
    Ok((address, bytes_written))
}

pub fn world_to_screen(
    worldPosition: [f32; 3],
    viewMatrix: [f32; 16],
    windowWidth: f32,
    windowHeight: f32,
) -> Option<[f32; 2]> {
    world_to_screen_for_layout(
        worldPosition,
        viewMatrix,
        windowWidth,
        windowHeight,
        MatrixLayout::Vertical,
    )
}

pub fn world_to_screen_for_layout(
    world_position: [f32; 3],
    view_matrix: [f32; 16],
    window_width: f32,
    window_height: f32,
    layout: MatrixLayout,
) -> Option<[f32; 2]> {
    let (clip_x, clip_y, clip_w) = match layout {
        MatrixLayout::Horizontal => (
            world_position[0] * view_matrix[0]
                + world_position[1] * view_matrix[4]
                + world_position[2] * view_matrix[8]
                + view_matrix[12],
            world_position[0] * view_matrix[1]
                + world_position[1] * view_matrix[5]
                + world_position[2] * view_matrix[9]
                + view_matrix[13],
            world_position[0] * view_matrix[3]
                + world_position[1] * view_matrix[7]
                + world_position[2] * view_matrix[11]
                + view_matrix[15],
        ),
        MatrixLayout::Vertical => (
            world_position[0] * view_matrix[0]
                + world_position[1] * view_matrix[1]
                + world_position[2] * view_matrix[2]
                + view_matrix[3],
            world_position[0] * view_matrix[4]
                + world_position[1] * view_matrix[5]
                + world_position[2] * view_matrix[6]
                + view_matrix[7],
            world_position[0] * view_matrix[12]
                + world_position[1] * view_matrix[13]
                + world_position[2] * view_matrix[14]
                + view_matrix[15],
        ),
    };

    if clip_w <= 0.0 {
        return None;
    }

    let ndc_x = clip_x / clip_w;
    let ndc_y = clip_y / clip_w;

    let screen_x = (ndc_x + 1.0) * window_width / 2.0;
    let screen_y = (1.0 - ndc_y) * window_height / 2.0;

    Some([screen_x, screen_y])
}

pub fn world_to_screen_auto(
    world_position: [f32; 3],
    view_matrix: [f32; 16],
    window_width: f32,
    window_height: f32,
) -> Option<[f32; 2]> {
    let (layout, _) = preferred_matrix_layout(&view_matrix)?;
    world_to_screen_for_layout(
        world_position,
        view_matrix,
        window_width,
        window_height,
        layout,
    )
}

// 计算物体到摄像机的世界空间距离，并返回一个与该距离反比的大小值（距离越近，size越大）
pub fn calculate_size_based_on_distance(worldPosition: [f32; 3], targetPosition: [f32; 3]) -> f32 {
    // 计算物体与摄像机之间的距离（欧几里得距离）
    let dx = worldPosition[0] - targetPosition[0];
    let dy = worldPosition[1] - targetPosition[1];
    let dz = worldPosition[2] - targetPosition[2];

    let distance = (dx.powi(2) + dy.powi(2) + dz.powi(2)).sqrt();

    // 返回与距离反比的大小值（距离越近，物体越大）
    let max_distance = 1000.0; // 最大距离，用于控制物体大小的衰减
    // 距离越近，物体越大
    let _size = 1.0 / (1.0 + distance / max_distance); // 距离越小，size越大，反之越小

    // 确保物体不会变得太小
    // size.max(min_size);

    distance
}

#[cfg(test)]
mod tests {
    use super::{
        MatrixLayout, ScreenQuadrant, list_processes, matching_layouts_in_quadrant,
        matrix_camera_error, point_in_polygon, read_memory_chain_bytes,
        resolve_memory_chain_address, screen_in_quadrant, view_matrix_score, world_to_screen,
        world_to_screen_for_layout, write_memory_bytes, write_memory_chain,
    };
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_ALL_ACCESS},
    };

    #[test]
    fn direct_address_does_not_require_pointer_read() {
        let handle = HANDLE(std::ptr::null_mut());
        let address = resolve_memory_chain_address(handle, 0x1000, &[0x24]).unwrap();
        assert_eq!(address, 0x1024);
    }

    #[test]
    fn world_to_screen_uses_standard_ndc_projection() {
        let identity = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        assert_eq!(
            world_to_screen([0.0, 0.0, 0.0], identity, 1920.0, 1080.0),
            Some([960.0, 540.0])
        );
        assert_eq!(
            world_to_screen([1.0, 1.0, 0.0], identity, 1920.0, 1080.0),
            Some([1920.0, 0.0])
        );
        assert_eq!(
            world_to_screen([0.0, 0.0, 0.0], [0.0; 16], 1920.0, 1080.0),
            None
        );
    }

    #[test]
    fn horizontal_matrix_uses_the_reference_projection() {
        let matrix = [
            1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 2.0,
        ];
        let screen = world_to_screen_for_layout(
            [1.0, 1.0, 0.0],
            matrix,
            1920.0,
            1080.0,
            MatrixLayout::Horizontal,
        )
        .unwrap();
        assert!((screen[0] - 1280.0).abs() < 0.01);
        assert!((screen[1] - 360.0).abs() < 0.01);
    }

    #[test]
    fn validation_checks_both_matrix_layouts() {
        let matrix = [
            1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 2.0,
        ];
        assert_eq!(
            matching_layouts_in_quadrant(
                &matrix,
                [1.0, 1.0, 0.0],
                1920.0,
                1080.0,
                MatrixLayout::ALL,
                ScreenQuadrant::RightTop,
            ),
            vec![MatrixLayout::Horizontal]
        );
    }

    #[test]
    fn quadrant_matching_uses_the_full_screen_quadrant() {
        assert!(screen_in_quadrant(
            100.0,
            100.0,
            1920.0,
            1080.0,
            ScreenQuadrant::LeftTop
        ));
        assert!(screen_in_quadrant(
            900.0,
            100.0,
            1920.0,
            1080.0,
            ScreenQuadrant::LeftTop
        ));
        assert!(!screen_in_quadrant(
            1100.0,
            100.0,
            1920.0,
            1080.0,
            ScreenQuadrant::LeftTop
        ));
    }

    #[test]
    fn target_trail_polygon_contains_only_the_enclosed_ground_area() {
        let polygon = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        assert!(point_in_polygon([0.0, 0.0], &polygon));
        assert!(point_in_polygon([9.9, -9.9], &polygon));
        assert!(!point_in_polygon([20.0, 0.0], &polygon));
        assert!(!point_in_polygon([0.0, -20.0], &polygon));
        assert!(!point_in_polygon([0.0, 0.0], &polygon[..2]));
    }

    #[test]
    fn view_matrix_scoring_accepts_camera_matrix() {
        let matrix = [
            1.0, 0.0, 0.0, -120.0, 0.0, 1.0, 0.0, 45.0, 0.0, 0.0, 1.0, 18.0, 0.0, 0.0, 0.0, 1.0,
        ];
        assert!(view_matrix_score(&matrix).is_some());

        let projection = [
            1.2, 0.0, 0.0, 0.0, 0.0, 1.7, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, -1.0, 0.0,
        ];
        assert!(view_matrix_score(&projection).is_none());
        let mut overflowed = matrix;
        overflowed[3] = f32::MAX / 4.0;
        assert!(view_matrix_score(&overflowed).is_none());
    }

    #[test]
    fn matrix_camera_position_matches_player_coordinates() {
        let matrix = [
            1.0, 0.0, 0.0, -10.0, 0.0, 1.0, 0.0, -20.0, 0.0, 0.0, 1.0, -30.0, 0.0, 0.0, 0.0, 1.0,
        ];
        assert!(matrix_camera_error(&matrix, [10.0, 20.0, 999.0]) < 0.001);
        assert!(matrix_camera_error(&matrix, [200.0, 300.0, 30.0]) > 100.0);
    }

    #[test]
    fn absolute_address_reads_without_pointer_chain() {
        let value = 0x1234_5678u32;
        let address = std::ptr::addr_of!(value) as usize;
        let process_handle =
            unsafe { OpenProcess(PROCESS_ALL_ACCESS, false, GetCurrentProcessId()).unwrap() };
        let handle = HANDLE(process_handle.0);
        let (resolved, bytes) = read_memory_chain_bytes(handle, 0, &[address], Some(4)).unwrap();
        let _ = unsafe { CloseHandle(handle) };

        assert_eq!(resolved, address);
        assert_eq!(bytes, value.to_le_bytes());
    }

    #[test]
    fn empty_write_is_rejected_before_win32_call() {
        let handle = HANDLE(std::ptr::null_mut());
        let error = write_memory_bytes(handle, 0, &[]).unwrap_err();
        assert_eq!(error, "写入数据不能为空");
    }

    #[test]
    fn process_list_contains_current_process() {
        let current_pid = std::process::id();
        let processes = list_processes();
        let current = processes
            .iter()
            .find(|process| process.pid == current_pid)
            .unwrap_or_else(|| panic!("进程 {current_pid} 未出现在进程列表中"));
        assert!(current.icon.is_some(), "当前进程未提取到程序图标");
    }

    #[test]
    fn writes_direct_and_pointer_chain_memory_in_current_process() {
        let mut direct_value = 0u32;
        let direct_address = std::ptr::addr_of_mut!(direct_value) as usize;
        let mut pointer_value = 0u32;
        let pointer_storage = std::ptr::addr_of_mut!(pointer_value) as usize;
        let pointer_storage_address = std::ptr::addr_of!(pointer_storage) as usize;

        let process_handle =
            unsafe { OpenProcess(PROCESS_ALL_ACCESS, false, GetCurrentProcessId()).unwrap() };
        let handle = HANDLE(process_handle.0);

        write_memory_bytes(handle, direct_address, &0x11223344u32.to_le_bytes()).unwrap();
        let (resolved_address, bytes_written) = write_memory_chain(
            handle,
            pointer_storage_address,
            &[0, 0],
            &0x55667788u32.to_le_bytes(),
        )
        .unwrap();
        let _ = unsafe { CloseHandle(handle) };

        assert_eq!(
            unsafe { std::ptr::read_volatile(std::ptr::addr_of!(direct_value)) },
            0x11223344
        );
        assert_eq!(resolved_address, std::ptr::addr_of!(pointer_value) as usize);
        assert_eq!(bytes_written, 4);
        assert_eq!(
            unsafe { std::ptr::read_volatile(std::ptr::addr_of!(pointer_value)) },
            0x55667788
        );
    }
}
