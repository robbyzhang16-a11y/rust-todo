# Windows native crash diagnostics

Rust Todo writes redacted Rust panic and application errors to
`%LOCALAPPDATA%\RustTodo\ai-errors.log`. From v1.6.3 onward, restarting
the app also takes a local, bounded snapshot of its own Windows Application
Error / WER BEX64 events from the previous 14 days in `native-events.log`
(only time, executable/version, module/version, exception code, module
offset and the BEX64 additional code; no report paths or raw event payloads).
The Chat **错误日志** copy button includes the snapshot even if the ordinary
Rust error log doesn't exist. The snapshot replaces the previous snapshot,
rather than appending duplicates every launch.

An unhandled native exception that reaches the installed top-level
exception filter signals a dedicated DbgHelp worker to attempt a filtered,
small stack/context/module minidump. Files are local in
`%LOCALAPPDATA%\RustTodo\crash-dumps`. The crash filter waits at most eight
seconds, then allows Windows to continue its normal crash handling. Dump
retention is at most four completed files, at most 24 MiB per file, and
64 MiB combined (pruned upon startup and completion). Interrupted partial
files are cleaned on startup. Collection does not change Windows Error
Reporting settings, use system-wide crash capture, require admin privileges,
or upload dumps. Even filtered dumps may include sensitive stack values;
the copied diagnostic text lists filenames, not dump contents. Only share
a dump intentionally with someone authorized to inspect it.

**Limits:** Windows fail-fast exceptions (including `0xc0000409`) bypass
top-level exception handlers. Windows event records are the fallback,
provided Windows Error Reporting/event logging records the incident. Other
forced exits, severe corruption, inaccessible disks, or a dump timing out
may leave no dump. Events alone do not demonstrate the exact call stack or
cause; correlate the exception/module offset with the matching release
binary and its debug symbols. The native collector does not claim to fix
the previous v1.6.1 incident without evidence. The original offsets from
v1.6.1 cannot be symbolized using a different version's symbols.

References:
- [Microsoft: MiniDumpWriteDump and dedicated dump thread guidance](https://learn.microsoft.com/windows/win32/api/minidumpapiset/nf-minidumpapiset-minidumpwritedump)
- [Microsoft: RaiseFailFastException bypasses handlers](https://learn.microsoft.com/windows/win32/api/errhandlingapi/nf-errhandlingapi-raisefailfastexception)
- [Microsoft: Fail Fast Exception C0000409](https://learn.microsoft.com/en-us/shows/inside/c0000409)
