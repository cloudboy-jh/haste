pub(super) use crate::machines::system::{cpu, disk, memory};
use core_foundation_sys::base::{CFAllocatorRef, CFRelease, CFTypeRef};
use std::mem::size_of;
use std::ptr::null;

pub(super) fn uptime() -> Option<u64> {
    // Darwin's CLOCK_MONOTONIC measures from boot, including sleep. Neither
    // CLOCK_UPTIME_RAW nor NSProcessInfo.systemUptime includes sleep.
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the output is a writable timespec and the clock ID is constant.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) } != 0 {
        return None;
    }
    time.tv_sec.try_into().ok()
}

pub(super) fn network() -> Option<&'static str> {
    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCNetworkReachabilityCreateWithAddress(
            allocator: CFAllocatorRef,
            address: *const libc::sockaddr,
        ) -> CFTypeRef;
        fn SCNetworkReachabilityGetFlags(target: CFTypeRef, flags: *mut u32) -> u8;
    }
    const REACHABLE: u32 = 1 << 1;
    const CONNECTION_REQUIRED: u32 = 1 << 2;

    // An unspecified address asks about the default network path, not a
    // particular host. This neither resolves a name nor tests internet access.
    let address = libc::sockaddr_in {
        sin_len: size_of::<libc::sockaddr_in>() as u8,
        sin_family: libc::AF_INET as _,
        sin_port: 0,
        sin_addr: libc::in_addr { s_addr: 0 },
        sin_zero: [0; 8],
    };
    let mut flags = 0;
    // SAFETY: the address has the matching family and size. Keep the Create
    // result alive for the synchronous query and release it on either outcome.
    unsafe {
        let path = SCNetworkReachabilityCreateWithAddress(
            null(),
            (&address as *const libc::sockaddr_in).cast(),
        );
        if path.is_null() {
            return None;
        }
        let success = SCNetworkReachabilityGetFlags(path, &mut flags);
        CFRelease(path);
        if success == 0 {
            return None;
        }
    }
    Some(if flags & REACHABLE == 0 {
        "Network: disconnected."
    } else if flags & CONNECTION_REQUIRED != 0 {
        "Network: a connection is required."
    } else {
        "Network: connected. Internet access not tested."
    })
}
