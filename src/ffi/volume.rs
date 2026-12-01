//! 卷容量：NSFileManager 列出已挂载的可见卷，NSURL 读容量键（与访达口径一致）。

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSArray, NSFileManager, NSNumber, NSString, NSURLResourceKey,
    NSURLVolumeAvailableCapacityForImportantUsageKey, NSURLVolumeAvailableCapacityKey,
    NSURLVolumeIsBrowsableKey, NSURLVolumeIsLocalKey, NSURLVolumeIsRootFileSystemKey,
    NSURLVolumeLocalizedNameKey, NSURLVolumeTotalCapacityKey, NSVolumeEnumerationOptions,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawVolume {
    pub name: String,
    pub path: String,
    pub is_root: bool,
    pub total: Option<u64>,
    pub available: Option<u64>,
}

fn number(v: Option<Retained<AnyObject>>) -> Option<u64> {
    let v = v?;
    let n = v.downcast_ref::<NSNumber>()?;
    let x = n.longLongValue();
    (x >= 0).then_some(x as u64)
}

fn flag(v: Option<Retained<AnyObject>>) -> bool {
    v.and_then(|v| v.downcast_ref::<NSNumber>().map(|n| n.boolValue()))
        .unwrap_or(false)
}

/// 可用空间：优先“重要用途可用”（含可清除空间，和访达一致）；它在不支持的文件系统（exFAT、FAT、NTFS 等外接盘）上是 0，
/// 这时用普通的可用空间，否则这类卷会显示成“已用 100%”。
pub fn pick_available(important: Option<u64>, plain: Option<u64>) -> Option<u64> {
    match important {
        Some(v) if v > 0 => Some(v),
        _ => plain.or(important),
    }
}

/// 列出用户可见的卷（跳过隐藏卷和不可浏览的系统卷）。失败返回 None。
pub fn volumes() -> Option<Vec<RawVolume>> {
    autoreleasepool(|_| {
        // SAFETY: 这些是 Foundation 导出的常量，进程内一直有效。
        let (k_name, k_total, k_avail, k_plain, k_browse, k_root, k_local) = unsafe {
            (
                NSURLVolumeLocalizedNameKey,
                NSURLVolumeTotalCapacityKey,
                NSURLVolumeAvailableCapacityForImportantUsageKey,
                NSURLVolumeAvailableCapacityKey,
                NSURLVolumeIsBrowsableKey,
                NSURLVolumeIsRootFileSystemKey,
                NSURLVolumeIsLocalKey,
            )
        };
        let keys: Retained<NSArray<NSURLResourceKey>> =
            NSArray::from_slice(&[k_name, k_total, k_avail, k_plain, k_browse, k_root, k_local]);
        // 枚举时只预取“是否本地、是否可浏览”；网络卷读容量可能阻塞，直接跳过。
        let filter_keys: Retained<NSArray<NSURLResourceKey>> =
            NSArray::from_slice(&[k_browse, k_local]);
        let fm = NSFileManager::defaultManager();
        let urls = fm.mountedVolumeURLsIncludingResourceValuesForKeys_options(
            Some(&filter_keys),
            NSVolumeEnumerationOptions::SkipHiddenVolumes,
        )?;
        let mut out = Vec::new();
        for url in urls.iter() {
            let Ok(f) = url.resourceValuesForKeys_error(&filter_keys) else {
                continue;
            };
            if !flag(f.objectForKey(k_browse)) || !flag(f.objectForKey(k_local)) {
                continue;
            }
            let Ok(values) = url.resourceValuesForKeys_error(&keys) else {
                continue;
            };
            let name = values
                .objectForKey(k_name)
                .and_then(|v| v.downcast_ref::<NSString>().map(|s| s.to_string()))
                .unwrap_or_default();
            let path = url.path().map(|p| p.to_string()).unwrap_or_default();
            out.push(RawVolume {
                name,
                path,
                is_root: flag(values.objectForKey(k_root)),
                total: number(values.objectForKey(k_total)),
                available: pick_available(
                    number(values.objectForKey(k_avail)),
                    number(values.objectForKey(k_plain)),
                ),
            });
        }
        Some(out)
    })
}

#[cfg(test)]
mod tests {
    use super::pick_available;

    #[test]
    fn available_falls_back_when_important_usage_is_zero() {
        assert_eq!(
            pick_available(Some(120), Some(100)),
            Some(120),
            "APFS：用含可清除空间的值"
        );
        assert_eq!(
            pick_available(Some(0), Some(64)),
            Some(64),
            "exFAT：重要用途可用是 0"
        );
        assert_eq!(pick_available(None, Some(64)), Some(64));
        assert_eq!(pick_available(Some(0), None), Some(0));
        assert_eq!(pick_available(None, None), None);
    }
}
