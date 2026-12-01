//! GCD 串行队列（QoS utility）和其上的单个定时器源。

use std::time::Duration;

use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_timer, DispatchObject, DispatchQoS, DispatchQueue, DispatchQueueAttr,
    DispatchRetained, DispatchSource, DispatchTime,
};

/// 采集用的串行队列。
pub fn utility_queue(label: &str) -> DispatchRetained<DispatchQueue> {
    let attr = DispatchQueueAttr::with_qos_class(None, DispatchQoS::Utility, 0);
    DispatchQueue::new(label, Some(&attr))
}

/// 一个重复定时器。创建后处于挂起状态，调 `start` 才开始；Drop 时取消。
pub struct Timer {
    src: DispatchRetained<DispatchSource>,
}

// SAFETY: dispatch 源本身是线程安全的对象。
unsafe impl Send for Timer {}
unsafe impl Sync for Timer {}

impl Timer {
    pub fn new(queue: &DispatchQueue, handler: impl Fn() + Send + Sync + 'static) -> Timer {
        // SAFETY: 计时器类型的 handle 和 mask 都必须为 0；队列有效。
        let src = unsafe {
            DispatchSource::new(
                (&raw const _dispatch_source_type_timer).cast_mut(),
                0,
                0,
                Some(queue),
            )
        };
        let block = RcBlock::new(handler);
        // SAFETY: dispatch 会复制（retain）这个块；块只在 queue 上执行。
        unsafe { src.set_event_handler_with_block(RcBlock::as_ptr(&block)) };
        Timer { src }
    }

    /// 首次在 `first` 之后触发，此后每 `interval` 一次，容差 `leeway`。
    pub fn schedule(&self, first: Duration, interval: Duration, leeway: Duration) {
        let start = DispatchTime::try_from(first).unwrap_or(DispatchTime::NOW);
        self.src
            .set_timer(start, interval.as_nanos() as u64, leeway.as_nanos() as u64);
    }

    pub fn start(&self) {
        self.src.resume();
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.src.cancel();
    }
}
