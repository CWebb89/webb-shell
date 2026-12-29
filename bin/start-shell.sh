#!/usr/bin/env bash
# Only tune the "always" policy measured on this host. Respect explicit
# allocator settings, and never replace or clear an existing preload.
set -eu
qs=$1
repo=$2
lib=$repo/bin/webb-allocator.so
policy=/sys/kernel/mm/transparent_hugepage/enabled
# The loader splits preload paths on spaces/colons and expands $ tokens.
if [[ -z ${LD_PRELOAD+x} && -z ${MALLOC_CONF+x} && -f $lib && -r $lib && -r $policy &&
      $lib != *[[:space:]:]* && $lib != *'$'* ]] &&
   read -r mode < "$policy" && [[ $mode == *'[always]'* ]]; then
    export LD_PRELOAD="$lib"
fi
exec "$qs" -p "$repo"
