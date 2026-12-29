"""Split Inter into the files `src/lib/assets/app.css` declares, so a page fetches only the
characters it draws.

    uv run --with fonttools --with brotli python scripts/split_inter_font.py InterVariable.woff2 InterVariable-Italic.woff2

The two arguments are the full fonts of the Inter 4.0 release (https://github.com/rsms/inter).
Prints the `unicode-range` of each part: app.css must carry them exactly, since a character
missing from its range is drawn in a fallback font, and the order printed: where ranges overlap,
the last face declared wins.
"""

import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

FONTS = Path(__file__).parent.parent / "static" / "fonts"

# In the file names. Browsers keep these files for a year, so a changed split needs new names.
VERSION = "v1"

# Google Fonts' latin range, then the symbols the UI itself writes, so that no page of the
# product needs a second file for them.
LATIN = """0-ff 131 152-153 2bb-2bc 2c6 2da 2dc 304 308 329 2000-206f 20ac 2122 2212 2215 feff fffd
    192 2190-2199 21b5 21d0-21d4 21e7 2211 2248 2260 2264-2265 2318 232b 25b2 25b6 25bc 25c0 25cf
    2605 26a0 2713 2717"""
LATIN_EXT = "100-36f 1d00-1dbf 1e00-1eff 2c60-2c7f a720-a7ff ab30-ab6f"
GREEK_CYRILLIC = "370-52f 1c80-1c8f 1f00-1fff 2de0-2dff a640-a69f"
# A letter and its combining accents must come from one file, or the browser draws both in a
# fallback font. The accents would slow every page down in the main file, so the others also hold
# what they combine with.
LATIN_LETTERS = "41-5a 61-7a c0-d6 d8-f6 f8-ff"
GREEK_CYRILLIC_ACCENTS = "300-301 304 306 308 30b 30f 313-314 342 345"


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
    for source, suffix in [(roman, ""), (italic, "-italic")]:
        covered = set(TTFont(source).getBestCmap())
        latin = parse(LATIN) & covered
        ext = parse(LATIN_EXT) & covered
        greek_cyrillic = parse(GREEK_CYRILLIC) & covered
        for part, codepoints in {
            "symbols": covered - latin - ext - greek_cyrillic,
            "greek-cyrillic": greek_cyrillic | (parse(GREEK_CYRILLIC_ACCENTS) & covered),
            "latin-ext": ext | parse(LATIN_LETTERS),
            "latin": latin,
        }.items():
            file = f"inter-{VERSION}-{part}{suffix}.woff2"
            options = subset.Options()
            options.flavor = "woff2"
            # Apps and documents style text with Inter's optional features (`ss04`, `tnum`).
            options.layout_features = ["*"]
            options.name_IDs = ["*"]
            font = subset.load_font(source, options)
            subsetter = subset.Subsetter(options)
            subsetter.populate(unicodes=codepoints)
            subsetter.subset(font)
            subset.save_font(font, str(FONTS / file), options)
            size = (FONTS / file).stat().st_size
            print(f"/fonts/{file} {size}\nunicode-range: {ranges(codepoints)};\n")


main(*sys.argv[1:])
