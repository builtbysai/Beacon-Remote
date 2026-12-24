# Opus (the sound codec) is built by CMake and ignores Rust's crt-static; this is its own switch for the same thing.
set(OPUS_STATIC_RUNTIME ON CACHE BOOL "" FORCE)
