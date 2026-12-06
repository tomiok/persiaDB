# 15.2.45 prototype "calloc": read_at's buffer from `vec![0; len]` (zeroed by the allocator, not written).
undef $/; $_ = <>;
s#    let mut buf = Vec::new\(\);\n    buf\.try_reserve_exact\(len\)\.map_err\(\|_\| oom\(\)\)\?;\n    buf\.resize\(len, 0\);#    let mut buf = vec![0_u8; len];#;
print;
