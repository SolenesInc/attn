//! The system's reports that the network changed, from the Network framework's path monitor.

use std::ffi::{c_char, c_void};

use block2::RcBlock;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> *mut c_void;
    fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
    fn nw_path_monitor_set_update_handler(
        monitor: *mut c_void,
        handler: &block2::Block<dyn Fn(*mut c_void)>,
    );
    fn nw_path_monitor_start(monitor: *mut c_void);
    fn nw_path_monitor_cancel(monitor: *mut c_void);
    fn nw_release(object: *mut c_void);
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *mut c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
}

/// Hears the network change until dropped.
pub struct NetworkWatch {
    monitor: *mut c_void,
    queue: *mut c_void,
}

/// Calls `changed` on a queue of its own each time the system's network path changes, and once
/// as the watch starts.
pub fn watch(changed: impl Fn() + Send + Sync + 'static) -> NetworkWatch {
    let handler = RcBlock::new(move |_path: *mut c_void| changed());
    unsafe {
        let queue = dispatch_queue_create(c"attn.network".as_ptr(), std::ptr::null_mut());
        let monitor = nw_path_monitor_create();
        nw_path_monitor_set_queue(monitor, queue);
        nw_path_monitor_set_update_handler(monitor, &handler);
        nw_path_monitor_start(monitor);
        NetworkWatch { monitor, queue }
    }
}

impl Drop for NetworkWatch {
    fn drop(&mut self) {
        unsafe {
            nw_path_monitor_cancel(self.monitor);
            nw_release(self.monitor);
            dispatch_release(self.queue);
        }
    }
}
