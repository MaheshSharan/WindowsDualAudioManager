//! Windows' multimedia scheduler (MMCSS), so audio threads are not starved under load.

use std::io::Error;

#[link(name = "avrt")]
extern "system" {
    fn AvSetMmThreadCharacteristicsW(task: *const u16, task_index: *mut u32) -> isize;
    fn AvSetMmThreadPriority(handle: isize, priority: i32) -> i32;
    fn AvRevertMmThreadCharacteristics(handle: isize) -> i32;
}

const AVRT_PRIORITY_CRITICAL: i32 = 2;

/// Keeps the calling thread registered until dropped. Drop it on the same thread.
pub struct AudioPriority(isize);

impl AudioPriority {
    /// Failure is logged and leaves the thread at normal priority.
    pub fn for_this_thread() -> AudioPriority {
        let task: Vec<u16> = "Pro Audio\0".encode_utf16().collect();
        let mut index = 0;
        // SAFETY: `task` is NUL-terminated and both pointers live through the call.
        let handle = unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &mut index) };
        if handle == 0 {
            log::warn!("no audio thread priority: {}", Error::last_os_error());
        // SAFETY: `handle` was just returned for this thread.
        } else if unsafe { AvSetMmThreadPriority(handle, AVRT_PRIORITY_CRITICAL) } == 0 {
            log::warn!("audio thread priority not raised: {}", Error::last_os_error());
        }
        AudioPriority(handle)
    }
}

impl Drop for AudioPriority {
    fn drop(&mut self) {
        // SAFETY: a non-zero handle came from registering this thread.
        if self.0 != 0 && unsafe { AvRevertMmThreadCharacteristics(self.0) } == 0 {
            log::warn!("could not release thread priority: {}", Error::last_os_error());
        }
    }
}
