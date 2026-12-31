"""Threadcrest terminal wordmark: two interwoven threads in braille cells."""
from __future__ import annotations

from rich.style import Style
from rich.text import Text

from freehand import meter

MARK = [
    "   ⢀⣠⣄⡀",
    "  ⠰⠟⣋⣙⠻⣶⡀",
    " ⢀⣴⡾⠛⠛⠷⣸⡇",
    " ⢸⡏⢶⣤⣤⡾⠟⠁",
    " ⠈⠿⣦⣍⣩⣴⠆",
    "   ⠈⠙⠋⠁"
]
ALONG = [
    "   0000",
    "  3333333",
    " jlnprs66",
    " jl999999",
    " jlnprsu",
    "   nprs"
]
WIDTH = max(len(row) for row in MARK)
NAME = "Threadcrest"
SLOGAN = "Make space for your next idea."
_SCALE = "0123456789abcdefghijklmnopqrstuvwxyz"


def crest_color(p: dict[str, str], cell: str) -> str:
    """Match the violet and teal paths of the approved crest in each terminal theme."""
    index = _SCALE.index(cell)
    bg = p.get("bg", "#0f0f11").lstrip("#")
    light = len(bg) == 6 and sum(int(bg[i:i + 2], 16) for i in (0, 2, 4)) > 510
    if light:
        return "#087F80" if index >= 18 else "#694FCA"
    if index >= 18:
        return meter.blend("#24B5B0", "#8DECD0", (index - 18) / 17)
    return meter.blend("#B2A0FF", "#7565E9", index / 17)

def mark(p: dict[str, str]) -> list[Text]:
    """The crest, a row of the terminal per entry, each padded to WIDTH."""
    rows = []
    for cells, along in zip(MARK, ALONG):
        row = Text()
        for ch, at in zip(cells, along):
            row.append(ch, Style(color=crest_color(p, at)) if ch != " " else None)
        row.append(" " * (WIDTH - len(cells)))
        rows.append(row)
    return rows


def slogan(p: dict[str, str]) -> Text:
    """The slogan, slanted as the logo sets it and in grey: the mark beside it is the one place the spectrum is."""
    return Text(SLOGAN, style=Style(color=p["dim"], italic=True))


def banner(p: dict[str, str], version: str, lines: list[Text], drawn: bool = True) -> list[Text]:
    """The welcome, a Text per row: the mark with the name, the slogan and *lines* (what this session is) beside it.
    Without *drawn* (a terminal that cannot show braille) the same text stands alone."""
    head = Text()
    head.append(NAME, style="bold")
    head.append(f"  v{version}", style="dim")
    beside = [Text(), head, slogan(p), Text(), *lines]
    if not drawn:
        return [Text("  ") + row for row in beside[1:]]
    drawing = mark(p) + [Text(" " * WIDTH)] * max(0, len(beside) - len(MARK))
    rows = []
    for i, row in enumerate(drawing):
        text = beside[i] if i < len(beside) else Text()
        rows.append((Text("  ") + row + Text("   ") + text) if text.plain else Text("  ") + row)
    return rows
