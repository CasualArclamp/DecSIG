# made by CasualArclamp
"""Get the sample files in files.json, one at a time, 10 s apart. Run it again to continue.

Usage: python -I tools/wiki_fetch.py samples/wiki/files.json samples/wiki/media
Audio comes first, then pictures. Each file is checked against the wiki's SHA-1.
"""
import hashlib, json, os, re, sys, time, urllib.parse, urllib.request
index, out = sys.argv[1:3]
os.makedirs(out, exist_ok=True)
files = json.load(open(index, encoding="utf8"))
audio = lambda f: bool(re.search(r"\.(mp3|ogg|wav|flac)$", f["file"], re.I))
# The ten modes of milestone 1 come first.
first = {"STANAG 4285", "High Frequency Data Link (HFDL)", "GMDSS Digital Selective Calling", "SITOR-B",
         "Automatic Link Establishment (2G ALE)", "WEFAX", "FT8", "Radio Teletype (RTTY)",
         "Phase Shift Keying (PSK)", "Morse Code (CW)"}
files.sort(key=lambda f: (not audio(f), not first & set(f["pages"]), f["file"]))
fails = 0
for n, f in enumerate(files, 1):
    u = urllib.parse.urlparse(f["url"])
    if u.hostname != "www.sigidwiki.com" or not u.path.startswith("/images/"):
        print("skip, unexpected address", f["file"], flush=True); continue
    path = os.path.join(out, f["sha1"][:8] + "_" + re.sub(r"[^A-Za-z0-9._-]", "_", f["file"])[-100:])
    if os.path.exists(path): continue
    try:
        r = urllib.request.Request("https://www.sigidwiki.com" + urllib.parse.quote(urllib.parse.unquote(u.path)), headers={"User-Agent": "sample-check/0.1"})
        data = urllib.request.urlopen(r, timeout=120).read()
        if hashlib.sha1(data).hexdigest() != f["sha1"]: raise ValueError("SHA-1 differs")
        with open(path + ".part", "wb") as h: h.write(data)
        os.replace(path + ".part", path); fails = 0
    except Exception as e:
        fails += 1; print("FAIL", f["file"], e, flush=True)
        if fails >= 5: sys.exit("five failures in sequence, stop")
    if n % 50 == 0: print(n, "of", len(files), flush=True)
    time.sleep(10)
print("complete")
