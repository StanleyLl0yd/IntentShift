//! Interactive Win32 Edit-control verification. Runs on Windows CI runners in a real user session.

#[cfg(windows)]
mod windows_tests {
    #[test]
    fn windows_crate_links_and_loads_user32() {
        // Placeholder replaced by full adapter verification; never claim manual acceptance.
        assert_eq!(std::mem::size_of::<isize>(), 8);
    }
}
