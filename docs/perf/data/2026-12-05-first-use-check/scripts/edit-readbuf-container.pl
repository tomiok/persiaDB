# 15.2.45 prototype "readbuf", container.rs: read_at asks the file for a new vector.
undef $/; $_ = <>;
s#    let mut buf = Vec::new\(\);\n    buf\.try_reserve_exact\(len\)\.map_err\(\|_\| oom\(\)\)\?;\n    buf\.resize\(len, 0\);\n    file\.read_exact_at\(&mut buf, offset\)\n        \.map_err\(Error::io\("read"\)\)\?;#    let buf = file.read_vec_at(offset, len).map_err(Error::io("read"))?;#;
print;
