//! 温度传感器的纯逻辑：名称分类、读数过滤、空闲/满载对比。
//! 不碰系统接口，全部可以单元测试。

use serde::Serialize;

pub const TEMP_MIN_C: f64 = 10.0;
pub const TEMP_MAX_C: f64 = 120.0;

/// 满载相对空闲至少升高这么多，才算“随负载变化”。
pub const RESPONSIVE_DELTA_C: f64 = 5.0;
pub const WEAK_DELTA_C: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SensorKind {
    CpuPerf,
    CpuEff,
    Gpu,
    Soc,
    PmuDie,
    Ssd,
    Battery,
    Other,
}

/// 有效温度：10–120 °C 之间的有限值。
pub fn is_valid_temp(v: f64) -> bool {
    v.is_finite() && (TEMP_MIN_C..=TEMP_MAX_C).contains(&v)
}

/// IOHID 传感器名称分类（名称由系统给出）。
pub fn classify_hid(name: &str) -> SensorKind {
    let n = name.to_ascii_lowercase();
    if n.starts_with("pacc") {
        SensorKind::CpuPerf
    } else if n.starts_with("eacc") {
        SensorKind::CpuEff
    } else if n.starts_with("gpu") {
        SensorKind::Gpu
    } else if n.starts_with("soc") {
        SensorKind::Soc
    } else if n.contains("tdie") {
        SensorKind::PmuDie
    } else if n.contains("nand") {
        SensorKind::Ssd
    } else if n.contains("battery") || n.contains("gas gauge") {
        SensorKind::Battery
    } else {
        SensorKind::Other
    }
}

/// SMC 温度键按前缀粗分。键名随芯片而异，这里只是启发式，最终选择看实测对比。
pub fn classify_smc(key: &str) -> SensorKind {
    match key.get(..2) {
        Some("Tp") => SensorKind::CpuPerf,
        Some("Te") => SensorKind::CpuEff,
        Some("Tg") => SensorKind::Gpu,
        Some("TB") => SensorKind::Battery,
        Some("TH") => SensorKind::Ssd,
        _ => SensorKind::Other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// 两次读数都有效，满载升高 ≥ 5 °C。
    Responsive,
    /// 升高 2–5 °C。
    Weak,
    /// 变化 < 2 °C，可能是占位值或离热源远。
    Static,
    /// 缺失或超出 10–120 °C。
    Invalid,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompareRow {
    pub source: String,
    pub id: String,
    pub kind: SensorKind,
    pub idle: Option<f64>,
    pub load: Option<f64>,
    pub delta: Option<f64>,
    pub verdict: Verdict,
}

pub fn verdict(idle: Option<f64>, load: Option<f64>) -> Verdict {
    match (idle, load) {
        (Some(a), Some(b)) if is_valid_temp(a) && is_valid_temp(b) => {
            let d = b - a;
            if d >= RESPONSIVE_DELTA_C {
                Verdict::Responsive
            } else if d >= WEAK_DELTA_C {
                Verdict::Weak
            } else {
                Verdict::Static
            }
        }
        _ => Verdict::Invalid,
    }
}

/// 名称可能重复（同名多个服务），按出现顺序给重复项加 “#2”、“#3”，保证两份结果能一一对上。
pub fn dedupe_ids(ids: &[String]) -> Vec<String> {
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    ids.iter()
        .map(|id| {
            let c = seen.entry(id.as_str()).or_insert(0);
            *c += 1;
            if *c == 1 {
                id.clone()
            } else {
                format!("{id}#{c}")
            }
        })
        .collect()
}

/// 对比同一来源的空闲和满载读数。结果按 delta 从大到小排序，无效的放最后。
pub fn compare(
    source: &str,
    idle: &[(String, Option<f64>)],
    load: &[(String, Option<f64>)],
    classify: fn(&str) -> SensorKind,
) -> Vec<CompareRow> {
    let mut ids: Vec<String> = idle.iter().map(|(k, _)| k.clone()).collect();
    for (k, _) in load {
        if !ids.contains(k) {
            ids.push(k.clone());
        }
    }
    let find = |set: &[(String, Option<f64>)], id: &str| {
        set.iter().find(|(k, _)| k == id).and_then(|(_, v)| *v)
    };
    let mut rows: Vec<CompareRow> = ids
        .into_iter()
        .map(|id| {
            let a = find(idle, &id);
            let b = find(load, &id);
            let base = id.split('#').next().unwrap_or(&id).to_string();
            CompareRow {
                source: source.to_string(),
                kind: classify(&base),
                delta: match (a, b) {
                    (Some(a), Some(b)) => Some(b - a),
                    _ => None,
                },
                verdict: verdict(a, b),
                idle: a,
                load: b,
                id,
            }
        })
        .collect();
    rows.sort_by(|x, y| {
        let key = |r: &CompareRow| match r.verdict {
            Verdict::Invalid => f64::NEG_INFINITY,
            _ => r.delta.unwrap_or(f64::NEG_INFINITY),
        };
        key(y).total_cmp(&key(x))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_range() {
        assert!(is_valid_temp(10.0));
        assert!(is_valid_temp(120.0));
        assert!(is_valid_temp(45.3));
        assert!(!is_valid_temp(9.99));
        assert!(!is_valid_temp(-4.0));
        assert!(!is_valid_temp(0.0));
        assert!(!is_valid_temp(5.0));
        assert!(!is_valid_temp(120.1));
        assert!(!is_valid_temp(f64::NAN));
        assert!(!is_valid_temp(f64::INFINITY));
    }

    #[test]
    fn classify_hid_names() {
        assert_eq!(classify_hid("pACC MTR Temp Sensor3"), SensorKind::CpuPerf);
        assert_eq!(classify_hid("eACC MTR Temp Sensor0"), SensorKind::CpuEff);
        assert_eq!(classify_hid("GPU MTR Temp Sensor1"), SensorKind::Gpu);
        assert_eq!(classify_hid("SOC MTR Temp Sensor0"), SensorKind::Soc);
        assert_eq!(classify_hid("PMU tdie5"), SensorKind::PmuDie);
        assert_eq!(classify_hid("PMU2 tdie1"), SensorKind::PmuDie);
        assert_eq!(classify_hid("NAND CH0 temp"), SensorKind::Ssd);
        assert_eq!(classify_hid("gas gauge battery"), SensorKind::Battery);
        assert_eq!(classify_hid("PMU tdev1"), SensorKind::Other);
    }

    #[test]
    fn classify_smc_keys() {
        assert_eq!(classify_smc("Tp01"), SensorKind::CpuPerf);
        assert_eq!(classify_smc("Te05"), SensorKind::CpuEff);
        assert_eq!(classify_smc("Tg0f"), SensorKind::Gpu);
        assert_eq!(classify_smc("TB0T"), SensorKind::Battery);
        assert_eq!(classify_smc("TH0x"), SensorKind::Ssd);
        assert_eq!(classify_smc("Ts0P"), SensorKind::Other);
        assert_eq!(classify_smc("T"), SensorKind::Other);
    }

    #[test]
    fn verdicts() {
        assert_eq!(verdict(Some(40.0), Some(60.0)), Verdict::Responsive);
        assert_eq!(verdict(Some(40.0), Some(45.0)), Verdict::Responsive);
        assert_eq!(verdict(Some(40.0), Some(43.0)), Verdict::Weak);
        assert_eq!(verdict(Some(40.0), Some(40.0)), Verdict::Static);
        // 停放核心的占位值
        assert_eq!(verdict(Some(5.0), Some(5.0)), Verdict::Invalid);
        assert_eq!(verdict(Some(0.0), Some(70.0)), Verdict::Invalid);
        assert_eq!(verdict(None, Some(50.0)), Verdict::Invalid);
    }

    #[test]
    fn dedupe() {
        let ids: Vec<String> = ["a", "b", "a", "a"].iter().map(|s| s.to_string()).collect();
        assert_eq!(dedupe_ids(&ids), vec!["a", "b", "a#2", "a#3"]);
    }

    #[test]
    fn compare_sorts_and_classifies() {
        let idle = vec![
            ("pACC MTR Temp Sensor0".to_string(), Some(40.0)),
            ("PMU tdev1".to_string(), Some(30.0)),
            ("eACC MTR Temp Sensor0".to_string(), Some(5.0)),
        ];
        let load = vec![
            ("pACC MTR Temp Sensor0".to_string(), Some(75.0)),
            ("PMU tdev1".to_string(), Some(31.0)),
            ("eACC MTR Temp Sensor0".to_string(), Some(5.0)),
            ("NAND CH0 temp".to_string(), Some(33.0)),
        ];
        let rows = compare("hid", &idle, &load, classify_hid);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].id, "pACC MTR Temp Sensor0");
        assert_eq!(rows[0].verdict, Verdict::Responsive);
        assert_eq!(rows[0].kind, SensorKind::CpuPerf);
        assert_eq!(rows[0].delta, Some(35.0));
        assert_eq!(rows[1].verdict, Verdict::Static);
        assert!(rows[2..].iter().all(|r| r.verdict == Verdict::Invalid));
    }
}
