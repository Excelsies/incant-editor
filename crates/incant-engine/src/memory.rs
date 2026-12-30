//! Gives memory back to the system.

/// Gives back every page that nothing is on. The allocator of glibc keeps what small pieces were on, up to all of the
/// texts that were closed, and has to be told. Elsewhere that is left to the allocator.
pub fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // The only call of the engine that the compiler cannot check. It is in every glibc that Rust runs on, may be
        // called at any time and from any thread, and moves nothing that is in use.
        #[allow(unsafe_code)]
        unsafe extern "C" {
            safe fn malloc_trim(keep: usize) -> std::ffi::c_int;
        }
        malloc_trim(0);
    }
}
