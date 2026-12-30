# made by CasualArclamp
"""List the sample files that the wiki's HF pages name, with size and URL.

Usage: python -I tools/wiki_index.py samples/wiki/pages.json samples/wiki/files.json
The delay of 10 s between requests is the crawl delay in the wiki's robots.txt.
"""
import json, re, sys, time, urllib.parse, urllib.request
src, out = sys.argv[1:3]
pages = json.load(open(src, encoding="utf8"))
names = {}
for title, text in pages.items():
    found = re.findall(r"\|\s*(?:Picture|Signal file)\s*=\s*([^|\n}]+)", text)
    found += re.findall(r"(?:File|Image|Media):([^|\]}\n]+)", text, re.I)
    for f in found:
        f = f.strip().replace("_", " ")
        if re.search(r"\.(mp3|ogg|wav|flac|jpe?g|png|gif)$", f, re.I):
            f = f[0].upper() + f[1:]
            names.setdefault(f, []).append(title)
keys = sorted(names); info = []; missing = []
for i in range(0, len(keys), 50):
    if i: time.sleep(10)
    data = urllib.parse.urlencode({"action": "query", "prop": "imageinfo", "iiprop": "url|size|sha1|user",
        "format": "json", "titles": "|".join("File:" + k for k in keys[i:i+50])}).encode()
    r = urllib.request.Request("https://www.sigidwiki.com/api.php", data=data, headers={"User-Agent": "sample-check/0.1"})
    for p in json.load(urllib.request.urlopen(r, timeout=60))["query"]["pages"].values():
        n = p["title"][5:]
        if "imageinfo" in p:
            e = p["imageinfo"][0]
            info.append({"file": n, "pages": sorted(set(names.get(n, []))), **{k: e.get(k) for k in ("url", "size", "sha1", "user")}})
        else: missing.append(n)
json.dump(info, open(out, "w", encoding="utf8"), ensure_ascii=False, indent=1)
for kind, pat in (("audio", r"\.(mp3|ogg|wav|flac)$"), ("pictures", r"\.(jpe?g|png|gif)$")):
    s = [x["size"] for x in info if re.search(pat, x["file"], re.I)]
    print(kind, len(s), "files", round(sum(s) / 1e6, 1), "MB, largest", round(max(s) / 1e6, 1))
print("missing", len(missing), "| hosts", {urllib.parse.urlparse(x["url"]).netloc for x in info})
audio_pages = {p for x in info if re.search(r"\.(mp3|ogg|wav|flac)$", x["file"], re.I) for p in x["pages"]}
print("modes with audio", len(audio_pages), "of", len(pages))
