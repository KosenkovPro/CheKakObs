# AccessKit Windows 0.34.0

Runtime sources from [AccessKit](https://github.com/AccessKit/accesskit/tree/c88605b96d04431f9c3c792464a0f2f253480e94/platforms/windows), crates.io checksum 106c2b961215864d1c2e703ee63269c25c4e80a577ffb2c1017b9c17dcdf83a1. Copyright The AccessKit Authors. Distributed under the [MIT license](LICENSE-MIT). Include this notice and license with binaries.

CheKakObs carries a local patch for requests arriving after HWND destruction. ClientToScreen failure propagates UIA_E_ELEMENTNOTAVAILABLE through the node and text providers. The manifest is standalone. Upstream examples and window integration tests are omitted. The util module contains a regression test for an invalid handle. Retire this patch once the locked GPUI dependency handles this case upstream.

CheKakObs also changes StringBuffer acquisition and destruction in util.rs. On Windows, COM cleanup can dispatch focus events to the adapter after the thread-local scratch pool has been destroyed. In that case the buffer uses a fresh Vec and releases it directly. The scratch_buffer_survives_thread_cleanup test runs a callback after the pool destructor and checks the pool was unavailable. Recheck both changes when updating the dependency.
