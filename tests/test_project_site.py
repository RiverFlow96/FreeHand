"""Keep the static GitHub Pages entry point portable under /Threadcrest/."""
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.links = []
        self.assets = []
        self.headings = 0

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "h1":
            self.headings += 1
        if "id" in attrs:
            assert attrs["id"] not in self.ids
            self.ids.add(attrs["id"])
        if tag == "a" and "href" in attrs:
            self.links.append(attrs["href"])
        if tag in ("script", "img"):
            self.assets.append(attrs["src"])
        if tag == "link" and attrs.get("rel") in ("stylesheet", "icon"):
            self.assets.append(attrs["href"])
        if tag == "img":
            assert attrs.get("alt")
            assert int(attrs["width"]) > 0 and int(attrs["height"]) > 0


def test_site_references_local_assets_and_valid_anchors_without_external_scripts():
    page = Page()
    source = (DOCS / "index.html").read_text()
    page.feed(source)
    assert page.headings == 1
    assert (DOCS / ".nojekyll").exists()
    for asset in page.assets:
        parts = urlsplit(asset)
        assert not parts.scheme and not parts.netloc and not parts.path.startswith("/")
        assert (DOCS / parts.path).is_file()
    for link in page.links:
        if link.startswith("#"):
            assert link[1:] in page.ids
        elif link != "./":
            assert link.startswith("https://github.com/")
            if "/blob/main/" in link:
                assert (ROOT / link.split("/blob/main/", 1)[1]).is_file()
    assert "https://github.com/RiverFlow96/Threadcrest" in source
    assert "https://github.com/microsoft/FreeHand" in source
    assert "not a production replacement" in source.lower()
    assert "https://riverflow96.github.io/Threadcrest/" in (ROOT / "README.md").read_text()


def test_site_icon_matches_the_packaged_application():
    assert (DOCS / "site-assets/icon.svg").read_bytes() == (
        ROOT / "src/freehand/web/favicon.svg"
    ).read_bytes()
