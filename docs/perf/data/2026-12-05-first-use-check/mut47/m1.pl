# 15.2.47 mutant m1: the worker verifies one instance but hands the commit a fresh, unchecked open of the same bytes,
# so the publish walks the output's FSTs again (the behaviour before 15.2.47).
undef $/; $_ = <>;
s#        let segment = self\.open_output\(&bytes\)\?;#        self.open_output(&bytes)?;\n        let segment = Segment::open_with_cache(ByteSource::new(bytes.clone()), &self.schema, Arc::clone(&self.cache))\n            .map_err(|source| MergeError::Verify { source })?;#;
print;
