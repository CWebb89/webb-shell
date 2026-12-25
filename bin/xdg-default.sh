#!/bin/sh

case "$1" in
  set)
    [ $# -ge 3 ] || exit 1

    case "$2" in
      term) exec gio mime x-scheme-handler/terminal "$3" ;;
      file) exec gio mime inode/directory "$3" ;;
      web)  exec xdg-settings set default-web-browser "$3" ;;
      *)    exit 1 ;;
    esac
    ;;

  get)
    role=$2

    case "$role" in
      term)
        mime=x-scheme-handler/terminal
        fallback=kitty
        ;;
      file)
        mime=inode/directory
        fallback=thunar
        ;;
      web)
        mime=
        fallback=chromium
        ;;
      *)
        exit 1
        ;;
    esac

    fb=$(command -v "$fallback" 2>/dev/null)

    if [ "$role" = web ]; then
      ids=$(xdg-settings get default-web-browser 2>/dev/null)
    else
      # Every handler line in preference order; header/"Registered" lines carry
      # no id. All of them are tried, not just the first: a role's first cached
      # handler is often a helper. kitty-open.desktop (NoDisplay=true, a
      # `kitty +open %U` shell launcher) sorts first for inode/directory, so
      # "first .desktop wins" made SUPER+T open a terminal instead of a file
      # manager.
      ids=$(gio mime "$mime" 2>/dev/null | awk '{print $NF}' | grep -F '.desktop' | awk '!seen[$0]++')
    fi

    data_dirs="${XDG_DATA_HOME:-$HOME/.local/share}:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

    file=
    old_ifs=$IFS

    for cand in $ids; do
      file=
      IFS=:
      for d in $data_dirs; do
        if [ -f "$d/applications/$cand" ]; then
          file="$d/applications/$cand"
          break
        fi
      done
      IFS=$old_ifs

      [ -n "$file" ] || continue
      # A NoDisplay entry is a desktop-integration helper, never a role answer.
      if grep -Eq '^NoDisplay[[:space:]]*=[[:space:]]*true' "$file"; then
        file=
        continue
      fi
      break
    done

    if [ -z "$file" ]; then
      printf '%s\n' "$fb"
      exit 0
    fi

    bin=$(sed -n 's/^Exec=//p' "$file" | head -1)
    bin=${bin%% *}

    cmd=$(command -v "$bin" 2>/dev/null)

    printf '%s\n' "${cmd:-$fb}"
    ;;

  *)
    exit 1
    ;;
esac
