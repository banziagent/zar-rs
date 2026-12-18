#!/bin/sh
set -eu

if [ "$#" -lt 4 ]; then
    echo "Usage: zarg-context ZARG ZARMOUNT ACTION PATH..." >&2
    exit 2
fi

zarg=$1
zarmount=$2
action=$3
shift 3

show_mount_error() {
    osascript \
        -e 'on run argv' \
        -e 'set archivePath to item 1 of argv' \
        -e 'set logPath to item 2 of argv' \
        -e 'set details to do shell script "/bin/cat " & quoted form of logPath' \
        -e 'display alert "Unable to mount ZAR archive" message (archivePath & return & return & details)' \
        -e 'end run' \
        "$1" "$2"
}

case "$action" in
    create)
        exec "$zarg" --context create -- "$@"
        ;;
    open|extract-here|extract-to|extract-to-folder|test|convert-to-zar|mount)
        ;;
    *)
        echo "Unknown ZAR context action: $action" >&2
        exit 2
        ;;
esac

pids=
for path do
    if [ "$action" = mount ]; then
        if [ "$(uname -s)" = Darwin ]; then
            if mountpoint=$(osascript -e \
                'POSIX path of (choose folder with prompt "Choose an empty folder to mount the ZAR archive:")' \
                2>&1); then
                :
            else
                case "$mountpoint" in
                    *"(-128)"*) continue ;;
                    *)
                        echo "Could not select a mountpoint: $mountpoint" >&2
                        exit 1
                        ;;
                esac
            fi
            [ -n "$mountpoint" ] || {
                echo "Could not select a mountpoint: osascript returned an empty path" >&2
                exit 1
            }
            if [ -n "$(find "$mountpoint" -mindepth 1 -maxdepth 1 -print -quit)" ]; then
                osascript -e \
                    'display alert "Mountpoint must be empty" message "Choose an empty folder to mount the ZAR archive."' \
                    >/dev/null
                exit 1
            fi
            mount_log=$(mktemp "${TMPDIR:-/tmp}/zarmount-context.XXXXXX")
            mount_pid_file="${mount_log}.pid"
            zarg_app=${ZARG_APP:-}
            if [ -z "$zarg_app" ]; then
                echo "ZARG_APP is not set; cannot launch the macOS mount helper." >"$mount_log"
                show_mount_error "$path" "$mount_log"
                rm -f "$mount_log"
                exit 1
            fi
            if ! open -n -g -j -a "$zarg_app" --args --mount-helper \
                "$zarmount" "$path" "$mountpoint" "$mount_log" "$mount_pid_file"; then
                echo "Could not launch the Zarg mount helper." >>"$mount_log"
                show_mount_error "$path" "$mount_log"
                rm -f "$mount_log" "$mount_pid_file"
                exit 1
            fi
            attempt=0
            while [ ! -s "$mount_pid_file" ] && [ "$attempt" -lt 100 ]; do
                sleep 0.1
                attempt=$((attempt + 1))
            done
            if [ ! -s "$mount_pid_file" ]; then
                echo "The Zarg mount helper did not start." >>"$mount_log"
                show_mount_error "$path" "$mount_log"
                rm -f "$mount_log" "$mount_pid_file"
                exit 1
            fi
            mount_pid=$(cat "$mount_pid_file")
            case "$mount_pid" in
                ''|*[!0-9]*)
                    echo "The Zarg mount helper returned an invalid process ID." >>"$mount_log"
                    show_mount_error "$path" "$mount_log"
                    rm -f "$mount_log" "$mount_pid_file"
                    exit 1
                    ;;
            esac
            (
                while kill -0 "$mount_pid" 2>/dev/null; do
                    sleep 1
                done
                if [ -s "$mount_log" ]; then
                    show_mount_error "$path" "$mount_log"
                fi
                rm -f "$mount_log" "$mount_pid_file"
            ) </dev/null >/dev/null 2>&1 &
            continue
        fi
        "$zarmount" --ask -- "$path" &
    else
        "$zarg" --context "$action" -- "$path" &
    fi
    pids="$pids $!"
done

status=0
for pid in $pids; do
    if ! wait "$pid"; then
        status=1
    fi
done
exit "$status"
