// Pure-JS menu model: parse JSONC, resolve the dotted-id tree, search.
// Supports Arch Linux and NixOS.
// No QML imports — keep logic testable in isolation.

// Desktop entries excluded from the dynamic Apps provider.
var hiddenAppIds = [
  "avahi-discover",
  "bssh",
  "bvnc",
  "xfce4-about",
  "thunar-bulk-rename",
  "thunar-settings",
  "lstopo",
  "nm-connection-editor",
  "qv4l2",
  "qvidcap",
  "cmake-gui",
];

// ============================================================
// JSONC PARSING
// ============================================================

// Copy whole spans between edits. Building the result one character at a
// time leaves a large transient string heap in Qt's JS engine.
function skipString(s, i) {
  // Start on the opening quote. Skip each escape and its following character.
  i++;
  while (i < s.length) {
    var code = s.charCodeAt(i++);
    if (code === 34) break; // double quote
    if (code === 92) i++; // backslash
  }
  return i;
}

function stripComments(s) {
  var parts = [];
  var start = 0;
  var i = 0;

  while (i < s.length) {
    var c = s.charAt(i);
    if (c === '"') {
      i = skipString(s, i);
      continue;
    }

    var next = c === "/" ? s.charAt(i + 1) : "";
    if (next !== "/" && next !== "*") {
      i++;
      continue;
    }

    parts.push(s.slice(start, i));
    i += 2;
    if (next === "/") {
      // Keep the line break in the next span.
      var newline = s.indexOf("\n", i);
      i = newline < 0 ? s.length : newline;
    } else {
      // Preserve line numbers, including in an unterminated block.
      while (i < s.length) {
        if (s.charAt(i) === "*" && s.charAt(i + 1) === "/") {
          i += 2;
          break;
        }
        if (s.charAt(i) === "\n") parts.push("\n");
        i++;
      }
    }
    start = i;
  }

  if (start === 0) return s;
  parts.push(s.slice(start));
  return parts.join("");
}

// Run after comments so a comma followed by a comment can still be trailing.
function stripTrailingCommas(s) {
  var parts = [];
  var start = 0;
  var i = 0;
  var whitespace = /\s/;

  while (i < s.length) {
    var c = s.charAt(i);
    if (c === '"') {
      i = skipString(s, i);
      continue;
    }

    if (c === ",") {
      var j = i + 1;
      while (j < s.length && whitespace.test(s.charAt(j))) j++;
      if (s.charAt(j) === "}" || s.charAt(j) === "]") {
        parts.push(s.slice(start, i));
        start = i + 1;
      }
      i = j;
      continue;
    }
    i++;
  }

  if (start === 0) return s;
  parts.push(s.slice(start));
  return parts.join("");
}

function stripJsonc(raw) {
  return stripTrailingCommas(stripComments(String(raw || "")));
}

// ============================================================
// MENU NORMALIZATION
// ============================================================

function normalizeAliases(v) {
  if (Array.isArray(v)) {
    return v.filter(function (a) {
      return a;
    });
  }

  if (typeof v === "string" && v) {
    return [v];
  }

  return [];
}

function kindOf(v) {
  if (v.action) return "action";
  if (v.open || v.toggle) return "handoff";

  return "submenu";
}

function normalizeItem(id, v) {
  v = v || {};

  var dot = id.indexOf(".");

  return {
    id: id,
    parent: dot >= 0 ? id.split(".").slice(0, -1).join(".") : "root",
    segment: dot >= 0 ? id.slice(id.lastIndexOf(".") + 1) : id,
    kind: kindOf(v),
    icon: v.icon || "",
    iconUrl: v.iconUrl || "",
    label: v.label || id,
    title: v.title || "",
    description: v.description || "",
    action: v.action || "",
    open: v.open || "",
    toggle: v.toggle || "",
    aliases: normalizeAliases(v.aliases),
    when: v.when || "",
    disabled: v.disabled || "",
    checked: v.checked || "",
    confirm: v.confirm || false,
    provider: v.provider || "",
  };
}

// Parse JSONC into an ordered menu model.
function parse(raw) {
  var empty = {
    items: {},
    order: [],
  };

  var stripped = stripJsonc(raw);

  if (!stripped.trim()) return empty;

  var parsed;

  try {
    parsed = JSON.parse(stripped);
  } catch (e) {
    console.warn("MenuModel: menu.jsonc parse error:", e);
    return empty;
  }

  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    console.warn("MenuModel: menu.jsonc parsed to an invalid root");
    return empty;
  }

  var items = {};
  var order = [];

  for (var id in parsed) {
    var entry = parsed[id];

    if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
      continue;
    }

    items[id] = normalizeItem(id, entry);
    order.push(id);
  }

  return {
    items: items,
    order: order,
  };
}

// ============================================================
// MENU TREE
// ============================================================

function childrenOf(model, id) {
  var out = [];

  for (var i = 0; i < model.order.length; i++) {
    var item = model.items[model.order[i]];

    if (item && item.parent === id) {
      out.push(item);
    }
  }

  return out;
}

// ============================================================
// SEARCH AND RANKING
// ============================================================

// Lower rank is better. A rank of -1 means no match.
function rankOf(item, q) {
  var label = item.label.toLowerCase();
  var segment = item.segment.toLowerCase();

  if (label === q || segment === q) return 0;
  if (label.indexOf(q) === 0) return 1;
  if (segment.indexOf(q) === 0) return 2;

  var words = label.split(/[^a-z0-9]+/);

  for (var w = 0; w < words.length; w++) {
    if (words[w] && words[w].indexOf(q) === 0) {
      return 3;
    }
  }

  if (label.indexOf(q) >= 0) return 4;

  if (item.description.toLowerCase().indexOf(q) >= 0) {
    return 5;
  }

  for (var a = 0; a < item.aliases.length; a++) {
    if (item.aliases[a].toLowerCase().indexOf(q) >= 0) {
      return 6;
    }
  }

  if (segment.indexOf(q) >= 0) return 7;

  return -1;
}

// Global search with stable file-order tie breaking.
function search(model, q) {
  var query = String(q || "").toLowerCase();

  if (!query) return [];

  var hits = [];

  for (var i = 0; i < model.order.length; i++) {
    var item = model.items[model.order[i]];

    if (!item || item.id === "root") continue;

    var rank = rankOf(item, query);

    if (rank >= 0) {
      hits.push({
        item: item,
        rank: rank,
        index: i,
      });
    }
  }

  hits.sort(function (a, b) {
    return a.rank - b.rank || a.index - b.index;
  });

  var out = [];

  for (var h = 0; h < hits.length; h++) {
    out.push(hits[h].item);
  }

  return out;
}

// ============================================================
// NAVIGATION
// ============================================================

// Build an ancestor breadcrumb.
function pathOf(model, id) {
  var parts = [];
  var item = model.items[id];
  var cur = item ? item.parent : "";

  for (var depth = 0; cur && cur !== "root" && depth < 32; depth++) {
    var parent = model.items[cur];

    if (!parent) break;

    parts.unshift(parent.label);
    cur = parent.parent;
  }

  return parts.join(" \u203a ");
}

// Resolve exact IDs before aliases.
function resolveRoute(model, route) {
  var r = String(route || "")
    .trim()
    .toLowerCase();

  if (!r || r === "root" || r === "menu") {
    return "root";
  }

  for (var i = 0; i < model.order.length; i++) {
    if (model.order[i].toLowerCase() === r) {
      return model.order[i];
    }
  }

  // Desktop provider aliases must not shadow menu routes.
  for (var j = 0; j < model.order.length; j++) {
    var item = model.items[model.order[j]];

    if (item.kind === "desktop") continue;

    for (var k = 0; k < item.aliases.length; k++) {
      if (item.aliases[k].toLowerCase() === r) {
        return item.id;
      }
    }
  }

  return "";
}

function titleOf(model, id) {
  if (id === "root") return "Menu";

  var item = model.items[id];

  return (item && (item.title || item.label)) || "Menu";
}

// ============================================================
// GUARD EVALUATION
// ============================================================

// Check an item's own visibility guard and those of its ancestors.
// This prevents hidden OS-specific submenus from leaking their
// children into global search.
function passesVisibilityGuards(model, item, guards) {
  if (!item) return false;

  var current = item;
  var depth = 0;

  while (current && depth < 32) {
    if (current.when && guards[current.when] === false) {
      return false;
    }

    if (!current.parent || current.parent === "root") {
      return true;
    }

    current = model.items[current.parent];
    depth++;
  }

  return !current;
}

// Submenus survive only when at least one child survives.
// Unknown guard results remain visible while evaluation is pending.
function survives(model, item, guards) {
  if (!passesVisibilityGuards(model, item, guards)) {
    return false;
  }

  if (item.kind !== "submenu") {
    return true;
  }

  var kids = childrenOf(model, item.id);

  for (var i = 0; i < kids.length; i++) {
    if (survives(model, kids[i], guards)) {
      return true;
    }
  }

  return false;
}

function isDisabled(item, guards) {
  return !!item.disabled && guards[item.disabled] === true;
}

function isChecked(item, guards) {
  return !!item.checked && guards[item.checked] === true;
}

// Collect unique guard expressions in stable order.
function guardExpressions(model) {
  var seen = {};
  var out = [];

  for (var i = 0; i < model.order.length; i++) {
    var item = model.items[model.order[i]];

    [item.when, item.disabled, item.checked].forEach(function (expr) {
      if (expr && !seen[expr]) {
        seen[expr] = true;
        out.push(expr);
      }
    });
  }

  return out;
}

// ============================================================
// DYNAMIC PROVIDERS
// ============================================================

// Replace generated provider rows without touching static rows.
function swapProviderRows(model, menuId, rows) {
  var srcItems = model && model.items ? model.items : {};

  var srcOrder = model && model.order ? model.order : [];

  var incoming = Array.isArray(rows) ? rows : [];

  var items = {};
  var order = [];

  for (var i = 0; i < srcOrder.length; i++) {
    var id = srcOrder[i];
    var existing = srcItems[id];

    if (!existing || existing.providerMenu === menuId) {
      continue;
    }

    items[id] = existing;
    order.push(id);
  }

  for (var j = 0; j < incoming.length; j++) {
    var row = incoming[j];

    if (!row || !row.id || items[row.id]) {
      continue;
    }

    row.providerMenu = menuId;
    items[row.id] = row;
    order.push(row.id);
  }

  return {
    items: items,
    order: order,
  };
}

// ============================================================
// APPLICATION USAGE
// ============================================================

function usageCount(item, usage) {
  return usage[item.desktopId || item.id] || 0;
}

// Frequently used applications appear first.
function orderAppsByUsage(model, usage) {
  var srcItems = model && model.items ? model.items : {};

  var srcOrder = model && model.order ? model.order : [];

  var kept = [];
  var used = [];
  var rest = [];

  for (var i = 0; i < srcOrder.length; i++) {
    var id = srcOrder[i];
    var item = srcItems[id];

    if (item && item.parent === "apps") {
      if (usageCount(item, usage) > 0) {
        used.push(id);
      } else {
        rest.push(id);
      }
    } else {
      kept.push(id);
    }
  }

  if (used.length === 0 && rest.length === 0) {
    return model;
  }

  used.sort(function (a, b) {
    var ca = usageCount(srcItems[a], usage);
    var cb = usageCount(srcItems[b], usage);

    if (ca !== cb) {
      return cb - ca;
    }

    return srcItems[a].label.localeCompare(srcItems[b].label);
  });

  return {
    items: srcItems,
    order: kept.concat(used, rest),
  };
}

// ============================================================
// CROSS-PLATFORM BASH GUARD PRELUDE
// ============================================================

// Shared Bash functions evaluated once per menu guard batch.
//
// Supported guards:
//   is_arch          - Running Arch Linux
//   is_nixos         - Running NixOS
//   pkg_has <name>   - Installed Arch package
//   cmd_has <name>   - Executable available in PATH
//   bar_in <id>      - Bar module enabled
//
// NixOS package detection will be implemented separately.
// Pacman must never be queried on NixOS.

function guardPrelude() {
  return `
# Detect the operating system.
__webb_os=unknown

if [[ -r /etc/os-release ]]; then
    __webb_os=$(source /etc/os-release; printf '%s' "\${ID:-unknown}")
fi

is_arch() {
    [[ "$__webb_os" == arch ]]
}

is_nixos() {
    [[ "$__webb_os" == nixos ]]
}

# Check whether executables are available.
cmd_has() {
    local cmd

    for cmd in "$@"; do
        command -v "$cmd" >/dev/null 2>&1 || return 1
    done

    return 0
}

# Cache the Arch package database.
declare -A __webb_pkgs=()

if is_arch && cmd_has pacman; then
    mapfile -t __webb_pkg_names < <(pacman -Qq 2>/dev/null)

    for __webb_n in "\${__webb_pkg_names[@]}"; do
        __webb_pkgs[$__webb_n]=1
    done
fi

# Check installed Arch packages.
pkg_has() {
    local p

    is_arch || return 1
    cmd_has pacman || return 1

    for p in "$@"; do
        if [[ -n \${__webb_pkgs[$p]-} ]]; then
            continue
        fi

        pacman -Q "$p" >/dev/null 2>&1 || return 1
    done

    return 0
}

# All checkmarks come from one config read.
read -r __webb_style __webb_backing __webb_bar <<< "$(jq -r '
    [ (if (.wallpaperTransition == "peel" or .wallpaperTransition == "bloom" or .wallpaperTransition == "auto")
       then .wallpaperTransition else "print" end),
      (if .stickerBacking == "filled" then "filled" else "peeled" end), ((.bar.layout // {}) | .[]? | .[]?) ]
    | join(" ")' "\${WEBB_SHELL_CONFIG:-$HOME/.config/webb-shell/config.json}" 2>/dev/null)"
: "\${__webb_style:=print}" "\${__webb_backing:=peeled}"

bar_in() {
    [[ " $__webb_bar " == *" $1 "* ]]
}
`;
}

// ============================================================
// NODE.JS EXPORTS
// ============================================================

// Allows the model to be tested independently of Quickshell.
if (typeof module !== "undefined" && module.exports) {
  module.exports = {
    hiddenAppIds: hiddenAppIds,
    stripJsonc: stripJsonc,
    normalizeAliases: normalizeAliases,
    kindOf: kindOf,
    normalizeItem: normalizeItem,
    parse: parse,
    childrenOf: childrenOf,
    rankOf: rankOf,
    search: search,
    pathOf: pathOf,
    resolveRoute: resolveRoute,
    titleOf: titleOf,
    passesVisibilityGuards: passesVisibilityGuards,
    survives: survives,
    isDisabled: isDisabled,
    isChecked: isChecked,
    guardExpressions: guardExpressions,
    swapProviderRows: swapProviderRows,
    orderAppsByUsage: orderAppsByUsage,
    guardPrelude: guardPrelude,
  };
}
