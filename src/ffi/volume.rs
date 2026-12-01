//! 卷容量：NSFileManager 列出已挂载的可见卷，NSURL 读容量键（与访达口径一致）。

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSArray, NSFileManager, NSNumber, NSString, NSURLResourceKey,
    NSURLVolumeAvailableCapacityForImportantUsageKey, NSURLVolumeIsBrowsableKey,
    NSURLVolumeIsLocalKey, NSURLVolumeIsRootFileSystemKey, NSURLVolumeLocalizedNameKey,
    NSURLVolumeTotalCapacityKey, NSVolumeEnumerationOptions,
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

/// 列出用户可见的卷（跳过隐藏卷和不可浏览的系统卷）。失败返回 None。
pub fn volumes() -> Option<Vec<RawVolume>> {
    autoreleasepool(|_| {
        // SAFETY: 这些是 Foundation 导出的常量，进程内一直有效。
        let (k_name, k_total, k_avail, k_browse, k_root, k_local) = unsafe {
            (
                NSURLVolumeLocalizedNameKey,
                NSURLVolumeTotalCapacityKey,
                NSURLVolumeAvailableCapacityForImportantUsageKey,
                NSURLVolumeIsBrowsableKey,
                NSURLVolumeIsRootFileSystemKey,
                NSURLVolumeIsLocalKey,
            )
        };
        let keys: Retained<NSArray<NSURLResourceKey>> =
            NSArray::from_slice(&[k_name, k_total, k_avail, k_browse, k_root, k_local]);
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
                available: number(values.objectForKey(k_avail)),
            });
        }
        Some(out)
    })
}
