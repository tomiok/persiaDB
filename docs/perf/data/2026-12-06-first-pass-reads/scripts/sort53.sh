#!/bin/sh
# 15.2.53 step 1: flat53.sh's TSV sorted by side, iteration, query and start time. Usage: sort53.sh < flat > sorted
LC_ALL=C sort -t "$(printf '\t')" -k2,2 -k1,1n -k3,3n -k15,15n
