use crate::hack::TargetCoordinateCandidate;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::{
    Foundation::HANDLE,
    System::{
        Diagnostics::Debug::ReadProcessMemory,
        Memory::{
            MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
            PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
            PAGE_WRITECOPY, VirtualQueryEx,
        },
    },
};

const CHUNK_BYTES: usize = 1024 * 1024;
const PAGE_BYTES: usize = 4096;
const CANCELLED: &str = "目标坐标查找已停止";

// Only matching XYZ start addresses survive the initial pass; no float snapshot.
pub struct TargetCoordinateScan {
    addresses: Vec<usize>,
    scanned_float_count: usize,
    center_range: f32,
}

fn cross2(left: [f64; 2], right: [f64; 2]) -> f64 {
    left[0] * right[1] - left[1] * right[0]
}

fn trail_center_fallback(points: &[[f32; 3]]) -> [f32; 3] {
    let area_twice = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64)
        .sum::<f64>();
    if area_twice.abs() > 1e-9 {
        let [center_x, center_y] = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .take(points.len())
            .fold([0.0, 0.0], |mut sum, (a, b)| {
                let cross = a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64;
                sum[0] += (a[0] as f64 + b[0] as f64) * cross;
                sum[1] += (a[1] as f64 + b[1] as f64) * cross;
                sum
            });
        return [
            (center_x / (3.0 * area_twice)) as f32,
            (center_y / (3.0 * area_twice)) as f32,
            points.iter().map(|point| point[2]).sum::<f32>() / points.len() as f32,
        ];
    }
    std::array::from_fn(|axis| {
        points.iter().map(|point| point[axis]).sum::<f32>() / points.len() as f32
    })
}

pub struct TargetTrailGeometry {
    pub center: [f32; 3],
    pub diagonals: Vec<([f32; 3], [f32; 3])>,
}

pub fn trail_geometry(points: &[[f32; 3]]) -> Result<TargetTrailGeometry, String> {
    validate_trail(points)?;
    let mut opposite_lines = Vec::<([f64; 3], [f64; 3])>::new();
    if points.len() % 2 == 0 {
        let half = points.len() / 2;
        for index in 0..half {
            opposite_lines.push((
                points[index].map(f64::from),
                points[index + half].map(f64::from),
            ));
        }
    } else {
        let half = points.len() / 2;
        for index in 0..points.len() {
            let edge_start = (index + half) % points.len();
            let edge_end = (edge_start + 1) % points.len();
            let midpoint = std::array::from_fn(|axis| {
                (points[edge_start][axis] as f64 + points[edge_end][axis] as f64) / 2.0
            });
            opposite_lines.push((points[index].map(f64::from), midpoint));
        }
    }

    let mut intersections = Vec::<[f64; 3]>::new();
    for first in 0..opposite_lines.len() {
        let (a, b) = opposite_lines[first];
        let direction_a = [b[0] - a[0], b[1] - a[1]];
        for (c, d) in opposite_lines.iter().skip(first + 1).copied() {
            let direction_b = [d[0] - c[0], d[1] - c[1]];
            let denominator = cross2(direction_a, direction_b);
            let scale = (direction_a[0].hypot(direction_a[1])
                * direction_b[0].hypot(direction_b[1]))
            .max(1.0);
            if denominator.abs() <= scale * 1e-12 {
                continue;
            }
            let between_starts = [c[0] - a[0], c[1] - a[1]];
            let along_a = cross2(between_starts, direction_b) / denominator;
            let along_b = cross2(between_starts, direction_a) / denominator;
            if !(-1e-9..=1.0 + 1e-9).contains(&along_a) || !(-1e-9..=1.0 + 1e-9).contains(&along_b)
            {
                continue;
            }
            let z_a = a[2] + along_a * (b[2] - a[2]);
            let z_b = c[2] + along_b * (d[2] - c[2]);
            intersections.push([
                a[0] + along_a * direction_a[0],
                a[1] + along_a * direction_a[1],
                (z_a + z_b) / 2.0,
            ]);
        }
    }

    let center = if intersections.is_empty() {
        trail_center_fallback(points)
    } else {
        std::array::from_fn(|axis| {
            (intersections.iter().map(|point| point[axis]).sum::<f64>()
                / intersections.len() as f64) as f32
        })
    };
    Ok(TargetTrailGeometry {
        center,
        diagonals: opposite_lines
            .into_iter()
            .map(|(a, b)| (a.map(|v| v as f32), b.map(|v| v as f32)))
            .collect(),
    })
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err(CANCELLED.to_owned())
    } else {
        Ok(())
    }
}

fn read_into(handle: HANDLE, address: usize, bytes: &mut [u8]) -> bool {
    let mut read = 0;
    unsafe {
        ReadProcessMemory(
            handle,
            address as *const _,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            Some(&mut read),
        )
        .is_ok()
            && read == bytes.len()
    }
}

fn decode_xyz(bytes: &[u8]) -> [f32; 3] {
    std::array::from_fn(|axis| {
        f32::from_le_bytes(bytes[axis * 4..axis * 4 + 4].try_into().unwrap())
    })
}

// Keep eight trailing bytes for XYZ crossing a chunk, page or region boundary.
fn visit_xyz_windows(
    handle: HANDLE,
    start: usize,
    end: usize,
    cancel: &AtomicBool,
    mut visit: impl FnMut(usize, [f32; 3]) -> Result<(), String>,
) -> Result<(), String> {
    let mut buffer = vec![0; (end - start).min(CHUNK_BYTES) + 8];
    let mut address = start;
    while address < end {
        check_cancel(cancel)?;
        let mut prefix = (end - address).min(CHUNK_BYTES);
        let mut length = prefix + 8;
        if !read_into(handle, address, &mut buffer[..length]) {
            prefix = prefix.min(PAGE_BYTES - address % PAGE_BYTES);
            length = prefix + 8;
            if !read_into(handle, address, &mut buffer[..length]) {
                length = prefix;
                if !read_into(handle, address, &mut buffer[..length]) {
                    address += prefix;
                    continue;
                }
            }
        }
        for offset in (0..prefix).step_by(4) {
            if offset % (16 * 1024) == 0 {
                check_cancel(cancel)?;
            }
            if offset + 12 <= length {
                visit(address + offset, decode_xyz(&buffer[offset..offset + 12]))?;
            } else {
                let mut tail = [0; 12];
                if read_into(handle, address + offset, &mut tail) {
                    visit(address + offset, decode_xyz(&tail))?;
                }
            }
        }
        address += prefix;
    }
    Ok(())
}

impl TargetCoordinateScan {
    pub fn scan(
        handle: HANDLE,
        center: [f32; 3],
        range: f32,
        center_range: f32,
        cancel: &AtomicBool,
        mut report: impl FnMut(usize, usize),
    ) -> Result<Self, String> {
        check_cancel(cancel)?;
        if center.iter().any(|value| !value.is_finite())
            || !range.is_finite()
            || !(0.5..=10_000.0).contains(&range)
            || !center_range.is_finite()
            || !(0.5..=10_000.0).contains(&center_range)
        {
            return Err("自身坐标或坐标筛选范围无效".to_owned());
        }
        let mut scan = Self {
            addresses: Vec::new(),
            scanned_float_count: 0,
            center_range,
        };
        let mut cursor = 0x10000usize;
        let mut last_report = std::time::Instant::now();
        report(0, 0);
        loop {
            check_cancel(cancel)?;
            let mut info = MEMORY_BASIC_INFORMATION::default();
            if unsafe {
                VirtualQueryEx(
                    handle,
                    Some(cursor as *const _),
                    &mut info,
                    std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            } == 0
            {
                break;
            }
            let region_end = (info.BaseAddress as usize).saturating_add(info.RegionSize);
            let readable = info.Protect.0 & (PAGE_GUARD.0 | PAGE_NOACCESS.0) == 0
                && matches!(info.Protect.0 & 0xFF,
                    value if value == PAGE_READONLY.0 || value == PAGE_READWRITE.0
                        || value == PAGE_WRITECOPY.0 || value == PAGE_EXECUTE_READ.0
                        || value == PAGE_EXECUTE_READWRITE.0 || value == PAGE_EXECUTE_WRITECOPY.0);
            if info.State == MEM_COMMIT && readable {
                let start = cursor.max(info.BaseAddress as usize).saturating_add(3) & !3;
                visit_xyz_windows(handle, start, region_end & !3, cancel, |address, xyz| {
                    scan.scanned_float_count = scan.scanned_float_count.saturating_add(1);
                    if xyz.iter().zip(center).all(|(value, origin)| {
                        value.is_finite() && (*value - origin).abs() <= range
                    }) {
                        scan.addresses
                            .try_reserve(1)
                            .map_err(|error| format!("保存目标候选地址失败：{error}"))?;
                        scan.addresses.push(address);
                    }
                    if address & 0xFFFF == 0
                        && last_report.elapsed() >= std::time::Duration::from_millis(150)
                    {
                        report(scan.scanned_float_count, scan.addresses.len());
                        last_report = std::time::Instant::now();
                    }
                    Ok(())
                })?;
            }
            if region_end <= cursor {
                break;
            }
            cursor = region_end;
        }
        report(scan.scanned_float_count, scan.addresses.len());
        if scan.addresses.is_empty() {
            return Err("自身坐标范围内没有 XYZ 候选，请扩大初筛范围后重试".to_owned());
        }
        Ok(scan)
    }

    pub fn candidate_count(&self) -> usize {
        self.addresses.len()
    }

    pub fn center_range(&self) -> f32 {
        self.center_range
    }

    pub fn exclude_address(&mut self, address: usize) {
        self.addresses.retain(|candidate| *candidate != address);
    }

    pub fn scanned_float_count(&self) -> usize {
        self.scanned_float_count
    }

    pub fn search_polygon(
        &self,
        handle: HANDLE,
        points: &[[f32; 3]],
        cancel: &AtomicBool,
    ) -> Result<Vec<TargetCoordinateCandidate>, String> {
        check_cancel(cancel)?;
        let center = trail_geometry(points)?.center;
        let mut candidates = Vec::new();
        let mut first = 0;
        while first < self.addresses.len() {
            check_cancel(cancel)?;
            let start = self.addresses[first];
            let mut end = first + 1;
            while end < self.addresses.len() && self.addresses[end] - start < 64 * 1024 {
                end += 1;
            }
            let mut next = first;
            visit_xyz_windows(
                handle,
                start,
                self.addresses[end - 1] + 4,
                cancel,
                |address, xyz| {
                    while next < end && self.addresses[next] < address {
                        next += 1;
                    }
                    if next < end
                        && self.addresses[next] == address
                        && xyz.iter().all(|value| value.is_finite())
                        && (xyz[0] - center[0]).hypot(xyz[1] - center[1]) <= self.center_range
                        && (xyz[2] - center[2]).abs() <= self.center_range
                        && point_in_trail([xyz[0], xyz[1]], points)
                    {
                        candidates.push(TargetCoordinateCandidate {
                            address,
                            coordinate: xyz,
                            distance: ((xyz[0] as f64 - center[0] as f64)
                                .hypot(xyz[1] as f64 - center[1] as f64))
                                as f32,
                        });
                    }
                    Ok(())
                },
            )?;
            first = end;
        }
        candidates.sort_by(|left, right| {
            left.coordinate[2]
                .total_cmp(&right.coordinate[2])
                .then_with(|| left.distance.total_cmp(&right.distance))
                .then_with(|| left.address.cmp(&right.address))
        });
        if candidates.is_empty() {
            return Err(format!(
                "标记点交点 ±{:.1} 范围内没有候选，请调整坐标范围或标记点后重新查找",
                self.center_range
            ));
        }
        Ok(candidates)
    }
}

pub fn validate_trail(points: &[[f32; 3]]) -> Result<(), String> {
    if points.len() < 3 {
        return Err("至少记录 3 个点后才能搜索".to_owned());
    }
    if points.iter().flatten().any(|value| !value.is_finite()) {
        return Err("轨迹坐标无效，请重新记录".to_owned());
    }
    let area = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64)
        .sum::<f64>()
        .abs();
    if area < 0.0001 {
        return Err("轨迹尚未围成区域，请继续记录或删除重复点".to_owned());
    }
    Ok(())
}

fn point_in_trail(point: [f32; 2], points: &[[f32; 3]]) -> bool {
    let [x, y] = point.map(f64::from);
    let mut inside = false;
    let mut previous = points[points.len() - 1];
    for &current in points {
        let [ax, ay] = [previous[0] as f64, previous[1] as f64];
        let [bx, by] = [current[0] as f64, current[1] as f64];
        let cross = (x - ax) * (by - ay) - (y - ay) * (bx - ax);
        if cross.abs() <= 1e-6 * ((bx - ax).hypot(by - ay)).max(1.0)
            && x >= ax.min(bx)
            && x <= ax.max(bx)
            && y >= ay.min(by)
            && y <= ay.max(by)
        {
            return true;
        }
        if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::{
        Memory::{MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree, VirtualProtect},
        Threading::GetCurrentProcess,
    };

    struct TestMemory {
        base: *mut u8,
        length: usize,
    }

    impl TestMemory {
        fn new(length: usize) -> Self {
            let base =
                unsafe { VirtualAlloc(None, length, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) }
                    .cast::<u8>();
            assert!(!base.is_null());
            unsafe { std::ptr::write_bytes(base, 0xFF, length) };
            Self { base, length }
        }

        fn put(&self, offset: usize, xyz: [f32; 3]) -> usize {
            assert!(offset + 12 <= self.length);
            unsafe {
                std::ptr::copy_nonoverlapping(xyz.as_ptr().cast::<u8>(), self.base.add(offset), 12);
            }
            self.base as usize + offset
        }
    }

    impl Drop for TestMemory {
        fn drop(&mut self) {
            unsafe { VirtualFree(self.base.cast(), 0, MEM_RELEASE).unwrap() };
        }
    }

    #[test]
    fn center_circle_filter_uses_diagonal_intersection_and_height() {
        let trail = [
            [-4.0, -4.0, 2.0],
            [4.0, -4.0, 2.0],
            [4.0, 4.0, 6.0],
            [-4.0, 4.0, 6.0],
        ];
        let geometry = trail_geometry(&trail).unwrap();
        assert_eq!(geometry.center, [0.0, 0.0, 4.0]);
        assert_eq!(geometry.diagonals.len(), 2);
        let memory = TestMemory::new(PAGE_BYTES);
        let inside = memory.put(0, [1.0, 1.0, 4.0]);
        let boundary = memory.put(32, [2.0, 0.0, 6.0]);
        let square_corner = memory.put(64, [1.8, 1.8, 4.0]);
        let above = memory.put(96, [0.0, 0.0, 6.1]);
        let scan = TargetCoordinateScan {
            addresses: vec![inside, boundary, square_corner, above],
            scanned_float_count: 4,
            center_range: 2.0,
        };
        let found = scan
            .search_polygon(
                unsafe { GetCurrentProcess() },
                &trail,
                &AtomicBool::new(false),
            )
            .unwrap();
        let addresses = found
            .iter()
            .map(|candidate| candidate.address)
            .collect::<Vec<_>>();
        assert_eq!(addresses, vec![inside, boundary]);
    }

    #[test]
    fn initial_scan_keeps_only_xyz_in_range_and_trail_rereads_those_addresses() {
        let memory = TestMemory::new(PAGE_BYTES);
        let center = [120_123.25, -234_567.5, 345_678.75];
        let inside = memory.put(0, [center[0] + 1.0, center[1] + 1.0, center[2]]);
        let outside = memory.put(32, [center[0] + 11.0, center[1], center[2]]);
        let wrong_z = memory.put(64, [center[0], center[1], center[2] + 11.0]);
        let edge = memory.put(96, [center[0] - 10.0, center[1] + 10.0, center[2] - 10.0]);
        let cancel = AtomicBool::new(false);
        let handle = unsafe { GetCurrentProcess() };
        let scan =
            TargetCoordinateScan::scan(handle, center, 10.0, 10.0, &cancel, |_, _| {}).unwrap();
        assert!(scan.addresses.contains(&inside));
        assert!(scan.addresses.contains(&edge));
        assert!(!scan.addresses.contains(&outside));
        assert!(!scan.addresses.contains(&wrong_z));

        memory.put(0, [center[0] + 2.0, center[1] + 2.0, center[2]]);
        memory.put(32, [center[0] + 1.0, center[1] + 1.0, center[2]]);
        let trail = [
            [center[0] - 5.0, center[1] - 5.0, center[2]],
            [center[0] + 5.0, center[1] - 5.0, center[2]],
            [center[0] + 5.0, center[1] + 5.0, center[2]],
            [center[0] - 5.0, center[1] + 5.0, center[2]],
        ];
        let found = scan.search_polygon(handle, &trail, &cancel).unwrap();
        let live = found
            .iter()
            .find(|candidate| candidate.address == inside)
            .unwrap();
        assert_eq!(live.coordinate[0], center[0] + 2.0);
        assert!(
            !found
                .iter()
                .any(|candidate| candidate.address == outside || candidate.address == edge)
        );
        assert!(
            found
                .windows(2)
                .all(|pair| pair[0].distance <= pair[1].distance)
        );
    }

    #[test]
    fn more_than_eight_million_candidates_can_continue_to_trail_search() {
        let count = 8 * 1024 * 1024 + 1;
        let memory = TestMemory::new(count * 12);
        let center = [456_123.25, -567_234.5, 678_345.75];
        for index in 0..count {
            memory.put(index * 12, center);
        }
        let handle = unsafe { GetCurrentProcess() };
        let cancel = AtomicBool::new(false);
        let scan =
            TargetCoordinateScan::scan(handle, center, 0.5, 0.5, &cancel, |_, _| {}).unwrap();
        assert!(scan.candidate_count() >= count);
        let last_address = memory.base as usize + (count - 1) * 12;
        assert!(scan.addresses.binary_search(&last_address).is_ok());

        // Move one of the saved candidates into a new enclosure before filtering.
        let moved = [center[0] + 100.0, center[1] + 100.0, center[2]];
        memory.put((count - 1) * 12, moved);
        let trail = [
            [moved[0] - 1.0, moved[1] - 1.0, moved[2]],
            [moved[0] + 1.0, moved[1] - 1.0, moved[2]],
            [moved[0] + 1.0, moved[1] + 1.0, moved[2]],
            [moved[0] - 1.0, moved[1] + 1.0, moved[2]],
        ];
        let found = scan.search_polygon(handle, &trail, &cancel).unwrap();
        assert!(found.iter().any(|candidate| {
            candidate.address == last_address && candidate.coordinate == moved
        }));
        assert!(!found.iter().any(|candidate| candidate.coordinate == center));
    }

    #[test]
    fn xyz_windows_keep_chunk_and_page_boundaries_and_skip_unreadable_pages() {
        let memory = TestMemory::new(CHUNK_BYTES + PAGE_BYTES * 3);
        let chunk = memory.put(CHUNK_BYTES - 4, [101.0, 202.0, 303.0]);
        let page = memory.put(PAGE_BYTES - 4, [101.0, 202.0, 303.0]);
        let after_gap = memory.put(CHUNK_BYTES + PAGE_BYTES * 2, [101.0, 202.0, 303.0]);
        let mut old = PAGE_READWRITE;
        unsafe {
            VirtualProtect(
                memory.base.add(CHUNK_BYTES + PAGE_BYTES).cast(),
                PAGE_BYTES,
                PAGE_NOACCESS,
                &mut old,
            )
            .unwrap();
        }
        let mut found = Vec::new();
        visit_xyz_windows(
            unsafe { GetCurrentProcess() },
            memory.base as usize,
            memory.base as usize + memory.length,
            &AtomicBool::new(false),
            |address, xyz| {
                if xyz == [101.0, 202.0, 303.0] {
                    found.push(address);
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(found, vec![page, chunk, after_gap]);
    }

    #[test]
    fn invalid_trails_and_cancelled_scans_do_not_start_searching() {
        assert!(validate_trail(&[[0.0; 3]; 3]).is_err());
        assert!(validate_trail(&[[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 2.0, 0.0]]).is_err());
        assert!(validate_trail(&[[0.0; 3], [f32::NAN; 3], [1.0; 3]]).is_err());
        let cancel = AtomicBool::new(true);
        assert!(
            TargetCoordinateScan::scan(HANDLE::default(), [1.0; 3], 20.0, 20.0, &cancel, |_, _| {
                panic!("cancelled scan read memory")
            })
            .is_err()
        );
        let scan = TargetCoordinateScan {
            addresses: vec![1],
            scanned_float_count: 1,
            center_range: 0.5,
        };
        assert!(
            scan.search_polygon(HANDLE::default(), &[], &cancel)
                .is_err()
        );
    }

    #[test]
    fn trail_includes_edges_and_supports_concave_shapes_in_both_directions() {
        let mut trail = vec![
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 4.0, 0.0],
            [2.0, 2.0, 0.0],
            [0.0, 4.0, 0.0],
        ];
        for _ in 0..2 {
            assert!(validate_trail(&trail).is_ok());
            assert!(point_in_trail([2.0, 0.0], &trail));
            assert!(point_in_trail([4.0, 4.0], &trail));
            assert!(point_in_trail([1.0, 1.0], &trail));
            assert!(!point_in_trail([2.0, 3.0], &trail));
            trail.reverse();
        }
    }
}
