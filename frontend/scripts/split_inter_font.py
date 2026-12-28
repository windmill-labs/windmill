"""Split Inter into the files `src/lib/assets/app.css` declares, so a page fetches only the
characters it draws.

    uv run --with fonttools --with brotli python scripts/split_inter_font.py InterVariable.woff2 InterVariable-Italic.woff2

The two arguments are the full fonts of the Inter 4.0 release (https://github.com/rsms/inter).
Prints the `unicode-range` of each part: app.css must carry them exactly, since a character
missing from its range is drawn in a fallback font.
"""

import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

STATIC = Path(__file__).parent.parent / "static"

# Google Fonts' latin range, then the symbols the UI itself writes, so that no page of the
# product needs a second file for them.
LATIN = """0-ff 131 152-153 2bb-2bc 2c6 2da 2dc 304 308 329 2000-206f 20ac 2122 2212 2215 feff fffd
    192 2190-2199 21b5 21d0-21d4 21e7 2211 2248 2260 2264-2265 2318 232b 25b2 25b6 25bc 25c0 25cf
    2605 26a0 2713 2717"""
LATIN_EXT = "100-36f 1d00-1dbf 1e00-1eff 2c60-2c7f a720-a7ff ab30-ab6f"
GREEK_CYRILLIC = "370-52f 1c80-1c8f 1f00-1fff 2de0-2dff a640-a69f"


def parse(spec):
    out = set()
    for part in spec.split():
        first, _, last = part.partition("-")
        out |= set(range(int(first, 16), int(last or first, 16) + 1))
    return out


def ranges(codepoints):
    out, ordered = [], sorted(codepoints)
    start = previous = ordered[0]
    for cp in [*ordered[1:], None]:
        if cp != previous + 1:
            out.append(f"U+{start:x}" + (f"-{previous:x}" if previous != start else ""))
            start = cp
        previous = cp
    return ", ".join(out)


def main(roman, italic):
    for source, main_file, suffix in [
        (roman, "Inter-Variable.woff2", ""),
        (italic, "Inter-Variable-Italic.woff2", "-italic"),
    ]:
        covered = set(TTFont(source).getBestCmap())
        latin = parse(LATIN) & covered
        ext = (parse(LATIN_EXT) & covered) - latin
        greek_cyrillic = (parse(GREEK_CYRILLIC) & covered) - latin
        for file, codepoints in {
            main_file: latin,
            f"fonts/inter-latin-ext{suffix}.woff2": ext,
            f"fonts/inter-greek-cyrillic{suffix}.woff2": greek_cyrillic,
            f"fonts/inter-symbols{suffix}.woff2": covered - latin - ext - greek_cyrillic,
        }.items():
            options = subset.Options()
            options.flavor = "woff2"
            # Apps and documents style text with Inter's optional features (`ss04`, `tnum`).
            options.layout_features = ["*"]
            options.name_IDs = ["*"]
            font = subset.load_font(source, options)
            subsetter = subset.Subsetter(options)
            subsetter.populate(unicodes=codepoints)
            subsetter.subset(font)
            subset.save_font(font, str(STATIC / file), options)
            size = (STATIC / file).stat().st_size
            print(f"/{file} {size}\nunicode-range: {ranges(codepoints)};\n")


main(*sys.argv[1:])
