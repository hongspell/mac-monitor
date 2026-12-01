//! AppleSMC 用户客户端（未公开接口）。
//!
//! 参数结构与选择子参照 vladkens/macmon（MIT）和 exelban/stats（MIT）的公开实现，
//! 这里是按其布局重写，没有直接复制代码。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use super::iokit::{IoConnect, IoObject, matching_services};

const SELECTOR: u32 = 2;
const CMD_READ_BYTES: u8 = 5;
const CMD_READ_INDEX: u8 = 8;
const CMD_READ_KEYINFO: u8 = 9;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct KeyDataVer {
    major: u8,
    minor: u8,
    build: u8,
    reserved: u8,
    release: u16,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct PLimitData {
    version: u16,
    length: u16,
    cpu_p_limit: u32,
    gpu_p_limit: u32,
    mem_p_limit: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct RawKeyInfo {
    data_size: u32,
    data_type: u32,
    data_attributes: u8,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct KeyData {
    key: u32,
    vers: KeyDataVer,
    p_limit_data: PLimitData,
    key_info: RawKeyInfo,
    result: u8,
    status: u8,
    data8: u8,
    data32: u32,
    bytes: [u8; 32],
}

const _: () = assert!(std::mem::size_of::<KeyData>() == 80);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInfo {
    pub size: u32,
    pub kind: u32,
}

/// 打开的 SMC 连接。
pub struct Smc {
    conn: IoConnect,
    pub service_name: String,
    /// 运行期按名读取时缓存 KeyInfo，每个键只问一次（读取开销约减半）。
    infos: RefCell<HashMap<u32, KeyInfo>>,
}

impl Smc {
    /// Apple Silicon 上有多个 AppleSMC 类的服务，只有 AppleSMCKeysEndpoint 能读键；
    /// 先试它，再试其余的。
    pub fn open() -> Result<Smc, String> {
        let services: Vec<(IoObject, String)> = matching_services("AppleSMC")
            .into_iter()
            .map(|s| {
                let n = s.name().unwrap_or_default();
                (s, n)
            })
            .collect();
        if services.is_empty() {
            return Err("没有找到 AppleSMC 服务".into());
        }
        let mut order: Vec<&(IoObject, String)> = services.iter().collect();
        order.sort_by_key(|(_, n)| n != "AppleSMCKeysEndpoint");
        let mut errors = Vec::new();
        for (svc, name) in order {
            match IoConnect::open(svc, 0) {
                Ok(conn) => {
                    let smc = Smc {
                        conn,
                        service_name: name.clone(),
                        infos: RefCell::new(HashMap::new()),
                    };
                    // 能读出 #KEY 才算可用。
                    if smc.key_count().is_some() {
                        return Ok(smc);
                    }
                    errors.push(format!("{name}: 打开成功但读不到 #KEY"));
                }
                Err(kr) => errors.push(format!("{name}: IOServiceOpen 返回 {kr:#x}")),
            }
        }
        Err(errors.join("; "))
    }

    fn call(&self, input: &KeyData) -> Option<KeyData> {
        let mut out = KeyData::default();
        let mut out_size = std::mem::size_of::<KeyData>();
        // SAFETY: 输入输出都是 80 字节的 repr(C) 结构。
        let kr = unsafe {
            super::iokit::IOConnectCallStructMethod(
                self.conn.0,
                SELECTOR,
                (input as *const KeyData).cast::<c_void>(),
                std::mem::size_of::<KeyData>(),
                (&mut out as *mut KeyData).cast::<c_void>(),
                &mut out_size,
            )
        };
        (kr == 0 && out.result == 0).then_some(out)
    }

    pub fn key_info(&self, key: u32) -> Option<KeyInfo> {
        let input = KeyData {
            key,
            data8: CMD_READ_KEYINFO,
            ..Default::default()
        };
        let out = self.call(&input)?;
        Some(KeyInfo {
            size: out.key_info.data_size,
            kind: out.key_info.data_type,
        })
    }

    pub fn read(&self, key: u32) -> Option<(KeyInfo, Vec<u8>)> {
        let info = self.key_info(key)?;
        self.read_with(key, info)
    }

    fn read_with(&self, key: u32, info: KeyInfo) -> Option<(KeyInfo, Vec<u8>)> {
        let input = KeyData {
            key,
            key_info: RawKeyInfo {
                data_size: info.size,
                ..Default::default()
            },
            data8: CMD_READ_BYTES,
            ..Default::default()
        };
        let out = self.call(&input)?;
        let n = (info.size as usize).min(32);
        Some((info, out.bytes[..n].to_vec()))
    }

    /// 运行期读取：KeyInfo 走缓存，解码成数值。读不到（含键不存在）返回 None。
    pub fn read_value(&self, key: u32) -> Option<f64> {
        let cached = self.infos.borrow().get(&key).copied();
        let info = match cached {
            Some(i) => i,
            None => {
                let i = self.key_info(key)?;
                self.infos.borrow_mut().insert(key, i);
                i
            }
        };
        let (info, bytes) = self.read_with(key, info)?;
        decode(info.kind, &bytes)
    }

    pub fn key_at(&self, index: u32) -> Option<u32> {
        let input = KeyData {
            data8: CMD_READ_INDEX,
            data32: index,
            ..Default::default()
        };
        self.call(&input).map(|o| o.key)
    }

    pub fn key_count(&self) -> Option<u32> {
        let (_, b) = self.read(fourcc("#KEY")?)?;
        // #KEY 是 ui32，大端。
        let arr: [u8; 4] = b.get(..4)?.try_into().ok()?;
        Some(u32::from_be_bytes(arr))
    }
}

/// 把 4 个 ASCII 字符编码成 SMC 键（大端）。
pub fn fourcc(s: &str) -> Option<u32> {
    let b = s.as_bytes();
    if b.len() != 4 {
        return None;
    }
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn fourcc_to_string(v: u32) -> String {
    v.to_be_bytes()
        .iter()
        .map(|&c| {
            if c.is_ascii_graphic() || c == b' ' {
                c as char
            } else {
                '?'
            }
        })
        .collect()
}

/// 按类型解码数值。Apple Silicon 上 flt 和整数都是小端（第 0 期实测：B0AV 按小端得 12064 mV，
/// 与注册表电压一致）。唯一例外是 #KEY，按大端读，见 `key_count`。
pub fn decode(kind: u32, bytes: &[u8]) -> Option<f64> {
    match fourcc_to_string(kind).as_str() {
        "flt " => Some(f32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as f64),
        "ui8 " => bytes.first().map(|&v| v as f64),
        "ui16" => Some(u16::from_le_bytes(bytes.get(..2)?.try_into().ok()?) as f64),
        "ui32" => Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as f64),
        "si8 " => bytes.first().map(|&v| v as i8 as f64),
        "si16" => Some(i16::from_le_bytes(bytes.get(..2)?.try_into().ok()?) as f64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourcc_roundtrip() {
        assert_eq!(fourcc("#KEY"), Some(0x234B_4559));
        assert_eq!(fourcc_to_string(0x234B_4559), "#KEY");
        assert_eq!(
            fourcc("PSTR").map(fourcc_to_string).as_deref(),
            Some("PSTR")
        );
        assert_eq!(fourcc("TOOLONG"), None);
        assert_eq!(fourcc("abc"), None);
    }

    #[test]
    fn decode_flt_little_endian() {
        let kind = fourcc("flt ").unwrap_or(0);
        let b = 42.5f32.to_le_bytes();
        assert_eq!(decode(kind, &b), Some(42.5));
        assert_eq!(decode(kind, &b[..2]), None);
    }

    #[test]
    fn decode_ints() {
        assert_eq!(decode(fourcc("ui8 ").unwrap_or(0), &[7]), Some(7.0));
        assert_eq!(
            decode(fourcc("ui16").unwrap_or(0), &[0x2f, 0x20]),
            Some(8239.0)
        );
        assert_eq!(decode(fourcc("ui16").unwrap_or(0), &[1, 2]), Some(513.0));
        assert_eq!(
            decode(fourcc("ui32").unwrap_or(0), &[0, 1, 0, 0]),
            Some(256.0)
        );
        assert_eq!(
            decode(fourcc("si16").unwrap_or(0), &[0x8b, 0xfe]),
            Some(-373.0)
        );
        assert_eq!(decode(fourcc("si8 ").unwrap_or(0), &[0xff]), Some(-1.0));
        assert_eq!(decode(fourcc("ch8*").unwrap_or(0), &[1]), None);
    }

    #[test]
    fn key_data_is_80_bytes() {
        assert_eq!(std::mem::size_of::<KeyData>(), 80);
        assert_eq!(std::mem::offset_of!(KeyData, key_info), 28);
        assert_eq!(std::mem::offset_of!(KeyData, result), 40);
        assert_eq!(std::mem::offset_of!(KeyData, data8), 42);
        assert_eq!(std::mem::offset_of!(KeyData, data32), 44);
        assert_eq!(std::mem::offset_of!(KeyData, bytes), 48);
    }
}
