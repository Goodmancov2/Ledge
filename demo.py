#!/usr/bin/env python3
"""Builds docs/app.html, the page the web demo runs, from the app's own interface.  ./demo.py"""
import base64, json, pathlib, re
here = pathlib.Path(__file__).parent
icons = {}
for f in sorted((here / "docs/icons").glob("*.svg")):
    svg = re.sub(r"<!--.*?-->", "", f.read_text(), flags=re.S)
    if f.stem in ("pinned", "prev", "next", "play", "pause", "sleep", "bolt", "record", "start", "dot"):
        svg = svg.replace('fill="none"', 'fill="currentColor"', 1)
    icons[f.stem] = "data:image/svg+xml;base64," + base64.b64encode(svg.encode()).decode()
bridge = """<script>
// The Mac app answers these messages in Rust; here the page around this frame does.
window.webkit = { messageHandlers: { ledge: { postMessage: s => parent.fromLedge(JSON.parse(s)) } } };
window.ICONS = %s;
</script>
<script>""" % json.dumps(icons)
html = (here / "ui/index.html").read_text()
assert html.count("<script>") == 1
(here / "docs/app.html").write_text("<!-- Made by demo.py from ui/index.html. Icons: Lucide, ISC licence, see icons/LICENSE -->\n" + html.replace("<script>", bridge, 1))

version = re.search(r'^version = "(.*)"', (here / "Cargo.toml").read_text(), re.M)[1]
page = here / "docs/index.html"
page.write_text(re.sub(r'<html lang="en"[^>]*>', f'<html lang="en" data-version="{version}">', page.read_text(), count=1))
