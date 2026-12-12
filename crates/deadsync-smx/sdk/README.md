# StepManiaX SDK

Library and unit tests from [rustmaniax-sdk 2.1.1](https://github.com/fchorney/rustmaniax-sdk/tree/c175102541545fe03c0ae3f8407ed9e803a94226), under the included MIT license.
The upstream manifest unconditionally requires hidapi even with a custom enumerator.
This copy uses deadlib-hid directly in the native enumerator, device and error types.
Keep the protocol, manager and timing logic in sync with upstream. Examples, captures
and standalone tools are omitted.
