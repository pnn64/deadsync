# deadlib-log

Dependency-free, synchronous log backend for DeadSync and other local crates.

- Compact severity levels, longest-prefix target filters, and optional
  statically specialized filter policies.
- UTC whole-second timestamps, reusable thread-local record buffers,
  multiline indentation, and scoped file context.
- Plain UTF-8 output with terminal control sequences removed.
- Generic synchronized Write sinks: format outside the lock, write and
  flush each complete record under it.

DeadSync configures the level, target filters, log rotation and stderr/file
output in `deadlib-platform`. The isolated reference workspaces use the adapter at `compat/` to re-export
this facade's macros for the Rustls comparison tool and reference codecs. It owns no
logger, level, buffer or sink. Its package name matches the Cargo dependency
requested by those crates. It implements only the surface they use.

Run `cargo test --locked --manifest-path tools/log-reference/Cargo.toml`
from the repository root to compare against the original registry `log`
and `env_logger` in an isolated workspace. The timestamp reference and
runtime output tests run with `cargo test -p deadlib-platform`. The TLS
logging integration test runs with `cargo test -p deadlib-net --test tls_logging`.

The terminal state table is adapted from anstyle-parse under MIT
(see LICENSE-anstyle-MIT).
