// Module quản lý hình học đa màn hình và Per-Monitor V2 DPI trên Windows
use serde::{Deserialize, Serialize};
use std::ptr::null_mut;
use windows_sys::core::BOOL;
use windows_sys::Win32::{
    Foundation::{LPARAM, POINT, RECT},
    Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW, MonitorFromPoint,
        MONITOR_DEFAULTTONEAREST,
    },
    UI::{
        HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
            SetProcessDpiAwarenessContext,
        },
        WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        },
    },
};
use xxhash_rust::xxh3::xxh3_64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn from_win32(r: RECT) -> Self {
        Self {
            x: r.left,
            y: r.top,
            width: (r.right - r.left).max(0),
            height: (r.bottom - r.top).max(0),
        }
    }

    pub fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    #[allow(dead_code)]
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.width && py >= self.y && py < self.y + self.height
    }

    pub fn clamp_subrect(&self, sub: Rect) -> Option<Rect> {
        let left = sub.x.max(self.x);
        let top = sub.y.max(self.y);
        let right = (sub.x + sub.width).min(self.x + self.width);
        let bottom = (sub.y + sub.height).min(self.y + self.height);
        if right > left && bottom > top {
            Some(Rect {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            })
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub index: usize,
    pub id: String,
    pub primary: bool,
    pub bounds: Rect,
    pub work_area: Rect,
    pub dpi_x: u32,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayTopology {
    pub monitors: Vec<MonitorInfo>,
    pub virtual_bounds: Rect,
    pub topology_hash: String,
}

/// Kích hoạt Per-Monitor V2 DPI ngay khi khởi chạy để mọi tọa độ là pixel vật lý chuẩn
pub fn enable_per_monitor_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Liệt kê toàn bộ màn hình vật lý, DPI và phạm vi virtual desktop (hỗ trợ tọa độ âm)
pub fn enumerate_topology() -> DisplayTopology {
    let mut monitors: Vec<MonitorInfo> = Vec::new();

    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _lprect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = unsafe { &mut *(lparam as *mut Vec<MonitorInfo>) };
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;

        if unsafe { GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _ as *mut _) } != 0 {
            let name_len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let device_name = String::from_utf16_lossy(&info.szDevice[..name_len]);

            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let hr = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
            if hr != 0 || dpi_x == 0 {
                dpi_x = 96;
            }

            let primary = (info.monitorInfo.dwFlags & 1) != 0;
            let bounds = Rect::from_win32(info.monitorInfo.rcMonitor);
            let work_area = Rect::from_win32(info.monitorInfo.rcWork);
            let idx = list.len();

            list.push(MonitorInfo {
                index: idx,
                id: device_name,
                primary,
                bounds,
                work_area,
                dpi_x,
                scale_factor: (dpi_x as f64) / 96.0,
            });
        }
        1
    }

    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null_mut(),
            Some(enum_proc),
            &mut monitors as *mut Vec<MonitorInfo> as LPARAM,
        );
    }

    // Sắp xếp màn hình chính lên vị trí 0, sau đó theo trục X -> Y
    monitors.sort_by(|a, b| {
        b.primary
            .cmp(&a.primary)
            .then_with(|| a.bounds.x.cmp(&b.bounds.x))
            .then_with(|| a.bounds.y.cmp(&b.bounds.y))
    });
    for (i, m) in monitors.iter_mut().enumerate() {
        m.index = i;
    }

    let virtual_bounds = unsafe {
        Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
        }
    };

    // Tạo mã băm hình học để DisplayFrameFence phát hiện thay đổi bố cục màn hình
    let mut sig = String::new();
    for m in &monitors {
        sig.push_str(&format!(
            "{}:{},{},{}x{}@{};",
            m.id, m.bounds.x, m.bounds.y, m.bounds.width, m.bounds.height, m.dpi_x
        ));
    }
    let topology_hash = format!("{:016x}", xxh3_64(sig.as_bytes()));

    DisplayTopology {
        monitors,
        virtual_bounds,
        topology_hash,
    }
}

impl DisplayTopology {
    pub fn primary(&self) -> Option<&MonitorInfo> {
        self.monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| self.monitors.first())
    }

    pub fn monitor_by_index(&self, index: Option<usize>) -> Option<&MonitorInfo> {
        match index {
            Some(i) => self.monitors.get(i),
            None => self.primary(),
        }
    }

    #[allow(dead_code)]
    pub fn monitor_for_point(&self, px: i32, py: i32) -> Option<&MonitorInfo> {
        if let Some(m) = self.monitors.iter().find(|m| m.bounds.contains(px, py)) {
            return Some(m);
        }
        unsafe {
            let hmon = MonitorFromPoint(POINT { x: px, y: py }, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _ as *mut _) != 0 {
                let bounds = Rect::from_win32(info.monitorInfo.rcMonitor);
                return self.monitors.iter().find(|m| m.bounds == bounds);
            }
        }
        self.primary()
    }

    /// Chuyển tọa độ chuẩn hóa [0.0..1.0] trên một màn hình sang pixel vật lý tuyệt đối
    pub fn normalized_to_physical(&self, monitor_index: Option<usize>, nx: f64, ny: f64) -> (i32, i32) {
        let bounds = self
            .monitor_by_index(monitor_index)
            .map(|m| m.bounds)
            .unwrap_or(self.virtual_bounds);
        let cx = nx.clamp(0.0, 1.0);
        let cy = ny.clamp(0.0, 1.0);
        let px = bounds.x + (cx * (bounds.width - 1).max(0) as f64).round() as i32;
        let py = bounds.y + (cy * (bounds.height - 1).max(0) as f64).round() as i32;
        (px, py)
    }

    /// Chuyển tọa độ pixel vật lý sang hệ tọa độ MOUSEEVENTF_ABSOLUTE | VIRTUALDESK [0..65535]
    /// Chính xác tuyệt đối trên cả màn hình phụ có tọa độ âm
    pub fn physical_to_sendinput_abs(&self, px: i32, py: i32) -> (i32, i32) {
        let vb = self.virtual_bounds;
        let denom_x = (vb.width - 1).max(1) as f64;
        let denom_y = (vb.height - 1).max(1) as f64;
        let ax = (((px - vb.x) as f64 * 65535.0) / denom_x)
            .round()
            .clamp(0.0, 65535.0) as i32;
        let ay = (((py - vb.y) as f64 * 65535.0) / denom_y)
            .round()
            .clamp(0.0, 65535.0) as i32;
        (ax, ay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_dpi_negative_secondary_mapping_is_exact() {
        // Giả lập đúng hệ máy 2 màn hình: Primary 2560x1440@(0,0) + Secondary 1080x1920@(-1080,-57)
        let topo = DisplayTopology {
            monitors: vec![
                MonitorInfo {
                    index: 0,
                    id: "DISPLAY1".to_string(),
                    primary: true,
                    bounds: Rect {
                        x: 0,
                        y: 0,
                        width: 2560,
                        height: 1440,
                    },
                    work_area: Rect {
                        x: 0,
                        y: 0,
                        width: 2560,
                        height: 1390,
                    },
                    dpi_x: 120,
                    scale_factor: 1.25,
                },
                MonitorInfo {
                    index: 1,
                    id: "DISPLAY2".to_string(),
                    primary: false,
                    bounds: Rect {
                        x: -1080,
                        y: -57,
                        width: 1080,
                        height: 1920,
                    },
                    work_area: Rect {
                        x: -1080,
                        y: -57,
                        width: 1080,
                        height: 1880,
                    },
                    dpi_x: 96,
                    scale_factor: 1.0,
                },
            ],
            virtual_bounds: Rect {
                x: -1080,
                y: -57,
                width: 3640,
                height: 1920,
            },
            topology_hash: "test".to_string(),
        };

        // Góc trên-trái của màn hình phụ (-1080, -57) phải ra (0, 0) trong hệ VIRTUALDESK
        assert_eq!(topo.normalized_to_physical(Some(1), 0.0, 0.0), (-1080, -57));
        assert_eq!(topo.physical_to_sendinput_abs(-1080, -57), (0, 0));

        // Góc dưới-phải màn hình chính (2559, 1439)
        assert_eq!(topo.normalized_to_physical(Some(0), 1.0, 1.0), (2559, 1439));
        let (ax, _) = topo.physical_to_sendinput_abs(2559, 1439);
        assert_eq!(ax, 65535);
    }
}
