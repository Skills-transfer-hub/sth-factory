#!/bin/sh
set -eu
cd "$(dirname "$0")"
export PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
for python in python3 python3.15 python3.14 python3.13 python3.12; do
    if "$python" -c 'import sys; sys.exit(sys.version_info < (3, 12))' 2>/dev/null; then
        runs="${STH_FACTORY_RUNS:-$HOME/.sth-factory/demo}"
        if [ ! -e "$runs" ]; then
            "$python" demo.py --output "$runs"
        fi
        exec "$python" factory.py serve --runs-root "$runs" --port "${STH_FACTORY_PORT:-0}"
    fi
done
echo "STH Factory requires Python 3.12+ and Git." >&2
exit 1
