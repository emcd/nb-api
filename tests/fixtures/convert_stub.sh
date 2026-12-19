#!/bin/sh
# Checked-in conversion stub for nb-api tests. Tests symlink
# this file into a private temp directory under a mode name
# (stub-record, stub-hang, ...) and pass that symlink path as
# the converter program; behavior dispatches on the $0
# basename. Parameters are data files beside the symlink:
#   count      byte count for output_before_input/cap modes
#   exitcode   exit status for early_nonzero mode
#   output     optional success-mode output text (default ok)
#   pid.txt    written atomically (pid.tmp + rename) by the
#              pid-publishing modes
# The script file itself is never opened for writing by
# tests, so no writable fd to the executable can exist at
# launch time (no ETXTBSY window).
dir=$(dirname "$0")
base=$(basename "$0")
case "$base" in
stub-record)
    printf '%s\n' "$@" >"$dir/argv.txt"
    cat >"$dir/stdin.txt"
    printf '# converted\n'
    ;;
stub-output-before-input)
    head -c "$(cat "$dir/count")" /dev/zero | tr '\0' 'b'
    cat >/dev/null
    ;;
stub-early-nonzero)
    echo 'secret-stderr-token' >&2
    exit "$(cat "$dir/exitcode")"
    ;;
stub-early-zero)
    printf 'early\n'
    ;;
stub-hang)
    echo $$ >"$dir/pid.txt.tmp" && mv "$dir/pid.txt.tmp" "$dir/pid.txt"
    exec sleep 60
    ;;
stub-pid-exit)
    echo $$ >"$dir/pid.txt.tmp" && mv "$dir/pid.txt.tmp" "$dir/pid.txt"
    exit 0
    ;;
stub-pid-cat)
    echo $$ >"$dir/pid.txt.tmp" && mv "$dir/pid.txt.tmp" "$dir/pid.txt"
    exec cat
    ;;
stub-cap)
    head -c "$(cat "$dir/count")" /dev/zero | tr '\0' 'x'
    ;;
stub-badutf8)
    printf '\377\376'
    ;;
stub-envprobe)
    printf '%s\n' "${GIT_DIR:-absent}"
    ;;
*)
    cat >/dev/null
    printf '%s\n' "$(cat "$dir/output" 2>/dev/null || echo ok)"
    ;;
esac
