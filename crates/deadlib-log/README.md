# deadlib-log

Dependency-free, synchronous log backend for DeadSync and other local crates.

- Compact severity levels, longest-prefix target filters, and optional
  statically specialized filter policies.
- UTC whole-second timestamps, reusable thread-local record buffers,
  multiline indentation, and scoped file context.
- Plain UTF-8 output with terminal control sequences removed.
- Generic synchronized Write sinks: format outside the lock, write and
  flush each complete record under it.

The compatibility implementation of the existing log facade lives in
deadlib-platform. This keeps third-party records, application-wide
severity controls, startup reporting, log rotation, and the stderr/file
tee intact while the backend itself has no dependencies. The facade is
not replaced in this migration.

Reference comparisons against env_logger and its timestamp formatter are
development-only tests in deadlib-platform. The terminal state table is
adapted from anstyle-parse under MIT (see LICENSE-anstyle-MIT).
