#!/usr/bin/env bash
# rep.sh SANDBOX N MENU…: opens each menu N times, in turns, and prints the times of each
S=$(dirname "$(readlink -f "$0")")/../sandbox/sandbox.sh; B=$(dirname "$(readlink -f "$0")")/../target/release/wayland-shell; box=$1 n=$2; shift 2
"$S" exec "$box" -- bash -c 'b=$1 n=$2; shift 2; for ((i=0;i<n;i++)); do for m in "$@"; do $b menu $m; sleep 0.45; echo "$m $($b stats)"; $b menu $m >/dev/null 2>&1; sleep 0.35; done; done' _ "$B" "$n" "$@" |
  awk '{ if ($3+0 > 0) { m=$1; k[m]++; v[m,k[m]]=$5; g[m]=($11>g[m])?$11:g[m]; w[m]=($13>w[m])?$13:w[m] } else print }
    END { for (m in k) { n=k[m]; for(i=1;i<=n;i++) for(j=i+1;j<=n;j++) if (v[m,j]<v[m,i]) {t=v[m,i];v[m,i]=v[m,j];v[m,j]=t}
      printf "%-10s shown: median %.1f, best %.1f, worst %.1f ms; longest gap between frames %.1f, most work in a frame %.1f ms (%d openings)\n", m, v[m,int((n+1)/2)], v[m,1], v[m,n], g[m], w[m], n } }'
