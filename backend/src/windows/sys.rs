//! Small conversions between Win32 types and Rust's.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, WIN32_ERROR},
    Networking::WinSock::{
        AF_INET, AF_INET6, IN_ADDR, IN_ADDR_0, IN6_ADDR, IN6_ADDR_0, SOCKADDR_IN, SOCKADDR_IN6,
        SOCKADDR_INET,
    },
};

pub fn check(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(win32_error(code))
    }
}

pub fn win32_error(code: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(code.cast_signed())
}

/// Whether `error` is the Win32 error `code`.
pub fn is(error: &io::Error, code: WIN32_ERROR) -> bool {
    error.raw_os_error() == Some(code.cast_signed())
}

/// A NUL-terminated UTF-16 string.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// UTF-16 units as the bytes the registry stores.
pub fn utf16_bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

pub fn sockaddr(address: IpAddr) -> SOCKADDR_INET {
    match address {
        IpAddr::V4(address) => SOCKADDR_INET {
            Ipv4: SOCKADDR_IN {
                sin_family: AF_INET,
                sin_port: 0,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(address.octets()),
                    },
                },
                sin_zero: [0; 8],
            },
        },
        IpAddr::V6(address) => SOCKADDR_INET {
            Ipv6: SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                sin6_addr: IN6_ADDR {
                    u: IN6_ADDR_0 {
                        Byte: address.octets(),
                    },
                },
                ..SOCKADDR_IN6::default()
            },
        },
    }
}

/// The address in `sockaddr`, or `None` for another family.
pub fn address(sockaddr: &SOCKADDR_INET) -> Option<IpAddr> {
    // SAFETY: the family comes first in every variant of the union, and the variant it names is
    // the one Windows or `sockaddr` filled in; any bit pattern is a valid address.
    unsafe {
        match sockaddr.si_family {
            AF_INET => Some(IpAddr::V4(Ipv4Addr::from(
                sockaddr.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes(),
            ))),
            AF_INET6 => Some(IpAddr::V6(Ipv6Addr::from(sockaddr.Ipv6.sin6_addr.u.Byte))),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sockaddr_round_trips_both_families() {
        for text in ["198.19.0.2", "fd7a:6e1c::1"] {
            let address_in: IpAddr = text.parse().unwrap();
            assert_eq!(address(&sockaddr(address_in)), Some(address_in));
        }
    }

    #[test]
    fn test_is_names_the_win32_error() {
        let error = win32_error(5010);
        assert!(is(&error, 5010));
        assert!(!is(&error, 5));
    }
}
