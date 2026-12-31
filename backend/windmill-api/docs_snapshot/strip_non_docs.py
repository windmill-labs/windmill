#!/usr/bin/env python3
"""Strip non-/docs pages from a fetched llms snapshot file, in place.

windmill.dev's published llms.txt / llms-full.txt also list the comparison,
use-case and solution pages of the marketing site. The backend embeds this
snapshot only for in-product docs search, so those pages are dead weight; drop
them at vendor time. The backend parser also filters to /docs/ as a guard
(see ../src/docs/search.rs).
"""
import re
import sys

DOCS_PREFIX = "https://www.windmill.dev/docs/"
DOCS_SUBSTR = "/docs/"


def is_source(line):
    if not line.startswith("Source:"):
        return None
    rest = line[len("Source:"):].strip()
    if not rest or any(c.isspace() for c in rest):
        return None
    return rest


def strip_full(text):
    """llms-full.txt: keep only /docs/ page sections, verbatim.

    Sections are split on `Source:` marker lines (the only unambiguous
    delimiter — `---` also occurs inside bodies). Each kept section is the exact
    original substring, so docs bodies stay byte-identical.
    """
    lines = text.split("\n")
    offs, pos = [], 0
    for l in lines:
        offs.append(pos)
        pos += len(l) + 1
    src = [(i, is_source(l)) for i, l in enumerate(lines) if is_source(l) is not None]
    if not src:
        return text

    def sec_start(si):
        j = si - 1
        while j >= 0 and lines[j].strip() == "":
            j -= 1
        return j if (j >= 0 and lines[j].startswith("## ")) else si

    starts = [sec_start(si) for si, _ in src]
    kept = [text[: offs[starts[0]]]]  # preamble/header verbatim
    for k, (_, url) in enumerate(src):
        begin = offs[starts[k]]
        end = offs[starts[k + 1]] if k + 1 < len(src) else len(text)
        if url.startswith(DOCS_PREFIX):
            kept.append(text[begin:end])
    out = "".join(kept)
    # A kept section carries its trailing `\n\n---\n\n` separator; if the last
    # points at a dropped section it dangles at EOF, so trim it.
    out = re.sub(r"\n+-{3,}[ \t]*\n+\Z", "\n", out)
    return out if out.endswith("\n") else out + "\n"


ENTRY_RE = re.compile(r"^\s*-\s*\[[^\]]+\]\(([^)\s]+)\)")
HEADER_RE = re.compile(r"^(#{1,6}) ")


def strip_index(text):
    """llms.txt: drop non-/docs index entries, then any `##`+ section left with
    no list items at all (headers with sub-sections or bare-link lists kept)."""
    lines = [
        l
        for l in text.split("\n")
        if not (ENTRY_RE.match(l) and DOCS_SUBSTR not in ENTRY_RE.match(l).group(1))
    ]
    out, i, n = [], 0, len(lines)
    while i < n:
        hm = HEADER_RE.match(lines[i])
        if hm and len(hm.group(1)) >= 2:
            level = len(hm.group(1))
            j = i + 1
            while j < n:
                hm2 = HEADER_RE.match(lines[j])
                if hm2 and len(hm2.group(1)) <= level:
                    break
                j += 1
            if any(lines[k].startswith("- ") for k in range(i + 1, j)):
                out.append(lines[i])
                i += 1
            else:
                i = j  # skip the whole empty section
            continue
        out.append(lines[i])
        i += 1
    return re.sub(r"\n{3,}", "\n\n", "\n".join(out)).rstrip("\n") + "\n"


def main(path):
    text = open(path, encoding="utf-8").read()
    if path.endswith("llms-full.txt"):
        out = strip_full(text)
    elif path.endswith("llms.txt"):
        out = strip_index(text)
    else:
        raise SystemExit(f"strip_non_docs: unexpected file {path}")
    open(path, "w", encoding="utf-8").write(out)


if __name__ == "__main__":
    main(sys.argv[1])
