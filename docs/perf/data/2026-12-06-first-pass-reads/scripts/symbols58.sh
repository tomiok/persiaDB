#!/bin/sh
# 15.2.56: which functions of the block cache's lookup each binary holds as symbols of their own (nm, defined
# symbols, demangled): `BlockCache::get_item`, `BlockCache::get`, `BlockCache::miss`, the hash map's `get` for the
# cache's key, the table's `find`, `State::touch`, `Stream::block`. One line per binary and symbol, with how many
# instances. Usage: symbols58.sh > symbols-nm.txt
T=/tmp/persia-wave8/t49; B=$T/final58/bin
for side in old main head; do for b in adapter-persia adapter-persia-aligned first_pass first_pass-aligned; do
  nm -C --defined-only $B/$side/$b | sed -E 's/^[0-9a-f]+ . //' | awk -v s=$side -v b=$b '
    /cache::BlockCache>::get_item::/ { n["BlockCache::get_item"]++ }
    /cache::BlockCache>::get::</ { n["BlockCache::get"]++ }
    /cache::BlockCache>::miss::/ { n["BlockCache::miss"]++ }
    /^<hashbrown::map::HashMap<persia_engine::segment::read::cache::Key, usize, [^ ]*>>::get::</ { n["HashMap<Key, usize>::get"]++ }
    /^<hashbrown::map::HashMap<persia_engine::segment::read::cache::Key, usize, [^ ]*>>::get_mut::</ { n["HashMap<Key, usize>::get_mut"]++ }
    /^<hashbrown::map::HashMap<persia_engine::segment::read::cache::Key, usize, [^ ]*>>::contains_key::</ { n["HashMap<Key, usize>::contains_key"]++ }
    /^<hashbrown::raw::RawTable<\(persia_engine::segment::read::cache::Key, usize\)>>::find::</ { n["RawTable<(Key, usize)>::find"]++ }
    /cache::State>::touch$/ { n["State::touch"]++ }
    /cache::State>::insert$/ { n["State::insert"]++ }
    /stream::Stream>::block$/ { n["Stream::block"]++ }
    END { for (k in n) printf "%s\t%s\t%s\t%d\n", s, b, k, n[k] }' | sort
done; done
