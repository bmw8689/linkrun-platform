//! DeviceManager：硬件资源调度。最小验证版只做 serial（串口），
//! 但整张表的字段和生命周期是按「以后加蓝牙/GPIO 不改结构」来设计的。

use crate::error::{ErrorCode, LrError};
use serialport::{SerialPort, SerialPortInfo};
use std::collections::HashMap;
use std::time::Duration;

pub const DEFAULT_TIMEOUT_MS: u128 = 60_000;

#[derive(Debug, Clone)]
pub struct DeviceRec {
    pub device_key: String,
    pub device_type: &'static str,
    pub owner_app: String,
    pub owner_app_name: String,
    pub owner_session: String,
    pub handle: String,
    pub acquired_ms: u128,
    pub timeout_ms: u128,
}

impl DeviceRec {
    pub fn is_expired(&self, now_ms: u128) -> bool {
        now_ms.saturating_sub(self.acquired_ms) > self.timeout_ms
    }
}

#[derive(Default)]
pub struct DeviceTable {
    map: HashMap<String, DeviceRec>,
}

impl DeviceTable {
    pub fn ns(&self) -> usize {
        self.map.len()
    }

    pub fn get(&self, key: &str) -> Option<&DeviceRec> {
        self.map.get(key)
    }

    /// 占用设备。已被别人占着就返回 E_DEVICE_BUSY，并把占用方名字带上，方便提示。
    pub fn acquire(
        &mut self,
        key: &str,
        kind: &'static str,
        app_id: &str,
        app_name: &str,
        session_id: &str,
        handle: &str,
        timeout_ms: u128,
    ) -> Result<(), LrError> {
        if let Some(rec) = self.map.get(key) {
            return Err(LrError::new(
                ErrorCode::DeviceBusy,
                format!("{} 正被「{}」占用，请先在那边关闭，或等超时自动释放", key, rec.owner_app_name),
            ));
        }
        self.map.insert(
            key.to_string(),
            DeviceRec {
                device_key: key.to_string(),
                device_type: kind,
                owner_app: app_id.to_string(),
                owner_app_name: app_name.to_string(),
                owner_session: session_id.to_string(),
                handle: handle.to_string(),
                acquired_ms: crate::now_ms(),
                timeout_ms,
            },
        );
        Ok(())
    }

    pub fn release(&mut self, key: &str) -> Option<DeviceRec> {
        self.map.remove(key)
    }

    /// 会话结束时按会话批量释放，返回被释放的 key。
    pub fn release_session(&mut self, session_id: &str) -> Vec<DeviceRec> {
        let keys: Vec<String> = self
            .map
            .values()
            .filter(|r| r.owner_session == session_id)
            .map(|r| r.device_key.clone())
            .collect();
        keys.iter().filter_map(|k| self.map.remove(k)).collect()
    }

    /// 超时回收：应用卡死没 close，也能自动腾出来。
    pub fn reap(&mut self, now_ms: u128) -> Vec<DeviceRec> {
        let keys: Vec<String> = self
            .map
            .values()
            .filter(|r| r.is_expired(now_ms))
            .map(|r| r.device_key.clone())
            .collect();
        keys.iter().filter_map(|k| self.map.remove(k)).collect()
    }

    /// 快照，用于心跳续期和展示
    pub fn snapshot(&self) -> Vec<DeviceRec> {
        self.map.values().cloned().collect()
    }

    /// 心跳：刷新占用时间戳，让超时回收只收拾真卡死的应用
    pub fn touch(&mut self, key: &str) {
        if let Some(r) = self.map.get_mut(key) {
            r.acquired_ms = crate::now_ms();
        }
    }

    /// 列表展示用：每个口是否被占
    pub fn owner_of(&self, key: &str) -> Option<String> {
        self.map.get(key).map(|r| r.owner_app_name.clone())
    }
}

/// 已打开的真实串口。句柄 → 端口对象 + 归属。
/// port 包一层 Mutex，这样读数据时可以先把表锁放掉，不堵别的应用。
pub struct PortEntry {
    pub session_id: String,
    pub app_id: String,
    pub device_key: String,
    pub port: std::sync::Arc<std::sync::Mutex<Box<dyn SerialPort>>>,
}

/// 枚举本机串口，只给名字和类型，不给内部细节。
pub fn list_ports() -> Vec<(String, String)> {
    match serialport::available_ports() {
        Ok(list) => list
            .into_iter()
            .map(|p| {
                let kind = kind_of(&p);
                (p.port_name, kind)
            })
            .collect(),
        Err(_) => vec![],
    }
}

fn kind_of(info: &SerialPortInfo) -> String {
    match &info.port_type {
        serialport::SerialPortType::UsbPort(_) => "usb".into(),
        serialport::SerialPortType::PciPort => "pci".into(),
        serialport::SerialPortType::BluetoothPort => "bluetooth".into(),
        serialport::SerialPortType::Unknown => "unknown".into(),
    }
}

/// 开串口。读超时固定 20ms：这样 read 能按 deadline 自己循环，
/// 不会因为端口阻塞把线程钉死。
pub fn open_port(path: &str, baud: u32) -> Result<Box<dyn SerialPort>, LrError> {
    serialport::new(path, baud)
        .timeout(Duration::from_millis(20))
        .open()
        .map_err(|e| {
            let msg = e.to_string();
            if msg.to_lowercase().contains("busy") || msg.to_lowercase().contains("permission") {
                LrError::new(ErrorCode::DeviceBusy, format!("{} 打不开：{}", path, msg))
            } else {
                LrError::new(ErrorCode::DeviceNotFound, format!("{} 打不开：{}", path, msg))
            }
        })
}

/// 按 deadline 循环读到有数据或超时为止。
pub fn read_until(port: &mut dyn SerialPort, timeout_ms: u64) -> Result<Vec<u8>, LrError> {
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(1));
    let mut out = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        match port.read(&mut buf) {
            Ok(0) => {
                if std::time::Instant::now() >= deadline {
                    break;
                }
            }
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                // 拿满一屏就先回去，前端会再来要
                if out.len() >= 4096 {
                    break;
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {
                if std::time::Instant::now() >= deadline {
                    break;
                }
            }
            Err(e) => return Err(LrError::new(ErrorCode::Internal, format!("读串口失败：{}", e))),
        }
    }
    Ok(out)
}
