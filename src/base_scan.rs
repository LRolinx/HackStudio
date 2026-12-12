use crate::hack::{self, ModuleInfo};
use crate::model::{BaseFinderSettings, BasePath};
#[cfg(test)]
mod tests;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::{
    Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, VirtualQueryEx},
    Threading::{IsWow64Process, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ},
};

const CHUNK: usize = 1024 * 1024;
const WORD: usize = size_of::<usize>();
const CANCELLED: &str = "已停止查找基址";

struct ReadHandle(HANDLE);
impl Drop for ReadHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn open(pid: u32) -> Result<ReadHandle, String> {
    let handle = ReadHandle(
        unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) }
            .map_err(|err| format!("无法读取进程 {pid} · {err}"))?,
    );
    let mut wow64 = windows::core::BOOL::default();
    unsafe { IsWow64Process(handle.0, &mut wow64) }
        .map_err(|err| format!("无法判断目标位数 · {err}"))?;
    if wow64.as_bool() || WORD != 8 {
        return Err("找基址目前仅支持 64 位进程".into());
    }
    Ok(handle)
}

impl BasePath {
    pub fn root(&self, module_base: usize) -> Result<usize, String> {
        module_base
            .checked_add(self.rva)
            .ok_or_else(|| "模块偏移溢出".into())
    }

    pub fn resolve(&self, handle: HANDLE, module_base: usize) -> Result<usize, String> {
        let mut chain = Vec::with_capacity(self.offsets.len() + 1);
        chain.push(self.rva);
        chain.extend_from_slice(&self.offsets);
        hack::resolve_memory_chain_address(handle, module_base, &chain)
    }

    pub fn read_spec(&self, pid: u32) -> Result<(usize, Vec<usize>), String> {
        let module = hack::get_module_info(pid, &self.module)
            .ok_or_else(|| format!("未找到模块 {}", self.module))?;
        if self.rva >= module.size {
            return Err("模块偏移已超出范围，请重新查找".into());
        }
        Ok((self.root(module.base)?, self.offsets.clone()))
    }
}

pub fn preview(pid: u32, path: &BasePath) -> Result<usize, String> {
    let handle = open(pid)?;
    let (root, offsets) = path.read_spec(pid)?;
    let mut chain = vec![root];
    chain.extend(offsets);
    hack::read_memory_chain_bytes(handle.0, 0, &chain, Some(1)).map(|(address, _)| address)
}

#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub level: AtomicUsize,
    pub scanned: AtomicUsize,
    pub matches: AtomicUsize,
}

impl Progress {
    fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }
}

// Keep only pointer slots that reach the previous layer. Matching suffixes share
// storage until a path actually reaches a module, even for overlapping ranges.
#[derive(Clone, Copy)]
struct Slot {
    address: usize,
    value: usize,
}

fn matching(slots: &[Slot], value: usize, limit: usize) -> &[Slot] {
    let end = value.saturating_add(limit);
    if value == 0 || value > slots.last().unwrap().address || end < slots[0].address {
        return &[];
    }
    let start = slots.partition_point(|s| s.address < value);
    let remaining = &slots[start..];
    &remaining[..remaining.partition_point(|s| s.address <= end)]
}

fn containing(modules: &[ModuleInfo], address: usize) -> Option<&ModuleInfo> {
    let index = modules
        .partition_point(|m| m.base <= address)
        .checked_sub(1)?;
    let module = &modules[index];
    (address - module.base < module.size).then_some(module)
}

struct Search<'a> {
    modules: &'a [ModuleInfo],
    levels: Vec<Vec<Slot>>,
    paths: Vec<BasePath>,
    limit: usize,
    progress: &'a Progress,
    bytes_left: usize,
}

impl Search<'_> {
    fn collect(
        &mut self,
        root: &ModuleInfo,
        slot: Slot,
        depth: usize,
        visited: &mut [usize; 7],
        offsets: &mut Vec<usize>,
    ) -> Result<(), String> {
        self.progress.check()?;
        visited[depth] = slot.address;
        if depth == self.levels.len() {
            self.bytes_left = self
                .bytes_left
                .checked_sub(size_of::<BasePath>() + root.name.len() + offsets.len() * WORD)
                .ok_or("路径占用过大，请减小层数或偏移")?;
            self.paths.push(BasePath {
                module: root.name.clone(),
                rva: visited[0] - root.base,
                offsets: offsets.clone(),
            });
            self.progress
                .matches
                .store(self.paths.len(), Ordering::Relaxed);
            return Ok(());
        }
        let level = self.levels.len() - depth - 1;
        let slots = &self.levels[level];
        let hits = matching(slots, slot.value, self.limit);
        if hits.is_empty() {
            return Ok(());
        }
        let start = slots.partition_point(|s| s.address < slot.value);
        for i in start..start + hits.len() {
            let next = self.levels[level][i];
            if visited[..=depth].contains(&next.address) {
                continue;
            }
            offsets.push(next.address - slot.value);
            self.collect(root, next, depth + 1, visited, offsets)?;
            offsets.pop();
        }
        Ok(())
    }

    fn inspect(
        &mut self,
        base: usize,
        bytes: &[u8],
        next: &mut Vec<Slot>,
        last: bool,
    ) -> Result<(), String> {
        let module = containing(self.modules, base);
        if last && module.is_none() {
            return Ok(());
        }
        for (i, chunk) in bytes.chunks_exact(WORD).enumerate() {
            let value = usize::from_le_bytes(chunk.try_into().unwrap());
            if matching(self.levels.last().unwrap(), value, self.limit).is_empty() {
                continue;
            }
            let address = base + i * WORD;
            let slot = Slot { address, value };
            if let Some(root) = module {
                self.collect(root, slot, 0, &mut [0; 7], &mut Vec::new())?;
            } else if !last {
                self.bytes_left = self
                    .bytes_left
                    .checked_sub(size_of::<Slot>())
                    .ok_or("中间指针占用过大，请减小层数或偏移")?;
                next.push(slot);
            }
        }
        Ok(())
    }
}

fn scan(
    handle: HANDLE,
    modules: &[ModuleInfo],
    target: usize,
    settings: &BaseFinderSettings,
    progress: &Progress,
) -> Result<Vec<BasePath>, String> {
    if let Some(module) = containing(modules, target) {
        return Ok(vec![BasePath {
            module: module.name.clone(),
            rva: target - module.base,
            offsets: vec![],
        }]);
    }
    let mut search = Search {
        modules,
        levels: vec![vec![Slot {
            address: target,
            value: 0,
        }]],
        paths: vec![],
        limit: settings.max_offset as usize,
        progress,
        bytes_left: 128 * 1024 * 1024,
    };
    let mut buffer = vec![0u8; CHUNK];
    for depth in 1..=settings.max_depth {
        progress.level.store(depth as usize, Ordering::Relaxed);
        let last = depth == settings.max_depth;
        let mut next = Vec::new();
        let mut cursor = 0x10000usize;
        loop {
            progress.check()?;
            let mut info = MEMORY_BASIC_INFORMATION::default();
            let queried = unsafe {
                VirtualQueryEx(
                    handle,
                    Some(cursor as *const _),
                    &mut info,
                    size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if queried == 0 {
                break;
            }
            let start = info.BaseAddress as usize;
            let end = start.saturating_add(info.RegionSize);
            if end <= cursor {
                break;
            }
            cursor = end;
            if info.State != MEM_COMMIT
                || !hack::readable_protection(info.Protect.0)
                || (last && containing(modules, start).is_none())
            {
                continue;
            }
            for base in (start..end).step_by(CHUNK) {
                let len = (end - base).min(CHUNK);
                hack::visit_readable_memory(
                    handle,
                    base,
                    &mut buffer[..len],
                    &progress.cancel,
                    |offset, bytes| search.inspect(base + offset, bytes, &mut next, last),
                )?;
                progress.scanned.fetch_add(len, Ordering::Relaxed);
            }
        }
        if next.is_empty() {
            break;
        }
        search.levels.push(next);
    }
    Ok(search.paths)
}

pub fn run(
    pid: u32,
    settings: &BaseFinderSettings,
    refine: bool,
    progress: &Progress,
) -> Result<Vec<BasePath>, String> {
    progress.check()?;
    let target = usize::try_from(settings.address).map_err(|_| "地址超出范围")?;
    if target == 0 {
        return Err("请填写当前地址".into());
    }
    if !(1..=6).contains(&settings.max_depth) || settings.max_offset > 0x10000 {
        return Err("层数应为 1–6，偏移应为 0–0x10000".into());
    }
    let handle = open(pid)?;
    hack::read_memory_chain_bytes(handle.0, 0, &[target], Some(1))
        .map_err(|_| "当前地址不可读，请确认进程和地址".to_owned())?;
    let mut modules = hack::enumerate_modules(pid);
    modules.sort_unstable_by_key(|m| m.base);
    if modules.is_empty() {
        return Err("无法获取进程模块列表".into());
    }
    let mut paths = if refine {
        settings.paths.as_ref().clone()
    } else {
        scan(handle.0, &modules, target, settings, progress)?
    };
    // A live process can move during a pass. Re-read each chain from the module.
    let mut checked = 0;
    for i in 0..paths.len() {
        progress.check()?;
        let path = &paths[i];
        if refine {
            progress.scanned.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(module) = modules
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(&path.module))
            && path.rva < module.size
            && path.resolve(handle.0, module.base).ok() == Some(target)
        {
            paths.swap(checked, i);
            checked += 1;
        }
    }
    paths.truncate(checked);
    if paths.is_empty() {
        return Err(if refine {
            "没有匹配新地址的路径，已保留原候选"
        } else {
            "未找到路径，可增大层数或偏移"
        }
        .into());
    }
    Ok(paths)
}
