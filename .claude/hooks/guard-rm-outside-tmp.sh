#!/usr/bin/env bash
# PreToolUse guard for `rm`: auto-allow deletes whose every operand is a whitelisted target —
# under /tmp, inside a git working tree located in $HOME (a version-controlled project dir), or
# in one of the browser-automation caches the MCP servers rebuild on demand.
# A delete proved to reach a path outside those roots gets an explicit `ask`, the only prompt
# `rm` gets; any other command that runs `rm` and cannot be proved is refused with a reason that
# says how to rewrite it (see lib-guarded-verb.sh). A command that runs no `rm` at all makes no
# decision (exit 0).
#
# The command is read one segment at a time, so chaining and line breaks carry no weight of
# their own: `rm -f /tmp/a && rm -rf /tmp/b` is two deletes, each proved on its own operands.
# A decision covers the whole command line, so `allow` is emitted only when every segment is
# an `rm` this guard proved or a `cd` it could resolve. A line that mixes a proven `rm` with
# some other command is refused: waving the rest of the line through with it would turn a
# trailing `rm -f /tmp/x` into a way to auto-approve anything.
#
# Deny-by-default: every token must consist only of a safe character set (alphanumerics,
# `. _ / -` and glob chars `* ? [ ]`), the one exception being the leading `~/` or `$HOME/` that
# `expand_home_prefix` rewrites first. That set contains none of the characters bash uses for
# quoting, expansion, or command separation ($ ` ~ { } ( ) ' " \ ; & | < >), so those forms
# fail by construction rather than needing to be enumerated. `canon_path` then resolves `..`
# and existing symlinks (so a symlink out of the allowed roots is caught), and a wildcard in a
# non-final path segment is refused because it can expand through a symlink realpath can't see.
#
# Which targets those roots cover, and the tradeoff they rest on, is `path_class` in
# lib-guarded-verb.sh. Globs auto-allow only under /tmp and the MCP caches — elsewhere their
# expansion could reach `.git` or a dotfile the literal checks never see. Relative operands resolve
# against the working directory the command runs from, which a `cd` in an earlier segment
# moves; once a `cd` is one this guard cannot resolve, that directory is unknown and a
# relative operand can no longer be proved.
#
# Assumes `jq`. Path canonicalization goes through `canon_path`, which covers both the Linux dev
# env and macOS; with neither backend available it proves nothing and every delete is refused.
set -uo pipefail
. "${BASH_SOURCE[0]%/*}/lib-guarded-verb.sh"

input=$(cat)
command -v jq >/dev/null 2>&1 || exit 0
cmd=$(printf '%s' "$input" | jq -r '.tool_input.command // empty' 2>/dev/null)
[ -z "$cmd" ] && exit 0
cwd=$(printf '%s' "$input" | jq -r '.cwd // empty' 2>/dev/null)

# Every bail-out below goes through `refuse` or `outside`, so the forms this guard will not
# reason about — wrapped, quoted, expanded — are turned down whenever an `rm` runs among them.
runs_verb rm "$cmd" && guarded=1 || guarded=0
# Word splitting reads a line of a multi-line string that starts with `rm` as a delete.
AS_TEXT="If this rm is only text inside a string, such as a commit message, pass that text through a quoted heredoc (<<'EOF') so it is read as data."

has_substitution "$cmd" && refuse "a command substitution (\$(…) or backticks), which cannot be evaluated before it runs" "Run the inner command first and write what it prints into the command."

# Proves one `rm` segment, whose tokens are in SEG_TOKS with `rm` at index 0, resolving relative
# operands against $seg_cwd. Returns only once every operand is an auto-allowable target;
# anything else exits through `refuse` or `outside`.
check_rm_segment() {
  local i=1 t p canon candidates had_operand=0 end_opts=0 fallback
  while [ "$i" -lt "${#SEG_TOKS[@]}" ]; do
    t="${SEG_TOKS[$i]}"
    i=$((i + 1))
    # Messages keep the token as written; everything downstream reasons about the expansion.
    p=$(expand_home_prefix "$t")
    # Whitelist every token (flags included, so an operator hidden in a flag like `-rf;rm`
    # can't slip past): any character outside the safe set makes it unsafe to reason about.
    [ -n "$(printf '%s' "$p" | tr -d 'A-Za-z0-9._/*?[]-')" ] \
      && refuse "\`$t\` has quotes, a variable other than \$HOME, or another shell character" "Write the path out literally, unquoted."
    # A glob in an option-looking token (`-[-]`) can expand to `--` and turn a later `-name`
    # into an operand — never a real option, so refuse.
    case "$t" in -*[*?[]*) refuse "glob inside the option \`$t\`" "Spell the option out." ;; esac
    if [ "$end_opts" = 0 ]; then
      [ "$t" = "--" ] && { end_opts=1; continue; }
      # Skip real options only before the first operand. A bare `-` is a filename, and under
      # POSIXLY_CORRECT GNU rm stops option parsing at the first operand, so a later `-name`
      # is a filename too — validate it rather than skipping it.
      if [ "$had_operand" = 0 ]; then
        case "$t" in -?*) continue ;; esac
      fi
    fi
    had_operand=1
    # No wildcard in a non-final path segment (`a/*/b`): it can expand through a symlink
    # realpath can't see. A slashless glob (`*.rs`) is a final-segment match — fine.
    case "$p" in */*) case "${p%/*}" in *[*?[]*)
      refuse "wildcard in a directory part of \`$t\`" "Name the directories literally; a wildcard may only be in the last path component." ;;
    esac ;; esac
    # A relative operand has as many candidate paths as the command has candidate working
    # directories, and every one of them has to be auto-allowable: a `cd` that fails at runtime
    # leaves the delete running in the directory it started in.
    case "$p" in
      /*) candidates=$(canon_path "$p") ;;
      *)  [ -n "$seg_cwd" ] || refuse "\`$t\` is relative to a working directory this guard cannot pin down" "Use the absolute path."
          candidates=$(canon_path "$seg_cwd/$p")
          [ -n "$alt_cwd" ] && candidates="$candidates
$(canon_path "$alt_cwd/$p")"
          ;;
    esac
    fallback=0                            # the first candidate is where a `cd` that worked leads
    while IFS= read -r canon; do
      [ -n "$canon" ] || refuse "cannot resolve \`$t\`" "Use the absolute path."
      # A glob may auto-allow only in a root where everything is deletable — /tmp and the MCP
      # caches, both of which `rm -rf <root>` already clears wholesale, so matching inside one
      # grants nothing more. In a checkout the expansion could reach `.git`, a dotfile like
      # `.*`, or a nested checkout root that the literal-path checks never see, so require
      # literal operands there.
      case "$p" in
        *[*?[]*)
          case "$(path_class "$canon")" in
            tmp | mcp-cache) ;;
            *) refuse "glob \`$t\` is outside /tmp and the MCP caches, where it could expand to .git or a dotfile" \
                 "List the matching files first, then pass each one to rm by name." ;;
          esac
          ;;
      esac
      if ! path_class "$canon" >/dev/null; then
        [ "$fallback" = 1 ] \
          && refuse "\`$t\` is relative, and if the \`cd\` before it failed it would be \`$canon\`" "Use the absolute path."
        outside "\`$canon\` is outside /tmp and the MCP caches, and not inside a git checkout in \$HOME"
      fi
      fallback=1
    done <<< "$candidates"
  done
  [ "$had_operand" = 1 ] || refuse "rm has no operand" "Name the files to delete."
}

split_segments "$cmd"
seg_cwd="${cwd:-$PWD}"
alt_cwd=""                                # where a `cd` that failed would have left the command
saw_cd=0
proved=0                                  # at least one `rm` segment came out auto-allowable
other=""                                  # ... and the first segment that is not ours, if any

for seg in "${SEGMENTS[@]}"; do
  segment_tokens "$seg"
  case "${SEG_TOKS[0]:-}" in
    "") continue ;;
    rm)
      check_rm_segment
      proved=1
      continue
      ;;
    cd)
      # A `cd` writes nothing, so it never blocks an allow; it only moves where a later relative
      # operand points, to one of the two candidates `apply_cd` describes.
      if [ "$saw_cd" = 0 ] && new_cwd=$(apply_cd "$seg_cwd" "${SEG_TOKS[@]:1}"); then
        alt_cwd="$seg_cwd"
        seg_cwd="$new_cwd"
      else
        # Not the harmless segment an allow assumes: whatever this guard could not account for
        # may be a redirect, and a redirect writes.
        seg_cwd="" alt_cwd=""
        [ -n "$other" ] || other="$seg"
      fi
      saw_cd=1
      continue
      ;;
  esac
  # Some other command shares the line. If an `rm` runs inside it after all — behind a wrapper,
  # an env prefix or a path — this guard cannot say what it deletes.
  segment_runs_verb rm "$seg" \
    && refuse "rm is not the leading command word in \`$(trim "$seg")\` (it runs behind a wrapper such as xargs, timeout, sudo or env, an assignment, a path such as /bin/rm, or quotes)" \
      "Run plain rm on literal paths; to delete what a search found, list the paths and pass them to rm by name. $AS_TEXT"
  [ -n "$other" ] || other="$seg"
done

[ "$proved" = 1 ] || exit 0
[ -z "$other" ] && decide allow 'rm operands are under /tmp, in an MCP cache, or inside a git checkout in $HOME'
refuse "this line also runs \`$(trim "$other")\`, which this guard does not examine" \
  "Run the rm in a Bash call of its own. $AS_TEXT"
