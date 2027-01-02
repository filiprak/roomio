"""Gets the name, sizes, materials and one photo of a product from its page.

usage: scrape.py URL FOLDER [--image N]
"""

import argparse
import html
import json
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

SIZE = re.compile(r"\d+(?:[.,]\d+)?\s?(?:cm|mm|kg|in|″|\")(?![\w])|\d+\s?[x×]\s?\d+", re.I)
MATERIAL = re.compile(r"\|(?:materia[lł]\w*|matière\w*|zusammensetzung|composition)[^|]{0,40}\|", re.I)
KINDS = {b"\xff\xd8": "jpg", b"\x89P": "png", b"RI": "webp", b"GI": "gif"}


def get(url, limit):
    if urllib.parse.urlsplit(url).scheme not in ("http", "https"):
        sys.exit(f"not a web address: {url}")
    request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
    try:
        with urllib.request.urlopen(request, timeout=30) as answer:
            return answer.read(limit), answer.headers.get_content_charset() or "utf-8"
    except (urllib.error.URLError, TimeoutError) as e:
        sys.exit(f"cannot get {url}: {e}")


def products(value):
    """All schema.org products anywhere in the data."""
    if isinstance(value, list):
        for v in value:
            yield from products(v)
    elif isinstance(value, dict):
        kind = value.get("@type", "")
        if any(k in ("Product", "ProductGroup") for k in (kind if isinstance(kind, list) else [kind])):
            yield value
        for v in value.values():
            yield from products(v)


def plain(value):
    """Text of a schema.org value, which may be wrapped in an object."""
    if isinstance(value, dict):
        parts = [value.get("name"), value.get("value"), value.get("unitText") or value.get("unitCode")]
        return " ".join(str(p) for p in parts if p)
    if isinstance(value, list):
        return ", ".join(plain(v) for v in value)
    return str(value)


def links(value):
    if isinstance(value, str):
        yield value
    elif isinstance(value, list):
        for v in value:
            yield from links(v)
    elif isinstance(value, dict):
        yield from links(value.get("contentUrl") or value.get("url") or [])


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("url")
    args.add_argument("folder", type=Path)
    args.add_argument("--image", type=int, default=1, help="which of the listed images to save")
    args = args.parse_args()

    data, charset = get(args.url, 20_000_000)
    page = data.decode(charset, "replace")

    found = []
    for block in re.findall(r"<script[^>]*ld\+json[^>]*>(.*?)</script>", page, re.S | re.I):
        try:
            found += products(json.loads(block, strict=False))
        except ValueError:
            pass
    product = found[0] if found else {}
    title = re.search(r"<title[^>]*>(.*?)</title>", page, re.S | re.I)
    print("name:", plain(product.get("name") or (html.unescape(title[1]).strip() if title else "?")))
    for key in ("description", "width", "depth", "height", "size", "material", "color", "additionalProperty"):
        if product.get(key):
            print(f"{key}: {plain(product[key])[:1000]}")

    text = re.sub(r"<(script|style|noscript)\b[^>]*>.*?</\1>", " ", page, flags=re.S | re.I)
    text = html.unescape(re.sub(r"<[^>]+>", "|", text))
    text = re.sub(r"\s+", " ", re.sub(r"[\s|]*\|[\s|]*", "|", text))

    print("\nsizes in the text (packages are listed too):")
    shown, end = 0, 0
    for m in SIZE.finditer(text):
        if m.start() < end or shown == 50:
            continue
        end = m.end() + 60
        print("  ", text[max(0, m.start() - 60) : end])
        shown += 1

    print("\nmaterials in the text:")
    end, pieces = 0, []
    for m in MATERIAL.finditer(text):
        if m.start() >= end:
            end = m.end() + 1500
            pieces.append(text[m.start() : end])
    # Many pages have the same text for small and large screens.
    for piece in list({p[:300]: p for p in pieces}.values())[:4]:
        print("  ", piece)

    images = list(links(product.get("image", [])))
    for tag in re.findall(r"<meta[^>]*og:image[\"'][^>]*>", page, re.I):
        images += [html.unescape(u) for u in re.findall(r"content=[\"']([^\"']+)", tag)]
    images = list(dict.fromkeys(urllib.parse.urljoin(args.url, u) for u in images))
    print("\nimages:")
    for i, url in enumerate(images, 1):
        print(f"  {i}. {url}")
    if not 1 <= args.image <= len(images):
        sys.exit("there is no such image on the page")
    photo, _ = get(images[args.image - 1], 50_000_000)
    kind = KINDS.get(photo[:2])
    if not kind:
        sys.exit("the image is not a JPEG, PNG, WebP or GIF")
    args.folder.mkdir(parents=True, exist_ok=True)
    file = args.folder / f"photo.{kind}"
    file.write_bytes(photo)
    print(f"\nsaved image {args.image} as {file}")


main()
