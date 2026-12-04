#!/bin/sh
# 15.2.14 fix-up: period-weighted inclusive share of the per-view merge and the page (frames `page_hits`, `merge`
# (inlined), `db::search::merge`, `FacetCounter::merge` / `::finish`), and the self shares of those symbols.
cd /tmp/persia-wave8/t39/out/p14/perf
for r in sorted-fp-r1 facet-fp-r1; do awk '/^[ \t]*[0-9]+[ \t]*$/{if(have){t+=per; if(h)i+=per}; per=$1; have=1; h=0; next} /^[ \t]+[0-9a-f]+ /{s=$0; sub(/^[ \t]+[0-9a-f]+ /,"",s); if (s ~ /^(page_hits|<persia_engine::db::views::CollectionViews>::page_hits|merge \(inlined\)|persia_engine::db::search::merge|<persia_engine::search::facet::FacetCounter>::(merge|finish))/) h=1} END{if(have){t+=per; if(h)i+=per}; printf "%s merge+page inclusive %.2f%%\n", FILENAME, 100*i/t}' $r.script; done
for r in sorted-self-r1 sorted-self-r2 facet-self-r1 facet-self-r2; do echo "$r self: $(perf report -i $r.data --no-children --sort sym -g none --stdio --percent-limit 0 2>/dev/null | grep -E "db::search::merge|page_hits|sort::sort_values|keyword_bytes|FacetCounter>::(merge|finish)" | awk '{printf "%s %s; ", $1, $3}')"; done
