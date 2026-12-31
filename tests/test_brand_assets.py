"""Keep the shipped icon, theme lockups and generated desktop artwork in sync, without image dependencies."""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
import re
import struct
import xml.etree.ElementTree as ET

from freehand import server

ROOT = Path(__file__).resolve().parents[1]
NS = "{http://www.w3.org/2000/svg}"
PALETTE = ("#B2A0FF", "#7565E9", "#24B5B0", "#8DECD0")


def svg(name):
    return ET.parse(ROOT / name).getroot()


def colors(root):
    return tuple(g.get("stop-color") for g in root.iter(NS + "stop"))


def mark_paths(root):
    mark = root.find(f".//{NS}g[@class='mark']")
    assert mark is not None
    return [(p.get("d"), p.get("stroke"), p.get("pathLength")) for p in mark.iter(NS + "path")]


def word(root):
    return root.find(f".//{NS}g[@class='word']/{NS}path")


def test_threadcrest_geometry_and_palette_match_across_themes_and_startup():
    lockups = []
    for theme in ("light", "dark"):
        logo = svg(f"src/freehand/web/logo-on-{theme}.svg")
        header = svg(f"docs/assets/readme-header-{theme}.svg")
        assert colors(logo) == colors(header) == PALETTE
        assert mark_paths(logo) == mark_paths(header)
        assert len(mark_paths(logo)) == 2
        assert all(length == "1" for _, _, length in mark_paths(logo))
        assert word(logo).get("d") == word(header).get("d")
        assert word(logo).get("fill") == ("#0B0B0C" if theme == "light" else "#F5F5F2")
        assert tuple(stroke for _, stroke, _ in mark_paths(logo)) == (
            ("#694FCA", "#087F80") if theme == "light" else ("url(#fh-splash-violet)", "url(#fh-splash-teal)"))
        lockups.append(([(d, length) for d, _, length in mark_paths(logo)], word(logo).get("d"), logo.get("viewBox")))
    assert lockups[0] == lockups[1]
    splash = svg("src/freehand/web/splash.svg")
    assert lockups[0] == ([(d, length) for d, _, length in mark_paths(splash)], word(splash).get("d"), splash.get("viewBox"))
    icon = svg("src/freehand/web/favicon.svg")
    assert colors(icon)[:4] == PALETTE
    assert [(d, length) for d, _, length in mark_paths(icon)] == lockups[0][0]
    approved = svg("docs/brand/threadcrest-symbol.svg")
    assert [(d, length) for d, _, length in mark_paths(approved)] == lockups[0][0]
    assert icon.get("aria-label") == "Threadcrest"
    assert icon.find(NS + "rect").get("rx") == "113"


def test_desktop_rasters_are_current_and_have_the_expected_canvas():
    manifest = json.loads((ROOT / "desktop/build/icons.json").read_text())
    outputs = {"desktop/build/icon.png", "desktop/build/icon-mac.png"}
    assert set(manifest["sha256"]) == outputs | {"src/freehand/web/favicon.svg"}
    assert manifest["size"] == 1024 and manifest["mac_tile"] == 824
    for name, digest in manifest["sha256"].items():
        data = (ROOT / name).read_bytes()
        assert hashlib.sha256(data).hexdigest() == digest, f"Regenerate desktop icons: {name} has changed"
        if name in outputs:
            assert data[:8] == b"\x89PNG\r\n\x1a\n"
            assert data[12:16] == b"IHDR"
            assert struct.unpack(">IIBB", data[16:26]) == (1024, 1024, 8, 6)


def test_desktop_packages_use_the_current_icons():
    build = json.loads((ROOT / "desktop/package.json").read_text())["build"]
    assert build["mac"]["icon"] == "build/icon-mac.png"
    assert build["linux"]["icon"] == "build/icon.png"
    assert {"build/icon.png", "build/icon-mac.png"} <= set(build["files"])


def test_web_serves_the_same_brand_assets_that_ship_on_disk():
    for name in ("favicon.svg", "logo-on-light.svg", "logo-on-dark.svg"):
        data, content_type = server.STATIC["/" + name]
        assert content_type == "image/svg+xml"
        assert data == (ROOT / "src/freehand/web" / name).read_bytes()


def test_readme_shows_real_fixture_promotional_artwork_and_preserves_upstream_attribution():
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    urls = re.findall(r'src="(docs/brand/threadcrest-(?:overview|features)-crest\.png)"', readme)
    assert set(urls) == {"docs/brand/threadcrest-overview-crest.png", "docs/brand/threadcrest-features-crest.png"}
    assert "# Threadcrest" in readme
    assert "https://github.com/microsoft/FreeHand" in readme
    assert "not affiliated with" in readme
    for url in urls:
        data = (ROOT / url).read_bytes()
        assert data[:8] == b"\x89PNG\r\n\x1a\n"
        w, h = struct.unpack(">II", data[16:24])
        assert w >= 1920 and h >= 1080


def test_license_notices_ship_with_both_desktop_and_python():
    package = json.loads((ROOT / "desktop/package.json").read_text())
    extra = {item["to"] for item in package["build"]["extraResources"]}
    assert {"licenses/LICENSE", "licenses/THIRD_PARTY_NOTICES.md", "licenses/wordmark-font-license.txt"} <= extra
    project = (ROOT / "pyproject.toml").read_text()
    for name in ("LICENSE", "THIRD_PARTY_NOTICES.md", "docs/brand/wordmark-font-license.txt"):
        assert f'"{name}"' in project
        assert (ROOT / name).is_file()
