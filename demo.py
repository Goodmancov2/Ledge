#!/usr/bin/env python3
"""Builds docs/app.html, the page the web demo runs, from the app's own interface, and docs/plugins.js from the
published plugins, when Ledge-Plugins is next to this folder.  ./demo.py"""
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
// The demo never takes a real address or token: these boxes hold placeholders and can't be typed in.
new MutationObserver(() => document.querySelectorAll('.homeset input:not([readonly])').forEach((i, n) => {
  i.readOnly = true; i.value = n ? 'placeholder-token' : 'http://homeassistant.local:8123'; i.title = 'A placeholder. The demo can\u2019t connect to a real home';
})).observe(document, { childList: true, subtree: true });
</script>
<script>""" % json.dumps(icons)
# Safari's name for San Francisco means nothing to other browsers.
font = lambda css: css.replace("-apple-system,", "-apple-system,BlinkMacSystemFont,system-ui,").replace('ui-monospace,"SF Mono",', 'ui-monospace,"SF Mono",Menlo,')
html = font((here / "ui/index.html").read_text())
assert html.count("<script>") == 1
(here / "docs/app.html").write_text("<!-- Made by demo.py from ui/index.html. Most icons: Lucide, ISC licence, see icons/LICENSE -->\n" + html.replace("<script>", bridge, 1))

version = re.search(r'^version = "(.*)"', (here / "Cargo.toml").read_text(), re.M)[1]
page = here / "docs/index.html"
page.write_text(re.sub(r'<html lang="en"[^>]*>', f'<html lang="en" data-version="{version}">', page.read_text(), count=1))

shop = here.parent / "Ledge-Plugins/dist"
if shop.exists():
    offers = json.loads(json.loads((shop / "index.json").read_text())["body"])["plugins"]
    packs = {p["id"]: json.loads((shop / f"{p['id']}-{p['version']}.json").read_text()) for p in offers}
    all = {"js": (here / "ui/plugin.js").read_text(), "css": font((here / "ui/plugin.css").read_text()), "offers": offers, "packs": packs}
    (here / "docs/plugins.js").write_text("// Made by demo.py from the published plugins. Their icons: Lucide, ISC licence, see icons/LICENSE\nwindow.PLUGINS = " + json.dumps(all, ensure_ascii=False) + ";\n")
