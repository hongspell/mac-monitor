//! `--probe`：列出全部传感器和可读属性，输出 JSON。
//! `--probe-compare`：对比空闲和满载两份探测结果。
//!
//! 探测是一次性操作，可以慢（全量 SMC 枚举要零点几秒），运行期不调用这里。

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState};
use serde_json::{Map, Value, json};

use crate::ffi::{cf, hid, iokit, power, smc, sysctl};
use crate::sampler::thermal::{self, classify_hid, classify_smc, is_valid_temp};

pub fn run() -> Value {
    let started = Instant::now();
    let mut root = Map::new();
    root.insert("probe_version".into(), json!(1));
    root.insert(
        "unix_time".into(),
        json!(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ),
    );
    root.insert("machine".into(), machine());
    root.insert("cpu_topology".into(), cpu_topology());
    root.insert("hid_temperature".into(), hid_section());
    root.insert("smc".into(), smc_section());
    root.insert("gpu".into(), gpu_section());
    root.insert("battery".into(), battery_section());
    let pi = NSProcessInfo::processInfo();
    root.insert(
        "thermal_state".into(),
        json!(thermal_state_name(pi.thermalState())),
    );
    root.insert("low_power_mode".into(), json!(pi.isLowPowerModeEnabled()));
    root.insert("probe_ms".into(), json!(started.elapsed().as_millis()));
    let mut v = Value::Object(root);
    redact_serials(&mut v);
    v
}

/// 探测结果会存进仓库，序列号类字段一律打码。
fn redact_serials(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, val) in m.iter_mut() {
                if k.to_ascii_lowercase().contains("serial") {
                    *val = json!("<redacted>");
                } else {
                    redact_serials(val);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(redact_serials),
        _ => {}
    }
}

fn thermal_state_name(s: NSProcessInfoThermalState) -> &'static str {
    match s {
        NSProcessInfoThermalState::Nominal => "nominal",
        NSProcessInfoThermalState::Fair => "fair",
        NSProcessInfoThermalState::Serious => "serious",
        NSProcessInfoThermalState::Critical => "critical",
        _ => "unknown",
    }
}

fn machine() -> Value {
    json!({
        "hw.model": sysctl::string("hw.model"),
        "cpu_brand": sysctl::string("machdep.cpu.brand_string"),
        "os_product_version": sysctl::string("kern.osproductversion"),
        "os_build": sysctl::string("kern.osversion"),
        "kernel": sysctl::string("kern.version"),
        "memsize_bytes": sysctl::int("hw.memsize"),
        "pagesize": sysctl::int("hw.pagesize"),
        "ncpu": sysctl::int("hw.ncpu"),
    })
}

fn cpu_topology() -> Value {
    let nlevels = sysctl::int("hw.nperflevels").unwrap_or(0);
    let levels: Vec<Value> = (0..nlevels)
        .map(|i| {
            json!({
                "level": i,
                "name": sysctl::string(&format!("hw.perflevel{i}.name")),
                "logicalcpu": sysctl::int(&format!("hw.perflevel{i}.logicalcpu")),
                "physicalcpu": sysctl::int(&format!("hw.perflevel{i}.physicalcpu")),
                "l2cachesize": sysctl::int(&format!("hw.perflevel{i}.l2cachesize")),
                "cpusperl2": sysctl::int(&format!("hw.perflevel{i}.cpusperl2")),
            })
        })
        .collect();

    // IODeviceTree:/cpus 下每个核一个节点。
    let mut nodes = Vec::new();
    if let Some(cpus) = iokit::entry_from_path("IODeviceTree:/cpus") {
        for child in cpus.children("IODeviceTree") {
            let mut m = Map::new();
            m.insert("name".into(), json!(child.name()));
            for key in [
                "cluster-type",
                "logical-cpu-id",
                "cpu-id",
                "logical-cluster-id",
                "cluster-id",
                "reg",
            ] {
                if let Some(v) = child.property(key) {
                    m.insert(key.into(), cf::to_json(&v));
                }
            }
            nodes.push(Value::Object(m));
        }
    }
    json!({ "nperflevels": nlevels, "perflevels": levels, "iodevicetree_cpus": nodes })
}

fn hid_section() -> Value {
    let t0 = Instant::now();
    match hid::scan_temperatures() {
        Ok(scan) => {
            let total_us: u128 = scan.sensors.iter().map(|s| s.read_us).sum();
            let n = scan.sensors.len().max(1) as u128;
            let names: Vec<String> = scan.sensors.iter().map(|s| s.name.clone()).collect();
            let ids = thermal::dedupe_ids(&names);
            let sensors: Vec<Value> = scan
                .sensors
                .iter()
                .zip(ids)
                .map(|(s, id)| {
                    json!({
                        "id": id,
                        "name": s.name,
                        "kind": classify_hid(&s.name),
                        "location_id": s.location_id,
                        "value_c": s.value,
                        "valid": s.value.is_some_and(is_valid_temp),
                        "read_us": s.read_us,
                    })
                })
                .collect();
            let valid = sensors.iter().filter(|s| s["valid"] == json!(true)).count();
            json!({
                "ok": true,
                "service_count": scan.services,
                "valid_count": valid,
                "read_total_us": total_us,
                "read_avg_us": total_us / n,
                "scan_ms": t0.elapsed().as_millis(),
                "sensors": sensors,
            })
        }
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

fn smc_section() -> Value {
    let smc = match smc::Smc::open() {
        Ok(s) => s,
        Err(e) => return json!({ "opened": false, "error": e }),
    };
    let Some(count) = smc.key_count() else {
        return json!({ "opened": true, "service": smc.service_name, "error": "读不到 #KEY" });
    };
    let t0 = Instant::now();
    let flt = smc::fourcc("flt ").unwrap_or(0);
    let mut temps = Vec::new();
    let mut power_keys = Vec::new();
    let mut type_hist: std::collections::BTreeMap<String, u32> = Default::default();
    let mut failed_index = 0u32;
    for i in 0..count {
        let Some(key) = smc.key_at(i) else {
            failed_index += 1;
            continue;
        };
        let name = smc::fourcc_to_string(key);
        let Some(info) = smc.key_info(key) else {
            continue;
        };
        *type_hist
            .entry(smc::fourcc_to_string(info.kind))
            .or_default() += 1;
        let first = name.as_bytes().first().copied();
        if info.kind == flt && (first == Some(b'T') || first == Some(b'P')) {
            let value = smc.read(key).and_then(|(i, b)| smc::decode(i.kind, &b));
            if first == Some(b'T') {
                temps.push(json!({
                    "key": name,
                    "kind": classify_smc(&name),
                    "value_c": value,
                    "valid": value.is_some_and(is_valid_temp),
                }));
            } else {
                power_keys.push(json!({ "key": name, "value": value }));
            }
        }
    }
    let enumerate_ms = t0.elapsed().as_millis();

    // 单独按名字读几个关心的键，并测单次读取耗时。
    let mut named = Map::new();
    for k in [
        "PSTR", "PDTR", "PPBR", "PHPC", "PZ0E", "B0TE", "B0AV", "B0AC",
    ] {
        let t = Instant::now();
        let r = smc::fourcc(k).and_then(|key| smc.read(key));
        let us = t.elapsed().as_micros();
        named.insert(
            k.into(),
            match r {
                Some((info, bytes)) => json!({
                    "type": smc::fourcc_to_string(info.kind),
                    "size": info.size,
                    "raw_hex": cf::hex(&bytes),
                    "value": smc::decode(info.kind, &bytes),
                    "read_us": us,
                }),
                None => json!({ "present": false }),
            },
        );
    }
    let valid = temps.iter().filter(|t| t["valid"] == json!(true)).count();
    json!({
        "opened": true,
        "service": smc.service_name,
        "key_count": count,
        "index_read_failures": failed_index,
        "enumerate_ms": enumerate_ms,
        "type_histogram": type_hist,
        "temperature_key_count": temps.len(),
        "temperature_valid_count": valid,
        "temperature_keys": temps,
        "power_flt_keys": power_keys,
        "named_keys": named,
    })
}

fn gpu_section() -> Value {
    let list: Vec<Value> = iokit::matching_services("IOAccelerator")
        .iter()
        .map(|svc| {
            let stats = svc
                .property("PerformanceStatistics")
                .map(|v| cf::to_json(&v));
            let keys: Vec<String> = match &stats {
                Some(Value::Object(m)) => m.keys().cloned().collect(),
                _ => Vec::new(),
            };
            json!({
                "class": svc.class(),
                "name": svc.name(),
                "model": svc.property("model").map(|v| cf::to_json(&v)),
                "gpu_core_count": svc.property("gpu-core-count").map(|v| cf::to_json(&v)),
                "performance_statistics_keys": keys,
                "performance_statistics": stats,
            })
        })
        .collect();
    Value::Array(list)
}

fn battery_section() -> Value {
    let regs = iokit::matching_services("AppleSmartBattery");
    let registry = regs
        .first()
        .and_then(|b| b.properties())
        .map(|d| cf::dict_to_json(&d));
    let (keys, selected, has_temp) = match &registry {
        Some(Value::Object(m)) => {
            let mut sel = Map::new();
            for k in [
                "CycleCount",
                "DesignCapacity",
                "AppleRawMaxCapacity",
                "NominalChargeCapacity",
                "AppleRawCurrentCapacity",
                "CurrentCapacity",
                "MaxCapacity",
                "Voltage",
                "AppleRawBatteryVoltage",
                "Amperage",
                "InstantAmperage",
                "IsCharging",
                "ExternalConnected",
                "FullyCharged",
                "Temperature",
                "VirtualTemperature",
                "BatteryHealth",
                "PowerTelemetryData",
                "AdapterDetails",
            ] {
                if let Some(v) = m.get(k) {
                    sel.insert(k.into(), v.clone());
                }
            }
            (
                m.keys().cloned().collect::<Vec<_>>(),
                Value::Object(sel),
                m.contains_key("Temperature"),
            )
        }
        _ => (Vec::new(), Value::Null, false),
    };
    json!({
        "registry_found": !regs.is_empty(),
        "registry_has_Temperature": has_temp,
        "registry_keys": keys,
        "registry_selected": selected,
        "registry_full": registry,
        "power_sources": power::power_sources(),
    })
}

/// 从探测 JSON 里取出 (id, 读数) 列表。
fn extract(v: &Value, section: &str, list: &str, id_key: &str) -> Vec<(String, Option<f64>)> {
    v[section][list]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| {
                    (
                        s[id_key].as_str().unwrap_or("").to_string(),
                        s["value_c"].as_f64(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn compare(idle: &Value, load: &Value) -> Value {
    let hid = thermal::compare(
        "hid",
        &extract(idle, "hid_temperature", "sensors", "id"),
        &extract(load, "hid_temperature", "sensors", "id"),
        classify_hid,
    );
    let smc = thermal::compare(
        "smc",
        &extract(idle, "smc", "temperature_keys", "key"),
        &extract(load, "smc", "temperature_keys", "key"),
        classify_smc,
    );
    let summarize = |rows: &[thermal::CompareRow]| {
        let mut m = Map::new();
        for v in [
            thermal::Verdict::Responsive,
            thermal::Verdict::Weak,
            thermal::Verdict::Static,
            thermal::Verdict::Invalid,
        ] {
            let name = serde_json::to_value(v).unwrap_or(Value::Null);
            let n = rows.iter().filter(|r| r.verdict == v).count();
            m.insert(name.as_str().unwrap_or("?").to_string(), json!(n));
        }
        Value::Object(m)
    };
    json!({
        "hid_summary": summarize(&hid),
        "smc_summary": summarize(&smc),
        "hid": hid,
        "smc": smc,
        "thermal_state": { "idle": idle["thermal_state"], "load": load["thermal_state"] },
        "smc_named_keys": { "idle": idle["smc"]["named_keys"], "load": load["smc"]["named_keys"] },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serials_are_redacted() {
        let mut v = json!({"Serial": "ABC", "a": [{"Hardware Serial Number": "X", "n": 1}], "SerialInfo": {"x": 1}});
        redact_serials(&mut v);
        assert_eq!(v["Serial"], json!("<redacted>"));
        assert_eq!(v["a"][0]["Hardware Serial Number"], json!("<redacted>"));
        assert_eq!(v["a"][0]["n"], json!(1));
        assert_eq!(v["SerialInfo"], json!("<redacted>"));
    }

    #[test]
    #[ignore = "需要本机硬件"]
    fn probe_finds_temperatures() {
        let v = run();
        let hid_valid = v["hid_temperature"]["valid_count"].as_u64().unwrap_or(0);
        let smc_valid = v["smc"]["temperature_valid_count"].as_u64().unwrap_or(0);
        assert!(hid_valid + smc_valid > 0, "IOHID 和 SMC 都没有有效温度");
        if let Some(p) = v["smc"]["named_keys"]["PSTR"]["value"].as_f64() {
            assert!((0.5..200.0).contains(&p), "PSTR = {p} W 超出合理范围");
        }
    }
}
