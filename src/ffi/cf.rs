//! CoreFoundation 辅助：把 CF 属性列表转换成 serde_json::Value，供探测输出。

use objc2_core_foundation::{
    CFArray, CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use serde_json::{Map, Value};

/// CFData 在 JSON 里最多展开的字节数，超过的只记录长度。
const MAX_DATA_BYTES: usize = 64;

/// 递归转换 CF 对象。未知类型输出占位字符串，不会失败。
pub fn to_json(obj: &CFType) -> Value {
    if let Some(s) = obj.downcast_ref::<CFString>() {
        return Value::String(s.to_string());
    }
    if let Some(b) = obj.downcast_ref::<CFBoolean>() {
        return Value::Bool(b.as_bool());
    }
    if let Some(n) = obj.downcast_ref::<CFNumber>() {
        return number_to_json(n);
    }
    if let Some(d) = obj.downcast_ref::<CFData>() {
        return data_to_json(d);
    }
    if let Some(a) = obj.downcast_ref::<CFArray>() {
        // SAFETY: CF 集合里的元素都是 CFType。
        let a: &CFArray<CFType> = unsafe { a.cast_unchecked() };
        return Value::Array(a.iter().map(|v| to_json(&v)).collect());
    }
    if let Some(d) = obj.downcast_ref::<CFDictionary>() {
        return dict_to_json(d);
    }
    Value::String("<unsupported CF type>".into())
}

pub fn dict_to_json(d: &CFDictionary) -> Value {
    // SAFETY: CF 集合里的键和值都是 CFType。
    let d: &CFDictionary<CFType, CFType> = unsafe { d.cast_unchecked() };
    let (keys, values) = d.to_vecs();
    let mut map = Map::new();
    for (k, v) in keys.iter().zip(values.iter()) {
        let key = match k.downcast_ref::<CFString>() {
            Some(s) => s.to_string(),
            None => format!("{:?}", to_json(k)),
        };
        map.insert(key, to_json(v));
    }
    Value::Object(map)
}

fn number_to_json(n: &CFNumber) -> Value {
    if n.is_float_type() {
        match n.as_f64() {
            Some(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
            None => Value::Null,
        }
    } else {
        n.as_i64().map_or(Value::Null, |i| Value::Number(i.into()))
    }
}

fn data_to_json(d: &CFData) -> Value {
    let bytes = d.to_vec();
    if bytes.len() <= MAX_DATA_BYTES {
        // 短的 data 常是 C 字符串（如 cluster-type = "E\0"），两种形式都给。
        let text: String = bytes
            .iter()
            .take_while(|b| **b != 0)
            .map(|b| *b as char)
            .collect();
        let printable = !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic() || c == ' ');
        let mut m = Map::new();
        m.insert("hex".into(), Value::String(hex(&bytes)));
        if printable {
            m.insert("text".into(), Value::String(text));
        }
        Value::Object(m)
    } else {
        Value::String(format!("<data {} bytes>", bytes.len()))
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 新建一个 CFString。
pub fn cfstr(s: &str) -> CFRetained<CFString> {
    CFString::from_str(s)
}
