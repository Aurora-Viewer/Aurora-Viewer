//! The threads that call back for a sound device's next buffer (cpal's own,
//! or the system's on macOS): they have a few milliseconds, so nothing may
//! make them sleep. The viewer's allocator asks (allocator/refused.rs).

use std::cell::Cell;

thread_local! {
    // no destructor and nothing to set up: readable inside the allocator
    static DEVICE: Cell<bool> = const { Cell::new(false) };
}

/// Called at the start of each callback: such a thread does nothing else.
#[inline]
pub(crate) fn enter() {
    DEVICE.set(true);
}

/// Whether the calling thread is a sound device's.
pub fn on_device_thread() -> bool {
    DEVICE.get()
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_device_s_thread_is_one() {
        assert!(
            std::thread::spawn(|| {
                super::enter();
                super::on_device_thread()
            })
            .join()
            .unwrap()
        );
        assert!(!super::on_device_thread());
    }
}
