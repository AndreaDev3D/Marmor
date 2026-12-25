//! Ask the operating system for full speed.

/// Windows 11 takes a program without a window for background work and keeps it on the slow,
/// power-saving cores: a texture bake then takes seven times as long. Say that this one is not.
/// Does nothing elsewhere, and nothing is lost when Windows refuses.
pub fn full_speed() {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        /// `PROCESS_POWER_THROTTLING_STATE`.
        #[repr(C)]
        struct Throttling {
            version: u32,
            control: u32,
            state: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut c_void;
            fn SetProcessInformation(process: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
        }
        const POWER_THROTTLING: i32 = 4;
        // Control the execution speed (1) and switch its throttling off (0).
        let off = Throttling { version: 1, control: 1, state: 0 };
        // SAFETY: the call takes nothing and returns this process's own pseudo handle.
        let me = unsafe { GetCurrentProcess() };
        // SAFETY: `me` is a valid handle, and `off` is a live value with the layout and size the call
        // documents for this class; the call only reads it.
        unsafe { SetProcessInformation(me, POWER_THROTTLING, (&raw const off).cast(), size_of::<Throttling>() as u32) };
    }
}
