//! 各卷容量（第 1 期只做容量；读写速率在第 2 期）。

use serde::Serialize;

use crate::ffi::volume::{self, RawVolume};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VolumeSnap {
    pub name: String,
    pub path: String,
    pub total: u64,
    pub available: u64,
    pub used: u64,
}

/// 丢掉读不到容量的卷，计算已用，启动卷排第一，其余按名字排。
pub fn summarize(raw: Vec<RawVolume>) -> Vec<VolumeSnap> {
    let mut v: Vec<(bool, VolumeSnap)> = raw
        .into_iter()
        .filter_map(|r| {
            let total = r.total.filter(|t| *t > 0)?;
            let available = r.available?.min(total);
            let name = if r.name.is_empty() {
                r.path.clone()
            } else {
                r.name
            };
            Some((
                r.is_root,
                VolumeSnap {
                    name,
                    path: r.path,
                    total,
                    available,
                    used: total - available,
                },
            ))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    v.into_iter().map(|(_, s)| s).collect()
}

pub struct DiskCollector;

impl DiskCollector {
    pub fn sample(&mut self) -> Result<Vec<VolumeSnap>, String> {
        let raw = volume::volumes().ok_or("mountedVolumeURLs 返回空")?;
        let v = summarize(raw);
        if v.is_empty() {
            return Err("没有读到任何卷的容量".into());
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(name: &str, root: bool, total: Option<u64>, avail: Option<u64>) -> RawVolume {
        RawVolume {
            name: name.into(),
            path: format!("/Volumes/{name}"),
            is_root: root,
            total,
            available: avail,
        }
    }

    #[test]
    fn root_first_and_invalid_dropped() {
        let v = summarize(vec![
            raw("Backup", false, Some(1000), Some(400)),
            raw("Macintosh HD", true, Some(500), Some(100)),
            raw("Broken", false, None, Some(1)),
            raw("Zero", false, Some(0), Some(0)),
            raw("Alpha", false, Some(10), Some(20)),
        ]);
        let names: Vec<&str> = v.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Macintosh HD", "Alpha", "Backup"]);
        assert_eq!(v[0].used, 400);
        assert_eq!(v[1].used, 0, "可用大于总量时截断");
    }

    #[test]
    fn empty_name_falls_back_to_path() {
        let mut r = raw("", false, Some(10), Some(5));
        r.path = "/Volumes/X".into();
        assert_eq!(summarize(vec![r])[0].name, "/Volumes/X");
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_has_root_volume() {
        let v = DiskCollector.sample().unwrap_or_default();
        assert!(!v.is_empty());
        assert!(v[0].total > 100_000_000_000);
    }
}
