# 15.2.45 prototype "readbuf", container/file.rs: a trait method with a zeroing default, and for File a seek, then
# std's read_to_end over `Take<&File>`, which reads into the spare capacity without zeroing it (File has read_buf).
undef $/; $_ = <>;
s#(    fn read_exact_at\(&self, buf: &mut \[u8\], offset: u64\) -> io::Result<\(\)>;\n)#$1\n    /// SCRATCH 15.2.45: `len` bytes at `offset` in a new vector.\n    fn read_vec_at(&self, offset: u64, len: usize) -> io::Result<Vec<u8>> {\n        let mut buf = vec![0_u8; len];\n        self.read_exact_at(&mut buf, offset)?;\n        Ok(buf)\n    }\n#;
s#(impl ContainerFile for File \{\n)#$1    fn read_vec_at(&self, offset: u64, len: usize) -> io::Result<Vec<u8>> {\n        use std::io::{Read, Seek, SeekFrom};\n        let mut f: &File = self;\n        f.seek(SeekFrom::Start(offset))?;\n        let mut buf = Vec::new();\n        buf.try_reserve_exact(len).map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;\n        f.take(u64::try_from(len).unwrap_or(u64::MAX)).read_to_end(&mut buf)?;\n        if buf.len() != len {\n            return Err(io::ErrorKind::UnexpectedEof.into());\n        }\n        Ok(buf)\n    }\n\n#;
print;
