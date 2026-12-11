#![allow(dead_code, non_snake_case)]

use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsString;
use std::ffi::c_void;
use std::os::windows::ffi::OsStringExt;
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

/// 获取指定进程中 `demo.exe` 的基地址
/// 修复64位地址被截断成32位地址，导致64位程序获取不了正确的地址
pub fn get_module_base_address(pid: u32, module_name: &str) -> Option<usize> {
    unsafe {
        let snapshot =
            CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid).ok()?;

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

                if name.eq_ignore_ascii_case(module_name) {
                    let _ = CloseHandle(snapshot);
                    return Some(entry.modBaseAddr as usize);
                }

                if !Module32NextW(snapshot, &mut entry).is_ok() {
                    break;
                }
            }
        }

        let _ = CloseHandle(snapshot);
        None
    }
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
    // 裁剪坐标
    let clipCoordsX = worldPosition[0] * viewMatrix[0]
        + worldPosition[1] * viewMatrix[1]
        + worldPosition[2] * viewMatrix[2]
        + viewMatrix[3];
    let clipCoordsY = worldPosition[0] * viewMatrix[4]
        + worldPosition[1] * viewMatrix[5]
        + worldPosition[2] * viewMatrix[6]
        + viewMatrix[7];
    let clipCoordsZ = worldPosition[0] * viewMatrix[8]
        + worldPosition[1] * viewMatrix[9]
        + worldPosition[2] * viewMatrix[10]
        + viewMatrix[11];
    let clipCoordsW = worldPosition[0] * viewMatrix[12]
        + worldPosition[1] * viewMatrix[13]
        + worldPosition[2] * viewMatrix[14]
        + viewMatrix[15];

    // 如果 clipCoordsW <= 0，物体在视图的背面，不显示
    if clipCoordsW <= 0.0 {
        return None;
    }

    // 转换为DNC坐标
    let ndcX = clipCoordsX / clipCoordsW;
    let ndcY = clipCoordsY / clipCoordsW;
    let _ndc_z = clipCoordsZ / clipCoordsW;

    // 转换成屏幕坐标
    let screenX = (ndcX + 1.0) * windowWidth / 2.0;
    let screenY = (1.0 - ndcY) * windowHeight / 2.0;

    Some([screenX, screenY])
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
        list_processes, read_memory_chain_bytes, resolve_memory_chain_address, world_to_screen,
        write_memory_bytes, write_memory_chain,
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
