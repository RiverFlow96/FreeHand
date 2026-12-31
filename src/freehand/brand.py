"""Threadcrest terminal wordmark: two interwoven threads in braille cells."""
from __future__ import annotations

from rich.style import Style
from rich.text import Text

from freehand import meter

MARK = ["   ⢀⡴⢦",
        "  ⢀⡴⠋ ⠙⢦",
        "⠠⠴⠋   ⢀⡴⠃",
        "⠐⠒⠦⡀ ⡴⠋",
        "    ⠙⠚"]
ALONG = ["".join(" " if ch == " " else "0123456789abcdefghijklmnopqrstuvwxyz"[min(35, y * 6 + x)]
                 for x, ch in enumerate(line)) for y, line in enumerate(MARK)]
WIDTH = max(len(row) for row in MARK)
NAME = "Threadcrest"
SLOGAN = "Make space for your next idea."
_SCALE = "0123456789abcdefghijklmnopqrstuvwxyz"


def mark(p: dict[str, str]) -> list[Text]:
    """The crest, a row of the terminal per entry, each padded to WIDTH."""
    stops = meter.spectrum(p)
    rows = []
    for cells, along in zip(MARK, ALONG):
        row = Text()
        for ch, at in zip(cells, along):
            row.append(ch, Style(color=meter.ramp(stops, _SCALE.index(at) / (len(_SCALE) - 1))) if ch != " " else None)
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
