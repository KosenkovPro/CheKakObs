#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

pub use linux::{current_platform, linux_platform};

#[path = "../../chekakobs_zoom.rs"]
mod zoom;
pub use zoom::{factor as interface_zoom_factor, set_interface_zoom};
